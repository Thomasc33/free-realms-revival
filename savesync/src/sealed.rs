//! The world as one sealed file in a folder that the phone's own backup takes along.
//!
//! A backup copies files one after another, so the live folder could arrive as half of one save and
//! half of the next. This file is only ever replaced whole, and the one before it stays until then.
use crate::{
    Error, Result, Snapshot,
    accounts::FILE as ACCOUNTS,
    now,
    snapshot::{Id, MAX_BYTES},
    world::{remove, rename, write_new},
};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

const CURRENT: &str = "world.frworld";
const BEFORE: &str = "before.frworld";
const FRESH: &str = "world.new";
/// The revision that a character last really entered. Beside the files, so that it goes with them to a new phone.
const ENTERED: &str = "entered";
/// A folder of its own, so that a phone's cloud backup, which has little room, can leave it out.
const ASIDE: &str = "aside";
/// How earlier versions named such files, beside the others.
const ASIDE_BEFORE: &str = "aside-";

/// All that may be in the file. A name or a field that the server gains later has to be looked at
/// and added here: until then nothing new is sealed, which the
/// player is told.
const FILES: [&str; 15] = [
    "cheats-used.json",
    "character.json",
    "character.social.json",
    "character.chat.json",
    "character.housing-directory.json",
    "gifts/offers.json",
    "gifts/stock.json",
    "gm-waypoints.json",
    "guilds.json",
    "identity.json",
    ACCOUNTS,
    "marketplace-sales.json",
    "realm-events.json",
    "redeem-codes.json",
    "shop-stock.json",
];
/// Folders with a file for each account or character, by number.
const NUMBERED: [(&str, &[&str]); 3] =
    [("characters", &["json", "social.json", "chat.json"]), ("gifts", &["json"]), ("mail", &["json"])];
/// Of the accounts file. `login_name_hash` and `public_keys` are those of the other players of a world that a
/// PC hosted: without them nobody but the owner could log in there again. Neither is a secret.
const DOCUMENT: [&str; 2] = ["schema_version", "store"];
const STORE: [&str; 7] =
    ["next_account_id", "next_character_guid", "accounts", "characters", "roles", "public_keys", "sanctions"];
const ACCOUNT: [&str; 5] = ["id", "login_name_hash", "flags", "slots", "character_guids"];
const CHARACTER: [&str; 4] = ["guid", "owner_account_id", "identity", "world_state"];

pub struct Sealed {
    folder: PathBuf,
}

