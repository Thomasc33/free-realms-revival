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
        // Somebody else's folder keeps the rights it has.
        #[cfg(windows)]
        Ok(_) if imp::foreign(path) => return check_private(path),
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
    use std::ffi::c_void;
    use std::os::windows::{ffi::OsStrExt, process::CommandExt};
    use std::path::PathBuf;
    use std::process::Command;
    use std::ptr::{null, null_mut};

    /// CREATE_NO_WINDOW: no console pops up, and Ctrl+C here does not reach the child.
    pub fn no_window(command: &mut Command) {
        command.creation_flags(0x0800_0000);
    }

    pub fn running_as_root() -> bool {
        false
    }

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(text: *const u16, revision: u32, descriptor: *mut *mut c_void, size: *mut u32) -> i32;
        fn GetNamedSecurityInfoW(name: *const u16, kind: i32, what: u32, owner: *mut *mut c_void, group: *mut *mut c_void, list: *mut *mut c_void, audit: *mut *mut c_void, descriptor: *mut *mut c_void) -> u32;
        fn CheckTokenMembership(token: *mut c_void, who: *const c_void, member: *mut i32) -> i32;
        fn GetTokenInformation(token: *mut c_void, what: i32, found: *mut c_void, length: u32, size: *mut u32) -> i32;
        fn EqualSid(one: *const c_void, other: *const c_void) -> i32;
        fn IsWellKnownSid(who: *const c_void, kind: i32) -> i32;
        fn LookupAccountSidW(system: *const u16, who: *const c_void, name: *mut u16, name_length: *mut u32, domain: *mut u16, domain_length: *mut u32, kind: *mut i32) -> i32;
    }

    /// A security descriptor that Windows allocated.
    struct Descriptor(*mut c_void);

    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: allocated by Windows with LocalAlloc, and freed only here.
            unsafe { LocalFree(self.0) };
        }
    }

    fn wide(text: &std::ffi::OsStr) -> io::Result<Vec<u16>> {
        let mut text: Vec<u16> = text.encode_wide().collect();
        if text.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        text.push(0);
        Ok(text)
    }

    /// A new folder has its owner-only rule from the start. Made without one, below a parent that passes nothing
    /// on, it would get entries of its own from Windows, for the user and the sign-in session.
    pub fn create_dir(path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let (name, rule) = (wide(path.as_os_str())?, wide("D:P(A;OICI;FA;;;OW)".as_ref())?);
        let mut made = null_mut();
        // SAFETY: both texts end in NUL, `made` is a live local, and `_made` keeps the descriptor for the call.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(rule.as_ptr(), 1, &mut made, null_mut()) == 0 {
                return Err(io::Error::last_os_error());
            }
            let _made = Descriptor(made);
            let attributes = SecurityAttributes { length: size_of::<SecurityAttributes>() as u32, descriptor: made, inherit: 0 };
            if CreateDirectoryW(name.as_ptr(), &attributes) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// Whether the folder belongs to somebody else. An owner that Windows cannot tell or does not know, as on a
    /// network drive, is none.
    pub fn foreign(path: &Path) -> bool {
        const FILE: i32 = 1;
        const OWNER: u32 = 1;
        let Ok(name) = wide(path.as_os_str()) else { return false };
        let (mut owner, mut found) = (null_mut(), null_mut());
        // SAFETY: `name` ends in NUL, every pointer names a live local, and `owner` points into the descriptor
        // that `_found` keeps until the end of the block.
        unsafe {
            if GetNamedSecurityInfoW(name.as_ptr(), FILE, OWNER, &mut owner, null_mut(), null_mut(), null_mut(), &mut found) != 0 {
                return false;
            }
            let _found = Descriptor(found);
            !owner.is_null() && is_foreign(owner)
        }
    }

    /// Whether an owner is neither this user nor, for a program that runs as administrator, the administrators.
    ///
    /// # Safety
    /// `owner` is a valid SID.
    pub unsafe fn is_foreign(owner: *const c_void) -> bool {
        const ADMINISTRATORS: i32 = 26;
        const USER: i32 = 1;
        // GetCurrentProcessToken() of the Windows headers.
        let program = -4isize as *mut c_void;
        // TOKEN_USER: a pointer to the user's SID, which lies behind it. A SID has 68 bytes at most.
        let mut user = [null_mut::<c_void>(); 16];
        let (mut kind, mut member, mut size) = (0, 0, 0);
        let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
        let (mut name_length, mut domain_length) = (name.len() as u32, domain.len() as u32);
        // SAFETY: the caller's SID, live locals, and buffers with their true lengths.
        unsafe {
            if GetTokenInformation(program, USER, user.as_mut_ptr().cast(), size_of_val(&user) as u32, &mut size) == 0 || EqualSid(user[0], owner) != 0 {
                return false;
            }
            if IsWellKnownSid(owner, ADMINISTRATORS) != 0 {
                // Without the administrator's rights Windows counts that group for refusals only.
                return CheckTokenMembership(null_mut(), owner, &mut member) != 0 && member == 0;
            }
            // Last, because it can take long on a company's computer that is away from its network.
            LookupAccountSidW(null(), owner, name.as_mut_ptr(), &mut name_length, domain.as_mut_ptr(), &mut domain_length, &mut kind) != 0
        }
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
        if foreign(path) {
            return Ok(Some("it belongs to another user of this computer.".into()));
        }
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
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn CreateDirectoryW(path: *const u16, attributes: *const SecurityAttributes) -> i32;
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
        let open = dir.clone();
        // Windows may give this folder entries of its own, and then it is refused: see the test below.
        #[cfg(windows)]
        let dir = open.join("new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(check_private(&open).is_err(), "a temporary folder starts with more than its owner");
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
        std::fs::remove_dir_all(&open).unwrap();
    }

    #[cfg(windows)]
    fn icacls(path: &Path, rules: &[&str]) -> bool {
        let program = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join("icacls.exe");
        std::process::Command::new(program).arg(path).args(rules).output().unwrap().status.success()
    }

    /// The access rules as Windows writes them, saved in `beside` for a moment.
    #[cfg(windows)]
    fn rights(path: &Path, beside: &Path) -> String {
        let saved = beside.join("rights");
        assert!(icacls(path, &["/save", &saved.display().to_string()]));
        let bytes = std::fs::read(&saved).unwrap();
        std::fs::remove_file(&saved).unwrap();
        String::from_utf16_lossy(&bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>())
    }

    /// The usual older folder: others can open it only because its parent says so.
    #[cfg(windows)]
    #[test]
    fn an_older_folder_with_inherited_rights_becomes_private_with_its_files() {
        let parent = std::env::temp_dir().join(format!("freerealms-inherited-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&parent).unwrap();
        assert!(icacls(&parent, &["/grant", "*S-1-1-0:(OI)(CI)F"]));
        let (old, world) = (parent.join("old"), parent.join("old").join("world"));
        std::fs::create_dir(&old).unwrap();
        std::fs::write(&world, b"kept").unwrap();
        assert!(rights(&world, &parent).contains(";;;WD)"));
        assert!(check_private(&old).is_err());
        private_dir(&old).unwrap();
        check_private(&old).unwrap();
        let after = rights(&world, &parent);
        assert!(after.contains("D:") && !after.contains(";;;WD)"), "{after}");
        assert_eq!(std::fs::read(&world).unwrap(), b"kept");
        std::fs::remove_dir_all(&parent).unwrap();
    }

    /// A parent that passes nothing on leaves an ordinary new folder with entries of its own. An older folder can
    /// have a stranger's.
    #[cfg(windows)]
    #[test]
    fn a_new_folder_is_private_below_any_parent_and_an_open_one_is_refused() {
        let parent = std::env::temp_dir().join(format!("freerealms-own-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&parent).unwrap();
        // Full control for this folder only: nothing for what is made in it.
        assert!(icacls(&parent, &["/inheritance:r", "/grant:r", "*S-1-3-4:F"]));
        let (new, open) = (parent.join("new"), parent.join("open"));
        imp::create_dir(&new).unwrap();
        check_private(&new).unwrap();
        private_dir(&new).unwrap();
        // What is made in it is private too, and stays so on the next start.
        std::fs::create_dir(new.join("state")).unwrap();
        private_dir(&new.join("state")).unwrap();
        std::fs::create_dir(&open).unwrap();
        std::fs::write(open.join("world"), b"kept").unwrap();
        assert!(icacls(&open, &["/grant", "*S-1-1-0:(OI)(CI)F"]));
        let refused = private_dir(&open).unwrap_err();
        assert!(refused.contains("is not private"), "{refused}");
        assert!(check_private(&open).is_err(), "it stays refused");
        assert_eq!(std::fs::read(open.join("world")).unwrap(), b"kept");
        assert_eq!(std::fs::read_dir(&open).unwrap().count(), 1);
        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_of_another_user_is_not_ours() {
        use std::ffi::c_void;
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn ConvertStringSidToSidW(text: *const u16, sid: *mut *mut c_void) -> i32;
        }
        // Everyone and Users: this program is in both groups. The last is no account that this computer knows.
        for (sid, foreign) in [("S-1-1-0", true), ("S-1-5-32-545", true), ("S-1-5-21-1-2-3-1001", false)] {
            let text: Vec<u16> = sid.encode_utf16().chain([0]).collect();
            let mut owner = std::ptr::null_mut();
            // SAFETY: the text ends in NUL and `owner` is a live local. A few bytes stay until the test ends.
            unsafe {
                assert_ne!(ConvertStringSidToSidW(text.as_ptr(), &mut owner), 0);
                assert_eq!(imp::is_foreign(owner), foreign, "{sid}");
            }
        }
        assert!(imp::foreign(Path::new(&std::env::var_os("SystemRoot").unwrap())), "Windows' own folder");
        assert!(!imp::foreign(Path::new("no such folder")), "nobody can tell");
        let dir = std::env::temp_dir().join(format!("freerealms-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        private_dir(&dir).unwrap();
        assert!(!imp::foreign(&dir));
        // Only an administrator may give a folder away. Refused, it keeps its rights, here the inherited ones.
        let given = dir.join("given");
        std::fs::create_dir(&given).unwrap();
        if icacls(&given, &["/setowner", "*S-1-5-32-545"]) {
            let refused = private_dir(&given).unwrap_err();
            assert!(refused.contains("another user"), "{refused}");
            let after = rights(&given, &dir);
            assert!(after.contains("ID;"), "{after}");
            // Back to the administrators, whose rights this program has. A rule for the owner may no longer
            // count after another owner, so everybody may open the empty folder until it is gone.
            assert!(icacls(&given, &["/setowner", "*S-1-5-32-544"]) && icacls(&given, &["/grant", "*S-1-1-0:F"]));
        }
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
