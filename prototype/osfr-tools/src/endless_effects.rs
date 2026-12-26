//! Effects the client never ends by itself: they have a particle part that goes on for ever and no
//! lifetime of their own. Started at a place they stay there until the client closes, also through a
//! change of zone, and every repeat burns on top of the last (the gloamfire of 14136). A lifetime is
//! no cure: ending them so crashes the client under load. Use an effect that ends by itself.
//! `data/endless_effects.json` lists them (`scripts/build_endless_effects.py`).

use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Default, Deserialize)]
struct Table {
    ids: BTreeSet<i32>,
    /// Our own rows that still start one, by name.
    known: BTreeMap<String, BTreeSet<i32>>,
    /// (R) What an actor that goes shows in place of an endless burst; packs in use start them.
    instead: BTreeMap<i32, i32>,
}

static TABLE: LazyLock<Table> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/endless_effects.json")).unwrap_or_default());

pub(crate) fn is_endless(effect: i32) -> bool {
    TABLE.ids.contains(&effect)
}

/// The burst of an actor that goes: nothing is left there to end an endless one with.
pub(crate) fn parting(effect: i32) -> i32 {
    TABLE.instead.get(&effect).copied().unwrap_or(effect)
}

/// The load check for such a burst. A pack chose the row's name: it is written escaped.
pub(crate) fn warn_parting(row: &str, effect: i32) {
    match parting(effect) {
        same if same == effect => warn_placed(row, [effect]),
        other => eprintln!("{}: effect {effect} never ends by itself; {other} is shown in its place", row.escape_debug()),
    }
}

/// The load check of content and packs: names a row that starts such an effect at a place. It is no
/// refusal, a decoration may be meant to stay.
pub(crate) fn warn_placed(row: &str, effects: impl IntoIterator<Item = i32>) {
    let known = |id: &i32| TABLE.known.get(row).is_some_and(|ids| ids.contains(id));
    for id in effects.into_iter().filter(|id| is_endless(*id) && !known(id)) {
        eprintln!("{}: effect {id} never ends by itself; where it is placed it stays until the client closes", row.escape_debug());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    /// Exactly the known rows of our battles start an endless effect at a place. Launch packets
    /// (`wire`), hits on a player, attached effects and poses go with their actor or flight.
    #[test]
    fn our_battles_place_no_endless_effect_but_the_known_ones() {
        assert!(is_endless(16981) && !is_endless(5409), "the table was read");
        assert!(TABLE.instead.iter().all(|(old, new)| is_endless(*old) && !is_endless(*new)));
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let read = |file: &Path| -> Value { serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap() };
        let mut rows: Vec<(String, Value)> = Vec::new();
        for (name, attack) in read(&content.join("attacks.json"))["attacks"].as_object().unwrap() {
            rows.extend(["land_effect", "edge_effect"].map(|key| (name.clone(), attack[key].clone())));
            if attack["wire"].is_null() {
                rows.push((name.clone(), attack["projectile_effect"].clone()));
            }
        }
        for (name, ability) in read(&content.join("weapon_kits.json"))["abilities"].as_object().unwrap() {
            rows.extend(["effect", "caster_effect", "impact_effect"].map(|key| (name.clone(), ability[key].clone())));
            rows.extend(ability["tier_effects"].as_array().into_iter().flatten().map(|id| (name.clone(), id.clone())));
        }
        for file in std::fs::read_dir(content.join("fights")).unwrap().map(|f| f.unwrap().path()) {
            let id = file.file_stem().unwrap().to_string_lossy().into_owned();
            for (r, rule) in read(&file)["script"].as_array().into_iter().flatten().enumerate() {
                for (s, step) in rule["do"].as_array().into_iter().flatten().enumerate() {
                    if step["effect"]["attach"] != true {
                        rows.push((format!("{id}/script/{r}/do/{s}"), step["effect"]["id"].clone()));
                    }
                }
            }
        }
        let mut found: BTreeMap<String, BTreeSet<i32>> = BTreeMap::new();
        for (row, id) in rows {
            if let Some(id) = id.as_i64().and_then(|id| i32::try_from(id).ok()).filter(|id| is_endless(*id)) {
                found.entry(row).or_default().insert(id);
            }
        }
        assert_eq!(found, TABLE.known, "use an effect that ends by itself");
    }
}
