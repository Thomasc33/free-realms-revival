//! Wine, for the game itself: the launcher and the servers are native programs on macOS and Linux,
//! and only `FreeRealms.exe` needs it. The rules are those of the packages' `packaging/common/core.sh`,
//! which keeps its Wine and its Windows folder ("prefix") in the same places.
//!
//! Wine shares this computer's network, so the client reaches the native servers and the launcher's
//! asset responder on 127.0.0.1 as in Windows. It is no safety cage: the game can read and change
//! the player's files.
use crate::{Result, patch, platform};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{RwLock, atomic::AtomicBool},
    time::Duration,
};

/// Starts the error of a launch that found no Wine that can run the game, so the launcher can offer one.
pub const NO_WINE: &str = "Free Realms is a Windows program, and this computer needs Wine to run it.";
/// Older ones do not run the client's 32-bit half reliably.
const OLDEST: u32 = 8;
/// (R) The CrossOver bottle the launcher makes for the game.
const BOTTLE: &str = "Free Realms Revival";
/// The client's folder is this drive of our Windows folder. (R) A late letter: Wine gives USB sticks
/// the first free one.
const DRIVE: &str = "y:";

/// A Wine build this launcher may download. `packaging/common/pins.sh` has the same; nothing is
/// taken from "latest": change the address and the hash together.
#[derive(Debug, PartialEq, Eq)]
pub struct Build {
    pub name: &'static str,
    url: &'static str,
    sha256: &'static str,
    pub megabytes: u32,
}
const LINUX: Build = Build {
    name: "Wine 11.0",
    url: "https://github.com/Kron4ek/Wine-Builds/releases/download/11.0/wine-11.0-amd64-wow64.tar.xz",
    sha256: "39574efa1132c3ca0d5c77dd2eddbe4a49cca0d6cc2c290ff4924493a1c40314",
    megabytes: 73,
};
const MACOS: Build = Build {
    name: "Wine 11.0",
    url: "https://github.com/Gcenx/macOS_Wine_builds/releases/download/11.0_1/wine-stable-11.0_1-macos-x64.tar.xz",
    sha256: "b50dc50ec7f41d58b115a6b685d4d1315ba3c797bd3aa0f49213f2703cb82388",
    megabytes: 185,
};

/// The opt-in experiment of `packaging/macos/README.md` ("Without Rosetta 2"): Mach9, a Wine for Apple
/// Silicon on macOS 27. The game ran with it on one Mac (README.md, "What was tried").
const MACOS_ARM64: Build = Build {
    name: "the experimental Wine of Mach9 0.8.1",
    url: "https://github.com/athei/mach9/releases/download/v0.8.1/wine-v0.8.1-macos-arm64.tar.xz",
    sha256: "8919bf14223fe977c82be975122d651f3c5d4e9508d28d2f9ad1a7598b933a25",
    megabytes: 115,
};

/// Whether the player asked for that experiment, by the packages' own switch.
fn without_rosetta() -> bool {
    platform::NAME == "macos-arm64" && std::env::var_os("FRR_ARM64_WINE").is_some_and(|value| !value.is_empty())
}

/// The build for a kind of computer (`platform::NAME`). None for Linux on ARM: that one runs Intel
/// programs only.
pub fn build(platform: &str) -> Option<&'static Build> {
    match platform {
        "linux-x64" => Some(&LINUX),
        "macos-arm64" if without_rosetta() => Some(&MACOS_ARM64),
        "macos-arm64" | "macos-x64" => Some(&MACOS),
        _ => None,
    }
}

/// How to get Wine without us.
pub fn advice(platform: &str) -> &'static str {
    match platform {
        "linux-arm64" => "This computer has an ARM processor. Install a Wine that runs Intel Windows programs, such as Hangover, or Wine through FEX or box64, and choose it in Settings.",
        "linux-x64" => "You can install Wine from your distribution, with its 32-bit half (wine32 on Debian and Ubuntu).",
        _ => "You can also install Wine or CrossOver yourself.",
    }
}

