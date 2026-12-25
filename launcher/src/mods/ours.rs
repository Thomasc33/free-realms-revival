//! The packs of this project (packaging/packs.py): the launcher has the list, with every SHA-256, and gets one from
//! the release of its own version when the player asks. Afterwards it is a mod like any other.
use super::{Found, basics, MAX_PACK, TOO_NEW, add, list, valid_id};
use crate::{
    Result, bounded_read, io_error,
    patch::{self, Entry, Url},
    platform,
};
use semver::Version;
use serde::Deserialize;
use std::{
    fmt, fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// In the launcher's folder: what is loaded so far.
const LOADING: &str = "pack-downloads";
/// (R) What stays free on the disk.
const SPARE: u64 = 64 << 20;

/// One row of `packs.json`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Ours {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// It changes the player's own world too, not only how things look.
    pub world: bool,
    pub size: u64,
    pub sha256: String,
    pub asset: String,
}

/// Why a pack did not come, in words for the player. Whatever they had is as it was.
#[derive(Debug, PartialEq, Eq)]
pub enum Trouble {
    Stopped,
    Offline,
    NotOurs,
    NoRoom(u64),
    Other(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => f.write_str("Stopped. What is loaded so far is kept."),
            Self::Offline => f.write_str("GitHub cannot be reached. Is this computer online?"),
            Self::NotOurs => f.write_str("The file that came is not the one we made, so it was thrown away."),
            Self::NoRoom(bytes) => write!(f, "The disk is too full. Make {} MB free first.", bytes.div_ceil(1 << 20)),
            Self::Other(why) => f.write_str(why),
        }
    }
}

/// The list inside this launcher.
pub fn ours() -> Vec<Ours> {
    read(include_bytes!("../../assets/packs.json")).unwrap_or_else(|error| {
        log::error!("packs.json: {error}");
        Vec::new()
    })
}

pub(super) fn read(json: &[u8]) -> Result<Vec<Ours>> {
    let mut all: Vec<Ours> = serde_json::from_slice(json).map_err(|error| error.to_string())?;
    all.retain(|pack| {
        valid_id(&pack.id) && patch::valid_hash(&pack.sha256) && (1..=MAX_PACK).contains(&pack.size)
            && patch::valid_path(&pack.asset) && !pack.asset.contains('/')
    });
    Ok(all)
}

/// Which of `ours` a server's world uses, that the player does not have or has switched off. The
/// new files of a pack begin with its name (`basics::own_start`).
pub fn missing<'a>(ours: &'a [Ours], things: &basics::Things, found: &[Found]) -> Vec<&'a Ours> {
    let images = things.images.iter().flat_map(|image| image.file.iter().chain(image.files.values()));
    let files = (things.models.iter().map(|model| &model.file)).chain(images);
    let files = files.chain(things.looks.iter().map(|look| &look.picture)).chain(things.wear.iter().map(|wear| &wear.file));
    let mut used: Vec<&str> = Vec::new();
    for file in files {
        let of = ours.iter().filter(|pack| file.starts_with(&basics::own_start(&pack.id)));
        // `plus_area_x.dds` is of `plus-area` if that is one of ours too, not of `plus`.
        used.extend(of.max_by_key(|pack| pack.id.len()).map(|pack| pack.id.as_str()));
    }
    let on = |pack: &Ours| pack.installed(found).is_some_and(|own| own.on && own.problem.is_none());
    ours.iter().filter(|pack| used.contains(&pack.id.as_str()) && !on(pack)).collect()
}

