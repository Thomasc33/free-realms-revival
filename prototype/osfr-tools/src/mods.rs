//! World mods: small folders of JSON changes a host lays over the world content.
//!
//! ```text
//! mods/bigger-prizes/
//!   mod.json                 {"format":1,"id":"bigger-prizes","name":"Bigger prizes","version":"1.0.0"}
//!   server/minigame_rewards.json   only the rows and fields that change
//!   client/                  pictures for the players' game; the launcher handles those
//! ```
//!
//! The original content is never written to. [`build`] copies it to a folder of its own and merges
//! every mod into the copy, in the order given; the server then loads that copy with all of its
//! usual checks, so a mod can break a rule but not skip one. docs/Modding.md is the guide.
use crate::character_store::replace_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

pub mod basics;
mod items;
pub mod named;
use basics::{NEW_IDS, NEW_TEXT, Text, Things};

/// The newest format. Format 1 has pictures, sounds and changed rows; format 2 adds new things
/// (text, items, models), each with a number of its own (`basics`); format 3 has what [`needed`] says.
///
/// Whatever a mod can do that the last release cannot takes the next number: an older launcher or
/// server then says that it is too old, where it would call an unknown file or field a mistake.
pub const FORMAT: u32 = 3;
pub const MANIFEST: &str = "mod.json";
/// In the merged copy: how many bytes of quests and people came with mods.
const ROOM: &str = "mods-room.json";
/// The clothes of the packs that have a model of their own, for `inventory`: which pack has the
/// files, and which clothes of the game a player without them is sent.
pub(crate) const STAND_INS: &str = "mods-stand-ins.json";

#[derive(Deserialize, Serialize)]
pub(crate) struct StandIn {
    pub pack: String,
    pub file: String,
    pub like: String,
}
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_FILES: usize = 2_000;
const MAX_DEPTH: usize = 6;
/// Fields that name a row, best first. A list whose rows all have the same one, each with another
/// value, is merged row by row; any other list is replaced whole.
const ROW_KEYS: [&str; 11] = [
    "id", "guid", "key", "item_id", "npc_guid", "npc", "npc_id", "profile_id", "entry_id", "zone_id", "name",
];
const DELETE: &str = "$delete";
/// Files no mod may bring: players' saves hold their exact content, or were checked against it. A
/// changed one would refuse everybody who played before, and after it is gone everybody who played
/// with it.
const FIXED: [&str; 7] = [
    "kart_entry.json", "encounters.json", "opening.json", "cooking.json", "inventory.json", "item-table.json",
    "item-table-supplement.json",
];
/// Lists whose rows a mod may change but neither add nor take out, for the same reason: a save names
/// the tricks of a pet and the clothes of each job.
const FIXED_ROWS: [(&str, &str); 2] = [("pets.json", "tricks"), ("profiles.json", "profiles")];
const REPLACE: &str = "$replace";
const APPEND: &str = "$append";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
}

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

/// 2 to 40 small letters, digits and dashes: safe as a folder name everywhere.
pub fn valid_id(id: &str) -> bool {
    (2..=40).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

impl Manifest {
    pub fn load(folder: &Path) -> io::Result<Self> {
        let path = folder.join(MANIFEST);
        let shown = path.display();
        let mut manifest: Self = serde_json::from_slice(&read(&path, MAX_MANIFEST)?)
            .map_err(|error| bad(format!("{shown}: {error}")))?;
        if !(1..=FORMAT).contains(&manifest.format) {
            return Err(bad(format!("{shown}: format {} needs a newer version of this program", manifest.format)));
        }
        if !valid_id(&manifest.id) {
            return Err(bad(format!("{shown}: \"id\" takes 2 to 40 small letters, digits and dashes")));
        }
        for (text, most) in [
            (&mut manifest.name, 60),
            (&mut manifest.version, 20),
            (&mut manifest.author, 60),
            (&mut manifest.description, 500),
        ] {
            *text = text.chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim().to_owned();
        }
        if manifest.name.is_empty() || manifest.version.is_empty() {
            return Err(bad(format!("{shown}: \"name\" and \"version\" are required")));
        }
        Ok(manifest)
    }
}

fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let about = |error: io::Error| io::Error::new(error.kind(), format!("{}: {error}", path.display()));
    let found = fs::symlink_metadata(path).map_err(about)?;
    if !found.is_file() {
        return Err(bad(format!("{} is not an ordinary file", path.display())));
    }
    if found.len() > limit {
        return Err(bad(format!("{} is larger than {} KB", path.display(), limit / 1024)));
    }
    fs::read(path).map_err(about)
}

/// The JSON files under `root`, sorted, as paths relative to it. Links are refused.
fn json_files(root: &Path) -> io::Result<Vec<PathBuf>> {
    fn walk(root: &Path, at: &Path, depth: usize, out: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(root.join(at))? {
            let entry = entry?;
            let (kind, name) = (entry.file_type()?, at.join(entry.file_name()));
            if kind.is_dir() && depth < MAX_DEPTH {
                walk(root, &name, depth + 1, out)?;
            } else if kind.is_file() && name.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                out.push(name);
            } else {
                return Err(bad(format!("{}: server/ takes .json files only", root.join(&name).display())));
            }
            if out.len() > MAX_FILES {
                return Err(bad(format!("{}: more than {MAX_FILES} files", root.display())));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, Path::new(""), 0, &mut out)?;
    }
    out.sort();
    Ok(out)
}

/// The mod folders inside `mods`, by name. A folder whose name starts with a dot or ends in `.off`
/// is left out.
pub fn folders(mods: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = match fs::read_dir(mods) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                !name.starts_with('.') && !name.ends_with(".off")
            })
            .map(|entry| entry.path())
            .collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    out.sort();
    Ok(out)
}

/// What one mod did, for the host to read.
#[derive(Debug, PartialEq, Eq)]
pub struct Applied {
    pub manifest: Manifest,
    /// Content files it changed or added.
    pub files: Vec<String>,
}

