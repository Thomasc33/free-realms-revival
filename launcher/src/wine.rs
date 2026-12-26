//! Wine, for the game itself: the launcher and the servers are native programs on macOS and Linux,
//! and only `FreeRealms.exe` needs it. The packages up to v0.5.1 ran the
//! Windows launcher in Wine and kept these same files and folders by the same rules, so theirs are found:
//!
//! - `prefix/`: the Windows folder. `prefix/closed-by-package` is there when one of us marked it as it
//!   was new, and has text once the player has used it. Only a marked folder is ever closed or removed.
//! - `prefix/made-by-wine`: the Wine that made it, [`PRIVATE`] or a path. No other Wine opens it.
//! - `wine/`: the Wine we downloaded. `wine-ok`: the Wine that last worked, "PROGRAM VERSION".
//! - `which-wine` and `lock` in the normal folder: the player's choice on a Mac, and one setup at a time.
//!
//! Mach9 has a whole folder of its own (" arm64"). CrossOver has a bottle of its own, which stays as
//! CrossOver makes it.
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
    sync::{OnceLock, RwLock, atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Starts the error of a launch that found no Wine that can run the game, so the launcher can offer one.
pub const NO_WINE: &str = "Free Realms is a Windows program, and this computer needs Wine to run it.";
/// Older ones do not run the client's 32-bit half reliably.
const OLDEST: u32 = 8;
/// (R) The CrossOver bottle the launcher makes for the game.
const BOTTLE: &str = "Free Realms Revival";
/// Without these two Wine skips its offers to fetch .NET and a web engine, which would wait for the player in
/// the middle of a step. Any program that is the first after a change of Wine makes it update the folder.
const NO_OFFERS: &str = "mscoree,mshtml=";
/// The files that those packages kept too; see above.
const CLOSED: &str = "closed-by-package";
const MAKER: &str = "made-by-wine";
const PRIVATE: &str = "private";
/// There while the game gets a Retina screen's real pixels.
const SHARP: &str = "retina.reg";
const WHICH: &str = "which-wine";
/// A launch that got no answer from Wine, however often it was tried.
const STUCK: &str = "The game could not be prepared. Restart the computer and try again.";
/// (R) No tool that only answers takes this long, also on a slow and busy computer.
const SHORT: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 60 });
/// (R) How long a folder may stand still before anyone looks whether Wine still works. Healthy first
/// preparations on one busy Mac took up to 28 s and stood still for 4 s at most.
const NO_GROWTH: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 60 });
/// (R) Asking the system, waiting for a server's end, and how long nothing may use the processor.
const BRIEF: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 10 });
/// (R) Nobody waits longer, also for a Wine that works.
const LONGEST: Duration = Duration::from_secs(20 * 60);
/// The first try and two more.
const TRIES: u32 = 3;
/// The folders that Wine makes as links to the player's own, for each Windows user (`WINE_LINKS`).
const LINKS: [&str; 7] =
    ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos", "AppData/Roaming/Microsoft/Windows/Templates"];

/// The two ways to run the game. Only a Mac with Apple Silicon and macOS 27 has a choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Wine for Intel; Apple Silicon needs Rosetta 2 for it.
    Normal,
    /// Mach9's Wine for Apple Silicon, always our own copy.
    Mach9,
}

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

/// The first choice on Apple Silicon with macOS 27. The game ran with it on one Mac (README.md, "What was tried").
const MACOS_ARM64: Build = Build {
    name: "Mach9 0.8.1",
    url: "https://github.com/athei/mach9/releases/download/v0.8.1/wine-v0.8.1-macos-arm64.tar.xz",
    sha256: "8919bf14223fe977c82be975122d651f3c5d4e9508d28d2f9ad1a7598b933a25",
    megabytes: 115,
};

/// The build for a kind of computer (`platform::NAME`). None for Linux on ARM: that one runs Intel
/// programs only.
pub fn build(platform: &str, kind: Kind) -> Option<&'static Build> {
    match platform {
        "linux-x64" => Some(&LINUX),
        "macos-arm64" | "macos-x64" if kind == Kind::Mach9 => Some(&MACOS_ARM64),
        "macos-arm64" | "macos-x64" => Some(&MACOS),
        _ => None,
    }
}

/// Whether this is a Mac with Apple Silicon, and its version of macOS. The Intel launcher in Rosetta sees
/// the real processor too.
fn mac() -> (bool, u32) {
    static MAC: OnceLock<(bool, u32)> = OnceLock::new();
    *MAC.get_or_init(|| {
        let ask = |name: &str| {
            let out = Command::new("/usr/sbin/sysctl").args(["-n", name]).output().ok().filter(|_| cfg!(target_os = "macos"));
            out.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned()).unwrap_or_default()
        };
        let version = ask("kern.osproductversion");
        (ask("hw.optional.arm64") == "1", version.split('.').next().and_then(|major| major.parse().ok()).unwrap_or(0))
    })
}

