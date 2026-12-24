//! Counts a player who starts the game, without knowing who: `playcount` says when and with which file,
//! and this downloads that file. GitHub's own download counter does the counting (docs/Player-Count.md).
use crate::patch::{Url, fetch_bytes};
use playcount::{System, TAG};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

/// Where the files are. `None` for every build but our own releases: a developer's build, a test and a fork
/// count nobody. `OSFR_PLAYER_COUNT_BASE` at build time names a stand-in for GitHub on this computer.
pub const BASE: Option<&str> = if cfg!(test) {
    None
} else if let Some(stand_in) = option_env!("OSFR_PLAYER_COUNT_BASE") {
    Some(stand_in)
} else {
    match (option_env!("OSFR_RELEASE_VERSION"), option_env!("GITHUB_REPOSITORY")) {
        (Some(_), Some(repository)) if same(repository, crate::release::REPO) => {
            Some("https://github.com/Thomasc33/free-realms-revival/releases/download")
        }
        _ => None,
    }
};

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    at == a.len() && at == b.len()
}

const FILE: &str = "player-count.txt";

/// One at a time: a start of the game, or the switch in Settings.
static BUSY: Mutex<()> = Mutex::new(());

fn system() -> System {
    match crate::wine_host().as_deref() {
        Some("Darwin") => System::Mac,
        Some(_) => System::Linux,
        None if cfg!(windows) => System::Windows,
        None if cfg!(target_os = "macos") => System::Mac,
        None => System::Linux,
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::auth::ensure_app_directory().ok()?.join(FILE))
}

/// The game has started. Returns at once; what goes wrong is a line in the log and is tried again at a
/// later start. `on` is the player's choice, which may change while this waits.
pub fn played(on: Arc<AtomicBool>) {
    // GitHub Actions and most other build services set CI.
    let Some(base) = BASE.filter(|_| std::env::var_os("CI").is_none()) else { return };
    std::thread::spawn(move || {
        let _one = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        if !on.load(Ordering::Relaxed) {
            return;
        }
        let Some(file) = file() else { return };
        match playcount::played(&file, SystemTime::now(), system(), |asset| download(base, asset)) {
            Ok(Some(asset)) => log::info!("player count: {asset}"),
            Ok(None) => (),
            Err(error) => log::info!("player count: not counted this time: {error}"),
        }
    });
}

fn download(base: &str, asset: &str) -> crate::Result<()> {
    let url = Url::release(&format!("{base}/{TAG}/{asset}"))?;
    fetch_bytes(&url, 4096, &AtomicBool::new(false)).map(drop)
}

/// The player turned counting on or off. Off: the last counted day goes too. On again: this
/// installation is not a new one, so an empty file stands in for the day that was forgotten.
pub fn switched(on: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let _one = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(file) = file()
            && let Err(error) = settle(&file, on.load(Ordering::Relaxed))
        {
            log::info!("player count: {FILE}: {error}");
        }
    });
}

fn settle(file: &Path, on: bool) -> io::Result<()> {
    let done = if on {
        fs::OpenOptions::new().write(true).create_new(true).open(file).map(drop)
    } else {
        fs::remove_file(file)
    };
    match done {
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::AlreadyExists) => Ok(()),
        done => done,
    }
}
