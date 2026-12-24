//! What townsfolk say when nothing else is theirs to say: no greeting, no step's line and no
//! quest line. `townsfolk_lines.json` gives a person one or more texts, spoken in turn from
//! visit to visit; without the file (or a row) the talk ends in the stock "Hello!" as before.
//!
//! (R) The original's answers for these people are not recovered. A row says where its texts come
//! from: `client` (the client's own text, tied to the person), `likely` (the client's own, the tie
//! is a guess) or `new` (written for this project, sent as `locale-additions.json` rows).
use serde::{Deserialize, de::IgnoredAny};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
};

pub const CONTENT_FILE: &str = "townsfolk_lines.json";
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_PEOPLE: usize = 10_000;
const MAX_LINES: usize = 8;

#[derive(Deserialize)]
struct File {
    schema_version: u32,
    people: Vec<Person>,
    /// Our own texts and the client's, by text id. A line must be one of them.
    texts: BTreeMap<u32, IgnoredAny>,
    recovered: BTreeMap<u32, IgnoredAny>,
}

/// One person: an NPC of `npcs/`, or a placed body of `npc_spawns_extra.json` that has no NPC
/// row and could not be talked to before.
#[derive(Clone, Debug, Deserialize)]
pub struct Person {
    #[serde(default)]
    pub npc_id: Option<u64>,
    #[serde(default)]
    pub spawn_guid: Option<u64>,
    pub name: String,
    pub string_ids: Vec<u32>,
    /// This person comes with content that may not be here yet; until then nobody can click them.
    #[serde(default)]
    pub awaited: bool,
}

impl Person {
    /// The key a click on this person resolves to: a bystander answers under its own guid.
    fn key(&self) -> Option<u64> {
        match (self.npc_id, self.spawn_guid) {
            (Some(key), None) | (None, Some(key)) => Some(key),
            _ => None,
        }
    }
}

/// Everybody's lines by the key a click resolves to; empty when the content has no such file.
pub fn load(content_dir: &Path) -> io::Result<BTreeMap<u64, Person>> {
    let path = content_dir.join(CONTENT_FILE);
    let size = match fs::metadata(&path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    if size > MAX_FILE_BYTES {
        return Err(invalid("the file is too large".into()));
    }
    let file: File =
        serde_json::from_slice(&fs::read(&path)?).map_err(|error| invalid(error.to_string()))?;
    if file.schema_version != 1 || file.people.len() > MAX_PEOPLE {
        return Err(invalid("unsupported schema or too many people".into()));
    }
    let mut people = BTreeMap::new();
    for person in file.people {
        let lines = &person.string_ids;
        let key = (person.key())
            .filter(|_| !lines.is_empty() && lines.len() <= MAX_LINES && !lines.contains(&0))
            .ok_or_else(|| invalid(format!("{}: one id and 1 to {MAX_LINES} texts", person.name)))?;
        let known = |id: &u32| file.texts.contains_key(id) || file.recovered.contains_key(id);
        if let Some(id) = lines.iter().find(|id| !known(id)) {
            return Err(invalid(format!("{}: text {id} is in neither list", person.name)));
        }
        if let Some(person) = people.insert(key, person) {
            return Err(invalid(format!("{}: a second row for {key}", person.name)));
        }
    }
    Ok(people)
}

fn invalid(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{CONTENT_FILE}: {what}"))
}