/// Copy `content` to `out` (emptied first) and lay `mods` over it. On an error `out` is not usable.
pub fn build(content: &Path, mods: &[PathBuf], out: &Path) -> io::Result<Vec<Applied>> {
    if out.starts_with(content) || content.starts_with(out) {
        return Err(bad("the modded content needs a folder of its own"));
    }
    match fs::remove_dir_all(out) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => copy(content, out)?,
    }
    let mut applied = Vec::<Applied>::new();
    let mut new_items = std::collections::BTreeMap::new();
    let mut new = Things::default();
    let mut stories = 0;
    let mut stand_ins = Vec::new();
    for folder in mods {
        let manifest = Manifest::load(folder)?;
        let mut story = 0;
        if applied.iter().any(|other| other.manifest.id == manifest.id) {
            return Err(bad(format!("two mods are called \"{}\"", manifest.id)));
        }
        let (root, mut files) = (folder.join("server"), Vec::new());
        for name in json_files(&root)? {
            // `startup/` holds recorded login messages with checksums, not world data. Some disks do
            // not tell capitals from small letters.
            let plain = name.to_string_lossy().to_ascii_lowercase().replace('\\', "/");
            if !name.components().all(|part| matches!(part, Component::Normal(_)))
                || plain.starts_with("startup/")
                || plain.split('/').any(basics::is_device)
            {
                return Err(bad(format!("{}: {} cannot be changed by a mod", manifest.id, name.display())));
            }
            if [ROOM, STAND_INS].contains(&plain.as_str()) {
                let why = "is written by the server itself, so a mod cannot bring it";
                return Err(bad(format!("{}: {} {why}", manifest.id, name.display())));
            }
            if FIXED.contains(&plain.as_str()) {
                let why = "cannot be changed by a mod, because the saves of players depend on it. New items go in items.json";
                return Err(bad(format!("{}: {} {why}", manifest.id, name.display())));
            }
            let bytes = read(&root.join(&name), MAX_FILE)?;
            if name.starts_with("quests") || name.starts_with("npcs") || name == Path::new("jobs.json") {
                story += bytes.len() as u64;
            }
            if manifest.format >= 2 && name == Path::new(items::FILE) {
                items::add(&bytes, &manifest.id, out, &mut new_items)?;
                files.push(items::FILE.to_owned());
                continue;
            }
            let change: Value = serde_json::from_slice(&bytes)
                .map_err(|error| bad(format!("{}: {}: {error}", manifest.id, name.display())))?;
            if let Some(part) = needed(&plain, &change) {
                let why = match part {
                    _ if manifest.format < 3 => "needs \"format\": 3 in mod.json",
                    Part { here: false, .. } => "needs a newer version of this program",
                    _ => "",
                };
                if !why.is_empty() {
                    return Err(bad(format!("{}: {}: {} {why}", manifest.id, name.display(), part.what)));
                }
            }
            let target = out.join(&name);
            let shown = name.display().to_string().replace('\\', "/");
            let merged = if target.is_file() {
                let mut base = serde_json::from_slice(&fs::read(&target)?)
                    .map_err(|error| bad(format!("{shown} in the world content: {error}")))?;
                let rows = FIXED_ROWS.iter().find(|(file, _)| *file == plain).map(|(_, list)| *list);
                let before = rows.map(|list| ids(&base, list));
                merge(&mut base, change, &shown).map_err(|error| bad(format!("{}: {error}", manifest.id)))?;
                if let Some(list) = rows.filter(|list| before != Some(ids(&base, list))) {
                    let why = "a mod can change these rows, but not add one or take one out: the saves of players name them";
                    return Err(bad(format!("{}: {shown} > {list}: {why}", manifest.id)));
                }
                base
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                change
            };
            replace_bytes(&target, &serde_json::to_vec(&merged)?)?;
            files.push(shown);
        }
        stories += story;
        if story > basics::MAX_STORY || stories > basics::MAX_STORIES {
            let (one, all) = (basics::MAX_STORY >> 20, basics::MAX_STORIES >> 20);
            return Err(bad(format!("{}: quests and people take at most {one} MB in a mod and {all} MB in all mods", manifest.id)));
        }
        let more = things(folder)?;
        for (count, name) in [
            (more.text.len(), "text/en_us.json"),
            (more.models.len(), "tables/models.json"),
            (more.images.len(), "tables/images.json"),
            (more.looks.len() + more.wear.len(), "client/clothing.json"),
        ] {
            if count > 0 {
                files.push(format!("{name} ({count} new)"));
            }
        }
        stand_ins.extend(more.wear.iter().map(|wear| StandIn {
            pack: manifest.id.clone(),
            file: wear.file.clone(),
            like: wear.like.clone(),
        }));
        join(&mut new, more).map_err(|error| bad(format!("{}: {error}", manifest.id)))?;
        applied.push(Applied { manifest, files });
    }
    items::check_icons(out, &new.images)?;
    items::check_clothes(out, &new_items, &new.wear)?;
    if !stand_ins.is_empty() {
        replace_bytes(&out.join(STAND_INS), &serde_json::to_vec(&stand_ins)?)?;
    }
    replace_bytes(&out.join(ROOM), stories.to_string().as_bytes())?;
    Ok(applied)
}

/// Something that a server file can have since format 3.
#[derive(Clone, Copy)]
struct Part {
    what: &'static str,
    /// Whether this server reads it. The change that brings the reader says so here: until then a
    /// mod with it is refused, where it would do nothing.
    here: bool,
}
const AREA: Part = Part { what: "a new area", here: true };
const EVENT: Part = Part { what: "a realm event", here: true };
const SPEECH: Part = Part { what: "\"how\": \"speak\"", here: true };

/// What in a server file only format 3 has. Earlier releases take most of it and do nothing with it.
fn needed(name: &str, change: &Value) -> Option<Part> {
    fn speaks(value: &Value) -> bool {
        match value {
            Value::Object(fields) => {
                fields.get("say").is_some_and(|say| say["how"] == "speak") || fields.values().any(speaks)
            }
            Value::Array(rows) => rows.iter().any(speaks),
            _ => false,
        }
    }
    if name.starts_with("areas/") {
        Some(AREA)
    } else if name == "realm_events.json" {
        Some(EVENT)
    } else {
        speaks(change).then_some(SPEECH)
    }
}

/// The names of the rows of `list`, sorted.
fn ids(content: &Value, list: &str) -> Vec<String> {
    let rows = content[list].as_array().into_iter().flatten();
    let mut ids: Vec<String> = rows.map(|row| row["id"].to_string()).collect();
    ids.sort();
    ids
}