impl Ours {
    /// The player's copy, on or off.
    pub fn installed<'a>(&self, found: &'a [Found]) -> Option<&'a Found> {
        found.iter().find(|mod_| mod_.manifest.as_ref().map_or(&mod_.title, |manifest| &manifest.id) == &self.id)
    }

    /// Whether the list has a newer one than `old`. An older launcher never takes a pack back.
    pub fn updates(&self, old: &Found) -> bool {
        let Some(manifest) = &old.manifest else { return old.problem.as_deref() != Some(TOO_NEW) };
        match (Version::parse(&self.version), Version::parse(&manifest.version)) {
            (Ok(new), Ok(old)) => new > old,
            _ => self.version != manifest.version,
        }
    }

    /// Download it from the release at `release`, and add it to `mods` in the launcher's folder `root`, or put it in the
    /// place of the one that is there. `progress` hears the bytes so far.
    pub fn get(&self, release: &str, root: &Path, cancel: &AtomicBool, progress: impl FnMut(u64)) -> std::result::Result<(), Trouble> {
        let folder = root.join(LOADING);
        fs::create_dir_all(&folder).map_err(|error| Trouble::Other(io_error(error)))?;
        let done = self.load(release, &folder, cancel, progress).and_then(|()| {
            let mods = root.join("mods");
            let zip = bounded_read(&folder.join(&self.asset), MAX_PACK).map_err(Trouble::Other)?;
            add(&zip, &mods, self.installed(&list(&mods))).map(drop).map_err(Trouble::Other)
        });
        // The zip has done its work. Of a stopped download the part stays, for the next try.
        let _ = fs::remove_file(folder.join(&self.asset));
        for file in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let old = !file.file_name().to_string_lossy().starts_with(&self.asset) && self.is_mine(&file.file_name().to_string_lossy());
            if done.is_ok() && old || file.metadata().is_ok_and(|about| about.is_file() && about.len() == 0) {
                let _ = fs::remove_file(file.path());
            }
        }
        let _ = fs::remove_dir(&folder); // only if it is empty
        done
    }

    /// Whether a file is a download of this pack, of any version: `pack-<id>-<8 of the hash>.zip`.
    fn is_mine(&self, file: &str) -> bool {
        file.strip_prefix(&format!("pack-{}-", self.id)).is_some_and(|rest| rest.find('.') == Some(8))
    }

    fn load(&self, release: &str, folder: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u64)) -> std::result::Result<(), Trouble> {
        let folder = patch::root(folder).map_err(Trouble::Other)?;
        let url = Url::release(&format!("{}/{}", release.trim_end_matches('/'), self.asset)).map_err(Trouble::Other)?;
        let entry = Entry { path: self.asset.clone(), size: self.size, sha256: self.sha256.clone(), asset: None, upstream: None, xxh64: None };
        // The zip and what comes out of it.
        let needed = 2 * self.size + SPARE;
        let lacks_room = || platform::free_space(&folder).is_some_and(|free| free < needed);
        if lacks_room() {
            return Err(Trouble::NoRoom(needed));
        }
        let (mut far, mut tries, mut wrong) = (0, 0, 0);
        loop {
            let before = far;
            let hear = |bytes: u64| {
                far = far.max(bytes);
                progress(bytes);
            };
            let Err(error) = patch::download(&folder, &entry, &url, cancel, hear, &mut 0) else { return Ok(()) };
            if cancel.load(Ordering::Relaxed) {
                return Err(Trouble::Stopped);
            }
            log::warn!("{}: {error}", self.asset);
            // What an earlier try left may be bad. A whole new one that is wrong is not ours.
            if error.contains("SHA-256") {
                wrong += 1;
                if wrong == 2 {
                    return Err(Trouble::NotOurs);
                }
                continue;
            }
            // A slow line goes on for as long as more comes.
            tries = if far > before { 0 } else { tries + 1 };
            if tries == 3 {
                return Err(if lacks_room() {
                    Trouble::NoRoom(needed)
                } else if patch::reachable(&url) {
                    Trouble::Other("The download did not work. Try again later.".into())
                } else {
                    Trouble::Offline
                });
            }
            patch::backoff(tries, cancel).map_err(|_| Trouble::Stopped)?;
        }
    }
}
