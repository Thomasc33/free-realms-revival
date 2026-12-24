//! T877: a release knows every item the original item table names.
//!
//! `data/release/item-table.json` is generated from the original table alone
//! (`scripts/build_item_catalogue.py --release-table`). `Inventory::load` reads it in a second
//! optional slot after the lab's `item-catalogue.json`, so a lab package keeps its richer rows and
//! a release gets the full table. These checks pin what resolves from release content alone, that
//! the loader's encoder reproduces the generator's bytes for every row, which file wins when both
//! exist, and the refusals.
use osfr_tools::inventory::Inventory;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

#[path = "common/item_catalogue.rs"]
mod item_catalogue;
#[path = "support/json.rs"]
mod json;
#[path = "support/npc_visibility.rs"]
mod npc_visibility;
#[path = "support/scratch.rs"]
mod scratch;
use json::read;
use npc_visibility::content_dir;
use scratch::Scratch;

fn data(relative: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data")
        .join(relative)
}

/// A scratch content folder holding the release `inventory.json` with its captured definitions
/// emptied (so every definition must come from a catalogue file), plus the named release files.
fn scratch_with(tag: &str, keep_table: bool) -> Scratch {
    let scratch = Scratch::new(tag);
    let mut inventory = read(&data("release/inventory.json"));
    inventory["definitions"] = json!([]);
    json::write_pretty(&scratch.path().join("inventory.json"), &inventory);
    if keep_table {
        fs::copy(
            data("release/item-table.json"),
            scratch.path().join("item-table.json"),
        )
        .unwrap();
    }
    scratch
}

/// Every integer under any of `keys`, as one number or a list of numbers.
fn ids(value: &Value, keys: &[&str], out: &mut BTreeSet<i32>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if keys.contains(&key.as_str()) {
                    let numbers = inner
                        .as_array()
                        .cloned()
                        .unwrap_or_else(|| vec![inner.clone()]);
                    out.extend(numbers.iter().filter_map(Value::as_i64).map(|n| n as i32));
                }
                ids(inner, keys, out);
            }
        }
        Value::Array(rows) => rows.iter().for_each(|row| ids(row, keys, out)),
        _ => {}
    }
}

/// (file, keys, captured definitions, maximum unresolved reconstruction-only references).
const CONSUMERS: [(&str, &[&str], usize, usize); 2] = [
    ("stores.json", &["item_id"], 883, 622),
    ("collection_catalogue.json", &["item_definition_id"], 231, 0),
];

fn resolved(inventory: &Inventory, wanted: &BTreeSet<i32>) -> usize {
    wanted.iter().filter(|id| inventory.has_definition(**id)).count()
}

