//! `townsfolk_lines.json`: everybody who can be clicked has something to say.
//!
//! Loads the shipped content through the real loaders. Wording (length, repeats, worn-out
//! openings) is checked by `scripts/townsfolk_lines.py`.
use osfr_tools::{
    npc_interaction::NpcInteraction,
    npc_presentation::{TALK, encode_cursors},
    townsfolk_lines,
    world::NpcVisibility,
    world_text::client_rows,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// Bodies that talk. Everything else with an NPC row is an animal, a prop or a machine.
const PEOPLE: [&str; 7] =
    ["human", "fairy", "chugawug", "dwarf", "troll", "robgoblin", "changeling"];

fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content")
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// Every regional row by NPC id.
fn regional() -> BTreeMap<u64, Value> {
    let mut rows = BTreeMap::new();
    for entry in fs::read_dir(content().join("npcs")).unwrap() {
        for row in read(&entry.unwrap().path())["records"].as_array().unwrap() {
            rows.insert(row["npc_id"].as_u64().unwrap(), row.clone());
        }
    }
    rows
}

fn greets(row: &Value) -> bool {
    row["greeting_string_id"].as_u64().is_some_and(|id| id != 0)
}

#[test]
fn everybody_who_can_be_clicked_has_a_line() {
    let lines = townsfolk_lines::load(&content()).unwrap();
    let world = NpcVisibility::load(&content()).unwrap();
    let regional = regional();
    let extras = read(&content().join("npc_spawns_extra.json"));
    let bodies: BTreeMap<u64, &Value> = (extras["records"].as_array().unwrap().iter())
        .map(|row| (row["spawn_guid"].as_u64().unwrap(), row))
        .collect();
    let mut clickable = BTreeSet::new();
    let mut silent = Vec::new();
    for (_, spawn) in world.drawn_spawns() {
        let Some(key) = world.content_key(spawn.actor_id) else {
            continue;
        };
        clickable.insert(key);
        let Some(row) = regional.get(&key) else {
            continue;
        };
        let body = bodies.get(&spawn.actor_id).copied().unwrap_or(row);
        let model = body["model_file_name"].as_str().unwrap_or_default().to_ascii_lowercase();
        let person = PEOPLE.iter().any(|people| model.starts_with(people));
        if person && !greets(row) && !lines.contains_key(&key) {
            silent.push((key, model));
        }
    }
    assert!(silent.is_empty(), "nothing to say: {silent:?}");
    let unseen: Vec<_> = (lines.iter())
        .filter(|(key, person)| !person.awaited && !clickable.contains(key))
        .collect();
    assert!(unseen.is_empty(), "lines for nobody: {unseen:?}");
    // A greeting is said first, so a line behind one would never be heard.
    let hidden: Vec<_> =
        lines.keys().filter(|key| regional.get(key).is_some_and(greets)).collect();
    assert!(hidden.is_empty(), "lines behind a greeting: {hidden:?}");
}

/// May, June and Edward share a name with a `npc_presentation.json` row that has no cursor.
#[test]
fn a_bystander_with_a_line_shows_the_talk_cursor() {
    let mut world = NpcVisibility::load(&content()).unwrap();
    let mut packets = Vec::new();
    for guid in [100_000_033_401, 100_000_033_412, 100_000_033_673] {
        let (zone, at) = (world.drawn_spawns())
            .find_map(|(zone, spawn)| (spawn.actor_id == guid).then_some((zone, spawn.position)))
            .unwrap();
        // A neighbour may already have been drawn from the last stop.
        packets.extend(world.update(zone, [at[0], at[1], at[2]]).unwrap());
        assert!(packets.contains(&encode_cursors(&[(guid, TALK)])), "{guid}");
    }
}

#[test]
fn a_person_says_the_next_line_on_the_next_visit() {
    let lines = townsfolk_lines::load(&content()).unwrap();
    let mut npcs =
        NpcInteraction::load(&content().join("npcs"), &content().join("stores.json")).unwrap();
    let (key, person) = lines.iter().find(|(_, person)| person.string_ids.len() == 2).unwrap();
    let (other, _) = lines.iter().next_back().unwrap();
    let said: Vec<_> = (0..3).map(|_| npcs.next_idle_line(*key).unwrap()).collect();
    assert_eq!(said, [person.string_ids[0], person.string_ids[1], person.string_ids[0]]);
    assert_eq!(npcs.next_idle_line(*other), Some(lines[other].string_ids[0]));
    assert_eq!(npcs.next_idle_line(1), None);
}

#[test]
fn a_line_that_is_in_neither_list_is_refused() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("townsfolk-unknown-line");
    fs::create_dir_all(&dir).unwrap();
    let file = |id: u32| {
        format!(
            r#"{{"schema_version": 1, "recovered": {{"5": {{}}}}, "texts": {{"6300000": "Hi"}},
                "people": [{{"npc_id": 7, "name": "A", "string_ids": [5, {id}]}}]}}"#
        )
    };
    fs::write(dir.join("townsfolk_lines.json"), file(6_300_000)).unwrap();
    assert_eq!(townsfolk_lines::load(&dir).unwrap()[&7].string_ids, [5, 6_300_000]);
    fs::write(dir.join("townsfolk_lines.json"), file(6_300_001)).unwrap();
    assert!(townsfolk_lines::load(&dir).unwrap_err().to_string().contains("6300001"));
}

/// The phone app has no launcher: the server puts the added rows beside the client's own.
#[test]
fn the_added_rows_join_the_clients_texts_and_replace_none() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("townsfolk-lines");
    fs::create_dir_all(&dir).unwrap();
    let additions = read(&content().join("../release/locale-additions.json"));
    let [kept, added] = [0, 1].map(|at| additions["rows"][at]["hash"].as_u64().unwrap() as u32);
    fs::write(dir.join("locale-additions.json"), additions.to_string()).unwrap();
    fs::write(dir.join("en_us_data.dat"), format!("\u{feff}{kept}\tucdt\tstock\r\n")).unwrap();
    let rows = client_rows(&dir.join("en_us_data.dat"), Some(&dir)).unwrap();
    assert_eq!(rows[&kept], "stock");
    assert_eq!(rows[&added], additions["rows"][1]["text"].as_str().unwrap());
}