/// What the loaders of quests and people in `content` allow on top of their own limit, so that a
/// mod never takes the room of the game's own content. Nothing in a world without mods.
pub(crate) fn room(content: &Path) -> u64 {
    let bytes = fs::read(content.join(ROOM)).unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or(0).min(basics::MAX_STORIES)
}

/// A mod's new text, in English. The other languages are checked too: players may get them.
pub fn text(folder: &Path) -> io::Result<Text> {
    let root = folder.join(basics::TEXT);
    let mut english = Text::new();
    if !root.is_dir() {
        return Ok(english);
    }
    let manifest = Manifest::load(folder)?;
    let wrong = |name: &str, error: String| bad(format!("{}: {}/{name}: {error}", manifest.id, basics::TEXT));
    if manifest.format < 2 {
        return Err(wrong("", "new text needs \"format\": 2 in mod.json".into()));
    }
    for entry in fs::read_dir(&root)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !basics::is_text_file(&name) {
            return Err(wrong(&name, "this folder takes en_us.json, de_de.json, es_es.json and fr_fr.json".into()));
        }
        let read = basics::parse_text(&read(&root.join(&name), basics::MAX_TEXT_FILE)?).map_err(|error| wrong(&name, error))?;
        if name == basics::ENGLISH {
            english = read;
        }
    }
    Ok(english)
}

/// Everything a mod adds to the lists of its players' clients, checked.
pub fn things(folder: &Path) -> io::Result<Things> {
    let tables = folder.join(basics::TABLES);
    let mut things = Things { text: text(folder)?, ..Default::default() };
    let clothing = folder.join("client").join(basics::CLOTHING);
    if !tables.is_dir() && !clothing.is_file() {
        return Ok(things);
    }
    let manifest = Manifest::load(folder)?;
    let wrong = |name: &str, error: String| bad(format!("{}: {name}: {error}", manifest.id));
    if manifest.format < 2 {
        return Err(wrong(basics::TABLES, "new things need \"format\": 2 in mod.json".into()));
    }
    if clothing.is_file() {
        let bytes = read(&clothing, basics::MAX_TABLE_FILE)?;
        (things.looks, things.wear) = basics::parse_clothing(&bytes).map_err(|error| wrong(basics::CLOTHING, error))?;
        if manifest.format < 3 && !things.wear.is_empty() {
            return Err(wrong(basics::CLOTHING, "\"models\" needs \"format\": 3 in mod.json".into()));
        }
    }
    if tables.is_dir() {
        for entry in fs::read_dir(&tables)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let bytes = read(&tables.join(&name), basics::MAX_TABLE_FILE)?;
            let read = match name.as_str() {
                basics::MODELS => basics::parse_models(&bytes).map(|rows| things.models = rows),
                basics::IMAGES => basics::parse_images(&bytes).map(|rows| things.images = rows),
                _ => Err("this folder takes models.json and images.json".into()),
            };
            read.map_err(|error| wrong(&name, error))?;
        }
    }
    let own = basics::own_start(&manifest.id);
    let files = things.models.iter().map(|model| &model.file).chain(things.wear.iter().map(|new| &new.file));
    let files = files.chain(things.images.iter().flat_map(|image| image.file.iter().chain(image.files.values())));
    let files = files.chain(things.looks.iter().flat_map(|look| [&look.picture].into_iter().chain(&look.tint_mask)));
    if let Some(name) = files.into_iter().find(|name| !name.starts_with(&own)) {
        return Err(wrong(name, format!("the name of a new file begins with {own}")));
    }
    Ok(things)
}

/// Put the things of two mods together. Two may not use one number, unless they say the same.
fn join(all: &mut Things, more: Things) -> Result<(), String> {
    for (number, words) in more.text {
        if all.text.insert(number, words.clone()).is_some_and(|other| other != words) {
            return Err(format!("another mod already uses the text number {number}"));
        }
    }
    // The client finds a text by a hash of its number.
    let mut hashes = std::collections::BTreeMap::new();
    for number in all.text.keys() {
        if let Some(other) = hashes.insert(basics::locale_hash(*number), number) {
            return Err(format!("the game cannot tell the text numbers {other} and {number} apart, take another for one"));
        }
    }
    if let Some(model) = more.models.iter().find(|new| all.models.iter().any(|old| old.id == new.id)) {
        return Err(format!("another mod already uses the model number {}", model.id));
    }
    if let Some(image) = more.images.iter().find(|new| all.images.iter().any(|old| old.id == new.id)) {
        return Err(format!("another mod already uses the image number {}", image.id));
    }
    if let Some(look) = more.looks.iter().find(|new| all.looks.iter().any(|old| old.texture_alias == new.texture_alias)) {
        return Err(format!("another mod already uses the look {}", look.texture_alias));
    }
    all.models.extend(more.models);
    all.images.extend(more.images);
    all.looks.extend(more.looks);
    all.wear.extend(more.wear);
    basics::check_wear(&all.wear, basics::MAX_WORLD_WEAR)
}

/// The new things of a world with `mods`, packed for its players; empty when there are none.
pub fn sent_things(mods: &[PathBuf]) -> io::Result<Vec<u8>> {
    let mut all = Things::default();
    for folder in mods {
        join(&mut all, things(folder)?).map_err(bad)?;
    }
    if all.is_empty() { Ok(Vec::new()) } else { basics::send(&all).map_err(bad) }
}

