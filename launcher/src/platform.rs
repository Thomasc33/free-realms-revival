//! What differs between Windows, macOS and Linux: names, folders and small services of the system.
//! The larger differences sit beside the code they belong to: `sandbox.rs` (Windows only),
//! `game/windows.rs` and `game/unix.rs`, `patch/windows.rs` and `patch/portable.rs`.
use std::path::{Path, PathBuf};

/// The game is a Windows program: everywhere else it needs Wine (`wine.rs`).
pub const USES_WINE: bool = cfg!(not(windows));

/// The names release files carry. This build takes only files for its own.
pub const WINDOWS_X64: &str = "windows-x64";
pub const NAME: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    WINDOWS_X64
} else if cfg!(all(windows, target_arch = "aarch64")) {
    "windows-arm64"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "macos-arm64"
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    "macos-x64"
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    "linux-arm64"
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "linux-x64"
} else {
    "unknown"
};

/// The file name of a program of ours: `osfr-login` is `osfr-login.exe` in Windows.
pub fn program(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Where the launcher's settings and keys go (in a folder of their own, `auth::ensure_app_directory`):
/// `%APPDATA%`, `~/Library/Application Support`, or `$XDG_CONFIG_HOME` (`~/.config`).
#[cfg(windows)]
pub fn config_home() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from).filter(|path| path.is_absolute())
}

/// The folder for `client/` and `server/`: the same one the Wine packages (`packaging/`) keep their
/// Wine and its Windows folder in, so a native launcher finds those again.
#[cfg(windows)]
pub fn install_home() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    local.is_absolute().then(|| local.join("FreeRealmsExpanded"))
}

/// An absolute folder from the environment, else `fallback` in the home folder. Home folders are
/// links on some systems, and the launcher refuses links in its own paths, so this one is resolved.
#[cfg(unix)]
fn home_folder(variable: Option<&str>, fallback: &str) -> Option<PathBuf> {
    let absolute = |key: &str| std::env::var_os(key).map(PathBuf::from).filter(|path| path.is_absolute());
    let folder = match variable.and_then(absolute) {
        Some(folder) => folder,
        None => {
            let home = absolute("HOME")?;
            home.canonicalize().unwrap_or(home).join(fallback)
        }
    };
    Some(folder.canonicalize().unwrap_or(folder))
}

#[cfg(target_os = "macos")]
pub fn config_home() -> Option<PathBuf> {
    home_folder(None, "Library/Application Support")
}

#[cfg(target_os = "macos")]
pub fn install_home() -> Option<PathBuf> {
    Some(config_home()?.join("Free Realms Revival"))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn config_home() -> Option<PathBuf> {
    home_folder(Some("XDG_CONFIG_HOME"), ".config")
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn install_home() -> Option<PathBuf> {
    Some(home_folder(Some("XDG_DATA_HOME"), ".local/share")?.join("free-realms-revival"))
}

/// The largest inside of a window on the main screen, where the game opens, in points: what the menu
/// bar and the Dock leave, less a title bar. In a taller one the game's picture is squeezed: 1600 x 992
/// showed as 1600 x 959 on a screen of 1080, and 1024 x 768 as 1024 x 748 on one of 810 (2026-12-23).
/// `None` where the launcher goes by the size of the screen.
#[cfg(target_os = "macos")]
pub fn window_room() -> Option<(f32, f32)> {
    const TITLE: f64 = 32.0; // macOS 27; earlier ones have 28
    let main = objc2_app_kit::NSScreen::screens(objc2::MainThreadMarker::new()?).firstObject()?;
    let room = main.visibleFrame().size;
    Some((room.width as f32, (room.height - TITLE) as f32))
}

#[cfg(not(target_os = "macos"))]
pub fn window_room() -> Option<(f32, f32)> {
    None
}

/// Everything the launcher and the programs it starts write is for this account only, as Windows'
/// profile folders are. Call it first in `main`.
pub fn keep_files_private() {
    #[cfg(unix)]
    // SAFETY: umask only sets this process's file mode mask and cannot fail.
    unsafe {
        libc::umask(0o077);
    }
}

/// Show `folder` in the system's file manager.
pub fn open_folder(folder: &Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program).arg(folder).spawn()?;
    if cfg!(unix) {
        // Unix keeps an ended child until someone asks how it ended.
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

/// Let `path` (a server program or the launcher) be started. Downloads arrive as plain files.
pub fn make_runnable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    let _ = path;
    Ok(())
}

/// Let this user write to a file of theirs that says it may only be read. Any other file stays as it is.
pub fn make_writable(path: &Path) {
    let Ok(found) = std::fs::symlink_metadata(path) else { return };
    let mut access = found.permissions();
    if !found.is_file() || !access.readonly() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        access.set_mode(access.mode() | 0o200);
    }
    #[cfg(not(unix))]
    access.set_readonly(false);
    let _ = std::fs::set_permissions(path, access);
}

/// Whether `path` starts as this system's programs do. Windows refuses any other file by itself, but
/// Unix hands one it does not know to the shell, which runs it as a script.
pub fn is_program(path: &Path) -> bool {
    if cfg!(windows) {
        return true;
    }
    let mut head = [0; 4];
    let read = std::fs::File::open(path).and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head));
    read.is_ok()
        && if cfg!(target_os = "macos") {
            // Mach-O for one processor, or for several
            matches!(head, [0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe])
        } else {
            head == *b"\x7fELF"
        }
}

/// System name, version and processor, and this computer's name.
#[cfg(unix)]
pub(crate) fn uname() -> Option<(String, String)> {
    // SAFETY: a zeroed structure of the documented type; on success every field is NUL terminated.
    unsafe {
        let mut names: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut names) != 0 {
            return None;
        }
        let text = |field: *const libc::c_char| std::ffi::CStr::from_ptr(field).to_string_lossy().into_owned();
        let system = [names.sysname.as_ptr(), names.release.as_ptr(), names.machine.as_ptr()].map(text).join(" ");
        Some((system, text(names.nodename.as_ptr())))
    }
}

/// What this computer is called, for the player's other devices.
pub fn computer_name() -> String {
    #[cfg(unix)]
    let name = uname().map(|(_, name)| name).unwrap_or_default();
    #[cfg(not(unix))]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    name.split('.').next().unwrap_or_default().to_owned()
}
