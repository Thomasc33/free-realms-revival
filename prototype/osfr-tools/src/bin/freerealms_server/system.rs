//! What differs between Windows and the others: owner-only folders, the stop signals, and running
//! as root. Also the one place that cleans text before a terminal shows it.
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Ctrl+C, a closed window, `systemctl stop`: the supervisor polls this.
pub static STOP: AtomicBool = AtomicBool::new(false);
/// The servers have saved and stopped, so Windows may end this program.
pub static FINISHED: AtomicBool = AtomicBool::new(false);

/// Text from a player, a client or a server log, safe to print: one line, no control or escape
/// characters, none that are invisible or turn the reading direction, and a bounded length.
pub fn clean(text: &str) -> String {
    const MOST: usize = 1000;
    let cut = text.char_indices().nth(MOST).map(|(at, _)| at);
    let shown = osfr_tools::player_reports::plain(&text[..cut.unwrap_or(text.len())]);
    if cut.is_some() { shown + "..." } else { shown }
}

/// Words of a player under a line of ours: a mark in front of every line, also where a long one wraps, so that
/// none of it can look like ours. (R) Narrow enough for a window of 80 columns, wide characters counted twice.
pub fn quoted(text: &str) -> String {
    const WIDE: usize = 64;
    let mut out = String::from("    > ");
    let mut at = 0;
    for word in osfr_tools::player_reports::plain(text).split(' ') {
        let wide = |c: char| if c.is_ascii() { 1 } else { 2 };
        let long: usize = word.chars().map(wide).sum();
        if at > 0 && at + 1 + long > WIDE {
            out += "\n    > ";
            at = 0;
        } else if at > 0 {
            out.push(' ');
            at += 1;
        }
        for c in word.chars() {
            if at + wide(c) > WIDE {
                out += "\n    > ";
                at = 0;
            }
            out.push(c);
            at += wide(c);
        }
    }
    out
}

/// Make `path` a folder that only its owner may open, or tighten the one that is there.
pub fn private_dir(path: &Path) -> Result<(), String> {
    let failed = |error: io::Error| format!("Cannot make {} private: {error}", path.display());
    match std::fs::symlink_metadata(path) {
        Ok(found) if !found.is_dir() => return Err(format!("{} is a link or a file, not a folder.", path.display())),
        Ok(_) => {}
        Err(_) => imp::create_dir(path).map_err(failed)?,
    }
    imp::restrict(path).map_err(failed)?;
    check_private(path)
}

/// `Err` says who else can open the folder.
pub fn check_private(path: &Path) -> Result<(), String> {
    match imp::others(path) {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(format!("{} is not private: {why}", path.display())),
        Err(error) => Err(format!("Cannot check who may open {}: {error}", path.display())),
    }
}

/// Write a file whole, readable by its owner only.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    osfr_tools::character_store::replace_bytes(path, bytes)
        .and_then(|()| imp::restrict_file(path))
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))
}

pub use imp::{catch_stop, no_window, running_as_root};

#[cfg(unix)]
mod imp {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::process::Command;

