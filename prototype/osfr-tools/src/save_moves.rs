//! The names beside a `state/` folder that everybody who moves or guards it must agree on, as endings of
//! that folder's name, and how its locks are opened. This file is the only place for them and uses only
//! the standard library, so that `savesync`, which does not depend on this crate, can include it by
//! its path. Who takes which lock is written in `save_lease.rs`.
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

/// `state.ready`: the world that comes, whole and checked.
pub const READY: &str = "ready";
/// `state.replaced`: the world that was here, on its way to the backups.
pub const REPLACED: &str = "replaced";
/// `state.previous`: the world that was here, while `freerealms-server` puts another in its place.
pub const PREVIOUS: &str = "previous";
/// `state.lock`: who plays on the world, copies it or replaces it.
pub const LOCK: &str = "lock";
/// `state.accounts.lock`: who changes the accounts, against who copies or replaces the folder.
pub const ACCOUNTS_LOCK: &str = "accounts.lock";
/// How long a mover waits for the accounts lock: a change of the accounts takes milliseconds.
pub const ACCOUNTS_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// (R) No change of the accounts, codes or shop counters takes this long.
const LEFT_LOCK: std::time::Duration = std::time::Duration::from_secs(60);

/// Beside each file in `state` that a server changes only under its `AccountStoreLock`: a file whose
/// existence is that lock.
pub fn change_locks(state: &Path) -> [PathBuf; 4] {
    ["identity.accounts.json", "shop-stock.json", "marketplace-sales.json", "redeem-codes.json"]
        .map(|name| state.join(format!("{name}.lock")))
}

/// A server that was killed during such a change leaves the lock. Then no login server starts again, or
/// limited shop items and codes stay busy. Every writer has it for milliseconds, so one that is more than a
/// minute old goes. Only for a program that keeps the servers out meanwhile.
pub fn drop_left_locks(state: &Path) {
    for lock in change_locks(state) {
        let made = std::fs::metadata(&lock).and_then(|found| found.modified());
        if made.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFT_LOCK)) {
            drop(std::fs::remove_file(lock)); // or the server says that it is there
        }
    }
}

/// One that never gets old enough, because its time is in the future.
pub fn lock_from_the_future(state: &Path) -> Option<PathBuf> {
    let ahead = |lock: &PathBuf| {
        std::fs::metadata(lock).and_then(|found| found.modified()).is_ok_and(|made| made.elapsed().is_err())
    };
    change_locks(state).into_iter().find(ahead)
}

/// How long until [`drop_left_locks`] takes the last of them away; `None` when nothing is left to wait for.
pub fn left_locks_go(state: &Path) -> Option<std::time::Duration> {
    // One from the future is as good as new: the clock was changed, and nothing says how old it is.
    let ages = change_locks(state).into_iter().filter_map(|lock| {
        Some(std::fs::metadata(lock).and_then(|found| found.modified()).ok()?.elapsed().unwrap_or_default())
    });
    let rest = ages.filter(|age| *age <= LEFT_LOCK).map(|age| LEFT_LOCK - age).max()?;
    Some(rest + std::time::Duration::from_millis(1))
}

pub fn beside(folder: &Path, ending: &str) -> PathBuf {
    let mut name = folder.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(ending);
    folder.with_file_name(name)
}

/// The lock may belong to another user, such as root after a command with sudo: reading is enough
/// to lock it, alone too: `flock` on Unix does not ask how the file was opened, and `LockFileEx` on
/// Windows asks for read or write access. (Linux over NFS does ask for write access. The lock then
/// fails with an error, and nobody goes on without it.) `None` only if it is missing and cannot be made.
pub fn open_lock(lock: &Path) -> io::Result<Option<File>> {
    let refused = match File::options().read(true).write(true).create(true).truncate(false).open(lock) {
        Err(error) if matches!(error.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) => error,
        opened => return opened.map(Some),
    };
    match File::open(lock) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(io::Error::new(refused.kind(), format!("{} belongs to another user: {refused}", lock.display()))),
    }
}