/// The packs in `mods` that have files for the client: how a launcher names each, and its id.
pub fn packs(mods: &[PathBuf]) -> io::Result<Vec<(u32, String)>> {
    let mut packs = Vec::new();
    for folder in mods.iter().filter(|folder| folder.join("client").is_dir()) {
        let manifest = Manifest::load(folder)?;
        packs.push((basics::pack_mark(&manifest.id, &manifest.version), manifest.id));
    }
    Ok(packs)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Lay `change` over `base`: objects field by field (`null` removes a field), lists of named rows
/// row by row, everything else replaced.
fn merge(base: &mut Value, change: Value, at: &str) -> Result<(), String> {
    match (base, change) {
        (Value::Object(base), Value::Object(change)) => {
            for (key, value) in change {
                if value.is_null() {
                    base.remove(&key);
                } else if let Some(old) = base.get_mut(&key) {
                    merge(old, value, &format!("{at} > {key}"))?;
                } else {
                    base.insert(key, value);
                }
            }
        }
        (base @ Value::Array(_), Value::Object(mut change)) if change.contains_key(REPLACE) => {
            match change.remove(REPLACE) {
                Some(whole @ Value::Array(_)) if change.is_empty() => *base = whole,
                _ => return Err(format!("{at}: {REPLACE} takes a list and stands alone")),
            }
        }
        // What is there already stays once, whoever added it.
        (Value::Array(base), Value::Object(mut change)) if change.contains_key(APPEND) => {
            let Some(Value::Array(more)) = change.remove(APPEND).filter(|_| change.is_empty()) else {
                return Err(format!("{at}: {APPEND} takes a list and stands alone"));
            };
            for value in more {
                if !base.contains(&value) {
                    base.push(value);
                }
            }
        }
        (Value::Array(base), Value::Array(change)) => {
            let Some(key) = row_key(base) else {
                *base = change;
                return Ok(());
            };
            for mut row in change {
                let Some(name) = row.get(key).filter(|name| scalar(name)).cloned() else {
                    return Err(format!("{at}: every row needs its \"{key}\", so we know which one you mean"));
                };
                let place = base.iter().position(|old| old.get(key) == Some(&name));
                let delete = row.as_object_mut().and_then(|row| row.remove(DELETE)) == Some(Value::Bool(true));
                match (place, delete) {
                    (Some(place), true) => {
                        base.remove(place);
                    }
                    (Some(place), false) => merge(&mut base[place], row, &format!("{at} > {key} {name}"))?,
                    (None, true) => return Err(format!("{at}: there is no {key} {name} to delete")),
                    (None, false) => base.push(row),
                }
            }
        }
        (base, change) => {
            let kind = |value: &Value| match value {
                Value::Object(_) => "a group",
                Value::Array(_) => "a list",
                _ => "a single value",
            };
            let (old, new) = (kind(base), kind(&change));
            if old != new && !base.is_null() {
                return Err(format!("{at}: this is {old} in the game, not {new}"));
            }
            *base = change;
        }
    }
    Ok(())
}

/// A look pack a server asks its players to use: the launcher shows it, downloads it when the player
/// agrees, and refuses it when the hash differs.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub sha256: String,
    pub size: u64,
    pub url: String,
}

/// The longest list the login server sends.
pub const MAX_PACK_LIST: usize = 16 * 1024;
pub const MAX_PACKS: usize = 32;
/// The largest look pack, zipped, and the most files in one.
pub const MAX_PACK: usize = 256 * 1024 * 1024;

/// Checks a list the host wrote or a tool made, and gives the bytes to send.
pub fn pack_list(json: &[u8]) -> io::Result<Vec<u8>> {
    let packs: Vec<Pack> = serde_json::from_slice(json).map_err(|error| bad(format!("the list of look packs: {error}")))?;
    for pack in &packs {
        let hash = pack.sha256.len() == 64 && pack.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let url = pack.url.starts_with("https://") && pack.url.len() <= 500 && pack.url.bytes().all(|b| b.is_ascii_graphic());
        if !valid_id(&pack.id) || !hash || !url || pack.size == 0 || pack.size > MAX_PACK as u64 {
            return Err(bad(format!("the look pack \"{}\" needs an https:// address, a size and a SHA-256", pack.id)));
        }
    }
    let bytes = serde_json::to_vec(&packs)?;
    if packs.len() > MAX_PACKS || bytes.len() > MAX_PACK_LIST {
        return Err(bad("the list of look packs is too long"));
    }
    Ok(bytes)
}

/// The zip players download: `mod.json` and `client/`. What the mod changes in the world stays here.
pub fn pack(folder: &Path) -> io::Result<Vec<u8>> {
    fn walk(root: &Path, at: &str, out: &mut Vec<(String, Vec<u8>)>, total: &mut usize) -> io::Result<()> {
        let mut entries = fs::read_dir(root.join(at))?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name().into_string().map_err(|_| bad("a file name is not readable text"))?;
            let (kind, name) = (entry.file_type()?, format!("{at}/{name}"));
            if kind.is_dir() && at.split('/').count() < MAX_DEPTH {
                walk(root, &name, out, total)?;
                continue;
            }
            let bytes = read(&entry.path(), MAX_PACK as u64)?;
            *total += bytes.len();
            if *total > MAX_PACK || out.len() >= MAX_FILES {
                return Err(bad(format!("a look pack holds at most {MAX_FILES} files and {} MB", MAX_PACK >> 20)));
            }
            out.push((name, bytes));
        }
        Ok(())
    }
    Manifest::load(folder)?;
    let mut files = vec![(MANIFEST.to_owned(), read(&folder.join(MANIFEST), MAX_MANIFEST)?)];
    if folder.join("client").is_dir() {
        walk(folder, "client", &mut files, &mut 0)?;
    }
    if files.len() == 1 {
        return Err(bad("this mod has nothing in its client folder, so players need no download"));
    }
    Ok(zip(&files))
}

/// A plain zip file: deflated entries, no dates, so the same files always give the same hash.
fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(bytes, 6);
        // Version 2.0, UTF-8 names, deflate, 1980-01-01.
        let mut head = vec![20, 0, 0, 8, 8, 0, 0, 0, 0x21, 0];
        head.extend(crc32(bytes).to_le_bytes());
        head.extend((packed.len() as u32).to_le_bytes());
        head.extend((bytes.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        index.extend(b"PK\x01\x02\x14\0");
        index.extend(&head);
        index.extend([0; 10]);
        index.extend((out.len() as u32).to_le_bytes());
        index.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(head);
        out.extend(name.as_bytes());
        out.extend(packed);
    }
    let (at, count) = (out.len() as u32, (files.len() as u16).to_le_bytes());
    out.extend(&index);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([count, count].concat());
    out.extend((index.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let table: [u32; 256] =
        std::array::from_fn(|n| (0..8).fold(n as u32, |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())));
    !bytes.iter().fold(!0_u32, |c, &b| table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8))
}

fn scalar(value: &Value) -> bool {
    value.is_number() || value.is_string()
}