    pub fn no_window(command: &mut Command) {
        // Ctrl+C in the terminal goes to a whole process group: the servers get their own, so
        // they hear only from us and can save.
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    fn user() -> io::Result<u32> {
        let out = Command::new("/usr/bin/id").arg("-u").output()?;
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .map_err(|_| io::Error::other("the id program gave no user number"))
    }

    pub fn running_as_root() -> bool {
        user().is_ok_and(|id| id == 0)
    }

    pub fn create_dir(path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::DirBuilder::new().mode(0o700).create(path)
    }

    pub fn restrict(path: &Path) -> io::Result<()> {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
    }

    pub fn restrict_file(path: &Path) -> io::Result<()> {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
    }

    pub fn others(path: &Path) -> io::Result<Option<String>> {
        let found = fs::metadata(path)?;
        Ok(if found.uid() != user()? {
            Some("it belongs to another user of this computer.".into())
        } else if found.mode() & 0o077 != 0 {
            Some("other users of this computer can open it.".into())
        } else {
            None
        })
    }

    unsafe extern "C" {
        fn signal(number: i32, handler: usize) -> usize;
    }

    extern "C" fn on_signal(_: i32) {
        // Only an atomic store: nothing else is allowed inside a signal handler.
        STOP.store(true, Ordering::Relaxed);
    }

    pub fn catch_stop() {
        const IGNORED: usize = 1;
        for number in [1, 2, 15] {
            // SAFETY: `signal` with a valid number and either our handler, which only stores to
            // an atomic, or the documented "ignore" value. HUP stays ignored under nohup.
            unsafe {
                if signal(number, on_signal as *const () as usize) == IGNORED && number == 1 {
                    signal(number, IGNORED);
                }
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    /// CREATE_NO_WINDOW: no console pops up, and Ctrl+C here does not reach the child.
    pub fn no_window(command: &mut Command) {
        command.creation_flags(0x0800_0000);
    }

    pub fn running_as_root() -> bool {
        false
    }

    pub fn create_dir(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }

    fn icacls(path: &Path, arguments: &[&str]) -> io::Result<()> {
        let system = std::env::var_os("SystemRoot").ok_or(io::Error::other("SystemRoot is not set"))?;
        let mut command = Command::new(PathBuf::from(system).join("System32").join("icacls.exe"));
        command.arg(path).args(arguments);
        no_window(&mut command);
        let out = command.output()?;
        if out.status.success() {
            Ok(())
        } else {
            Err(io::Error::other(clean(&String::from_utf8_lossy(&out.stderr))))
        }
    }

    /// The launcher's rule for its own keys: nothing inherited, and full control for the owner
    /// alone (S-1-3-4, "owner rights"). Everything made inside inherits it.
    pub fn restrict(path: &Path) -> io::Result<()> {
        icacls(path, &["/inheritance:r", "/grant:r", "*S-1-3-4:(OI)(CI)F"])
    }

    /// Files inherit the folder's rule.
    pub fn restrict_file(_: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn others(path: &Path) -> io::Result<Option<String>> {
        // `/save` writes the rules in the one form that is the same in every Windows language.
        // The name is new each time: two commands may check at once.
        let mut number = [0u8; 8];
        getrandom::getrandom(&mut number).map_err(|_| io::Error::other("no randomness"))?;
        let saved = path.join(format!("rights-{}.tmp", u64::from_le_bytes(number)));
        let text = icacls(path, &["/save", &saved.display().to_string()]).and_then(|()| std::fs::read(&saved));
        let _ = std::fs::remove_file(&saved);
        let units: Vec<u16> = text?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        Ok(strangers(&String::from_utf16_lossy(&units)))
    }

    /// Whether the saved rules let in anyone but the owner, the system and administrators.
    pub fn strangers(saved: &str) -> Option<String> {
        let Some((_, rules)) = saved.split_once("D:") else {
            return Some("it has no access rules.".into());
        };
        if !rules.contains('(') {
            return Some("it has no access rules.".into());
        }
        rules
            .split('(')
            .skip(1)
            .filter_map(|rule| rule.split(')').next())
            .any(|rule| {
                let who = rule.split(';').nth(5).unwrap_or_default();
                rule.starts_with("A;") && !matches!(who, "OW" | "SY" | "BA" | "S-1-3-4")
            })
            .then(|| "other users of this computer may be able to open it.".into())
    }

    type Handler = unsafe extern "system" fn(u32) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<Handler>, add: i32) -> i32;
    }

    unsafe extern "system" fn on_event(event: u32) -> i32 {
        STOP.store(true, Ordering::Relaxed);
        // Close, sign-out and shutdown end this process as soon as the handler returns, so hold
        // it while the servers save (Windows itself sets the limit, a few seconds).
        if event >= 2 {
            for _ in 0..300 {
                if FINISHED.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        1
    }

    pub fn catch_stop() {
        // SAFETY: a handler with the documented signature that lives as long as the program.
        unsafe {
            SetConsoleCtrlHandler(Some(on_event), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_text_cannot_steer_the_terminal() {
        for (raw, shown) in [
            ("Bob Smith", "Bob Smith"),
            ("Zo\u{eb} \u{41b}\u{438}", "Zo\u{eb} \u{41b}\u{438}"),
            ("\u{1b}[2J\u{1b}[31mBob", "[2J [31mBob"),
            ("\u{1b}]0;title\u{7}Bob", "]0;title Bob"),
            ("\u{9b}31mBob", "31mBob"),
            ("Bob\r\nServer: you are banned", "Bob Server: you are banned"),
            ("a\u{202e}b\u{200b}c\u{feff}", "a b c"),
            ("\u{0}\t\u{8}", ""),
        ] {
            assert_eq!(clean(raw), shown, "{raw:?}");
        }
        assert_eq!(clean(&"x".repeat(5000)).len(), 1003, "a cut line says so");
        // Spaces cannot push made-up words to where they look like a line of ours.
        let faked = quoted(&format!("They are mean{}2026-12-24 12:01 [tell] come here {}", " ".repeat(60), "\u{754c}".repeat(200)));
        assert!(faked.contains("mean 2026") && faked.lines().count() > 6, "{faked}");
        for line in faked.lines() {
            assert!(line.starts_with("    > ") && line.chars().count() <= 70, "{line}");
        }
    }

    #[test]
    fn a_private_folder_stays_private_and_an_open_one_is_reported() {
        let dir = std::env::temp_dir().join(format!("freerealms-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(check_private(&dir).is_err(), "a temporary folder starts with more than its owner");
        private_dir(&dir).unwrap();
        check_private(&dir).unwrap();
        let key = dir.join("key");
        write_private(&key, b"secret").unwrap();
        assert_eq!(std::fs::read(&key).unwrap(), b"secret");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(private_dir(&key).is_err(), "a file is no folder");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_rules_are_read_in_their_language_free_form() {
        assert!(imp::strangers("x\r\nD:P(A;OICI;FA;;;OW)\r\n").is_none());
        assert!(imp::strangers("x\r\nD:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)").is_none());
        for open in ["D:(A;OICI;FA;;;OW)(A;OICIID;0x1200a9;;;BU)", "D:P(A;;FA;;;WD)", "D:NO_ACCESS_CONTROL", ""] {
            assert!(imp::strangers(open).is_some(), "{open}");
        }
    }
}
