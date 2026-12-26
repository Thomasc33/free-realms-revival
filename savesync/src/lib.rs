//! Carry a solo world between a player's own devices: PC to phone and back, without an account.
//!
//! [`World`] is one device's `server/` folder. [`Snapshot`] is its progress at one moment, whole.
//! [`plan`] compares this device with another place and [`carry_out`] acts on it; when both sides
//! have progress the other lacks, nothing happens until the player chooses. The places are
//! [`nearby`] (home network, QR code) and [`folder`] (the player's own cloud folder).
//!
//! Design, limits and the integration plan: `README.md`.

mod accounts;
mod error;
pub mod folder;
pub mod nearby;
mod sealed;
mod snapshot;
mod stats;
mod sync;
mod world;

pub use accounts::Access;
pub use error::{Error, Result};
pub use sealed::Sealed;
pub use snapshot::{Character, Header, Id, Snapshot, Version};
pub use stats::Sheet;
pub use sync::{Choice, Done, Plan, Transport, carry_out, plan};
pub use world::{left_locks_go, lock_from_the_future, Backup, Check, Device, Imported, Replace, Times, World};

use sha2::{Digest, Sha256};

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| Error::NoRandomness)?;
    Ok(bytes)
}

pub(crate) fn now() -> u64 {
    let now = std::time::SystemTime::now();
    now.duration_since(std::time::UNIX_EPOCH).map_or(0, |age| age.as_secs())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; N];
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

/// Text from another device or a save, safe to show: one line, no control or direction marks.
pub(crate) fn shown(text: &str, most: usize) -> String {
    let hidden = |c: &char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    text.chars().filter(|c| !hidden(c)).take(most).collect::<String>().trim().to_owned()
}
