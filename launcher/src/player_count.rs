//! Counts a player who starts the game, without knowing who: `playcount` says when and with which file,
//! and this asks GitHub for that file. GitHub's own download counter does the counting (docs/Player-Count.md).
use crate::patch::{Url, reachable, status};
use playcount::{Sent, System};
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
///
/// The failure of a request does not say how far it came. So a connection is tried first: without one GitHub
/// surely counted nothing, and after it a missing answer may have been counted.
fn send(base: &str, asset: &str) -> Sent {
    let url = match Url::release(&format!("{base}/{asset}")) {
        Ok(url) if reachable(&url) => url,
        Ok(_) => return Sent::Not("GitHub cannot be reached.".into()),
        Err(error) => return Sent::Not(error),
    };
    match status(&url) {
        Ok(301 | 302 | 303 | 307 | 308) => Sent::Counted,
        Ok(status) => Sent::Not(format!("GitHub answered HTTP {status}.")),
        Err(error) => Sent::Unknown(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn a_redirect_counts_and_is_not_followed_and_a_lost_answer_is_unknown() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/player-count", server.local_addr().unwrap());
        let answers = ["302 Found\r\nLocation: https://elsewhere.example/x?sig=1", "200 OK", "404 Not Found", ""];
        let asked = std::thread::spawn(move || {
            answers.map(|answer| {
                let mut request = [0; 2048];
                // The connection that is only tried says nothing.
                let (mut client, size) = loop {
                    let (mut client, _) = server.accept().unwrap();
                    match client.read(&mut request) {
                        Ok(size) if size > 0 => break (client, size),
                        _ => (),
                    }
                };
                if answer.is_empty() {
                    return String::from_utf8_lossy(&request[..size]).lines().next().unwrap_or_default().to_owned();
                }
                write!(client, "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                String::from_utf8_lossy(&request[..size]).lines().next().unwrap_or_default().to_owned()
            })
        });
        // Each answer meets the next request: one that followed the redirect would fail, or shift them.
        assert_eq!(send(&base, "day-mac.txt"), Sent::Counted);
        assert!(matches!([0; 2].map(|_| send(&base, "day-mac.txt")), [Sent::Not(_), Sent::Not(_)]));
        assert!(matches!(send(&base, "day-mac.txt"), Sent::Unknown(_)));
        // The server is gone now.
        let asked = asked.join().unwrap();
        assert!(matches!(send(&base, "day-mac.txt"), Sent::Not(_)));
        assert_eq!(asked, [0; 4].map(|_| "GET /player-count/day-mac.txt HTTP/1.1"));
    }
}