fn captured_ids() -> BTreeSet<i32> {
    read(&data("release/inventory.json"))["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| i32::try_from(row["id"].as_i64().unwrap()).unwrap())
        .collect()
}

/// Both catalogues require full coverage, including inventory-only and supplement-only items.
fn stock_and_recipe_ids() -> BTreeSet<i32> {
    let mut wanted = BTreeSet::new();
    ids(&read(&content_dir().join("vendors.json")), &["item_id", "item_ids"], &mut wanted);
    for id in 75_853..=75_858 {
        assert!(wanted.contains(&id), "missing Miesha stock item {id}");
    }

    let mut recipes = BTreeSet::new();
    ids(
        &read(&content_dir().join("recipes.json")),
        &["definition_id", "recipe_item_definition_id"],
        &mut recipes,
    );
    for id in [38_819, 910_227] {
        assert!(recipes.contains(&id), "missing device recipe reference {id}");
    }
    wanted.extend(recipes);
    wanted
}

#[test]
fn release_content_alone_resolves_the_shop_vendor_recipe_and_collection_ids() {
    let after = Inventory::load(&data("release"), None).unwrap();
    for id in stock_and_recipe_ids() {
        assert!(after.has_definition(id), "unresolved vendor or recipe item {id}");
    }
    let reference = read(&data("reference/item_table_ps3.json"));
    // Legacy-only store items can lack a definition only if neither a capture
    // nor the PC supplement supplies one. Compare identities, not totals.
    let mut supplied = captured_ids();
    let supplement = read(&data("release/item-table-supplement.json"));
    supplied.extend(supplement["rows"].as_array().unwrap().iter()
        .map(|row| i32::try_from(row[0].as_i64().unwrap()).unwrap()));
    let exceptions: BTreeSet<_> = reference["reconstruction_only_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| i32::try_from(id.as_i64().unwrap()).unwrap())
        .filter(|id| !supplied.contains(id))
        .collect();
    for (file, keys, _, max_missing) in CONSUMERS {
        let mut wanted = BTreeSet::new();
        ids(&read(&content_dir().join(file)), keys, &mut wanted);
        let covered = resolved(&after, &wanted);
        if file == "stores.json" {
            for item in [10384, 78581] {
                assert!(wanted.contains(&item) && after.has_definition(item), "missing listing {item}");
            }
            assert!(covered >= 17_867, "lost release coverage: {covered} shop items");
        } else {
            assert_eq!(covered, 1_553, "collection catalogue coverage");
        }
        assert!(wanted.len() - covered <= max_missing, "{file} has new unresolved references");
        // What stays unresolved is only ids the original table lacks (Legacy-only; the lab keeps them).
        for id in wanted.iter().filter(|id| !after.has_definition(**id)) {
            assert!(
                exceptions.contains(id),
                "{file}: item {id} is missing from the table and is not a known reconstruction-only id"
            );
        }
    }
}

#[test]
fn the_captured_rows_alone_resolve_exactly_the_ids_before_the_table() {
    // `inventory.json` of the overlay without `item-table.json`: the release as it was.
    let scratch = Scratch::new("t877-captured");
    fs::copy(
        data("release/inventory.json"),
        scratch.path().join("inventory.json"),
    )
    .unwrap();
    let before = Inventory::load(scratch.path(), None).unwrap();
    let captured = captured_ids();
    // L1494 added captured stock, whereas L1523's device and Sunstone need the supplement.
    assert!((75_853..=75_858).all(|id| before.has_definition(id)));
    assert!(!before.has_definition(38_819) && !before.has_definition(910_227));
    for id in stock_and_recipe_ids() {
        assert_eq!(before.has_definition(id), captured.contains(&id), "captured item {id}");
    }
    for (file, keys, expected, _) in CONSUMERS {
        let mut wanted = BTreeSet::new();
        ids(&read(&content_dir().join(file)), keys, &mut wanted);
        assert_eq!(resolved(&before, &wanted), expected, "{file} before the table");
        for id in wanted {
            assert_eq!(before.has_definition(id), captured.contains(&id), "{file}: captured item {id}");
        }
    }
}

#[test]
fn every_table_row_encodes_to_the_generators_bytes() {
    let table = read(&data("release/item-table.json"));
    let inventory = Inventory::load(scratch_with("t877-wire", true).path(), None).unwrap();
    let mut digest = Sha256::new();
    let rows = table["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 57_925);
    for row in rows {
        let id = row[0].as_i64().unwrap() as i32;
        let record = inventory
            .definition_record(id)
            .unwrap_or_else(|| panic!("item {id} is not loaded"));
        assert_eq!(record[..4], id.to_le_bytes());
        digest.update(record);
    }
    assert_eq!(
        format!("{:x}", digest.finalize()),
        table["wire_sha256"].as_str().unwrap()
    );
    // Sample rows: price from the wire row (reader 00cff140 case 27), and the model/texture/tint
    // the catalogue look reads.
    assert_eq!(inventory.definition_coin_price(2), Some(320));
    let look = inventory.look(2).unwrap();
    assert_eq!(look.texture, "miner-twotone-L3");
    assert_eq!(look.tint_alias, "dyetint");
    assert_eq!(look.default_tint, 0);
}

#[test]
fn the_table_file_is_publishable() {
    let path = data("release/item-table.json");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.len() < 10 * 1024 * 1024, "{} bytes", text.len());
    let table: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        table["source"]["sha256"],
        "dd925781568a006a0d17d38b1ac98f752bdeaca0a067fbbb5693adba572fda49"
    );
    assert!(
        table["source"]["table"]
            .as_str()
            .unwrap()
            .contains("PS3 client")
    );
    // The rows are item data (a model name may say "sanctuary"); the file's own description names
    // only the original table.
    let mut description = table.clone();
    description["rows"] = Value::Null;
    let description = description.to_string().to_ascii_lowercase();
    for forbidden in ["legacy", "sanctuary", "agpl"] {
        assert!(
            !description.contains(forbidden),
            "item-table.json cites {forbidden}"
        );
    }
}

#[test]
fn the_lab_catalogue_wins_where_both_files_define_an_item() {
    let scratch = scratch_with("t877-wins", true);
    // Item 2 is in both files with different bytes; 999999 is only in the lab catalogue.
    item_catalogue::write(
        scratch.path(),
        &[
            item_catalogue::sized_row(2, 64),
            item_catalogue::sized_row(999_999, 64),
        ],
    );
    let inventory = Inventory::load(scratch.path(), None).unwrap();
    assert_eq!(inventory.definition_record(2).unwrap().len(), 64);
    assert_eq!(inventory.definition_record(999_999).unwrap().len(), 64);
    // A table-only item is still defined, and keeps its table bytes.
    assert!(inventory.definition_record(3).unwrap().len() > 64);
}

#[test]
fn a_malformed_table_is_refused() {
    let table = read(&data("release/item-table.json"));
    let mut broken = vec![];
    let mut wrong_schema = table.clone();
    wrong_schema["schema_version"] = json!(2);
    broken.push(("schema", wrong_schema));
    let mut wrong_columns = table.clone();
    wrong_columns["columns"].as_array_mut().unwrap().swap(0, 1);
    broken.push(("columns", wrong_columns));
    let mut duplicate = table.clone();
    let first = duplicate["rows"][0].clone();
    duplicate["rows"].as_array_mut().unwrap().push(first);
    broken.push(("duplicate id", duplicate));
    let mut bad_flags = table.clone();
    bad_flags["rows"][0][1][22] = json!(128);
    broken.push(("flag bits", bad_flags));
    let mut long_text = table.clone();
    long_text["rows"][0][2] = json!("x".repeat(4097));
    broken.push(("text length", long_text));
    let mut bad_id = table.clone();
    bad_id["rows"][0][0] = json!(0);
    broken.push(("id", bad_id));
    for (what, document) in broken {
        let scratch = scratch_with("t877-bad", false);
        fs::write(
            scratch.path().join("item-table.json"),
            serde_json::to_vec(&document).unwrap(),
        )
        .unwrap();
        assert!(
            Inventory::load(scratch.path(), None).is_err(),
            "a table with a bad {what} was accepted"
        );
    }
}

/// L1250 (A61): beside the job roster and the kits, every release-table weapon a combat job wields
/// gains its two ability entries, its basic and its super under `ITEM_ABILITY_BASE + 2 * id` and
/// the next, which map back to it and their slot; captured rows stay byte for byte as captured.
/// Without those files (the folders above) the table's rows stay as the generator encodes them.
#[test]
fn release_table_weapons_gain_their_two_abilities_beside_the_kits() {
    use osfr_tools::inventory::ITEM_ABILITY_BASE;
    let scratch = Scratch::new("l1250-weapon-abilities");
    for file in ["inventory.json", "item-table.json", "item-table-supplement.json"] {
        fs::copy(data(&format!("release/{file}")), scratch.path().join(file)).unwrap();
    }
    for file in ["opening-abilities.json", "weapon_kits.json", "status_effects.json"] {
        fs::copy(content_dir().join(file), scratch.path().join(file)).unwrap();
    }
    let inventory = Inventory::load(scratch.path(), None).unwrap();
    // The local definition and observer outfit must agree, without losing the target dye.
    for (id, expected, texture, tint) in [
        (55_018, "weapon_ar_ag_sword_curledhandles.adr", "sdesign", 261),
        (55_334, "axe_ar_ag_weapon_jeweledaxe.adr", "warrior-twistedhandle-P", 0),
    ] {
        let record = inventory.definition_record(id).unwrap();
        let look = inventory.look(id).unwrap();
        let outfit = inventory.outfit_attachments(&[19_197, 19_787, id]).unwrap();
        assert!(outfit.windows(expected.len()).any(|w| w == expected.as_bytes()));
        assert_eq!(look.texture, texture);
        assert_eq!(look.default_tint, tint);
        assert_eq!(&record[46..50], &(expected.len() as u32).to_le_bytes());
        assert_eq!(&record[50..50 + expected.len()], expected.as_bytes());
        assert_eq!(&record[54 + expected.len()..54 + expected.len() + texture.len()], texture.as_bytes());
    }
    let release = read(&data("release/inventory.json"));
    let captured: BTreeSet<i64> = (release["definitions"].as_array().unwrap().iter())
        .map(|row| row["id"].as_i64().unwrap())
        .collect();
    let table = read(&data("release/item-table.json"));
    let slot = table["columns"].as_array().unwrap().iter().position(|c| c == "Slot").unwrap();
    let class = table["columns"].as_array().unwrap().iter().position(|c| c == "Class").unwrap();
    let mut gained = 0;
    for row in table["rows"].as_array().unwrap() {
        let id = row[0].as_i64().unwrap();
        if row[1][slot] != 7 || captured.contains(&id) {
            continue;
        }
        let id = id as i32;
        let basic = ITEM_ABILITY_BASE + 2 * id;
        match (inventory.weapon_ability(0, basic), inventory.weapon_ability(0, basic + 1)) {
            (Some(first), Some(second)) => {
                assert_eq!((first, second), ((id, 0), (id, 1)), "item {id}");
                gained += 1;
            }
            (None, None) => {}
            other => panic!("item {id} has one of its two entries: {other:?}"),
        }
    }
    assert!(gained > 0, "no release-table weapon gained its abilities");
    // A Brawler hammer of the release table, the class the starter Mallet has (71).
    let hammer = (table["rows"].as_array().unwrap().iter())
        .find(|row| row[1][slot] == 7 && row[1][class] == 71 && !captured.contains(&row[0].as_i64().unwrap()))
        .map(|row| row[0].as_i64().unwrap() as i32)
        .expect("a release-table Brawler hammer");
    assert_eq!(inventory.weapon_ability(0, ITEM_ABILITY_BASE + 2 * hammer), Some((hammer, 0)));
    // The basic entry of a generated Tomahawk uses the image, not its image-set ID.
    let axe = inventory.definition_record(7592).unwrap();
    assert_eq!(&axe[12..16], &3103_i32.to_le_bytes());
    assert_eq!(&axe[axe.len() - 20..axe.len() - 16], &14128_i32.to_le_bytes());
    // Both wands have Lightning Blast, but their inventory tooltips show different bolts.
    for (id, image) in [(4962, 2236_i32), (75170, 296)] {
        let wand = inventory.definition_record(id).unwrap();
        assert_eq!(&wand[wand.len() - 4..], &image.to_le_bytes());
    }
    for row in release["definitions"].as_array().unwrap() {
        let id = row["id"].as_i64().unwrap() as i32;
        let hex: String = inventory.definition_record(id).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, row["serialized_hex"].as_str().unwrap(), "captured row {id} changed");
    }
}

