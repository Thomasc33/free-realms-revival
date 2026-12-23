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
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

pub const FORMAT: u32 = 1;
pub const MANIFEST: &str = "mod.json";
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
const REPLACE: &str = "$replace";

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
        if manifest.format != FORMAT {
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
    for folder in mods {
        let manifest = Manifest::load(folder)?;
        if applied.iter().any(|other| other.manifest.id == manifest.id) {
            return Err(bad(format!("two mods are called \"{}\"", manifest.id)));
        }
        let (root, mut files) = (folder.join("server"), Vec::new());
        for name in json_files(&root)? {
            // `startup/` holds recorded login messages with checksums, not world data.
            if !name.components().all(|part| matches!(part, Component::Normal(_))) || name.starts_with("startup") {
                return Err(bad(format!("{}: {} cannot be changed by a mod", manifest.id, name.display())));
            }
            let change: Value = serde_json::from_slice(&read(&root.join(&name), MAX_FILE)?)
                .map_err(|error| bad(format!("{}: {}: {error}", manifest.id, name.display())))?;
            let target = out.join(&name);
            let shown = name.display().to_string().replace('\\', "/");
            let merged = if target.is_file() {
                let mut base = serde_json::from_slice(&fs::read(&target)?)
                    .map_err(|error| bad(format!("{shown} in the world content: {error}")))?;
                merge(&mut base, change, &shown).map_err(|error| bad(format!("{}: {error}", manifest.id)))?;
                base
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                change
            };
            fs::write(&target, serde_json::to_vec(&merged)?)?;
            files.push(shown);
        }
        applied.push(Applied { manifest, files });
    }
    Ok(applied)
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
        let cheap = scratch.make("cheap");
        scratch.put("mods/cheap/server/stores.json", json!({"stores": [
            {"id": 1, "items": [{"item_id": 7, "price": 1}, {"item_id": 8, "$delete": true}, {"item_id": 9, "price": 3}]},
            {"id": 3, "name": "Kites", "items": []}]}));
        scratch.put("mods/cheap/server/quests/mine.json", json!({"quests": []}));
        let after = scratch.make("later");
        scratch.put("mods/later/server/stores.json", json!({"stores": [{"id": 1, "name": null}]}));
        let done = scratch.build(&[cheap, after]).unwrap();
        assert_eq!(done[0].files, ["quests/mine.json", "stores.json"]);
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
        fs::remove_file(scratch.0.join("mods/oops/server/stores.json")).unwrap();
        scratch.put("mods/oops/server/startup/a.json", json!({}));
        assert!(scratch.build(std::slice::from_ref(&folder)).unwrap_err().to_string().contains("cannot be changed"));
        fs::remove_dir_all(scratch.0.join("mods/oops/server")).unwrap();
        fs::create_dir_all(scratch.0.join("mods/oops/server")).unwrap();
        fs::write(scratch.0.join("mods/oops/server/run.exe"), "x").unwrap();
        assert!(scratch.build(&[folder]).unwrap_err().to_string().contains(".json files only"));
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
        scratch.put("mods/new/mod.json", json!({"format": 2, "id": "new", "name": "n", "version": "1"}));
        assert!(Manifest::load(&scratch.0.join("mods/new")).unwrap_err().to_string().contains("newer version"));
    }
}