/// The player's own choice from Settings: a Wine program or an app holding one. Empty: look for one.
static CHOICE: RwLock<PathBuf> = RwLock::new(PathBuf::new());

pub fn choose(text: &str) {
    if let Ok(mut choice) = CHOICE.write() {
        *choice = PathBuf::from(text.trim());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wine {
    program: PathBuf,
    /// CrossOver keeps its Windows folders ("bottles") itself and is told which by name.
    crossover: bool,
    /// Made for Apple Silicon. It cannot open a Windows folder of an Intel Wine, or the other way round.
    arm64: bool,
    data: PathBuf,
}

/// Inside an app: the WineHQ-style ones, then CrossOver.
const IN_APP: [&str; 2] = [
    "Contents/Resources/wine/bin/wine",
    "Contents/SharedSupport/CrossOver/bin/wine",
];

/// Where Wine may be, best first: the player's choice alone, or `FRR_WINE`, the system's, CrossOver,
/// and the private copy.
fn candidates(choice: &Path, data: &Path) -> Vec<PathBuf> {
    if !choice.as_os_str().is_empty() {
        return match choice.is_dir() {
            true => IN_APP.map(|inside| choice.join(inside)).into(),
            false => vec![choice.to_owned()],
        };
    }
    if without_rosetta() {
        return vec![private_wine(data)];
    }
    let mut found: Vec<PathBuf> = std::env::var_os("FRR_WINE").map(PathBuf::from).into_iter().collect();
    if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let folders = [PathBuf::from("/Applications"), home.join("Applications")];
        for app in ["Wine Stable", "Wine Staging", "Wine Devel"] {
            found.extend(folders.iter().map(|folder| folder.join(format!("{app}.app")).join(IN_APP[0])));
        }
        found.extend(["/opt/homebrew/bin/wine", "/usr/local/bin/wine", "/opt/local/bin/wine"].map(PathBuf::from));
        found.extend(folders.iter().map(|folder| folder.join("CrossOver.app").join(IN_APP[1])));
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        found.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()).map(|p| p.join("wine")));
        found.extend(["/opt/wine-stable/bin/wine", "/opt/wine-staging/bin/wine", "/opt/cxoffice/bin/wine"].map(PathBuf::from));
    }
    found.push(private_wine(data));
    found
}

fn private_wine(data: &Path) -> PathBuf {
    data.join("wine").join(if cfg!(target_os = "macos") && !without_rosetta() { IN_APP[0] } else { "bin/wine" })
}

/// A Mac program for Apple Silicon only: a 64-bit Mach-O header with that processor's number.
fn is_arm64_mac(program: &Path) -> bool {
    let mut head = [0; 8];
    File::open(program).and_then(|mut file| file.read_exact(&mut head)).is_ok()
        && head == [0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]
}

fn has_rosetta() -> bool {
    Command::new("/usr/bin/arch").args(["-x86_64", "/usr/bin/true"]).output().is_ok_and(|out| out.status.success())
}