/// Whether the player can choose between [`Kind`]s here.
pub fn mach9_runs_here() -> bool {
    mac().0 && mac().1 >= 27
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

/// What the player answered in this run; `which-wine` has it once that has worked.
static PICK: RwLock<Option<Kind>> = RwLock::new(None);

pub fn pick(kind: Kind) {
    if let Ok(mut pick) = PICK.write() {
        *pick = Some(kind);
    }
}

fn choice() -> PathBuf {
    CHOICE.read().map(|choice| choice.clone()).unwrap_or_default()
}

/// The way in use. `None`: the player has not chosen yet. Who has a Windows folder keeps its Wine.
fn kind_in(base: &Path, choice: &Path) -> Option<Kind> {
    if !choice.as_os_str().is_empty() {
        let mach9 = choice == private_wine(&data(base, Kind::Mach9), Kind::Mach9);
        return Some(if mach9 { Kind::Mach9 } else { Kind::Normal });
    }
    if !mach9_runs_here() {
        return Some(Kind::Normal);
    }
    let made = |kind| data(base, kind).join("prefix/system.reg").is_file().then_some(kind);
    let remembered = fs::read_to_string(base.join(WHICH)).unwrap_or_default();
    PICK.read().ok().and_then(|pick| *pick).or(match remembered.trim() {
        "mach9" => Some(Kind::Mach9),
        "rosetta" => Some(Kind::Normal),
        _ => made(Kind::Normal).or(made(Kind::Mach9)),
    })
}

pub fn kind() -> Option<Kind> {
    kind_in(&base().ok()?, &choice())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wine {
    program: PathBuf,
    /// CrossOver keeps its Windows folders ("bottles") itself and is told which by name.
    crossover: bool,
    kind: Kind,
    data: PathBuf,
}

/// Inside an app: the WineHQ-style ones, then CrossOver.
const IN_APP: [&str; 2] = [
    "Contents/Resources/wine/bin/wine",
    "Contents/SharedSupport/CrossOver/bin/wine",
];

/// Where Wine may be, best first: the player's choice alone, or `FRR_WINE`, the system's, our own copy
/// and CrossOver.
fn candidates(choice: &Path, data: &Path, kind: Kind) -> Vec<PathBuf> {
    if !choice.as_os_str().is_empty() {
        return match choice.is_dir() {
            true => IN_APP.map(|inside| choice.join(inside)).into(),
            false => vec![choice.to_owned()],
        };
    }
    let own = private_wine(data, kind);
    if kind == Kind::Mach9 {
        return vec![own];
    }
    let mut found: Vec<PathBuf> = std::env::var_os("FRR_WINE").map(PathBuf::from).into_iter().collect();
    if cfg!(target_os = "macos") {
        let folders = [PathBuf::from("/Applications"), home().join("Applications")];
        for app in ["Wine Stable", "Wine Staging", "Wine Devel"] {
            found.extend(folders.iter().map(|folder| folder.join(format!("{app}.app")).join(IN_APP[0])));
        }
        found.extend(["/opt/homebrew/bin/wine", "/usr/local/bin/wine", "/opt/local/bin/wine"].map(PathBuf::from));
        found.push(own);
        found.extend(folders.iter().map(|folder| folder.join("CrossOver.app").join(IN_APP[1])));
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        found.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()).map(|p| p.join("wine")));
        found.extend(["/opt/wine-stable/bin/wine", "/opt/wine-staging/bin/wine"].map(PathBuf::from));
        found.push(own);
        found.push("/opt/cxoffice/bin/wine".into());
    }
    found
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn private_wine(data: &Path, kind: Kind) -> PathBuf {
    data.join("wine").join(if cfg!(target_os = "macos") && kind == Kind::Normal { IN_APP[0] } else { "bin/wine" })
}

/// A Mac program for Intel and nothing else, by its Mach-O header. A script is none: it could start any Wine.
fn is_intel_mac(program: &Path) -> bool {
    const INTEL: [u8; 4] = [7, 0, 0, 1];
    let mut head = Vec::new();
    if File::open(program).and_then(|file| file.take(8 + 20 * 8).read_to_end(&mut head)).is_err() || head.len() < 8 {
        return false;
    }
    match head[..4] {
        [0xcf, 0xfa, 0xed, 0xfe] => head[4..8] == INTEL,
        [0xca, 0xfe, 0xba, 0xbe] => {
            let count = usize::from(head[7]);
            head[4..7] == [0; 3] && (1..=8).contains(&count)
                && head[8..].chunks_exact(20).take(count).filter(|part| part[..4] == [1, 0, 0, 7]).count() == count
        }
        _ => false,
    }
}

/// Without Rosetta 2 an Intel Wine cannot start on Apple Silicon.
pub fn needs_rosetta() -> bool {
    mac().0 && !Command::new("/usr/bin/arch").args(["-x86_64", "/usr/bin/true"]).output().is_ok_and(|out| out.status.success())
}
pub const GET_ROSETTA: &str = "This Mac needs Rosetta 2, which Apple provides for running Intel programs. Open Terminal, run \"softwareupdate --install-rosetta\", accept Apple's licence and press Play again.";

/// "wine-11.0 (Staging)" is 11.
fn major(version: &str) -> Option<u32> {
    let digits = version.trim().strip_prefix("wine-")?;
    digits.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn is_crossover(program: &Path) -> bool {
    program.with_file_name("cxbottle").is_file()
}

/// How long a tool may take.
#[derive(Clone, Copy)]
enum Limit<'a> {
    /// For CrossOver, where nobody has seen the deadlock and a cut-off bottle would stay broken.
    None,
    /// For tools that change nothing.
    Total(Duration),
    /// As long as this Windows folder grows or a program in it works.
    Folder(&'a Path),
}

enum Ran {
    /// Whether it was content, and what it printed.
    Ended(bool, String),
    NotStarted,
    /// It took too long, and nothing in the folder worked any more. The tool was ended.
    Stuck,
    /// It took far too long, but something still works. Only the tool was ended.
    Endless,
}

/// Every wait for a Wine tool goes through here. Wine's server can deadlock while it takes in a new process
/// (12.0-rc2 on macOS: `init_process_tracing` waits for a message that never comes), and then nothing that
/// asks it ever ends. A tool that is stuck is ended here, with what it started in its own process group; its
/// server is for [`Wine::end_server`].
fn run(what: &str, command: &mut Command, limit: Limit) -> Ran {
    command.stdin(Stdio::null());
    if matches!(limit, Limit::None) {
        return command.output().map_or(Ran::NotStarted, |out| {
            Ran::Ended(out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_owned())
        });
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    let mut child = match command.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
        Ok(child) => child,
        Err(error) => {
            log::warn!("wine: {what} did not start: {error}");
            return Ran::NotStarted;
        }
    };
    // Read beside the wait: a server that the tool started may keep the pipe open after it.
    let (sender, printed) = mpsc::channel();
    if let Some(mut out) = child.stdout.take() {
        thread::spawn(move || {
            let mut part = [0; 1 << 16];
            while let Ok(count @ 1..) = out.read(&mut part) {
                if sender.send(part[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    let begun = Instant::now();
    let (mut size, mut looked, mut grown, mut pause) = (0, begun, begun, Duration::ZERO);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut text = Vec::new();
                while text.len() < 1 << 26
                    && let Ok(part) = printed.recv_timeout(Duration::from_secs(3))
                {
                    text.extend(part);
                }
                if let Limit::Folder(_) = limit {
                    let (took, pause) = (begun.elapsed().as_secs_f32(), pause.max(grown.elapsed()).as_secs());
                    log::info!("wine: {what} took {took:.1} s, its folder stood still for {pause} s at most");
                }
                return Ran::Ended(status.success(), String::from_utf8_lossy(&text).trim().to_owned());
            }
            Ok(None) => (),
            Err(error) => log::warn!("wine: {what}: {error}"),
        }
        if let Limit::Folder(folder) = limit
            && looked.elapsed() >= Duration::from_secs(1)
        {
            let now = patch::size_of(folder);
            if now != size {
                pause = pause.max(grown.elapsed());
                (size, grown) = (now, Instant::now());
            }
            looked = Instant::now();
        }
        let over = match limit {
            Limit::None => None,
            Limit::Total(time) => (begun.elapsed() >= time).then_some(Ran::Stuck),
            Limit::Folder(_) if begun.elapsed() >= LONGEST => Some(Ran::Endless),
            Limit::Folder(folder) if grown.elapsed() >= NO_GROWTH => {
                if works(folder, child.id()) {
                    log::info!("wine: {what} is slow, but Wine still works");
                    grown = Instant::now();
                    None
                } else {
                    // It may have ended during the look.
                    matches!(child.try_wait(), Ok(None)).then_some(Ran::Stuck)
                }
            }
            Limit::Folder(_) => None,
        };
        if let Some(over) = over {
            log::warn!("wine: {what} did not end in {} s; ending it", begun.elapsed().as_secs());
            // Not waited for yet, so the number is still this child's.
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
            return over;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Wine's own background programs. They say nothing: `winedevice.exe` used 2 % of a processor beside a frozen
/// server (measured with Mach9 0.8.1).
const BACKGROUND: [&str; 6] = ["winedevice.exe", "services.exe", "plugplay.exe", "svchost.exe", "rpcss.exe", "explorer.exe"];

/// The processor time used by each program in the Windows folder `prefix`, its server too, and by `tool`.
/// Wine names the server's own folder after the Windows folder's place on the disk, and all of them have files
/// in there open. `None`: this computer does not tell.
#[cfg(unix)]
fn used(prefix: &Path, tool: u32) -> Option<Vec<(u32, String)>> {
    use std::os::unix::fs::MetadataExt;
    let ask = |program: &str, arguments: &[&str]| match run(program, Command::new(program).args(arguments), Limit::Total(BRIEF)) {
        Ran::Ended(_, text) if !text.is_empty() => Some(text), // lsof also complains when it has told what it knows
        _ => None,
    };
    let about = fs::metadata(prefix).ok()?;
    let server = format!("/server-{:x}-{:x}/", about.dev(), about.ino());
    let (mut here, mut process) = (vec![tool], 0);
    for line in ask("lsof", &["-nPw", "-u", &unsafe { libc::getuid() }.to_string(), "-Fpn"])?.lines() {
        match line.split_at_checked(1) {
            Some(("p", number)) => process = number.parse().ok()?,
            Some(("n", name)) if name.contains(&server) => here.push(process),
            _ => (),
        }
    }
    let times = ask("ps", &["-axo", "pid=,time=,command="])?;
    let times = times.lines().filter(|line| !BACKGROUND.iter().any(|name| line.contains(name))).filter_map(|line| {
        let mut words = line.split_whitespace();
        Some((words.next()?.parse().ok()?, words.next()?.to_owned()))
    });
    Some(times.filter(|(process, _)| here.contains(process)).collect())
}
#[cfg(not(unix))]
fn used(_: &Path, _: u32) -> Option<Vec<(u32, String)>> {
    None
}

/// Whether anything in the Windows folder, or `tool`, uses the processor now: a slow step or a game that is
/// being played does, and nothing on a stuck server. What cannot be known counts as work.
fn works(prefix: &Path, tool: u32) -> bool {
    let before = used(prefix, tool);
    thread::sleep(BRIEF);
    before.is_none() || before != used(prefix, tool)
}

impl Wine {
    fn new(program: PathBuf, data: &Path, kind: Kind) -> Option<Self> {
        let crossover = is_crossover(&program);
        program.is_file().then(|| Self { program, crossover, kind, data: data.to_owned() })
    }

    /// Its own words for its version; `None` when it does not start or is too old, an error when it is stuck.
    /// A build that names itself in another way passes: the 32-bit check decides.
    fn version(&self) -> Result<Option<String>> {
        let limit = if self.crossover { Limit::None } else { Limit::Total(SHORT) };
        match run("--version", Command::new(&self.program).arg("--version"), limit) {
            Ran::Ended(true, text) => {
                let old = !self.crossover && major(&text).is_some_and(|major| major < OLDEST);
                Ok((!old).then_some(text))
            }
            Ran::Ended(..) | Ran::NotStarted => Ok(None),
            Ran::Stuck | Ran::Endless => Err(STUCK.into()),
        }
    }

    fn server(&self, option: &str) {
        let beside = |program: &Path| Some(program.with_file_name("wineserver")).filter(|server| server.is_file());
        let Some(server) = beside(&self.program).or_else(|| beside(&self.program.canonicalize().ok()?)) else {
            return log::warn!("wine: no wineserver beside {}", self.program.display());
        };
        run(&format!("wineserver {option}"), Command::new(server).arg(option).env("WINEPREFIX", self.prefix()), Limit::Total(BRIEF));
    }

    /// Give the server of our Windows folder time to end by itself, which it does soon after its last program:
    /// it saves the registry as it goes. One that stays is left alone.
    fn finish(&self) {
        if !self.crossover {
            self.server("-w");
        }
    }

    /// End the server of our Windows folder, and with it every Windows program in that folder: they end when
    /// their server is gone. `-k9` finds the server by its lock on a file and needs no answer from it.
    fn end_server(&self) {
        self.server("-k9");
        self.server("-w");
    }

    /// End a stuck server in a folder that is kept. Wine notes that it has updated a folder before it does so:
    /// without that note it begins again.
    pub(crate) fn unstick(&self) {
        self.end_server();
        let note = self.prefix().join(".update-timestamp");
        if fs::read_to_string(&note).is_ok_and(|text| text.trim() != "disable") {
            let _ = fs::remove_file(note);
        }
    }

    /// Whether the server of our Windows folder still takes in a new program, or anything there works.
    pub(crate) fn answers(&self) -> bool {
        self.crossover || !matches!(self.echo(), Ran::Stuck)
    }

    /// The Windows folder the game runs in.
    fn prefix(&self) -> PathBuf {
        if !self.crossover {
            return self.data.join("prefix");
        }
        let bottles = if cfg!(target_os = "macos") { "Library/Application Support/CrossOver/Bottles" } else { ".cxoffice" };
        home().join(bottles).join(BOTTLE)
    }

    /// How `made-by-wine` names this one.
    fn name(&self) -> String {
        match self.program == private_wine(&self.data, self.kind) {
            true => PRIVATE.into(),
            false => self.program.display().to_string(),
        }
    }

    /// Whether this Wine may open our Windows folder: the right kind of program, and the one that made it.
    /// A CrossOver bottle is not that folder.
    fn fits(&self) -> bool {
        if self.crossover {
            return self.kind == Kind::Normal;
        }
        if self.kind == Kind::Mach9 && self.name() != PRIVATE {
            return false;
        }
        if self.kind == Kind::Normal && mac().0 && !is_intel_mac(&self.program) {
            return false;
        }
        maker(&self.data, self.kind).is_none_or(|maker| maker == self.name() || same_file(Path::new(&maker), &self.program))
    }

    /// The file that says which Wine last worked, and what it says for this one. CrossOver's is apart: the
    /// packages do not know it.
    fn ok_file(&self) -> PathBuf {
        self.data.join(if self.crossover { "wine-ok-crossover" } else { "wine-ok" })
    }
    fn ok_text(&self, version: &str) -> String {
        format!("{} {version}\n", self.program.display())
    }
    fn worked(&self, version: &str) -> bool {
        let ready = if self.crossover { self.prefix().is_dir() } else { self.prefix().join("system.reg").is_file() };
        ready && fs::read_to_string(self.ok_file()).is_ok_and(|text| text == self.ok_text(version))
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
        // The game brings Microsoft's d3dx9_31.dll. Mach9 prefers it by itself too; this keeps it so.
        let mach9 = if self.kind == Kind::Mach9 { "d3dx9_31=n,b" } else { "" };
        let own = std::env::var("WINEDLLOVERRIDES").unwrap_or_default();
        let all = ["winemenubuilder.exe,winedbg.exe=d", mach9, overrides, own.as_str()];
        command.env("WINEDLLOVERRIDES", all.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(";"));
        if std::env::var_os("WINEDEBUG").is_none() {
            command.env("WINEDEBUG", "fixme-all");
        }
        command.stdin(Stdio::null());
        command
    }

    /// How long a step in our Windows folder may take.
    fn limit<'a>(&self, prefix: &'a Path) -> Limit<'a> {
        if self.crossover { Limit::None } else { Limit::Folder(prefix) }
    }

    fn echo(&self) -> Ran {
        let mut command = self.command(NO_OFFERS);
        command.args([r"C:\windows\syswow64\cmd.exe", "/c", "echo frr-32bit-ok"]);
        run("the 32-bit check", &mut command, self.limit(&self.prefix()))
    }

    /// The game is a 32-bit program. Ask Wine itself: run its 32-bit command prompt. An error: how it got stuck.
    fn runs_32bit(&self) -> std::result::Result<bool, Ran> {
        if !self.prefix().join("drive_c/windows/syswow64/cmd.exe").is_file() {
            return Ok(false);
        }
        match self.echo() {
            Ran::Ended(_, text) => Ok(text == "frr-32bit-ok"),
            Ran::NotStarted => Ok(false),
            stuck => Err(stuck),
        }
    }

    /// Make the Windows folder when there is none, and see that 32-bit programs run in it. When Wine gets
    /// stuck its processes are ended and it is tried again, a new folder from the start.
    fn prepare(&self) -> Result<bool> {
        // An earlier start was cut off: nobody knows how far it came, so begin again. `system.reg` proves
        // nothing, for Wine saves it now and then while it still fills the folder.
        if !self.crossover && self.unused() {
            log::info!("wine: a half-made Windows folder is made again");
            self.remove_new();
        }
        for attempt in 1..=TRIES {
            let stuck = match self.prepare_once() {
                Ok(works) => return Ok(works),
                Err(stuck) => stuck,
            };
            log::warn!("wine: the preparation got stuck (try {attempt} of {TRIES})");
            if !matches!(stuck, Ran::Stuck) {
                break; // something there still works: not ours to end
            }
            if self.unused() {
                self.remove_new();
            } else {
                self.unstick();
            }
        }
        Err(STUCK.into())
    }

    /// Marked by one of us when it was new, and never used by the player.
    fn unused(&self) -> bool {
        let prefix = self.prefix();
        fs::metadata(prefix.join(CLOSED)).is_ok_and(|marker| marker.len() == 0) && !there(&prefix.join("drive_c/FreeRealmsRevival"))
    }

    /// Take a new, unused folder away. Its last programs may still write as they end.
    fn remove_new(&self) {
        self.end_server();
        for _ in 0..25 {
            if fs::remove_dir_all(self.prefix()).is_ok() || !there(&self.prefix()) {
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
        log::warn!("wine: the new Windows folder could not be taken away");
    }

    /// Whether 32-bit programs run in the Windows folder. A new one that does not work is taken away again, so
    /// another Wine can start afresh.
    fn prepare_once(&self) -> std::result::Result<bool, Ran> {
        let prefix = self.prefix();
        if self.crossover {
            if !prefix.exists() {
                let tool = self.program.with_file_name("cxbottle");
                let mut make = Command::new(tool);
                make.args(["--bottle", BOTTLE, "--create", "--template", "win10_64"]);
                let made = run("cxbottle", &mut make, Limit::None);
                log::info!("wine: CrossOver bottle made: {}", matches!(made, Ran::Ended(true, _)));
            }
            return self.runs_32bit(); // a bottle is CrossOver's to remove
        }
        let marker = prefix.join(CLOSED);
        // Marked before Wine fills it, so that a setup that is cut off is closed the next time.
        if fs::create_dir_all(&prefix).is_err()
            || !there(&prefix.join("drive_c"))
                && fs::write(&marker, "").and_then(|()| fs::write(prefix.join(MAKER), self.name() + "\n")).is_err()
        {
            return Ok(false);
        }
        if !prefix.join("system.reg").is_file() {
            match run("wineboot -i", self.command(NO_OFFERS).args(["wineboot", "-i"]), self.limit(&prefix)) {
                Ran::Ended(..) | Ran::NotStarted => self.finish(),
                stuck => return Err(stuck),
            }
        }
        if let Err(error) = close(&prefix, &home()) {
            log::warn!("wine: the Windows folder could not be closed: {error}");
        }
        let runs = self.runs_32bit()?;
        if !runs {
            if self.unused() {
                self.remove_new();
            }
            return Ok(false);
        }
        self.finish();
        // The server writes `system.reg`, by which a finished folder is known, now and then and as it ends.
        let begun = Instant::now();
        while !prefix.join("system.reg").is_file() {
            if begun.elapsed() >= SHORT {
                log::warn!("wine: the new Windows folder was never saved");
                return Err(if works(&prefix, 0) { Ran::Endless } else { Ran::Stuck });
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(true)
    }

    /// Every start closes a marked folder again. After the first, other links in it are the player's.
    fn settle(&self) -> std::io::Result<()> {
        if self.crossover {
            return Ok(());
        }
        let prefix = self.prefix();
        close(&prefix, &home())?;
        if fs::metadata(prefix.join(CLOSED)).is_ok_and(|marker| marker.len() == 0) {
            fs::write(prefix.join(CLOSED), "closed\n")?;
        }
        match prefix.join(MAKER).is_file() {
            true => Ok(()),
            false => fs::write(prefix.join(MAKER), self.name() + "\n"), // a folder from before there was this file
        }
    }

    /// Give the game a Retina screen's real pixels, or the plain ones again. Wine then tells it of a display
    /// scale of 200 %, by which our program makes its window and interface (`interface_size`); the game's own
    /// program would open at half the size. Only Mach9: the other Wine draws too slowly for four times the pixels (R).
    fn sharpen(&self, on: bool) {
        let marker = self.prefix().join(SHARP);
        if self.kind != Kind::Mach9 || self.crossover {
            return;
        }
        // Wine's own settings count as well as the marker: a start may have ended between the two.
        let set = fs::read(self.prefix().join("user.reg"))
            .is_ok_and(|text| String::from_utf8_lossy(&text).contains("\"RetinaMode\"=\"y\""));
        let marked = marker.is_file();
        if on == marked && on == set {
            return;
        }
        // The marker is there before the settings are, and goes after them.
        if on && fs::write(&marker, "").is_err() {
            return log::warn!("wine: Retina pixels left off: the marker cannot be written");
        }
        let (retina, scale) = if on { ("\"y\"", "dword:000000c0") } else { ("-", "-") };
        let text = format!(
            "REGEDIT4\r\n\r\n[HKEY_CURRENT_USER\\Software\\Wine\\Mac Driver]\r\n\"RetinaMode\"={retina}\r\n\r\n\
             [HKEY_CURRENT_USER\\Control Panel\\Desktop]\r\n\"LogPixels\"={scale}\r\n"
        );
        let file = self.prefix().join("drive_c").join(SHARP);
        let set = || run("regedit", self.command(NO_OFFERS).args(["regedit", "/S", &format!(r"C:\{SHARP}")]), Limit::Folder(&self.prefix()));
        let done = fs::write(&file, text).is_ok()
            && match set() {
                Ran::Stuck => {
                    self.unstick();
                    matches!(set(), Ran::Ended(true, _))
                }
                ran => matches!(ran, Ran::Ended(true, _)),
            };
        self.finish(); // the game's own desktop shall start with the new values
        let _ = fs::remove_file(&file);
        // Gone when the settings are taken back, and when they could not be made.
        if on != done {
            let _ = fs::remove_file(&marker);
        }
        log::info!("wine: Retina pixels {}: {done}", if on { "on" } else { "off" });
    }

    /// The command that starts the client. Wine takes the Unix path and shows the game the same
    /// file on the drive that holds it. What Wine says goes to `game.log`.
    pub fn game(&self, executable: &Path, folder: &Path, arguments: &[String]) -> std::io::Result<Command> {
        if !self.crossover {
            mount(&self.prefix(), folder)?;
        }
        self.sharpen(platform::retina() && crate::interface_size::applied(folder));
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

/// Something is there, also a link that leads nowhere now.
fn there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn same_file(one: &Path, other: &Path) -> bool {
    one.canonicalize().is_ok_and(|one| other.canonicalize().is_ok_and(|other| one == other))
}

/// The Wine that made the Windows folder in `data`. One from before `made-by-wine` belongs to the Wine
/// that last worked with it.
fn maker(data: &Path, kind: Kind) -> Option<String> {
    let read = |path: PathBuf| fs::read_to_string(path).ok().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty());
    if let Some(maker) = read(data.join("prefix").join(MAKER)) {
        return Some(maker);
    }
    if !data.join("prefix/system.reg").is_file() {
        return None;
    }
    let last = read(data.join("wine-ok"))?;
    let program = Path::new(last.rsplit_once(" wine-")?.0);
    let name = if program == private_wine(data, kind) { PRIVATE.into() } else { program.display().to_string() };
    (!is_crossover(program)).then_some(name)
}

/// Wine shows Windows programs the whole disk as Z:, and the player's own Desktop, Documents and so on
/// as folders of the Windows user (macOS would also ask the player about each). Take both away, but only
/// in a folder that was marked when it was new: in another one the player may have files behind those
/// links. A program that means to can still reach every file: this is tidiness, not a sandbox. This
/// puts right what a stop between "remove" and "make" left, too.
fn close(prefix: &Path, home: &Path) -> std::io::Result<()> {
    let Ok(marker) = fs::metadata(prefix.join(CLOSED)) else { return Ok(()) };
    let used = marker.len() > 0;
    let folders = |path: &str| fs::read_dir(prefix.join(path)).into_iter().flatten().flatten().map(|entry| entry.path());
    for link in folders("dosdevices").filter(|link| fs::read_link(link).is_ok_and(|target| target == Path::new("/"))) {
        fs::remove_file(link)?;
    }
    let by_wine = |link: &Path| {
        fs::read_link(link).is_ok_and(|target| {
            let own = ["", "Desktop", "Documents", "Downloads", "Music", "Pictures", "Movies", "Videos", "Templates"];
            target.is_absolute() && (!used || own.iter().any(|name| target == home.join(name)))
        })
    };
    for user in folders("drive_c/users").filter(|user| user.is_dir() && !user.ends_with("Public")) {
        let moved = user.join("AppData");
        for name in LINKS {
            // The player moved AppData to a disk that is not there now: leave it alone.
            if name.starts_with("AppData") && moved.is_symlink() && !moved.is_dir() {
                continue;
            }
            let link = user.join(name);
            if by_wine(&link) {
                fs::remove_file(&link)?;
            }
            if !there(&link) {
                fs::create_dir_all(&link)?;
            }
        }
    }
    Ok(())
}

/// See that a drive holds `folder`: without one the game's own relative paths fail. (R) Ours is Y:, a late
/// letter, for Wine gives USB sticks the first free one. A drive that the player made stays as it is.
fn mount(prefix: &Path, folder: &Path) -> std::io::Result<()> {
    let drives = prefix.join("dosdevices");
    let folder = folder.canonicalize()?;
    let letters = || (b'c'..=b'z').map(|letter| drives.join(format!("{}:", letter as char)));
    if letters().any(|drive| drive.canonicalize().is_ok_and(|shows| folder.starts_with(shows))) {
        return Ok(());
    }
    let ours = drives.join("y:");
    if prefix.join(CLOSED).is_file() && ours.is_symlink() {
        fs::remove_file(&ours)?; // the client was somewhere else before
    }
    let free = letters().rev().skip(1).find(|drive| !there(drive));
    let _free = free.ok_or_else(|| std::io::Error::other("the Windows folder has no free drive letter"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder, _free)?;
    Ok(())
}

/// Our normal folder: the packages have the same one.
fn base() -> Result<PathBuf> {
    platform::install_home().ok_or_else(|| "There is no home folder to keep Wine's files in.".into())
}

/// The folder with the Wine and the Windows folder of this kind.
fn data(base: &Path, kind: Kind) -> PathBuf {
    let mut folder = base.as_os_str().to_owned();
    if kind == Kind::Mach9 {
        folder.push(" arm64");
    }
    folder.into()
}

/// One setup at a time, also with the packages' app: it keeps the same lock.
struct Lock {
    #[cfg(target_os = "macos")]
    path: PathBuf,
    #[cfg(not(target_os = "macos"))]
    _file: File,
}

impl Lock {
    fn take(base: &Path) -> Result<Self> {
        const BUSY: &str = "Free Realms Revival is already being set up in another window. Finish that first, then try again.";
        let disk = |error: std::io::Error| format!("Could not make the folder for Wine: {error}");
        fs::create_dir_all(base).map_err(disk)?;
        let path = base.join("lock");
        #[cfg(target_os = "macos")]
        {
            let mut shlock = Command::new("/usr/bin/shlock");
            let taken = shlock.arg("-f").arg(&path).arg("-p").arg(std::process::id().to_string()).output();
            taken.is_ok_and(|out| out.status.success()).then_some(Self { path }).ok_or_else(|| BUSY.into())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let file = File::create(path).map_err(disk)?;
            match file.try_lock() {
                Err(fs::TryLockError::WouldBlock) => Err(BUSY.into()),
                _ => Ok(Self { _file: file }), // a disk without locks must not stop the game
            }
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// The Wines that may open our Windows folder, start and are new enough, with their versions. The one that
/// last worked comes first. Also whether one was stuck.
fn usable(data: &Path, kind: Kind, choice: &Path) -> (Vec<(Wine, String)>, bool) {
    let mut stuck = false;
    let mut found: Vec<_> = candidates(choice, data, kind)
        .into_iter()
        .filter_map(|program| {
            let wine = Wine::new(program, data, kind)?;
            if !wine.fits() {
                log::info!("wine: {} is not the Wine for this Windows folder", wine.program.display());
                return None;
            }
            let version = wine.version().unwrap_or_else(|_| {
                stuck = true;
                None
            })?;
            Some((wine, version))
        })
        .collect();
    found.sort_by_key(|(wine, version)| !wine.worked(version));
    (found, stuck)
}

/// The Wine [`ready`] prepared.
pub fn find() -> Result<Wine> {
    let (base, choice) = (base()?, choice());
    let found = kind_in(&base, &choice).and_then(|kind| usable(&data(&base, kind), kind, &choice).0.into_iter().next());
    found
        .filter(|(wine, version)| wine.worked(version))
        .map(|(wine, _)| wine)
        .ok_or_else(|| format!("{NO_WINE} No Wine is set up for the game yet."))
}

/// Find a Wine that runs 32-bit programs, make its Windows folder and close it. The first time takes a
/// minute or two; after that a moment. Call it before a login: its token does not live that long.
pub fn ready() -> Result<Wine> {
    let (base, choice) = (base()?, choice());
    let kind = kind_in(&base, &choice).ok_or_else(|| format!("{NO_WINE} This Mac can do that in two ways."))?;
    let data = data(&base, kind);
    let _lock = Lock::take(&base)?;
    let disk = |error: std::io::Error| format!("Could not prepare the Windows folder for the game: {error}");
    fs::create_dir_all(&data).map_err(disk)?;
    let mut tried = Vec::new();
    let (found, mut stuck) = usable(&data, kind, &choice);
    for (wine, version) in found {
        if !wine.worked(&version) {
            log::info!("wine: trying {version}");
            let works = wine.prepare().unwrap_or_else(|_| {
                stuck = true;
                false
            });
            if !works {
                tried.push(wine.program.display().to_string());
                continue;
            }
        }
        wine.settle().map_err(disk)?;
        let _ = fs::write(wine.ok_file(), wine.ok_text(&version));
        if mach9_runs_here() && choice.as_os_str().is_empty() {
            let _ = fs::write(base.join(WHICH), if kind == Kind::Mach9 { "mach9\n" } else { "rosetta\n" });
        }
        return Ok(wine);
    }
    if kind == Kind::Normal && needs_rosetta() {
        let other = if mach9_runs_here() { " Or choose Mach9 in Settings, which does not need it." } else { "" };
        return Err(format!("{GET_ROSETTA}{other}"));
    }
    if stuck {
        return Err(STUCK.into());
    }
    if let Some(maker) = maker(&data, kind).filter(|maker| tried.is_empty() && (maker != PRIVATE || !choice.as_os_str().is_empty())) {
        let maker = if maker == PRIVATE { "the one that was downloaded for it".into() } else { maker };
        return Err(format!(
            "The game's Windows folder was made with another Wine: {maker}. A different one could damage it, so nothing was changed. Install or choose that Wine again. To start with a new folder instead, move this one away: {}",
            data.join("prefix").display()
        ));
    }
    Err(match tried.is_empty() {
        true => format!("{NO_WINE} No usable Wine was found (version {OLDEST} or newer)."),
        false => format!("{NO_WINE} The game is a 32-bit program, and this Wine cannot run those: {}.", tried.join(", ")),
    })
}

/// The Windows folders of the packages here, the one in use first.
pub fn windows_folders() -> Vec<PathBuf> {
    let Ok(base) = base() else { return Vec::new() };
    let mut kinds = vec![Kind::Normal];
    if cfg!(target_os = "macos") {
        kinds.push(Kind::Mach9);
        kinds.sort_by_key(|one| Some(*one) != kind_in(&base, Path::new("")));
    }
    kinds.into_iter().map(|kind| data(&base, kind).join("prefix")).collect()
}

/// Whether the game was made ready for this Wine before. If not, the first start takes a while.
pub fn prepared() -> bool {
    base().is_ok_and(|base| {
        kind_in(&base, &choice()).is_some_and(|kind| {
            ["wine-ok", "wine-ok-crossover"].iter().any(|file| data(&base, kind).join(file).is_file())
        })
    })
}

/// Whether the launcher's own copy of this kind of Wine is there.
pub fn downloaded(kind: Kind) -> bool {
    base().is_ok_and(|base| private_wine(&data(&base, kind), kind).is_file())
}

/// Whether there is a Wine of this kind to try, ours or the player's.
pub fn present(kind: Kind) -> bool {
    base().is_ok_and(|base| candidates(&choice(), &data(&base, kind), kind).iter().any(|program| program.is_file()))
}

/// (R) What Wine and its Windows folder still take on the disk, about 1 GB each. A Wine of the player's is there.
pub fn room_to_come() -> u64 {
    const EACH: u64 = 1_000_000_000;
    if !platform::USES_WINE || prepared() {
        return 0;
    }
    let kind = kind().unwrap_or(if mach9_runs_here() { Kind::Mach9 } else { Kind::Normal });
    let folder = base().map_or(0, |base| patch::size_of(&data(&base, kind).join("prefix")));
    EACH.saturating_sub(folder) + if present(kind) { 0 } else { EACH }
}

/// Download the pinned Wine into our own folder. It is unpacked only if its SHA-256 is right.
pub fn download(kind: Kind, cancel: &AtomicBool) -> Result<()> {
    let build = build(platform::NAME, kind).ok_or("There is no Wine download for this computer.")?;
    let base = base()?;
    let data = data(&base, kind);
    let _lock = Lock::take(&base)?;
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
pub(crate) mod tests {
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
        assert_eq!(candidates(Path::new("my/wine"), data, Kind::Normal), [PathBuf::from("my/wine")]);
        let app = std::env::temp_dir();
        assert_eq!(candidates(&app, data, Kind::Normal), IN_APP.map(|inside| app.join(inside)));
        let own = private_wine(data, Kind::Mach9);
        assert_eq!(candidates(Path::new(""), data, Kind::Mach9), [own], "only Mach9 opens Mach9's folder");
    }

    #[test]
    fn only_a_mac_program_for_intel_counts_as_one() {
        let program = std::env::temp_dir().join(format!("osfr-wine-kind-{}", std::process::id()));
        let thin = |processor| vec![0xcf, 0xfa, 0xed, 0xfe, processor, 0, 0, 1, 0, 0];
        let both = [&[0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2, 1, 0, 0, 7][..], &[0; 16], &[1, 0, 0, 12], &[0; 16]].concat();
        for (bytes, intel) in [(thin(7), true), (thin(12), false), (both, false), (b"#!/bin/sh\nexec wine".to_vec(), false)] {
            fs::write(&program, bytes).unwrap();
            assert_eq!(is_intel_mac(&program), intel);
        }
        fs::remove_file(&program).unwrap();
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

    /// The packaging lists every program that is downloaded, these too.
    #[test]
    fn the_pins_are_the_packages() {
        let Ok(pins) = fs::read_to_string("../packaging/common/pins.sh") else { return };
        for (name, build) in [("LINUX", LINUX), ("MACOS", MACOS), ("MACOS_ARM64", MACOS_ARM64)] {
            for line in [
                format!("WINE_{name}_URL='{}'", build.url),
                format!("WINE_{name}_SHA256='{}'", build.sha256),
                format!("WINE_{name}_MB={}", build.megabytes),
            ] {
                assert!(pins.lines().any(|l| l == line), "{line}");
            }
        }
    }

    /// A shell script in Wine's place, in a new data folder.
    #[cfg(unix)]
    fn stand_in(name: &str, answer: &str) -> Wine {
        let data = std::env::temp_dir().join(format!("osfr-wine-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        install(&data.canonicalize().unwrap(), "fake-wine", answer)
    }
    #[cfg(unix)]
    fn install(data: &Path, name: &str, answer: &str) -> Wine {
        let program = data.join(name);
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\n--version) echo wine-11.0;;\nwineboot) user=\"$WINEPREFIX/drive_c/users/me\"; \
             mkdir -p \"$WINEPREFIX/drive_c/windows/syswow64\" \"$user/AppData/Roaming/Microsoft/Windows\" \"$WINEPREFIX/dosdevices\"; \
             ln -s / \"$WINEPREFIX/dosdevices/z:\"; ln -s \"$HOME/Desktop\" \"$user/Desktop\"; ln -s \"$HOME/Mine\" \"$user/Documents\"; \
             ln -s \"$HOME/Templates\" \"$user/AppData/Roaming/Microsoft/Windows/Templates\"; \
             : >\"$WINEPREFIX/system.reg\"; : >\"$WINEPREFIX/drive_c/windows/syswow64/cmd.exe\"; echo boot >>\"{0}/boots\";;\n\
             *cmd.exe) echo {answer};;\n*) printf '%s|' \"$WINEPREFIX\" \"$PWD\" \"$@\";;\nesac\n",
            data.display()
        );
        fs::write(&program, script).unwrap();
        platform::make_runnable(&program).unwrap();
        Wine::new(program, data, Kind::Normal).unwrap()
    }
    /// Retina pixels are set and taken back once each, the marker is there before they are, and settings
    /// without a marker, or a marker without settings, are put right.
    #[cfg(unix)]
    #[test]
    fn retina_pixels_and_their_marker_survive_an_interrupted_start() {
        let mut wine = stand_in("retina", "unused");
        let prefix = wine.prefix();
        fs::create_dir_all(prefix.join("drive_c")).unwrap();
        // As Wine: the values go to user.reg. It also notes each run, and whether the marker was there.
        let script = "#!/bin/sh\ncd \"$WINEPREFIX\"\n[ -e retina.reg ] && echo marked >>runs || echo bare >>runs\n\
                      [ -e broken ] && exit 1\ncase \"$WINEDLLOVERRIDES\" in *mscoree,mshtml=*) ;; *) exit 1;; esac\ngrep -v '=-' drive_c/retina.reg >user.reg\nexit 0\n";
        fs::write(&wine.program, script).unwrap();
        let marker = prefix.join(SHARP);
        let state = || {
            let set = fs::read_to_string(prefix.join("user.reg")).is_ok_and(|text| text.contains("dword:000000c0"));
            (marker.is_file(), set, fs::read_to_string(prefix.join("runs")).unwrap_or_default())
        };
        wine.sharpen(true);
        assert_eq!(state(), (false, false, String::new()), "only Mach9");
        wine.kind = Kind::Mach9;
        wine.sharpen(false);
        assert_eq!(state(), (false, false, String::new()));
        fs::write(prefix.join("broken"), "").unwrap();
        wine.sharpen(true);
        assert_eq!(state(), (false, false, "marked\n".into()), "a failed regedit takes the marker away");
        fs::remove_file(prefix.join("broken")).unwrap();
        for on in [true, true, false, false] {
            wine.sharpen(on);
        }
        assert_eq!(state(), (false, false, "marked\n".repeat(3)));
        wine.sharpen(true);
        fs::remove_file(&marker).unwrap();
        wine.sharpen(false);
        assert_eq!(state(), (false, false, "marked\n".repeat(4) + "bare\n"), "settings without a marker are cleared");
        fs::write(&marker, "").unwrap();
        wine.sharpen(true);
        assert_eq!((state().0, state().1), (true, true), "a marker without settings");
        fs::remove_dir_all(&wine.data).unwrap();
    }
    /// The links that show the game the player's own files.
    #[cfg(unix)]
    fn open_links(prefix: &Path) -> Vec<&'static str> {
        let user = prefix.join("drive_c/users/me");
        let mut open: Vec<_> = LINKS.into_iter().filter(|name| user.join(name).is_symlink()).collect();
        open.extend(prefix.join("dosdevices/z:").is_symlink().then_some("z:"));
        open
    }

    /// What Wine is given, and what becomes of its Windows folder.
    #[cfg(unix)]
    #[test]
    fn a_prefix_is_made_once_and_a_wine_without_32_bit_leaves_none() {
        let wine = stand_in("once", "no");
        let data = wine.data.clone();
        assert_eq!(wine.version().unwrap().as_deref(), Some("wine-11.0"));
        assert!(!wine.prepare().unwrap() && !wine.prefix().exists(), "a useless prefix is taken away");
        let wine = install(&data, "fake-wine", "frr-32bit-ok");
        assert!(wine.prepare().unwrap() && wine.settle().is_ok() && wine.prepare().unwrap());
        assert_eq!(fs::read_to_string(data.join("boots")).unwrap(), "boot\nboot\n", "once for each new prefix");

        let folder = data.join("client");
        fs::create_dir(&folder).unwrap();
        let exe = folder.join("FreeRealms.exe");
        let arguments = ["inifile=Baseline.ini".to_owned(), "Server=127.0.0.1:20042".to_owned()];
        assert!(wine.game(&exe, &folder, &arguments).is_ok(), "and again, with its drive there already");
        assert!(wine.game(&exe, &folder, &arguments).unwrap().status().unwrap().success());
        assert_eq!(fs::read_link(wine.prefix().join("dosdevices/y:")).unwrap(), folder);
        assert!(!wine.prefix().join("dosdevices/x:").is_symlink());
        let expected = format!(
            "{}|{}|{}|inifile=Baseline.ini|Server=127.0.0.1:20042|",
            wine.prefix().display(), folder.display(), exe.display()
        );
        assert_eq!(fs::read_to_string(data.join("game.log")).unwrap(), expected);
        fs::remove_dir_all(&data).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_new_windows_folder_is_closed_also_after_a_cut_off_setup_and_an_older_one_never() {
        let wine = stand_in("close", "frr-32bit-ok");
        let prefix = wine.prefix();
        // The launcher is ended after Wine has made the folder: only the marks are there.
        fs::create_dir_all(&prefix).unwrap();
        fs::write(prefix.join(CLOSED), "").unwrap();
        fs::write(prefix.join(MAKER), wine.name()).unwrap();
        wine.command("").args(["wineboot", "-i"]).output().unwrap();
        assert_eq!(open_links(&prefix).len(), 4);
        // Saved once, but without its 32-bit half: it cannot be finished, so it is made again.
        fs::remove_dir_all(prefix.join("drive_c/windows/syswow64")).unwrap();
        fs::write(prefix.join("half"), "").unwrap();
        assert!(wine.prepare().unwrap() && wine.settle().is_ok());
        assert!(!prefix.join("half").exists());
        assert_eq!(open_links(&prefix), [""; 0]);
        assert!(LINKS.iter().all(|name| prefix.join("drive_c/users/me").join(name).is_dir()));
        // Wine brings its links back, and the player makes one: only Wine's go.
        let documents = prefix.join("drive_c/users/me/Documents");
        fs::remove_dir(&documents).unwrap();
        std::os::unix::fs::symlink("/", prefix.join("dosdevices/z:")).unwrap();
        std::os::unix::fs::symlink(&wine.data, &documents).unwrap();
        wine.settle().unwrap();
        assert_eq!(open_links(&prefix), ["Documents"]);

        // A used folder that lost its 32-bit half stays as it is.
        fs::remove_dir_all(prefix.join("drive_c/windows/syswow64")).unwrap();
        assert!(!wine.prepare().unwrap() && documents.is_symlink());

        // A folder that nobody marked when it was new.
        fs::remove_dir_all(&prefix).unwrap();
        wine.command("").args(["wineboot", "-i"]).output().unwrap();
        assert!(wine.prepare().unwrap() && wine.settle().is_ok());
        assert_eq!(open_links(&prefix).len(), 4);
        fs::remove_file(prefix.join("system.reg")).unwrap();
        assert!(!install(&wine.data, "fake-wine", "no").prepare().unwrap() && prefix.is_dir(), "nor removed");
        fs::remove_dir_all(&wine.data).unwrap();
    }

    /// As Wine with a stuck server: `wineboot` and `cmd.exe` write their number and wait for ever while there is
    /// a file `stuck`, which only `wineserver -k9` in the right Windows folder takes away.
    #[cfg(unix)]
    pub(crate) fn stuck_stand_in(name: &str) -> Wine {
        let wine = stand_in(name, "frr-32bit-ok");
        let data = wine.data.display().to_string();
        let script = fs::read_to_string(&wine.program).unwrap();
        let wait = format!(
            "#!/bin/sh\ncase \"$1\" in --version) ;; *) if [ -e \"{data}/stuck\" ]; then mkdir -p \"$WINEPREFIX\"; \
             : >\"$WINEPREFIX/half\"; sleep 600 & echo $! >>\"{data}/waiting\"; wait; fi;; esac\n"
        );
        fs::write(&wine.program, script.replacen("#!/bin/sh\n", &wait, 1)).unwrap();
        let server = wine.data.join("wineserver");
        let script = format!("#!/bin/sh\necho \"$1 $WINEPREFIX\" >>\"{data}/ends\"\n[ \"$1\" = -k9 ] && rm -f \"{data}/stuck\"\nexit 0\n");
        fs::write(&server, script).unwrap();
        platform::make_runnable(&server).unwrap();
        fs::write(wine.data.join("stuck"), "").unwrap();
        wine
    }
    #[cfg(unix)]
    impl Wine {
        /// Take a stand-in's folder away.
        pub(crate) fn forget(&self) {
            fs::remove_dir_all(&self.data).unwrap();
        }
    }
    #[cfg(unix)]
    fn none_waits(data: &Path) -> bool {
        let numbers = fs::read_to_string(data.join("waiting")).unwrap();
        // The system may take a moment to clear an ended process away.
        numbers.lines().count() == 1
            && (0..100).any(|_| {
                thread::sleep(Duration::from_millis(50));
                numbers.lines().all(|number| unsafe { libc::kill(number.parse().unwrap(), 0) } != 0)
            })
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_first_preparation_is_ended_and_made_again_from_the_start() {
        let wine = stuck_stand_in("stuck-new");
        let prefix = wine.prefix();
        assert!(wine.prepare().unwrap());
        assert!(!prefix.join("half").exists() && prefix.join("system.reg").is_file(), "a new folder");
        assert!(none_waits(&wine.data), "what the stuck one started is ended too");
        let ends = fs::read_to_string(wine.data.join("ends")).unwrap();
        assert_eq!(ends, format!("-k9 {0}\n-w {0}\n-w {0}\n-w {0}\n", prefix.display()), "only this folder's server");
        fs::remove_dir_all(&wine.data).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_check_leaves_an_existing_folder_and_one_that_stays_stuck_says_so() {
        let wine = stuck_stand_in("stuck-old");
        let prefix = wine.prefix();
        fs::create_dir_all(prefix.join("drive_c/windows/syswow64")).unwrap();
        for file in ["system.reg", "drive_c/windows/syswow64/cmd.exe", "drive_c/mine", ".update-timestamp"] {
            fs::write(prefix.join(file), "mine").unwrap();
        }
        assert!(wine.prepare().unwrap(), "the second try answers");
        let note = prefix.join(".update-timestamp");
        assert!(!note.exists(), "Wine shall update the folder again");
        assert!(prefix.join("drive_c/mine").is_file() && prefix.join("half").is_file(), "the same folder");
        assert!(none_waits(&wine.data));
        // A server that nothing ends, and a folder that Wine shall never update.
        fs::write(&note, "disable\n").unwrap();
        fs::write(wine.data.join("stuck"), "").unwrap();
        fs::write(wine.data.join("wineserver"), "#!/bin/sh\nexit 1\n").unwrap();
        assert_eq!(wine.prepare().unwrap_err(), STUCK);
        assert!(note.is_file());
        assert_eq!(fs::read_to_string(prefix.join("drive_c/mine")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(wine.data.join("waiting")).unwrap().lines().count(), 1 + TRIES as usize);
        fs::remove_dir_all(&wine.data).unwrap();
    }

    /// The check waits, as in a folder that Wine updates, while a program there uses the processor.
    #[cfg(unix)]
    #[test]
    fn a_slow_wine_that_still_works_is_waited_for() {
        use std::os::unix::fs::MetadataExt;
        let wine = stuck_stand_in("slow");
        let prefix = wine.prefix();
        fs::create_dir_all(prefix.join("drive_c/windows/syswow64")).unwrap();
        for file in ["system.reg", "drive_c/windows/syswow64/cmd.exe"] {
            fs::write(prefix.join(file), "").unwrap();
        }
        let about = fs::metadata(&prefix).unwrap();
        let server = wine.data.join(format!("server-{:x}-{:x}", about.dev(), about.ino()));
        fs::create_dir(&server).unwrap();
        let mut busy = Command::new("/bin/sh")
            .args(["-c", "exec 3>\"$0/lock\"; while :; do :; done"])
            .arg(&server)
            .spawn()
            .unwrap();
        let (check, stuck) = (wine.clone(), wine.data.join("stuck"));
        let check = thread::spawn(move || check.answers());
        thread::sleep(NO_GROWTH + 4 * BRIEF);
        let waits = !check.is_finished();
        busy.kill().unwrap();
        busy.wait().unwrap();
        assert!(waits && stuck.is_file(), "nothing was ended");
        assert!(!check.join().unwrap(), "now nothing works any more");
        fs::remove_dir_all(&wine.data).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn only_the_wine_that_made_a_windows_folder_opens_it() {
        let wine = stand_in("maker", "frr-32bit-ok");
        let other = install(&wine.data, "other-wine", "frr-32bit-ok");
        let made_by = || maker(&wine.data, Kind::Normal);
        assert_eq!(made_by(), None);
        assert!(wine.prepare().unwrap());
        assert_eq!(made_by(), Some(wine.name()));
        // On Apple Silicon a script is refused before anyone asks who made the folder.
        assert_eq!((wine.fits(), other.fits()), (!mac().0, false));
        // A folder from before `made-by-wine` belongs to the Wine that last worked with it.
        fs::remove_file(wine.prefix().join(MAKER)).unwrap();
        fs::write(other.ok_file(), other.ok_text("wine-9.0 (Ubuntu 9.0)")).unwrap();
        assert_eq!(made_by(), Some(other.name()));
        fs::remove_dir_all(&wine.data).unwrap();
    }
}