fn row_key(rows: &[Value]) -> Option<&'static str> {
    if rows.is_empty() {
        return None;
    }
    let rows: Vec<&Map<String, Value>> = rows.iter().map(Value::as_object).collect::<Option<_>>()?;
    ROW_KEYS.into_iter().find(|key| {
        let mut seen = std::collections::HashSet::new();
        rows.iter().all(|row| row.get(*key).is_some_and(|name| scalar(name) && seen.insert(name.to_string())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("osfr-mods-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("content/quests")).unwrap();
            fs::create_dir_all(root.join("content/startup")).unwrap();
            let scratch = Self(root);
            scratch.put("content/stores.json", json!({"schema_version": 1, "stores": [
                {"id": 1, "name": "Hats", "items": [{"item_id": 7, "price": 100}, {"item_id": 8, "price": 5}]},
                {"id": 2, "name": "Shoes", "items": []}]}));
            scratch
        }
        fn put(&self, path: &str, value: Value) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
        }
        fn get(&self, path: &str) -> Value {
            serde_json::from_slice(&fs::read(self.0.join(path)).unwrap()).unwrap()
        }
        fn make(&self, id: &str) -> PathBuf {
            self.put(&format!("mods/{id}/mod.json"), json!({"format": 1, "id": id, "name": id, "version": "1"}));
            self.0.join("mods").join(id)
        }
        fn build(&self, mods: &[PathBuf]) -> io::Result<Vec<Applied>> {
            build(&self.0.join("content"), mods, &self.0.join("out"))
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_mod_changes_only_what_it_names_and_never_the_original() {
        let scratch = Scratch::new("merge");
        let before = scratch.get("content/stores.json");
        scratch.put("content/jobs.json", json!({"records": [{"id": "adventurer", "quest_ids": [1, 2]}]}));
        let cheap = scratch.make("cheap");
        scratch.put("mods/cheap/server/stores.json", json!({"stores": [
            {"id": 1, "items": [{"item_id": 7, "price": 1}, {"item_id": 8, "$delete": true}, {"item_id": 9, "price": 3}]},
            {"id": 3, "name": "Kites", "items": []}]}));
        scratch.put("mods/cheap/server/quests/mine.json", json!({"quests": []}));
        let after = scratch.make("later");
        for (id, quests) in [("cheap", json!([2, 3])), ("later", json!([3, 4, 4]))] {
            scratch.put(&format!("mods/{id}/server/jobs.json"), json!({"records": [{"id": "adventurer", "quest_ids": {"$append": quests}}]}));
        }
        scratch.put("mods/later/server/stores.json", json!({"stores": [{"id": 1, "name": null}]}));
        let done = scratch.build(&[cheap, after]).unwrap();
        assert_eq!(done[0].files, ["jobs.json", "quests/mine.json", "stores.json"]);
        assert_eq!(scratch.get("out/jobs.json"), json!({"records": [{"id": "adventurer", "quest_ids": [1, 2, 3, 4]}]}), "a plain list grows, each once");
        assert_eq!(scratch.get("out/stores.json"), json!({"schema_version": 1, "stores": [
            {"id": 1, "items": [{"item_id": 7, "price": 1}, {"item_id": 9, "price": 3}]},
            {"id": 2, "name": "Shoes", "items": []},
            {"id": 3, "name": "Kites", "items": []}]}));
        assert_eq!(scratch.get("out/quests/mine.json"), json!({"quests": []}));
        assert_eq!(scratch.get("content/stores.json"), before);
        // Turning every mod off again leaves nothing behind.
        scratch.build(&[]).unwrap();
        assert_eq!(scratch.get("out/stores.json"), before);
        assert!(!scratch.0.join("out/quests/mine.json").exists());
    }

    #[test]
    fn a_mod_cannot_change_what_the_saves_of_players_depend_on() {
        let scratch = Scratch::new("pinned");
        let tricks = json!({"tricks": [{"id": 1, "icon": 5}, {"id": 2, "icon": 6}]});
        scratch.put("content/pets.json", tricks);
        let folder = scratch.make("pins");
        let mods = [folder.clone()];
        for (format, name) in [(1, "kart_entry.json"), (2, "encounters.json"), (1, "Opening.json"), (2, "cooking.json")] {
            scratch.put("mods/pins/mod.json", json!({"format": format, "id": "pins", "name": "x", "version": "1"}));
            scratch.put(&format!("mods/pins/server/{name}"), json!({}));
            let error = scratch.build(&mods).unwrap_err().to_string();
            assert!(error.contains(name) && error.contains("saves of players"), "{error}");
            fs::remove_file(folder.join("server").join(name)).unwrap();
        }
        for name in ["mods-stand-ins.json", "Mods-Room.json"] {
            scratch.put(&format!("mods/pins/server/{name}"), json!([]));
            let error = scratch.build(&mods).unwrap_err().to_string();
            assert!(error.contains(name) && error.contains("written by the server itself"), "{error}");
            fs::remove_file(folder.join("server").join(name)).unwrap();
        }
        let pets = |row: Value| scratch.put("mods/pins/server/pets.json", json!({"tricks": [row]}));
        pets(json!({"id": 2, "icon": 7}));
        scratch.build(&mods).unwrap();
        for row in [json!({"id": 3, "icon": 7}), json!({"id": 2, "$delete": true})] {
            pets(row);
            assert!(scratch.build(&mods).unwrap_err().to_string().contains("not add one or take one out"));
        }
    }

    #[test]
    fn a_new_item_joins_the_table_and_mistakes_are_named() {
        let scratch = Scratch::new("items");
        let mut row = vec![0; 23];
        (row[0], row[3], row[7], row[18]) = (34018, 232, 1, -1);
        scratch.put("content/item-table.json", json!({"rows": [[42, row, "beanie.adr", "wool", "dyetint"]]}));
        scratch.put("content/item-table-supplement.json", json!({"rows": []}));
        let made = |id: &str| {
            let folder = scratch.make(id);
            scratch.put(&format!("mods/{id}/mod.json"), json!({"format": 2, "id": id, "name": id, "version": "1"}));
            folder
        };
        let (hat, other) = (made("hat"), made("other"));
        let put = |id: &str, item: Value| scratch.put(&format!("mods/{id}/server/items.json"), json!({"items": [item]}));
        put("hat", json!({"id": 3500001, "like": 42, "name": 7000001, "tintable": true}));
        scratch.build(std::slice::from_ref(&hat)).unwrap();
        let table = scratch.get("out/item-table-supplement.json");
        assert_eq!((&table["rows"][0][0], &table["rows"][0][2]), (&json!(3500001), &json!("beanie.adr")));
        assert_eq!((&table["rows"][0][1][0], &table["rows"][0][1][7], &table["rows"][0][1][22]), (&json!(7000001), &json!(1), &json!(32)));
        assert_eq!(scratch.get("content/item-table-supplement.json"), json!({"rows": []}));
        assert_eq!((&table["rows"][0][1][3], &table["rows"][0][4]), (&json!(232), &json!("dyetint")));
        // The colours of the copied pictures do not go over new ones, unless the mod asks.
        for (asked, wanted) in [(json!({}), (0, "")), (json!({"icon_tint": 5, "tint": "blue"}), (5, "blue"))] {
            let mut item = json!({"id": 3500001, "like": 42, "icon": 9, "texture": "new-wool"});
            item.as_object_mut().unwrap().extend(asked.as_object().unwrap().clone());
            put("hat", item);
            scratch.build(std::slice::from_ref(&hat)).unwrap();
            let table = scratch.get("out/item-table-supplement.json");
            assert_eq!((&table["rows"][0][1][3], &table["rows"][0][4]), (&json!(wanted.0), &json!(wanted.1)));
        }
        for (item, wanted) in [
            (json!({"id": 3500001, "like": 42}), "the mod hat already uses this number"),
            (json!({"id": 42, "like": 42}), "a new item's \"id\" is 3500000 to 3999999"),
            (json!({"id": 3500002, "like": 43}), "there is no item 43"),
            (json!({"id": 3500002, "colour": 1}), "unknown field"),
            (json!({"id": 3500002, "like": 42, "gender": 7}), "\"gender\" takes 0 to 2"),
            (json!({"id": 3500002, "like": 42, "model": "../x.adr\0"}), ".adr"),
            (json!({"id": 3500002}), "needs a \"name\""),
            (json!({"id": 3500002, "like": 42, "category": 9}), "no item of the game has the \"category\" 9"),
            (json!({"id": 3500002, "like": 42, "model": "beany.adr"}), "the game has no clothes with the model beany.adr"),
        ] {
            put("other", item);
            let error = scratch.build(&[hat.clone(), other.clone()]).unwrap_err().to_string();
            assert!(error.starts_with("other: items.json") && error.contains(wanted), "{error}");
        }
        // Clothes that no item of the game wears, capitals, and things that nobody wears are fine.
        for item in [
            json!({"id": 3500002, "like": 42, "model": "freestyle_<race>_<gender>_head_beanie_floppy.adr"}),
            json!({"id": 3500002, "like": 42, "model": "Beanie.adr"}),
            json!({"id": 3500002, "like": 42, "slot": 0, "model": "other_lamp.adr"}),
        ] {
            put("other", item);
            scratch.build(&[hat.clone(), other.clone()]).unwrap();
        }
    }

    #[test]
    fn mods_have_room_of_their_own_for_quests_and_people() {
        let scratch = Scratch::new("room");
        let folder = scratch.make("tale");
        scratch.build(std::slice::from_ref(&folder)).unwrap();
        assert_eq!((room(&scratch.0.join("out")), room(&scratch.0.join("content"))), (0, 0));
        scratch.put("mods/tale/server/npcs/a.json", json!({"records": ["x".repeat(1000)]}));
        scratch.build(std::slice::from_ref(&folder)).unwrap();
        assert!((1000..1100).contains(&room(&scratch.0.join("out"))));
        scratch.put("mods/tale/server/npcs/a.json", json!({"records": ["x".repeat(basics::MAX_STORY as usize)]}));
        assert!(scratch.build(&[folder]).unwrap_err().to_string().contains("at most 4 MB in a mod"));
    }

    #[test]
    fn new_text_is_plain_and_has_a_free_number() {
        let read = |number: &str, words: &str| basics::parse_text(json!({number: words}).to_string().as_bytes());
        for good in ["Lantern Hat", "50% off", "Wow, 100%", "Two<br>lines", "<font color=\"#ff0011\"><b>Red</b></font>", "Süß *player*!"] {
            assert_eq!(read("7000001", good).unwrap()[&7000001], good);
        }
        for bad in ["", " ", "a\nb", "a\tb", "<img src='x'>", "<br", "a > b", "<font size=\"99\">", "%s", "%%", "100%d", "\u{202e}abc", "\u{1f600}",
            "see http://x", &"x".repeat(1001)] {
            assert!(read("7000001", bad).is_err(), "{bad:?}");
        }
        for number in ["1", "07000001", "+7000001", "7900000", "x", "7360431", "99999999999"] {
            assert!(read(number, "x").is_err(), "{number}");
        }
        assert!(basics::parse_text(b"[]").is_err());
        assert_eq!(basics::locale_hash(7_900_000), 4_259_856_422, "as the client's own rows");
        // Two mods may bring the same words, not two different ones.
        let scratch = Scratch::new("text");
        let made = |id: &str, words: &str| {
            let folder = scratch.make(id);
            scratch.put(&format!("mods/{id}/mod.json"), json!({"format": 2, "id": id, "name": id, "version": "1"}));
            scratch.put(&format!("mods/{id}/text/en_us.json"), json!({"7000001": words}));
            folder
        };
        let (one, same, other) = (made("one", "Hat"), made("same", "Hat"), made("other", "Cap"));
        scratch.build(&[one.clone(), same.clone()]).unwrap();
        let sent = sent_things(&[one.clone(), same]).unwrap();
        assert_eq!(basics::receive(&sent).unwrap().text, Text::from([(7000001, "Hat".into())]));
        // From a server that means harm: cut, padded, a wrong number, something endless.
        let packed = |open: &[u8]| miniz_oxide::deflate::compress_to_vec(open, 6);
        for bad in [&sent[..sent.len() - 1], b"junk", &packed(b"{\"text\": {\"5\": \"x\"}}"), &packed(&vec![b' '; 5 << 20])] {
            assert!(basics::receive(bad).is_err());
        }
        assert!(scratch.build(&[one, other]).unwrap_err().to_string().contains("text number 7000001"));
        // Two numbers with one hash in the client.
        let folder = made("twins", "Hat");
        scratch.put("mods/twins/text/en_us.json", json!({"7035387": "Hat", "7049916": "Cap"}));
        assert!(scratch.build(&[folder]).unwrap_err().to_string().contains("apart"));
    }

    #[test]
    fn new_models_icons_and_looks_are_checked_and_reach_the_players() {
        let scratch = Scratch::new("things");
        let mut row = vec![0; 23];
        (row[0], row[7], row[18]) = (34018, 1, -1);
        scratch.put("content/item-table.json", json!({"rows": [[42, row, "beanie.adr", "wool", "dyetint"]]}));
        scratch.put("content/item-table-supplement.json", json!({"rows": []}));
        let folder = scratch.make("my-pack");
        scratch.put("mods/my-pack/mod.json", json!({"format": 2, "id": "my-pack", "name": "x", "version": "1.2"}));
        let models = |row: Value| scratch.put("mods/my-pack/tables/models.json", json!({"models": [row]}));
        let images = |row: Value| scratch.put("mods/my-pack/tables/images.json", json!({"images": [row]}));
        let looks = |row: Value| scratch.put("mods/my-pack/client/clothing.json", json!({"looks": [row]}));
        let (model, image, look) = (
            json!({"id": 3500001, "file": "my_pack_cat.adr", "like": 5, "scale": 1.5}),
            json!({"id": 3500002, "files": {"32": "my_pack_s.png", "64": "my_pack_m.png"}, "like": 7}),
            json!({"models": ["Human_M_Shirt.adr"], "texture_alias": "my-shirt", "picture": "my_pack_a.png", "tint_mask": null, "hides": "0309f8"}),
        );
        (models(model.clone()), images(image.clone()), looks(look.clone()));
        scratch.put("mods/my-pack/server/items.json", json!({"items": [{"id": 3500009, "like": 42, "icon": 3500002}]}));
        let mods = [folder];
        scratch.build(&mods).unwrap();
        let sent = sent_things(&mods).unwrap();
        let got = basics::receive(&sent).unwrap();
        assert_eq!((got.models.len(), got.images.len(), got.looks[0].hidden()), (1, 1, Some(vec![3, 9, 0xf8])));
        assert_eq!(packs(&mods).unwrap(), [(basics::pack_mark("my-pack", "1.2"), "my-pack".to_owned())]);
        // Bytes changed on the way never end in a panic.
        for at in 0..sent.len() {
            let mut bad = sent.clone();
            bad[at] ^= 0x55;
            let _ = basics::receive(&bad);
        }
        let with = |row: &Value, key: &str, value: Value| {
            let mut row = row.clone();
            row[key] = value;
            row
        };
        for bad in [
            with(&model, "id", json!(5)),
            with(&model, "like", json!(3500007)),
            with(&model, "file", json!("other_cat.adr")),
            with(&model, "file", json!("my_pack_../x.adr")),
            with(&model, "file", json!("my_pack_x.exe")),
            with(&model, "scale", json!(1e9)),
            with(&model, "extra", json!(1)),
        ] {
            models(bad.clone());
            assert!(scratch.build(&mods).is_err(), "{bad}");
        }
        models(model);
        for bad in [
            with(&image, "file", json!("my_pack_s.png")),
            with(&image, "files", json!({})),
            with(&image, "files", json!({"48": "my_pack_s.png"})),
            with(&image, "files", json!({"32": "my_pack_s.png", "64": "my_pack_s.dds"})),
            with(&image, "id", json!(3500003)),
        ] {
            images(bad.clone());
            assert!(scratch.build(&mods).is_err(), "{bad}");
        }
        images(image);
        for bad in [
            with(&look, "models", json!([])),
            with(&look, "models", json!(["..\\x.adr"])),
            with(&look, "texture_alias", json!("a b")),
            with(&look, "picture", json!("sky.dds")),
            with(&look, "hides", json!("0")),
        ] {
            looks(bad.clone());
            assert!(scratch.build(&mods).is_err(), "{bad}");
        }
    }

    #[test]
    fn clothes_with_a_model_of_their_own_have_one_of_the_game_to_show() {
        let scratch = Scratch::new("wear");
        let mut row = vec![0; 23];
        (row[0], row[7], row[18]) = (34018, 1, -1);
        scratch.put("content/item-table.json", json!({"rows": [[42, row, "beanie.adr", "wool", "dyetint"]]}));
        scratch.put("content/item-table-supplement.json", json!({"rows": []}));
        let mods = [scratch.make("porter")];
        let about = |format: u32| scratch.put("mods/porter/mod.json", json!({"format": format, "id": "porter", "name": "x", "version": "1"}));
        let clothes = |rows: Value| scratch.put("mods/porter/client/clothing.json", json!({"models": rows}));
        let cap = json!({"file": "porter_<race>_<gender>_cap.adr", "like": "Beanie.adr", "textures": ["porter-cap"]});
        scratch.put("mods/porter/server/items.json", json!({"items": [
            {"id": 3500001, "like": 42, "model": "porter_<race>_<gender>_cap.adr", "texture": "porter-cap"}]}));
        (about(3), clothes(json!([cap])));
        scratch.build(&mods).unwrap();
        assert_eq!(basics::receive(&sent_things(&mods).unwrap()).unwrap().wear.len(), 1);
        about(2);
        assert!(scratch.build(&mods).unwrap_err().to_string().contains("needs \"format\": 3"));
        about(3);
        for (change, wanted) in [
            (json!({"file": "other_cap.adr"}), "begins with porter_"),
            (json!({"file": "porter_<race>/../x.adr"}), "take an .adr name"),
            (json!({"like": "hat.dds"}), "take an .adr name"),
            (json!({"like": "beany.adr"}), "no item of the game has the model beany.adr"),
            (json!({"like": "Freestyle_<race>_<gender>_head_giantears.adr"}), "has no files for some of the four bodies"),
            (json!({"textures": ["a b"]}), "\"textures\" takes"),
            (json!({"textures": ["other-cap"]}), "porter-cap"),
            (json!({"extra": 1}), "unknown field"),
        ] {
            let mut bad = cap.clone();
            bad.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            clothes(json!([bad]));
            let error = scratch.build(&mods).unwrap_err().to_string();
            assert!(error.contains(wanted), "{error}");
        }
        clothes(json!([cap, {"file": "porter_human_m_cap.adr", "like": "beanie.adr"}]));
        assert!(scratch.build(&mods).unwrap_err().to_string().contains("there twice"));
        clothes(json!([]));
        assert!(scratch.build(&mods).unwrap_err().to_string().contains("item 3500001"), "others would see nothing");
    }

    #[test]
    fn mistakes_are_named_for_the_modder() {
        let scratch = Scratch::new("mistakes");
        let folder = scratch.make("oops");
        let mut fails = |change: Value, wanted: &str| {
            scratch.put("mods/oops/server/stores.json", change);
            let error = scratch.build(std::slice::from_ref(&folder)).unwrap_err().to_string();
            assert!(error.contains(wanted), "{error}");
        };
        fails(json!({"stores": [{"name": "Hats"}]}), "every row needs its \"id\"");
        fails(json!({"stores": [{"id": 9, "$delete": true}]}), "there is no id 9");
        fails(json!({"stores": 5}), "this is a list in the game, not a single value");
        fails(json!({"stores": [{"id": 1, "items": {"$replace": 1}}]}), "takes a list");
        fails(json!({"stores": {"$append": 1}}), "takes a list");
        fs::remove_file(scratch.0.join("mods/oops/server/stores.json")).unwrap();
        scratch.put("mods/oops/server/startup/a.json", json!({}));
        assert!(scratch.build(std::slice::from_ref(&folder)).unwrap_err().to_string().contains("cannot be changed"));
        fs::remove_dir_all(scratch.0.join("mods/oops/server")).unwrap();
        fs::create_dir_all(scratch.0.join("mods/oops/server")).unwrap();
        fs::write(scratch.0.join("mods/oops/server/run.exe"), "x").unwrap();
        assert!(scratch.build(&[folder]).unwrap_err().to_string().contains(".json files only"));
        // Older Windows opens a device under these names, with any ending.
        for (name, fine) in [("aux", false), ("com1", false), ("lpt9", false), ("com", true), ("com10", true), ("auxiliary", true)] {
            let rows = format!(r#"{{"models":[{{"file":"{name}.adr","like":"cap.adr"}}]}}"#);
            assert_eq!(basics::parse_clothing(rows.as_bytes()).is_ok(), fine, "{name}");
        }
    }

    #[test]
    fn what_older_releases_do_not_know_needs_format_3() {
        let scratch = Scratch::new("format-3");
        let folder = scratch.make("fresh");
        let speak = json!({"presets": {"bun": {"rules": [{"do": [{"telegraph": {"say": {"text": "Shh", "how": "speak"}}}]}]}}});
        let rows = [("areas/attic.json", json!({}), AREA), ("realm_events.json", json!({}), EVENT), ("behaviours.json", speak, SPEECH)];
        for (name, content, part) in rows {
            let _ = fs::remove_dir_all(folder.join("server"));
            scratch.put(&format!("mods/fresh/server/{name}"), content);
            for format in 1..=3 {
                scratch.put("mods/fresh/mod.json", json!({"format": format, "id": "fresh", "name": "x", "version": "1"}));
                let built = scratch.build(std::slice::from_ref(&folder)).map_err(|error| error.to_string());
                match built {
                    Ok(_) => assert!(format == 3 && part.here, "{name}"),
                    Err(error) if format < 3 => assert!(error.contains("needs \"format\": 3"), "{name} {format}: {error}"),
                    Err(error) => assert!(!part.here && error.contains("needs a newer version"), "{name}: {error}"),
                }
            }
        }
    }

    #[test]
    fn a_look_pack_is_a_zip_without_the_world_changes() {
        let scratch = Scratch::new("pack");
        let folder = scratch.make("sky");
        assert!(pack(&folder).unwrap_err().to_string().contains("nothing in its client folder"));
        scratch.put("mods/sky/server/stores.json", json!({}));
        fs::create_dir_all(folder.join("client/sky")).unwrap();
        fs::write(folder.join("client/sky/sun.dds"), vec![7; 5_000]).unwrap();
        let zip = pack(&folder).unwrap();
        assert!(zip.starts_with(b"PK\x03\x04") && zip.len() < 1_000);
        assert_eq!(zip, pack(&folder).unwrap(), "same files, same hash");
        let holds = |name: &[u8]| zip.windows(name.len()).filter(|part| *part == name).count();
        assert_eq!((holds(b"client/sky/sun.dds"), holds(b"stores.json")), (2, 0));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn announced_packs_need_https_and_a_hash() {
        let row = |url: &str, hash: &str| json!([{"id": "sky", "name": "Sky", "version": "1", "url": url, "sha256": hash, "size": 9}]);
        let check = |value: Value| pack_list(&serde_json::to_vec(&value).unwrap());
        let hash = "0123456789abcdef".repeat(4);
        assert!(check(row("https://example.com/sky.zip", &hash)).is_ok());
        assert!(check(row("http://example.com/sky.zip", &hash)).is_err());
        assert!(check(row("https://example.com/sky.zip", "00")).is_err());
        assert!(check(json!([])).is_ok());
    }

    #[test]
    fn manifests_and_folders_are_checked() {
        let scratch = Scratch::new("manifest");
        let good = scratch.make("good-one");
        scratch.make("not-now.off");
        assert_eq!(folders(&scratch.0.join("mods")).unwrap(), [good.clone()]);
        assert!(folders(&scratch.0.join("none")).unwrap().is_empty());
        assert!(scratch.build(&[good.clone(), good]).unwrap_err().to_string().contains("two mods"));
        for id in ["", "a", "Up", "../x", "a b", "-a", "a-"] {
            assert!(!valid_id(id), "{id}");
        }
        scratch.put("mods/new/mod.json", json!({"format": FORMAT + 1, "id": "new", "name": "n", "version": "1"}));
        assert!(Manifest::load(&scratch.0.join("mods/new")).unwrap_err().to_string().contains("newer version"));
    }
}