/// "wine-11.0 (Staging)" is 11.
fn major(version: &str) -> Option<u32> {
    let digits = version.trim().strip_prefix("wine-")?;
    digits.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

impl Wine {
    fn new(program: PathBuf, data: &Path) -> Option<Self> {
        let crossover = program.with_file_name("cxbottle").is_file();
        let arm64 = is_arm64_mac(&program);
        program.is_file().then(|| Self { program, crossover, arm64, data: data.to_owned() })
    }

    /// Its own words for its version; `None` when it does not start or is too old.
    /// A build that names itself in another way passes: the 32-bit check decides.
    fn version(&self) -> Option<String> {
        let out = Command::new(&self.program).arg("--version").stdin(Stdio::null()).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let old = !self.crossover && major(&text).is_some_and(|major| major < OLDEST);
        (out.status.success() && !old).then_some(text)
    }

    /// The Windows folder the game runs in.
    fn prefix(&self) -> PathBuf {
        if !self.crossover {
            let own = self.arm64 && !without_rosetta(); // the experiment has a whole folder of its own
            return self.data.join(if own { "prefix-arm64" } else { "prefix" });
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let bottles = if cfg!(target_os = "macos") { "Library/Application Support/CrossOver/Bottles" } else { ".cxoffice" };
        home.join(bottles).join(BOTTLE)
    }

    /// This Wine in our Windows folder. winemenubuilder would add menu entries and file types of its
    /// own; winedbg would hold a crashed game open behind a window, and the launcher waits for its
    /// end to start it again.
    fn command(&self, overrides: &str) -> Command {
        let mut command = Command::new(&self.program);
        if self.crossover {
            command.args(["--bottle", BOTTLE]);
        } else {
            command.env("WINEPREFIX", self.prefix()).env("WINEARCH", "win64");
        }
        let own = std::env::var("WINEDLLOVERRIDES").unwrap_or_default();
        let all = ["winemenubuilder.exe,winedbg.exe=d", overrides, own.as_str()];
        command.env("WINEDLLOVERRIDES", all.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(";"));
        if std::env::var_os("WINEDEBUG").is_none() {
            command.env("WINEDEBUG", "fixme-all");
        }
        command.stdin(Stdio::null());
        command
    }

    /// The game is a 32-bit program. Ask Wine itself: run its 32-bit command prompt.
    fn runs_32bit(&self) -> bool {
        self.prefix().join("drive_c/windows/syswow64/cmd.exe").is_file()
            && self
                .command("")
                .args([r"C:\windows\syswow64\cmd.exe", "/c", "echo frr-32bit-ok"])
                .output()
                .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "frr-32bit-ok")
    }

    /// Make the Windows folder when there is none, and see that 32-bit programs run in it. A new one
    /// that does not work is taken away again, so another Wine can start afresh.
    fn prepare(&self) -> bool {
        let prefix = self.prefix();
        let new = !prefix.exists();
        if self.crossover {
            if new {
                let tool = self.program.with_file_name("cxbottle");
                let made = Command::new(tool)
                    .args(["--bottle", BOTTLE, "--create", "--template", "win10_64"])
                    .stdin(Stdio::null())
                    .output();
                log::info!("wine: CrossOver bottle made: {}", made.is_ok_and(|out| out.status.success()));
            }
            return self.runs_32bit(); // a bottle is CrossOver's to remove
        }
        if fs::create_dir_all(&prefix).is_err() {
            return false;
        }
        if !prefix.join("system.reg").is_file() {
            // Without mscoree and mshtml Wine skips its offers to fetch .NET and a web engine.
            let _ = self.command("mscoree,mshtml=").args(["wineboot", "-i"]).output();
            close(&prefix);
        }
        if self.runs_32bit() {
            return true;
        }
        if new {
            let server = self.program.with_file_name("wineserver");
            let _ = Command::new(server).arg("-k").env("WINEPREFIX", &prefix).output();
            let _ = fs::remove_dir_all(&prefix);
        }
        false
    }

    /// The command that starts the client. Wine takes the Unix path and shows the game the same
    /// file on the drive that holds it. What Wine says goes to `game.log`.
    pub fn game(&self, executable: &Path, folder: &Path, arguments: &[String]) -> std::io::Result<Command> {
        if !self.crossover {
            mount(&self.prefix(), folder)?;
        }
        let mut command = self.command("");
        command.arg(executable).args(arguments).current_dir(folder);
        if let Ok(log) = File::create(self.data.join("game.log"))
            && let Ok(also) = log.try_clone()
        {
            command.stdout(log).stderr(also);
        }
        Ok(command)
    }
}

/// A new Windows folder of ours shows the game less of the computer: not the whole disk as Z:, and
/// folders of its own for the links to the player's Desktop, Documents and so on (macOS would also
/// ask the player about each). Wine makes these only once. A program that means to can still
/// reach every file: this is tidiness, not a sandbox.
fn close(prefix: &Path) {
    let _ = fs::remove_file(prefix.join("dosdevices/z:"));
    let folders = |path: PathBuf| fs::read_dir(path).into_iter().flatten().flatten();
    for user in folders(prefix.join("drive_c/users")) {
        for folder in folders(user.path()).filter(|f| f.file_type().is_ok_and(|kind| kind.is_symlink())) {
            let _ = fs::remove_file(folder.path()).and_then(|()| fs::create_dir(folder.path()));
        }
    }
}

/// Make `folder` the drive [`DRIVE`]. Without a drive that holds it the game's own relative paths fail.
fn mount(prefix: &Path, folder: &Path) -> std::io::Result<()> {
    let link = prefix.join("dosdevices").join(DRIVE);
    if fs::read_link(&link).is_ok_and(|now| now == folder) {
        return Ok(());
    }
    if fs::symlink_metadata(&link).is_ok() {
        fs::remove_file(&link)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder, &link)?;
    Ok(())
}

fn data() -> Result<PathBuf> {
    let mut home = platform::install_home().ok_or("There is no home folder to keep Wine's files in.")?.into_os_string();
    if without_rosetta() {
        home.push(" arm64"); // where the packages keep the experiment
    }
    Ok(home.into())
}

/// Marks the Wine that last passed `prepare`, as "PROGRAM VERSION", so later starts do not ask again.
fn mark(wine: &Wine, version: &str) -> String {
    format!("{} {version}\n", wine.program.display())
}

/// The Wines here that start and are new enough, with their versions.
fn usable(data: &Path) -> impl Iterator<Item = (Wine, String)> + use<> {
    let choice = CHOICE.read().map(|choice| choice.clone()).unwrap_or_default();
    let data = data.to_owned();
    candidates(&choice, &data).into_iter().filter_map(move |program| {
        let wine = Wine::new(program, &data)?;
        let version = wine.version()?;
        Some((wine, version))
    })
}

/// The Wine [`ready`] prepared.
pub fn find() -> Result<Wine> {
    let data = data()?;
    let good = fs::read_to_string(data.join("wine-ok")).unwrap_or_default();
    usable(&data)
        .find(|(wine, version)| mark(wine, version) == good && wine.prefix().is_dir())
        .map(|(wine, _)| wine)
        .ok_or_else(|| format!("{NO_WINE} No Wine is set up for the game yet."))
}

/// Find a Wine that runs 32-bit programs and make its Windows folder. The first time takes a minute
/// or two; after that a moment. Call it before a login: its token does not live that long.
pub fn ready() -> Result<Wine> {
    if let Ok(wine) = find() {
        return Ok(wine);
    }
    let data = data()?;
    fs::create_dir_all(&data).map_err(|error| format!("Could not make the folder for Wine: {error}"))?;
    let mut tried = Vec::new();
    for (wine, version) in usable(&data) {
        log::info!("wine: trying {version}");
        if wine.prepare() {
            let _ = fs::write(data.join("wine-ok"), mark(&wine, &version));
            return Ok(wine);
        }
        tried.push(wine.program.display().to_string());
    }
    // Without Rosetta 2 an Intel Wine cannot even say its version, so ask about it last.
    if platform::NAME == "macos-arm64" && !has_rosetta() {
        let choice = CHOICE.read().map(|choice| choice.clone()).unwrap_or_default();
        if candidates(&choice, &data).iter().any(|program| program.is_file() && !is_arm64_mac(program)) {
            return Err("This Mac needs Rosetta 2, which Apple provides for running Intel programs. Open Terminal, run \"softwareupdate --install-rosetta\", accept Apple's licence and press Play again.".into());
        }
    }
    Err(match tried.is_empty() {
        true => format!("{NO_WINE} No usable Wine was found (version {OLDEST} or newer)."),
        false => format!("{NO_WINE} The game is a 32-bit program, and this Wine cannot run those: {}.", tried.join(", ")),
    })
}

/// Whether the game was made ready for some Wine before. If not, the first start takes a while.
pub fn prepared() -> bool {
    data().is_ok_and(|data| data.join("wine-ok").is_file())
}

/// Whether the launcher's own copy of Wine is there.
pub fn downloaded() -> bool {
    data().is_ok_and(|data| private_wine(&data).is_file())
}

/// Download the pinned Wine into our own folder. It is unpacked only if its SHA-256 is right.
pub fn download(cancel: &AtomicBool) -> Result<()> {
    let build = build(platform::NAME).ok_or("There is no Wine download for this computer.")?;
    let data = data()?;
    let disk = |error: std::io::Error| format!("Could not unpack Wine: {error}");
    fs::create_dir_all(&data).map_err(disk)?;
    let limit = u64::from(build.megabytes + 50) << 20;
    let url = patch::Url::release(build.url)?;
    let bytes = patch::fetch_optional(&url, limit, Duration::from_secs(3600), cancel)?
        .ok_or("The Wine download is gone from its page.")?;
    if patch::sha256(&bytes)? != build.sha256 {
        return Err("The Wine download was not the expected file. Nothing was installed.".into());
    }
    let (archive, new, wine) = (data.join("wine.tar.xz"), data.join("wine.new"), data.join("wine"));
    fs::write(&archive, bytes).map_err(disk)?;
    if new.exists() {
        fs::remove_dir_all(&new).map_err(disk)?;
    }
    fs::create_dir(&new).map_err(disk)?;
    let unpacked = Command::new("tar").arg("-xJf").arg(&archive).arg("-C").arg(&new).arg("--strip-components=1").output();
    let _ = fs::remove_file(&archive);
    if !unpacked.map_err(disk)?.status.success() {
        let _ = fs::remove_dir_all(&new);
        return Err("Could not unpack Wine. Is the disk full, or is the program xz missing?".into());
    }
    if wine.exists() {
        fs::remove_dir_all(&wine).map_err(disk)?;
    }
    fs::rename(&new, &wine).map_err(disk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_wines_own_words() {
        assert_eq!(major("wine-11.0"), Some(11));
        assert_eq!(major("wine-9.0 (Ubuntu 9.0~repack-4build3)\n"), Some(9));
        assert_eq!(major("wine-10.0-rc2 (Staging)"), Some(10));
        assert_eq!((major("Wine 11"), major(""), major("wine-")), (None, None, None));
    }

    #[test]
    fn a_chosen_wine_is_the_only_one_looked_at() {
        let data = Path::new("data");
        assert_eq!(candidates(Path::new("my/wine"), data), [PathBuf::from("my/wine")]);
        let app = std::env::temp_dir();
        assert_eq!(candidates(&app, data), IN_APP.map(|inside| app.join(inside)));
        assert_eq!(candidates(Path::new(""), data).last(), Some(&private_wine(data)), "ours comes last");
    }

    #[test]
    fn a_wine_for_apple_silicon_gets_a_windows_folder_of_its_own() {
        let data = std::env::temp_dir().join(format!("osfr-wine-arm64-{}", std::process::id()));
        fs::create_dir_all(&data).unwrap();
        let program = data.join("wine");
        for (processor, folder) in [(0x0c, "prefix-arm64"), (0x07, "prefix")] {
            fs::write(&program, [0xcf, 0xfa, 0xed, 0xfe, processor, 0, 0, 1, 0, 0]).unwrap();
            assert_eq!(Wine::new(program.clone(), &data).unwrap().prefix(), data.join(folder));
        }
        fs::remove_dir_all(&data).unwrap();
    }

    /// Live check, run by hand: the pinned builds are still there and still the same bytes.
    #[test]
    #[ignore = "downloads 375 MB"]
    fn live_wine_downloads_match_their_pins() {
        for build in [LINUX, MACOS, MACOS_ARM64] {
            let url = patch::Url::release(build.url).unwrap();
            let limit = u64::from(build.megabytes + 50) << 20;
            let bytes = patch::fetch_optional(&url, limit, Duration::from_secs(1800), &AtomicBool::new(false)).unwrap().unwrap();
            assert_eq!(patch::sha256(&bytes).unwrap(), build.sha256);
        }
    }

    /// The packages and the launcher must fetch the same Wine.
    #[test]
    fn the_pins_are_the_packages_pins() {
        let Ok(pins) = fs::read_to_string("../packaging/common/pins.sh") else { return };
        for (name, build) in [("LINUX", LINUX), ("MACOS", MACOS), ("MACOS_ARM64", MACOS_ARM64)] {
            if !pins.contains(&format!("WINE_{name}_URL=")) {
                assert_eq!(name, "MACOS_ARM64", "only the experiment may be missing");
                continue;
            }
            for line in [
                format!("WINE_{name}_URL='{}'", build.url),
                format!("WINE_{name}_SHA256='{}'", build.sha256),
                format!("WINE_{name}_MB={}", build.megabytes),
            ] {
                assert!(pins.lines().any(|l| l == line), "{line}");
            }
        }
    }

    /// A shell script in Wine's place: what it is given, and what becomes of its Windows folder.
    #[cfg(unix)]
    #[test]
    fn a_prefix_is_made_once_and_a_wine_without_32_bit_leaves_none() {
        let data = std::env::temp_dir().join(format!("osfr-wine-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        let script = |answer: &str| {
            format!(
                "#!/bin/sh\ncase \"$1\" in\n--version) echo wine-11.0;;\nwineboot) mkdir -p \"$WINEPREFIX/drive_c/windows/syswow64\" \"$WINEPREFIX/drive_c/users/me\" \"$WINEPREFIX/dosdevices\"; \
                 ln -s / \"$WINEPREFIX/dosdevices/z:\"; ln -s / \"$WINEPREFIX/drive_c/users/me/Desktop\"; \
                 : >\"$WINEPREFIX/system.reg\"; : >\"$WINEPREFIX/drive_c/windows/syswow64/cmd.exe\"; echo boot >>\"{0}/boots\";;\n\
                 *cmd.exe) echo {answer};;\n*) printf '%s|' \"$WINEPREFIX\" \"$PWD\" \"$@\";;\nesac\n",
                data.display()
            )
        };
        let program = data.join("fake-wine");
        let install = |answer: &str| {
            fs::write(&program, script(answer)).unwrap();
            platform::make_runnable(&program).unwrap();
            Wine::new(program.clone(), &data).unwrap()
        };
        let wine = install("no");
        assert_eq!(wine.version().as_deref(), Some("wine-11.0"));
        assert!(!wine.prepare() && !wine.prefix().exists(), "a useless prefix is taken away");
        let wine = install("frr-32bit-ok");
        assert!(wine.prepare() && wine.prepare());
        assert_eq!(fs::read_to_string(data.join("boots")).unwrap(), "boot\nboot\n", "once for each new prefix");

        let folder = data.canonicalize().unwrap();
        let exe = folder.join("FreeRealms.exe");
        let arguments = ["inifile=Baseline.ini".to_owned(), "Server=127.0.0.1:20042".to_owned()];
        assert!(wine.game(&exe, &folder, &arguments).is_ok(), "and again, with its drive there already");
        assert!(wine.game(&exe, &folder, &arguments).unwrap().status().unwrap().success());
        assert_eq!(fs::read_link(wine.prefix().join("dosdevices/y:")).unwrap(), folder);
        assert!(!wine.prefix().join("dosdevices/z:").exists(), "not the whole disk");
        assert!(!wine.prefix().join("drive_c/users/me/Desktop").is_symlink());
        let expected = format!(
            "{}|{}|{}|inifile=Baseline.ini|Server=127.0.0.1:20042|",
            wine.prefix().display(), folder.display(), exe.display()
        );
        assert_eq!(fs::read_to_string(data.join("game.log")).unwrap(), expected);
        fs::remove_dir_all(&data).unwrap();
    }
}