/// L1251 (A62): the original table files some job weapons under the job's Gear class (Brawler Gear
/// 25, wield type 0) where live sent the weapon class (the captured Mallet of Sweeps: 71), so those
/// weapons matched no job's family and left it unarmed. The generator reclasses a weapon of an
/// original class whose captured weapons all name one other live class: no weapon keeps such a
/// class, and each target is a job weapon family (it has a wield type).
#[test]
fn release_table_weapons_take_the_live_class_their_captured_siblings_name() {
    let table = read(&data("release/item-table.json"));
    let columns = table["columns"].as_array().unwrap();
    let slot = columns.iter().position(|c| c == "Slot").unwrap();
    let class = columns.iter().position(|c| c == "Class").unwrap();
    let remapped = table["weapon_class_from_capture"].as_object().unwrap();
    assert!(!remapped.is_empty(), "no original weapon class was remapped");
    for (original, live) in remapped {
        assert!(
            table["wield_by_class"][live.to_string()].as_i64().is_some_and(|wield| wield > 0),
            "class {original} maps to {live}, which is no job's weapon family"
        );
    }
    for row in table["rows"].as_array().unwrap() {
        let kept = row[1][class].to_string();
        assert!(
            row[1][slot] != 7 || !remapped.contains_key(&kept),
            "weapon {} keeps original class {kept}",
            row[0]
        );
    }
    // The Brawler's Hammer of Rumbling (75033, a release-table weapon) is a Brawler hammer.
    let inventory = Inventory::load(scratch_with("l1251-classes", true).path(), None).unwrap();
    assert!(inventory.weapon_of_family(75033, 71));
}
