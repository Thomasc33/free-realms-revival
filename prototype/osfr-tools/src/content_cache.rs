//! Parsed content that logins share.
//!
//! The gateway runs every player on one loop, and a login used to parse the whole content set
//! again: seconds in which nobody else was served. [`cloned`] parses a part once per content
//! folder and hands each login its own copy. It must only hold what the files alone decide:
//! nothing from a save, no clock and no random stream.
//!
//! An edited file is parsed again at the next login, as before: every use compares the exact
//! listing (path, size, time) of the folder and of the bundled content a loader may fall back to.
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, SystemTime},
};

/// The files of a content folder as last seen.
type Listing = Vec<(PathBuf, u64, SystemTime)>;
type Parts = HashMap<(&'static str, TypeId), Arc<dyn Any + Send + Sync>>;

/// A process serves one content folder; tests and a reload use a few more.
const MAX_FOLDERS: usize = 4;
/// Not a content folder beyond this many files: listing it would cost more than it saves.
const MAX_FILES: usize = 8192;
/// A file written this recently may change again without its time moving (coarse clocks).
const SETTLE: Duration = Duration::from_secs(2);

struct Folder {
    directory: PathBuf,
    listing: Arc<Listing>,
    parts: Parts,
}

fn folders() -> &'static Mutex<Vec<Folder>> {
    static FOLDERS: OnceLock<Mutex<Vec<Folder>>> = OnceLock::new();
    FOLDERS.get_or_init(Mutex::default)
}

fn list(directory: &Path, found: &mut Listing) -> Option<()> {
    for entry in fs::read_dir(directory).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        let mut metadata = entry.metadata().ok()?;
        if metadata.is_symlink() {
            metadata = fs::metadata(&path).ok()?;
        }
        if metadata.is_dir() {
            list(&path, found)?;
        } else {
            found.push((path, metadata.len(), metadata.modified().ok()?));
        }
        if found.len() > MAX_FILES {
            return None;
        }
    }
    Some(())
}

/// `None` while the files cannot be trusted to stay as listed: then nothing is shared.
fn settled(directory: &Path) -> Option<Arc<Listing>> {
    let mut found = Listing::new();
    list(directory, &mut found)?;
    let bundled = crate::content::bundled_content();
    // Only the machine that built the server has this folder. Listing it anywhere else failed,
    // and then every login parsed the whole content again.
    if bundled != directory && bundled.is_dir() {
        list(&bundled, &mut found)?;
    }
    let now = SystemTime::now();
    let fresh = |time: &SystemTime| {
        let age = now.duration_since(*time).unwrap_or_else(|ahead| ahead.duration());
        age < SETTLE
    };
    if found.iter().any(|(_, _, time)| fresh(time)) {
        return None;
    }
    Some(Arc::new(found))
}

thread_local! {
    /// The folder this thread is loading from and its listing, taken once per load.
    static PASS: RefCell<Option<(PathBuf, Option<Arc<Listing>>)>> = const { RefCell::new(None) };
}

/// One load of a content folder: while this is held its files are listed once, not once per part.
pub struct Pass(Option<(PathBuf, Option<Arc<Listing>>)>);

pub fn pass(directory: &Path) -> Pass {
    PASS.with_borrow_mut(|current| {
        let previous = current.take();
        *current = match &previous {
            Some((folder, listing)) if folder == directory => {
                Some((folder.clone(), listing.clone()))
            }
            _ => Some((directory.to_path_buf(), settled(directory))),
        };
        Pass(previous)
    })
}

impl Drop for Pass {
    fn drop(&mut self) {
        PASS.set(self.0.take());
    }
}

/// A copy of what `load` reads from `directory`, parsed only if a file changed since the last
/// call. `part` names the loader; an error is returned and not kept.
pub(crate) fn cloned<T: Any + Clone + Send + Sync>(
    directory: &Path,
    part: &'static str,
    load: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let _pass = pass(directory);
    let listing = PASS.with_borrow(|current| current.as_ref().and_then(|(_, l)| l.clone()));
    let Some(listing) = listing else {
        return load();
    };
    let key = (part, TypeId::of::<T>());
    let known = {
        let folders = folders().lock().unwrap_or_else(PoisonError::into_inner);
        folders
            .iter()
            .find(|f| f.directory == directory && f.listing == listing)
            .and_then(|f| f.parts.get(&key).cloned())
    };
    if let Some(known) = known.as_deref().and_then(|part| part.downcast_ref::<T>()) {
        return Ok(known.clone());
    }
    let value = load()?;
    let shared: Arc<dyn Any + Send + Sync> = Arc::new(value.clone());
    let mut folders = folders().lock().unwrap_or_else(PoisonError::into_inner);
    let index = folders.iter().position(|f| f.directory == directory);
    let mut folder = match index {
        Some(index) => folders.remove(index),
        None => Folder { directory: directory.to_path_buf(), listing: listing.clone(), parts: Parts::new() },
    };
    if folder.listing != listing {
        folder.parts.clear();
        folder.listing = listing;
    }
    folder.parts.insert(key, shared);
    if folders.len() >= MAX_FOLDERS {
        folders.remove(0);
    }
    folders.push(folder);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str, age_s: u64) {
        fs::write(path, text).unwrap();
        let time = SystemTime::now() - Duration::from_secs(age_s);
        fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn a_part_is_parsed_once_until_a_file_changes() {
        let folder = std::env::temp_dir().join(format!("osfr-content-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("npcs")).unwrap();
        let file = folder.join("npcs/a.json");
        let parses = std::cell::Cell::new(0);
        let read = || {
            cloned(&folder, "test", || {
                parses.set(parses.get() + 1);
                fs::read_to_string(&file)
            })
        };
        write(&file, "one", 100);
        assert_eq!((read().unwrap(), read().unwrap()), ("one".into(), "one".into()));
        assert_eq!(parses.get(), 1);
        // The same size, another time: parsed again.
        write(&file, "two", 50);
        assert_eq!((read().unwrap(), parses.get()), ("two".into(), 2));
        // Just written: its time could stand still over the next edit, so it is never shared.
        write(&file, "six", 0);
        assert_eq!((read().unwrap(), read().unwrap(), parses.get()), ("six".into(), "six".into(), 4));
        // A failed load is not kept.
        fs::remove_file(&file).unwrap();
        assert!(read().is_err());
        write(&file, "ten", 100);
        assert_eq!(read().unwrap(), "ten");
        fs::remove_dir_all(&folder).unwrap();
    }
}
