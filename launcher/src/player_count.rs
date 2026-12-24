//! Counts a player who starts the game, without knowing who: `playcount` says when and with which file,
//! and this asks GitHub for that file. GitHub's own download counter does the counting (docs/Player-Count.md).
use crate::patch::{Url, redirects};
use playcount::System;
pub use playcount::{choice, choose};
use std::{path::PathBuf, time::SystemTime};

/// Where the files are; a release job can look for this address in the finished program. `None` for every build
/// but our own releases: a developer's build, a test and a fork count nobody. `OSFR_PLAYER_COUNT_BASE` at build
/// time names a stand-in for GitHub on this computer.
pub const BASE: Option<&str> = if cfg!(test) {
    None
} else if let Some(stand_in) = option_env!("OSFR_PLAYER_COUNT_BASE") {
    Some(stand_in)
} else {
    match (option_env!("OSFR_RELEASE_VERSION"), option_env!("GITHUB_REPOSITORY")) {
        (Some(_), Some(repository)) if same(repository, crate::release::REPO) => {
            Some("https://github.com/Thomasc33/free-realms-revival/releases/download/player-count")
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

fn system() -> System {
    match crate::wine_host().as_deref() {
        Some("Darwin") => System::Mac,
        Some(_) => System::Linux,
        None if cfg!(windows) => System::Windows,
        None if cfg!(target_os = "macos") => System::Mac,
        None => System::Linux,
    }
}

/// Where the choice and the last counted day are kept.
pub fn file() -> Option<PathBuf> {
    Some(crate::auth::ensure_app_directory().ok()?.join("player-count.txt"))
}

/// The game has started. Returns at once; what goes wrong is a line in the log and is tried again at a
/// later start.
pub fn played(file: PathBuf) {
    // GitHub Actions and most other build services set CI.
    let Some(base) = BASE.filter(|_| std::env::var_os("CI").is_none()) else { return };
    std::thread::spawn(move || match playcount::played(&file, SystemTime::now(), system(), |asset| send(base, asset)) {
        Ok(Some(asset)) => log::info!("player count: {asset}"),
        Ok(None) => (),
        Err(error) => log::info!("player count: not counted this time: {error}"),
    });
}

/// GitHub counts when github.com hands out the redirect to the file. What the file's own host says must not
/// matter: a player whose filter blocks that host would be counted again at every start.
fn send(base: &str, asset: &str) -> crate::Result<()> {
    redirects(&Url::release(&format!("{base}/{asset}"))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn a_redirect_counts_and_is_not_followed() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/player-count", server.local_addr().unwrap());
        let answers = ["302 Found\r\nLocation: https://elsewhere.example/x?sig=1", "200 OK", "404 Not Found"];
        let asked = std::thread::spawn(move || {
            answers.map(|answer| {
                let (mut client, _) = server.accept().unwrap();
                let mut request = [0; 2048];
                let size = client.read(&mut request).unwrap();
                write!(client, "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                String::from_utf8_lossy(&request[..size]).lines().next().unwrap_or_default().to_owned()
            })
        });
        // Each answer meets the next request: one that followed the redirect would fail, or shift them.
        assert_eq!([0; 3].map(|_| send(&base, "day-mac.txt").is_ok()), [true, false, false]);
        assert_eq!(asked.join().unwrap(), [0; 3].map(|_| "GET /player-count/day-mac.txt HTTP/1.1"));
    }
}
