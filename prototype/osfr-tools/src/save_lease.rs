//! Who may use a world's saves: one gateway, or a program that replaces the folder (`savesync`).
use crate::save_moves::{READY, REPLACED};
use std::{
    ffi::OsString,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

/// `state.lock` beside a `state/` folder. It never moves with the folder, so it also covers the
/// moment in which there is none, and on Windows it does not keep the folder from moving.
pub fn beside(folder: &Path) -> Option<PathBuf> {
    let mut name = OsString::from(folder.file_name()?);
    name.push(".lock");
    Some(folder.with_file_name(name))
}

/// Why [`take`] and [`hold`] refuse a save whose import or restore was cut off. A server would make a new, empty
/// world in the gap. The program that moves worlds finishes it (`savesync::World::open`).
#[derive(Debug)]
pub struct Unfinished;

impl std::fmt::Display for Unfinished {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a world is still being moved in here; finish that first")
    }
}

impl std::error::Error for Unfinished {}

impl Unfinished {
    /// Whether this is why [`take`] or [`hold`] failed.
    pub fn is(error: &io::Error) -> bool {
        error.get_ref().is_some_and(|inner| inner.is::<Self>())
    }

    pub fn waits_beside(folder: &Path) -> bool {
        [READY, REPLACED].iter().any(|ending| {
            let mut name = folder.file_name().unwrap_or_default().to_owned();
            name.push(".");
            name.push(ending);
            folder.with_file_name(name).exists()
        })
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
    if let Some(lock) = folder.and_then(beside) {
        if let Some(parent) = lock.parent() {
            fs::create_dir_all(parent)?;
        }
        if let Some(file) = open_beside(&lock)? {
            held.push(claim(file, realm)?);
        }
    }
    if folder.is_some_and(Unfinished::waits_beside) {
        return Err(io::Error::other(Unfinished));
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
    let mut held = Vec::new();
    if let Some(file) = beside(folder).map(|lock| open_beside(&lock)).transpose()?.flatten() {
        held.push(claim(file, true)?);
    }
    if Unfinished::waits_beside(folder) {
        return Err(io::Error::other(Unfinished));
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

fn open(path: &Path) -> io::Result<File> {
    File::options().read(true).write(true).create(true).truncate(false).open(path)
}

/// The lock may belong to another user, such as root after a command with sudo: reading is enough
/// to lock it. `None` only if it is missing and cannot be made: a host may let the server write only
/// inside its folders, and then nothing else can replace the folder there either.
fn open_beside(lock: &Path) -> io::Result<Option<File>> {
    let refused = match open(lock) {
        Err(error) if matches!(error.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) => error,
        opened => return opened.map(Some),
    };
    match File::open(lock) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(io::Error::new(refused.kind(), format!("{} belongs to another user: {refused}", lock.display()))),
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
        if open(&lock).is_ok() {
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
