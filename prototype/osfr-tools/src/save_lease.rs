//! Who may use a world's saves: one gateway, or a program that copies or replaces the folder.
//!
//! The locks, in the order in which they are taken. All are held by the system for an open file, so
//! none outlives its program, but for the last, which is a file that exists. The first four never
//! move with the folder.
//!
//! | | Lock | Alone | Shared |
//! |---|---|---|---|
//! | 0 | `run/lock` (`freerealms-server`), `savesync.lock` (`savesync`) | one `run`, `backup` or `restore`; one transfer | |
//! | 1 | `state.lock` | a realm's gateway and `Solo::start` ([`take`]); `backup`, `restore`, `setup --import` ([`hold`]); `savesync` | gateways without accounts, which may share a folder |
//! | 2 | `state.accounts.lock` | [`hold`]; `savesync` | every change of the accounts, codes or shop counters, for the moment it takes ([`accounts`], in `AccountStoreLock`): `osfr-login`, `osfr-account`, the gateway, `freerealms-server`, `Solo` |
//! | 3 | `state/characters/.osfr-gateway.lock` | as 1 | as 1 |
//! | 4 | `state/character.json.gateway.lock` | as 1, and each gateway without accounts | |
//! | 5 | `state/identity.accounts.json.lock`, and beside the codes and shop counters (`save_moves::change_locks`) | every change of that file (`AccountStoreLock`) | |
//!
//! So accounts can change while a server runs, which does not take 2, but not while the folder is
//! copied or replaced. Whoever changes accounts takes only 2 and 5. The gateway does so while it holds
//! 1, 3 and 4: that cannot block, since nobody holds 2 alone without 1. After 1 or 2, and before
//! anything is made, everybody looks for a world that waits ([`Unfinished`]).
use crate::save_moves::{ACCOUNTS_LOCK, ACCOUNTS_WAIT, LOCK, PREVIOUS, READY, REPLACED, beside, open_lock};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::Path,
    time::{Duration, Instant},
};

/// Why nobody may use a save whose import or restore was cut off. A server would make a new, empty
/// world in the gap. The program that moved the world finishes it: `savesync::World::open`, or for
/// `state.previous` the next command of `freerealms-server`.
#[derive(Debug)]
pub struct Unfinished;

impl std::fmt::Display for Unfinished {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a world is still being moved in here; finish that first")
    }
}

impl std::error::Error for Unfinished {}

impl Unfinished {
    /// Whether this is why [`take`], [`hold`] or [`accounts`] failed.
    pub fn is(error: &io::Error) -> bool {
        error.get_ref().is_some_and(|inner| inner.is::<Self>())
    }

    pub fn waits_beside(folder: &Path) -> bool {
        let there = |ending| beside(folder, ending).exists();
        // With a world in its place `state.previous` is only a leftover.
        there(READY) || there(REPLACED) || (there(PREVIOUS) && !folder.exists())
    }

    fn look(folder: &Path) -> io::Result<()> {
        if Self::waits_beside(folder) { Err(io::Error::other(Self)) } else { Ok(()) }
    }
}

/// A realm owns its whole character directory, including trade/claim recovery.
/// Solo hosts may share a directory, but not a save or a realm's character
/// directory. Keep locks off the atomically replaced files: stale sidecars
/// confer no ownership after the OS closes a crashed gateway's handles.
///
/// `state` is the gateway's configured save. The lock beside its folder comes first, before
/// anything is made in it, and then the look for an unfinished transfer ([`Unfinished`]). The two
/// inside stay: programs before `state.lock` know only those.
pub fn take(state: &Path, realm: bool) -> io::Result<Vec<File>> {
    let mut held = Vec::new();
    let folder = state.parent().filter(|path| !path.as_os_str().is_empty());
    if let Some(folder) = folder.filter(|folder| folder.file_name().is_some()) {
        if let Some(parent) = folder.parent() {
            fs::create_dir_all(parent)?;
        }
        // Without the lock: a host may let the server write only inside its folders, and then
        // nothing else can replace the folder there either.
        if let Some(file) = open_lock(&beside(folder, LOCK))? {
            held.push(claim(file, realm)?);
        }
        Unfinished::look(folder)?;
    }
    let folder = folder.unwrap_or(Path::new("."));
    let directory = if realm { folder.join("characters") } else { folder.to_path_buf() };
    fs::create_dir_all(&directory)?;
    held.push(claim(open(&directory.join(".osfr-gateway.lock"))?, realm)?);
    let mut name = state.as_os_str().to_owned();
    name.push(".gateway.lock");
    held.push(claim(open(Path::new(&name))?, true)?);
    Ok(held)
}

