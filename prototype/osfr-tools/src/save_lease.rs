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

/// Why [`take`] refuses a save whose import or restore was cut off. A server would make a new, empty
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
    /// Whether this is why [`take`] failed.
    pub fn is(error: &io::Error) -> bool {
        error.get_ref().is_some_and(|inner| inner.is::<Self>())
    }

    fn waits_beside(folder: &Path) -> bool {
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
        match open(&lock) {
            Ok(file) => held.push(claim(file, realm)?),
            // A host may let the server write only inside its folders. Nothing else can replace
            // the folder there either.
            Err(error)
                if matches!(error.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) => {}
            Err(error) => return Err(error),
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

fn open(path: &Path) -> io::Result<File> {
    File::options().read(true).write(true).create(true).truncate(false).open(path)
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
}
