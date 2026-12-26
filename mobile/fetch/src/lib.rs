//! Fetches the game's files onto the phone: the original client's from the community host the
//! launcher uses, and the server's content and terrain from this project's signed release.
//!
//! - `plan.rs`: which client files, in which pieces, with a SHA-256 for everything that is kept. It
//!   is part of the app, so the host cannot change it.
//! - `release.rs`: the release's list, trusted only with the release key's signature.
//! - `net.rs`: HTTPS through the system, on Wi-Fi unless told otherwise.
//! - `job.rs`: the download itself, and what is on disk.
//! - `ios.rs`, `android.rs`: the functions for the app, and Android's HTTPS.
#[cfg(target_os = "android")]
pub mod android;
pub mod ios;
mod job;
mod net;
mod plan;
mod release;

pub use job::{Fetcher, Phase, Problem, Status};
pub use net::Sources;
pub use plan::Plan;

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};

/// (R) The longest that [`program`] goes on: somebody waits before a window.
const PROGRAM: Duration = Duration::from_secs(60);

/// The part of the original program that holds its login key, which other people's servers ask for.
/// `downloads` is the folder of a [`Fetcher`], which need not have run. The program is never on disk, and never
/// runs. This waits for the network, but about a minute in all and only until `stop`, and uses mobile data too:
/// whoever asks wants to play over it. The log says why there is `None`.
pub fn program(downloads: &Path, stop: &AtomicBool) -> Option<Vec<u8>> {
    let sources = Sources::for_folder(downloads);
    let chunk = sources.plan.program.as_ref()?;
    let late = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let late = late.clone();
        move || {
            std::thread::sleep(PROGRAM);
            late.store(true, Relaxed);
        }
    });
    for wait in [0, 1, 3] {
        std::thread::sleep(Duration::from_secs(wait));
        if stop.load(Relaxed) || late.load(Relaxed) {
            break;
        }
        match net::chunk(&sources, chunk, true, [stop, &late], |_| {}) {
            Ok(bytes) => return Some(bytes),
            Err(fault) => log::warn!("the login key: {fault:?}"),
        }
    }
    None
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