/// For a program that copies or replaces the whole folder of saves, `folder`: the same locks in the
/// same order, all of them alone. Nothing is made inside, and the folder may be read-only or missing.
/// An unfinished transfer refuses it too: the folder may be the wrong world, or be put aside later.
pub fn hold(folder: &Path) -> io::Result<Vec<File>> {
    let held = hold_to_repair(folder)?;
    Unfinished::look(folder)?;
    Ok(held)
}

/// [`hold`] for the program that finishes a replacement that was cut off.
pub fn hold_to_repair(folder: &Path) -> io::Result<Vec<File>> {
    let mut held = Vec::new();
    if let Some(file) = open_lock(&beside(folder, LOCK))? {
        held.push(claim(file, true)?);
    }
    if let Some(file) = open_lock(&beside(folder, ACCOUNTS_LOCK))? {
        held.push(claim_within(file, true, ACCOUNTS_WAIT)?);
    }
    for inside in ["characters/.osfr-gateway.lock", "character.json.gateway.lock"] {
        match File::open(folder.join(inside)) {
            Ok(file) => {
                let file = claim(file, true)?;
                // Windows moves no folder with an open file in it, and copies no locked file.
                if !cfg!(windows) {
                    held.push(file);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(held)
}

/// For one change of a file beside the accounts, `store`: the folder stays where it is until this is
/// dropped. A running server does not matter. Only a folder called `state` is ever replaced, so any
/// other needs no lock; `None` then, and where [`take`] goes on without one.
pub fn accounts(store: &Path, wait: Duration) -> io::Result<Option<File>> {
    let store = std::path::absolute(store)?;
    let Some(folder) = store.parent().filter(|folder| folder.file_name().is_some_and(|name| name == "state")) else {
        return Ok(None);
    };
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)?;
    }
    let held = open_lock(&beside(folder, ACCOUNTS_LOCK))?.map(|file| claim_within(file, false, wait)).transpose()?;
    Unfinished::look(folder)?;
    Ok(held)
}

/// A lock inside the folder. There is no going on without it.
fn open(path: &Path) -> io::Result<File> {
    open_lock(path)?.ok_or_else(|| {
        io::Error::new(io::ErrorKind::PermissionDenied, format!("{} is missing and cannot be made", path.display()))
    })
}

fn claim_within(file: File, alone: bool, wait: Duration) -> io::Result<File> {
    let until = Instant::now() + wait;
    loop {
        match if alone { file.try_lock() } else { file.try_lock_shared() } {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Err(TryLockError::WouldBlock) => {
                let why = if alone { "the accounts are being changed" } else { "the world is being copied or replaced" };
                return Err(io::Error::new(io::ErrorKind::WouldBlock, format!("{why}; try again in a moment")));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
}

fn claim(file: File, alone: bool) -> io::Result<File> {
    if alone { file.try_lock()? } else { file.try_lock_shared()? }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As a release before `state.lock` left it: only the old locks, inside.
    #[test]
    fn an_existing_folder_starts_and_is_held_whole() {
        let root = std::env::temp_dir().join(format!("osfr-lease-{}", std::process::id()));
        let state = root.join("state/character.json");
        fs::create_dir_all(root.join("state/characters")).unwrap();
        File::create(root.join("state/characters/.osfr-gateway.lock")).unwrap();
        File::create(root.join("state/character.json.gateway.lock")).unwrap();
        let held = take(&state, true).unwrap();
        assert!(open(&root.join("state.lock")).unwrap().try_lock().is_err());
        assert!(take(&state, true).is_err() && take(&root.join("state/other.json"), false).is_err());
        drop(held);
        let first = take(&state, false).unwrap();
        let second = take(&root.join("state/other.json"), false).unwrap();
        assert!(take(&state, false).is_err(), "one save, one host");
        drop((first, second));
        // A transfer that was cut off between its two moves: nothing is made in the gap.
        fs::rename(root.join("state"), root.join("state.replaced")).unwrap();
        assert!(Unfinished::is(&take(&state, true).unwrap_err()));
        assert!(!root.join("state").exists());
        fs::rename(root.join("state.replaced"), root.join("state")).unwrap();
        // Accounts may change while a server runs, but not while the folder is replaced or missing.
        let store = root.join("state/identity.accounts.json");
        let change = || crate::account_store::AccountStoreLock::acquire(&store).map(drop);
        let server = take(&state, true).unwrap();
        change().unwrap();
        drop(server);
        let replacing = hold(&root.join("state")).unwrap();
        fs::rename(root.join("state"), root.join("state.previous")).unwrap();
        assert_eq!(change().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        drop(replacing);
        assert!(Unfinished::is(&change().unwrap_err()) && Unfinished::is(&take(&state, true).unwrap_err()));
        assert!(!root.join("state").exists());
        fs::remove_dir_all(root).unwrap();
    }

    /// A copied folder may bring its locks read-only.
    #[test]
    fn locks_that_can_only_be_read_hold_as_well() {
        let root = std::env::temp_dir().join(format!("osfr-lease-read-{}", std::process::id()));
        let state = root.join("state/character.json");
        drop(take(&state, true).unwrap());
        let locks = ["state.lock", "state/characters/.osfr-gateway.lock", "state/character.json.gateway.lock"].map(|name| root.join(name));
        let read_only = |yes| locks.iter().for_each(|lock| {
            let mut access = fs::metadata(lock).unwrap().permissions();
            access.set_readonly(yes);
            fs::set_permissions(lock, access).unwrap();
        });
        // Programs that opened the locks for writing, before: each keeps the server out.
        let writers = locks.each_ref().map(|lock| File::options().write(true).open(lock).unwrap());
        read_only(true);
        for writer in &writers {
            writer.try_lock().unwrap();
            assert_eq!(take(&state, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
            writer.unlock().unwrap();
        }
        // And the server keeps them out, and every other server.
        let server = take(&state, true).unwrap();
        assert!(writers.iter().all(|writer| writer.try_lock().is_err()));
        assert!(take(&state, true).is_err() && hold(&root.join("state")).is_err());
        drop(server);
        read_only(false);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_of_another_user_still_counts() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("osfr-lease-other-{}", std::process::id()));
        let state = root.join("state/character.json");
        let lock = root.join("state.lock");
        let allow = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        drop(take(&state, true).unwrap());
        allow(&lock, 0o444);
        if File::options().write(true).open(&lock).is_ok() {
            return fs::remove_dir_all(root).unwrap(); // root may open everything
        }
        let other = File::open(&lock).unwrap();
        other.lock().unwrap();
        assert!(take(&state, true).is_err());
        drop(other);
        assert_eq!(take(&state, true).unwrap().len(), 3);
        allow(&lock, 0o000);
        assert!(take(&state, true).unwrap_err().to_string().contains("another user"));
        // Missing, and it cannot be made: go on with the two inside.
        fs::remove_file(&lock).unwrap();
        allow(&root, 0o555);
        assert_eq!(take(&state, true).unwrap().len(), 2);
        allow(&root, 0o755);
        fs::remove_dir_all(root).unwrap();
    }
}