impl Sealed {
    /// `folder` exists, or nothing can be kept.
    pub fn new(folder: &Path) -> Self {
        Self { folder: folder.into() }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// Whether there is a file at all, also one that cannot be read.
    pub fn any(&self) -> bool {
        [CURRENT, BEFORE].iter().any(|name| self.at(name).exists())
    }

    /// Whether the newest file is there and cannot be read, so that [`Self::newest`] is an older one.
    pub fn newest_is_damaged(&self) -> bool {
        self.read(CURRENT).is_err()
    }

    /// The newest world that is whole. An error when there are files and none can be used.
    pub fn newest(&self) -> Result<Option<Snapshot>> {
        let mut fault = None;
        for name in [CURRENT, BEFORE] {
            match self.read(name) {
                Ok(Some(world)) => return Ok(Some(world)),
                Ok(None) => {}
                Err(error @ Error::Damaged(_)) => fault = fault.or(Some(error)),
                // The older one must not pass for the newest.
                Err(error) => return Err(error),
            }
        }
        fault.map_or(Ok(None), Err)
    }

    fn read(&self, name: &str) -> Result<Option<Snapshot>> {
        let mut bytes = Vec::new();
        match File::open(self.at(name)) {
            Ok(file) => file.take(2 * MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Snapshot::decode(&bytes).map(Some)
    }

    /// The revision that a character last really entered: the newest sealed one that is known to be playable.
    fn entered_revision(&self) -> Result<Option<Id>> {
        match fs::read_to_string(self.at(ENTERED)) {
            Ok(text) => Ok(text.parse().ok()),
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidData) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// A character entered the world as it was sealed under `revision`. From now on that one stays, as the newest
    /// file or as the one before it, until a later one is entered. False, and no change, if it is not here any more.
    pub fn enter(&self, revision: Id) -> Result<bool> {
        if self.entered_revision()? == Some(revision) {
            return Ok(true);
        }
        let here = [CURRENT, BEFORE].iter().any(|name| self.holds(name, revision));
        if here {
            let fresh = self.at("entered.new");
            remove(&fresh)?;
            write_new(&fresh, revision.to_string().as_bytes())?;
            rename(&fresh, &self.at(ENTERED))?;
        }
        Ok(here)
    }

    /// The world that a character last really entered, as it was then.
    pub fn entered(&self) -> Option<Snapshot> {
        let revision = self.entered_revision().ok()??;
        [CURRENT, BEFORE].iter().filter_map(|name| self.read(name).ok()?).find(|world| world.header.revision == revision)
    }

    fn holds(&self, name: &str, revision: Id) -> bool {
        matches!(self.read(name), Ok(Some(world)) if world.header.revision == revision)
    }

    /// Seal `world`. Whatever goes wrong, the file that was there stays. The one before it stays too while it is the
    /// last that a character entered: then only the newest is replaced.
    pub fn put(&self, world: &Snapshot) -> Result<()> {
        allowed(world)?;
        let present = match self.read(CURRENT) {
            Ok(present) => present,
            Err(Error::Damaged(_)) => {
                self.move_aside(CURRENT)?;
                None
            }
            Err(error) => return Err(error),
        };
        let same = |old: &Snapshot| {
            old.header.world == world.header.world
                && old.header.files == world.header.files
                && (old.header.revision == world.header.revision || old.header.ancestors == world.header.ancestors)
        };
        if present.as_ref().is_some_and(same) {
            return Ok(());
        }
        let entered = self.entered_revision()?;
        let gives_way = match (&present, entered) {
            (Some(present), Some(last)) if present.header.revision != last => match self.read(BEFORE) {
                Ok(before) => before.is_none_or(|before| before.header.revision != last),
                Err(Error::Damaged(_)) => true,
                // It may be the last one that was entered.
                Err(error) => return Err(error),
            },
            (present, _) => present.is_some(),
        };
        remove(&self.at(FRESH))?;
        self.write(world).inspect_err(|_| drop(remove(&self.at(FRESH))))?;
        if gives_way {
            rename(&self.at(CURRENT), &self.at(BEFORE))?;
        }
        Ok(rename(&self.at(FRESH), &self.at(CURRENT))?)
    }

    fn write(&self, world: &Snapshot) -> Result<()> {
        write_new(&self.at(FRESH), &world.encode()?)?;
        // What the disk has, not what was meant.
        match self.read(FRESH)? {
            Some(read) if read.header == world.header => Ok(()),
            _ => Err(Error::Damaged("it was not written right")),
        }
    }

    /// Keep `world`, one that is sealed here, under another name as well: what is sealed next is no later state
    /// of it. [`Self::hand_over`] brings it to a screen. One with the same saves that waits there already is enough.
    pub fn copy_aside(&self, world: &Snapshot) -> Result<()> {
        let same = |old: &Snapshot| old.header.world == world.header.world && old.header.same_saves(&world.header);
        if self.waiting()?.iter().any(|name| matches!(self.read(name), Ok(Some(old)) if same(&old))) {
            return Ok(());
        }
        remove(&self.at(FRESH))?;
        self.write(world).inspect_err(|_| drop(remove(&self.at(FRESH))))?;
        self.move_aside_from(FRESH, CURRENT)
    }

    /// The player goes on without these: keep them under another name, where nothing replaces them.
    /// [`Self::hand_over`] brings them to a screen.
    pub fn set_aside(&self) -> Result<()> {
        [CURRENT, BEFORE].iter().filter(|name| self.at(name).exists()).try_for_each(|name| self.move_aside(name))
    }

    /// Give each file that was set aside to `keep`, and delete it once that has it. One that cannot be
    /// read waits: a newer app may be able to.
    pub fn hand_over(&self, keep: impl Fn(&Snapshot) -> Result<()>) -> Result<()> {
        for name in self.waiting()? {
            match self.read(&name) {
                Ok(Some(world)) => {
                    keep(&world)?;
                    remove(&self.at(&name))?;
                }
                Ok(None) | Err(Error::Damaged(_) | Error::NewerFormat(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// The files that were set aside.
    fn waiting(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.folder)? {
            names.extend(entry?.file_name().into_string().ok().filter(|name| name.starts_with(ASIDE_BEFORE)));
        }
        match fs::read_dir(self.at(ASIDE)) {
            Ok(files) => {
                for entry in files {
                    names.extend(entry?.file_name().to_str().map(|name| format!("{ASIDE}/{name}")));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        Ok(names)
    }

    fn move_aside(&self, name: &str) -> Result<()> {
        self.move_aside_from(name, name)
    }

    fn move_aside_from(&self, file: &str, name: &str) -> Result<()> {
        fs::create_dir_all(self.at(ASIDE))?;
        let free = (0..).map(|n| self.at(&format!("{ASIDE}/{}-{n}-{name}", now()))).find(|path| !path.exists());
        Ok(free.map_or(Ok(()), |path| rename(&self.at(file), &path))?)
    }
}

/// Only what is listed above may leave the device this way.
fn allowed(world: &Snapshot) -> Result<()> {
    let unlisted = world.header.files.iter().find(|file| !listed(&file.path));
    if let Some(file) = unlisted {
        return Err(Error::UnknownFile(file.path.clone()));
    }
    let all = world.accounts()?;
    let document = all.document();
    let within = |value: &Value, names: &[&str]| match value.as_object() {
        Some(fields) => fields.keys().all(|name| names.contains(&name.as_str())),
        None => false,
    };
    let store = &document["store"];
    let each = |what: &str, names: &[&str]| match &store[what] {
        Value::Null => true,
        all => all.as_object().is_some_and(|all| all.values().all(|one| within(one, names))),
    };
    let fine = within(document, &DOCUMENT)
        && within(store, &STORE)
        && each("accounts", &ACCOUNT)
        && each("characters", &CHARACTER)
        && all.owner_keys().is_empty();
    if fine { Ok(()) } else { Err(Error::UnknownFile(ACCOUNTS.into())) }
}

fn listed(path: &str) -> bool {
    // The server keeps the last good copy of a save beside it.
    let path = path.strip_suffix(".last-good").unwrap_or(path);
    let numbered = |(folder, ends): &(&str, &[&str])| {
        let name = path.strip_prefix(folder).and_then(|rest| rest.strip_prefix('/')).and_then(|name| name.split_once('.'));
        name.is_some_and(|(number, end)| number.parse::<u64>().is_ok() && ends.contains(&end))
    };
    FILES.contains(&path) || NUMBERED.iter().any(numbered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Names in the server's code that are no part of a save. Content that ships with it is found by itself.
    const NO_SAVES: &[&str] = &[
        // Programs that a phone does not have, and their settings.
        ".osfr-release.json", "accounts.json", "console.json", "report.json", "server.json", "session.json", "shared-ids.json",
        "state.json", "zone_7.obs.json", "osfr-login-migration-{}-{sequence}.json", "zone_{zone}.obs.json",
        // The staff's own folder (`--world`), content and packs.
        "collection_coin_edits.json", "event_overrides.json", "events.json", "marks.json", "text.json", "dungeons.json",
        "item-catalogue.json", "items.json", "look-packs.json", "loot_tables.json", "minigames.json", "mod.json",
        "mods-stand-ins.json", "npc_placements.json", "npcs.json", "original-quest-coverage.json", "piece_022.json",
        "pois.json", "realm_events.json", "startup.json",
        "{id}.json", "{kind}.json", "{name}.json", "{}.json",
        // What a mod brings to the players, and a note in the content made from mods.
        "clothing.json", "de_de.json", "en_us.json", "es_es.json", "fr_fr.json", "images.json", "models.json", "mods-room.json",
        // Stay behind, or stop a world from being read (`snapshot::kind`).
        "packs.json", "claim-undo.json", "{target}-{stamp}.json",
        // Made by tests.
        "a-character.json", "b-character.json", "blocked.json", "character-{guid}.json", "character-{id}.json",
        "legacy-identity-v1.json", "movie_harvesting.json", "pets-save-with-pets.json", "quest_giver_258.json",
        "synthetic.json", "victim.json", "viewer-{id}.json", "initial-character.json", "leftover.json", "other.json",
        "other-realm.json", "osfr-kart-direct-{}-{nonce}.json", "{FIGHT}.json",
    ];

    fn each(folder: &Path, see: &mut dyn FnMut(&Path)) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { each(&path, see) } else { see(&path) }
        }
    }

    /// A save file that the list lacks would end the sealing of every world that has it.
    #[test]
    fn every_file_that_the_server_names_is_sealed_or_known_to_be_no_save() {
        let server = Path::new(env!("CARGO_MANIFEST_DIR")).join("../prototype/osfr-tools");
        let mut content = BTreeSet::new();
        each(&server.join("data"), &mut |path| {
            content.insert(path.file_name().unwrap().to_str().unwrap().to_owned());
        });
        let mut named = BTreeSet::new();
        each(&server.join("src"), &mut |path| {
            let code = fs::read_to_string(path).unwrap_or_default().replace("\r\n", "\n"); // as Windows checks it out
            let code = code.split("#[cfg(test)]\nmod ").next().unwrap();
            for line in code.lines().filter(|line| !line.trim_start().starts_with("//")) {
                let words = line.split('"').skip(1).step_by(2).filter(|word| word.ends_with(".json") && !word.contains(' '));
                named.extend(words.filter_map(|word| word.rsplit('/').next()).filter(|name| *name != ".json").map(str::to_owned));
            }
        });
        let sealed = |name: &str| {
            let numbered = name.replace("{guid}", "1").replace("{account}", "1");
            let places = ["", "character.", "characters/", "characters/1.", "gifts/", "mail/"];
            places.iter().any(|place| listed(&format!("{place}{numbered}")))
        };
        assert!(named.contains("cheats-used.json") && named.contains("guilds.json"), "the search finds nothing");
        let unknown: Vec<_> =
            named.iter().filter(|name| !sealed(name) && !content.contains(*name) && !NO_SAVES.contains(&name.as_str())).collect();
        assert!(unknown.is_empty(), "in a save? Then add it to the lists above, otherwise to NO_SAVES: {unknown:?}");
    }
}
