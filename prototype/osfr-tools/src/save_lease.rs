//! Who may use a world's saves: one gateway, or a program that replaces the folder (`savesync`).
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

/// A realm owns its whole character directory, including trade/claim recovery.
/// Solo hosts may share a directory, but not a save or a realm's character
/// directory. Keep locks off the atomically replaced files: stale sidecars
/// confer no ownership after the OS closes a crashed gateway's handles.
///
/// `state` is the gateway's configured save. The lock beside its folder comes first, before
/// anything is made in it. The two inside stay: programs before `state.lock` know only those.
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
        fs::remove_dir_all(root).unwrap();
    }
}
