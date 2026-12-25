//! T524: sparkling collection nodes through the real 26/8 route (`Gameplay::handle_in_world`).
//!
//! A jobless player clicks (26/8) a placed `collection_nodes.json` node in range: one item
//! from the pool's weighted table is granted, that item's collection entry is recorded through
//! the shared T450 ledger path (the 38/10 follows the item grant), and the node hides until the
//! pool's respawn. Every refusal changes nothing. The suite also pins the AddNpc sparkle fields
//! (scoped to the collection nodes and the Chef mushrooms), the water companion actor, the
//! content gaps that must refuse, relog and the gateway dispatch.
//!
//! Node guids come from `harvest_nodes::collection_node_guid`; the roll is a per-player OS
//! entropy stream in production, so a test that pins an item seeds the stream with
//! `Gameplay::seed_collection_rolls` (the same seed on a probe `GatheringNodes` computes the
//! expected item without going through the request). The gameplay content is the private
//! opening package plus a definition for every water-pool drop; node, catalogue and coin
//! content are the repository's `data/content` unless a test builds a minimal NPC package.

#[path = "common/field_battle_fixture.rs"]
mod field_battle_fixture;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[path = "support/quest_loadout.rs"]
mod quest_loadout;
#[path = "common/gateway_vendor.rs"]
mod gateway_vendor;
#[path = "common/item_catalogue.rs"]
mod item_catalogue;
#[path = "support/json.rs"]
mod json;
#[path = "support/pickup_fixture.rs"]
mod pickup_fixture;

use osfr_tools::{
    character_store::CharacterState,
    collection_catalogue::CollectionCatalogueContent,
    gameplay::{Gameplay, Outcome},
    gateway::Gateway,
    harvest_nodes::{
        GatheringNodes, NodeActor, NodeChange, apply_node_changes, collection_node_guid,
    },
    harvesting::CHEF_PROFILE_ID,
    inventory::InventoryItem,
    mining::MINER_PROFILE_ID,
    npc_interaction::NpcInteractRequest,
    startup_world::parse_add_npc,
    world::NpcVisibility,
};
use pickup_fixture::{PickupFixture, added, at, bundled, removed, said, shipped_nodes, snapshot};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

/// Sparkling water: spawn 151 in the 18-drop `stillwater-sparkling-water` pool.
const WATER_NODE: u32 = 151;
/// Two nodes in different pools with the same 18-item table (Stillwater and Sanctuary
/// central), for the "entry already collected" case.
const SAME_ITEM_A: u32 = 186;
const SAME_ITEM_B: u32 = 840;
/// The rare-node subtitle locale row (`Rare Collection`) on every rare collection type.
const RARE_SUBTITLE: i32 = -2_118_222_202;
const FILLER: i32 = 1195;
/// The seeded click: `seed_collection_rolls(ROLL_SEED)` makes the next roll `WATER_ITEM`.
/// `WATER_ITEM` is the pinned first draw of SplitMix64 seed 7 over the water pool's weights
/// (18 rows of weight 100, in `collection_nodes.json` order); it is in the middle of the table
/// so an "always the first drop" bug cannot pass.
const ROLL_SEED: u64 = 7;
const WATER_ITEM: i32 = 23_179;
static NEXT: AtomicU64 = AtomicU64::new(0);

/// The first draw of `seed` on `spawn_id`'s pool, computed on a probe loader (no request).
fn seeded_item(seed: u64, spawn_id: u32) -> i32 {
    let mut nodes = shipped_nodes();
    nodes.seed_rolls(seed);
    nodes
        .collect_item(collection_node_guid(spawn_id))
        .expect("a collect roll") as i32
}

fn node(spawn_id: u32) -> NodeActor {
    let guid = collection_node_guid(spawn_id);
    shipped_nodes()
        .actors()
        .find(|actor| actor.guid == guid)
        .unwrap_or_else(|| panic!("collection spawn {spawn_id} is placed"))
        .clone()
}

fn pool_drops(spawn_id: u32) -> Vec<u32> {
    let content = json::read(&bundled().join("collection_nodes.json"));
    let spawn = content["spawns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spawn| spawn["id"] == spawn_id)
        .expect("spawn row");
    let key = spawn["pool_key"].as_str().unwrap();
    content["pools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pool| pool["key"] == key)
        .expect("pool row")["drop_table"]
        .as_array()
        .unwrap()
        .iter()
        .map(|drop| drop["item_definition_id"].as_u64().unwrap() as u32)
        .collect()
}

fn catalogue() -> CollectionCatalogueContent {
    CollectionCatalogueContent::load(&bundled())
        .expect("catalogue load")
        .expect("the catalogue file")
}

/// Define every drop of the water pool in the fixture pack, so a click can never refuse for an
/// undefined item (the gateway test cannot seed the roll; the pinned test still knows its item).
fn define_water_drops(fixture: &PickupFixture) {
    let rows: Vec<Value> = pool_drops(WATER_NODE)
        .into_iter()
        .map(|item| item_catalogue::sized_row(item, 64))
        .collect();
    item_catalogue::write(fixture.dir(), &rows);
}

fn click(game: &mut Gameplay, target: u64, who: &CharacterState, now_ms: u64) -> Outcome {
    // The real client reports its pose, which refreshes the NPC view, before the click.
    view(game, who);
    raw_click(game, target, who, now_ms)
}

fn raw_click(game: &mut Gameplay, target: u64, who: &CharacterState, now_ms: u64) -> Outcome {
    let request = NpcInteractRequest {
        target,
        trailing_flag: false,
    };
    game.handle_in_world(&request.encode(), who, now_ms)
        .expect("the 26/8 request is accepted")
}

fn view(game: &mut Gameplay, who: &CharacterState) {
    game.update_npc_visibility(who)
        .expect("the NPC view update is served");
}

/// Definition counts that a pickup could change; rentals are not stack rows.
fn counts(items: &[InventoryItem]) -> BTreeMap<i32, u32> {
    let mut counts = BTreeMap::new();
    for item in items.iter().filter(|item| item.rental.is_none()) {
        *counts.entry(item.definition_id).or_default() += item.count;
    }
    counts
}

/// The items a pickup can change, one entry per definition.
fn delta(before: &[InventoryItem], after: &[InventoryItem]) -> Vec<(i32, u32)> {
    let before = counts(before);
    let after = counts(after);
    let mut changed = Vec::new();
    for definition in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let from = before.get(definition).copied().unwrap_or(0);
        let to = after.get(definition).copied().unwrap_or(0);
        if from != to {
            changed.push((*definition, to.saturating_sub(from)));
        }
    }
    changed.sort();
    changed
}

fn state_delta(
    before: &osfr_tools::gameplay::GameplayState,
    after: &osfr_tools::gameplay::GameplayState,
) -> Vec<(i32, u32)> {
    delta(&before.inventory.items, &after.inventory.items)
}

fn collected(game: &Gameplay, entry: i32) -> bool {
    game.state()
        .progression_extras
        .is_some_and(|extras| extras.collections.is_collected(entry))
}

fn add_entry(entry_id: i32) -> Vec<u8> {
    let catalogue = catalogue();
    let (entry, collection) = catalogue.entry(entry_id).expect("entry row");
    let mut packet = vec![38, 0, 10, 0];
    for value in [
        entry.id as u32,
        entry.icon_id as u32,
        entry.icon_tint_id as u32,
        entry.name_id as u32,
        collection.id as u32,
        entry.index,
        0,
    ] {
        packet.extend(value.to_le_bytes());
    }
    packet.push(1);
    packet
}

fn entry_packet(outcome: &Outcome) -> Option<&Vec<u8>> {
    outcome
        .replies
        .iter()
        .find(|packet| packet.starts_with(&[38, 0, 10, 0]))
}

/// The first item grant (38/2 add or 38/3 count update) after the request.
fn item_packet(outcome: &Outcome) -> Option<usize> {
    outcome
        .replies
        .iter()
        .position(|packet| packet.starts_with(&[38, 0]) && !packet.starts_with(&[38, 0, 10, 0]))
}

fn entry_packet_index(outcome: &Outcome) -> Option<usize> {
    outcome
        .replies
        .iter()
        .position(|packet| packet.starts_with(&[38, 0, 10, 0]))
}

fn fill_inventory(state: &mut osfr_tools::gameplay::GameplayState) {
    let items = &mut state.inventory.items;
    let mut next = items.iter().map(|item| item.id).max().unwrap_or(0) + 1;
    while items.len() < 4096 {
        items.push(InventoryItem {
            id: next,
            definition_id: FILLER,
            tint: 0,
            count: 1,
            consumed_count: 0,
            stored_count: 0,
            last_cast_time: i64::from(i32::MAX),
            rental: None,
            ability_count: 0,
            activate_enabled: false,
        });
        next += 1;
    }
    state.inventory.next_instance_id = Some(i64::from(next));
}

fn enter_material_room(
    game: &mut Gameplay,
    door: &osfr_tools::encounter::director::entrances::Entrance,
    node: &NodeActor,
    now: u64,
) -> CharacterState {
    use npc_quest_chain::{CHARACTER, character_at_for, send};
    let at = character_at_for(CHARACTER, 0, door.at);
    game.initialize_world(&at, now).unwrap();
    view(game, &at);
    let card = raw_click(game, door.guid, &at, now + 100);
    let details = card.replies.iter().find(|p| p.starts_with(&[41, 0, 114, 0])).unwrap();
    let go = send(game, &at, &field_battle_fixture::go(details), now + 200);
    let zone = go.zoning.expect("the dungeon door's Go starts the fight");
    assert_eq!(zone.zone_id, node.zone_id);
    let mut inside = character_at_for(CHARACTER, zone.zone_id, node.position);
    assert!(!raw_click(game, node.guid, &inside, now + 250).changed, "still loading");
    inside.position = zone.position;
    game.initialize_world(&inside, now + 300).unwrap();
    inside
}

#[test]
fn dungeon_materials_follow_the_active_job_and_cannot_be_replayed() {
    use npc_quest_chain::{Fixture, copy_tree, seed_active_profile};
    use osfr_tools::encounter::director::entrances::Table;

    let fixture = Fixture::new().with_bulk_quests();
    copy_tree(&bundled().join("fights"), &fixture.path().join("fights"));
    for file in [
        osfr_tools::mining::CONTENT_FILE, osfr_tools::harvesting::CONTENT_FILE, "activity_catalogue.json",
        "opening-abilities.json", "job_abilities.json", "enemies.json", "instance_pacing.json",
        "behaviours.json", "attacks.json", "entrances.json", "power_ups.json", "status_effects.json",
    ] {
        fixture.copy_content(file);
    }
    for file in ["item-table.json", "job_xp_curve.json"] {
        fs::copy(bundled().with_file_name("release").join(file), fixture.path().join(file)).unwrap();
    }
    let doors = Table::load(&bundled()).unwrap().unwrap();
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    let base = Gameplay::load(fixture.path(), None).unwrap().state();
    let nodes = shipped_nodes();
    // SplitMix64 seed 1 selects the third direct essence. Retail: Sword Essence of Earth
    // at gRREic6P_0k 192 and Axe Essence of Earth at xvWj10Yav6o 224.
    // Floren Forest: seed 0 gives Warrior Story pg. 2 (VbNvSzewTdI 238).
    // Seed 5 rolls the unlinked Archer bow strings: entry only, no invented item.
    for (fight, site, job, model, name, item, entry, seed) in [
        (14012, 1401201, 2, 710, 76703, 23574, 1449, 3), // ipMnRrc3xbI 396
        (14012, 1401202, 35, 696, 76715, 23736, 1611, 1),
        (14016, 1401601, 2, 710, 76703, 23574, 1449, 3), // l9KGu6gpmC4 50s; roll not shown
        (14037, 1403701, 32, 716, 76711, 23708, 1583, 0),
        (14037, 1403701, 35, 696, 76715, 0, 1615, 5),
        (14039, 1403901, 35, 696, 76715, 23745, 1620, 4), // kzQwygvZGos 152–156
        (14034, 1403401, 2, 711, 76703, 23590, 1465, 1),
        (14034, 1403402, 11, 707, 76705, 23614, 1489, 1),
        (14034, 1403403, 35, 697, 76715, 23749, 1624, 1),
        (14057, 1405701, 32, 717, 76711, 23726, 1601, 1),
        (14057, 1405701, 12, 719, 76725, 23870, 1745, 1),
        (14057, 1405701, 43, 705, 76721, 23822, 1697, 1),
    ] {
        let node = nodes.actors().find(|n| n.guid == collection_node_guid(site)).unwrap();
        let door = doors.entrances.iter().find(|d| d.fight == Some(fight)).unwrap();
        let mut state = base.clone();
        seed_active_profile(&mut state, job, &[]);
        quest_loadout::equip_weapon(&mut state, job);
        state.profiles.as_mut().unwrap().experience.insert(job, curves[&job].xp_for(20));
        if site == 1403401 {
            let mut extras = state.progression_extras.take().unwrap_or_default();
            extras.collections = serde_json::from_value(json!({
                "collected": [1462, 1463, 1464], "completed": []
            })).unwrap();
            state.progression_extras = Some(extras);
        }
        let mut game = Gameplay::load(fixture.path(), Some(state)).unwrap();
        let fake = npc_quest_chain::character_at_for(npc_quest_chain::CHARACTER, node.zone_id, node.position);
        assert!(game.npc_model(node.guid).is_none());
        assert!(!raw_click(&mut game, node.guid, &fake, 10).changed, "no live fight");
        let mut who = enter_material_room(&mut game, door, node, 100);
        assert_eq!(game.active_profile(), Some(job));
        assert!(!raw_click(&mut game, node.guid, &who, 500).changed, "too far at entry");
        who.position = node.position;
        let packets = game.update_npc_visibility(&who).unwrap();
        let spawn = parsed(&packets, node.guid);
        assert_eq!((spawn.model_id, spawn.name_string_id), (model, name));
        let (subtitle, sparkle) = if matches!(fight, 14012 | 14016 | 14037 | 14039) { (-1, 5742) } else { (RARE_SUBTITLE, 5740) };
        assert_eq!((spawn.hide_nameplate, spawn.sub_text_name_string_id), (0, subtitle));
        assert!(spawn.is_interactable != 0);
        assert_eq!(spawn.composite_effect_id, sparkle);
        assert_eq!(packets.iter().filter_map(|p| parse_add_npc(p).ok())
            .filter(|s| s.position == spawn.position && s.sub_text_name_string_id == subtitle)
            .count(), 1, "stacked job variants");
        let wrong = collection_node_guid(if fight == 14034 { 1405701 } else { 1403401 });
        assert!(game.npc_model(wrong).is_none());
        assert!(!raw_click(&mut game, wrong, &who, 550).changed);

        game.seed_collection_rolls(seed);
        if entry == 1615 {
            use osfr_tools::{game_rules::{GameRuleSet, MembershipState, RulePolicy}, quest_engine::QuestStatus};
            let hunt = |counts: &[u32], full: bool| {
                let mut active = fixture.game(Some(base.clone())).state();
                npc_quest_chain::seed_quest(&mut active, 3010032, QuestStatus::Active, counts);
                seed_active_profile(&mut active, job, &[]);
                quest_loadout::equip_weapon(&mut active, job);
                active.profiles.as_mut().unwrap().experience.insert(job, curves[&job].xp_for(20));
                let mut hold = |item: i32| {
                    let mut held = active.inventory.items[0].clone();
                    held.id = active.inventory.items.iter().map(|item| item.id).max().unwrap() + 1;
                    (held.definition_id, held.tint) = (item, 0);
                    active.inventory.next_instance_id = Some(i64::from(held.id) + 1);
                    active.inventory.items.push(held);
                };
                if counts[1] == 1 {
                    hold(45094); // Bullseye's string, already bought
                }
                if full {
                    // The door wants room for every prize, so the full bag holds one of each.
                    let table = json::read(&bundled().join(format!("fights/{fight}.json")));
                    for prize in table["rewards"]["wheel"].as_array().unwrap() {
                        if prize["job"].as_i64().is_none_or(|of| of == i64::from(job)) {
                            hold(prize["item_id"].as_i64().unwrap() as i32);
                        }
                    }
                    fill_inventory(&mut active);
                }
                let rules = GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default());
                let mut hunter = fixture.game(Some(active));
                hunter.set_game_rules(rules);
                enter_material_room(&mut hunter, door, node, 100);
                view(&mut hunter, &who);
                hunter.seed_collection_rolls(seed);
                hunter
            };
            // Only Archers draw this entry at all.
            let shipped = json::read(&bundled().join("collection_nodes.json"));
            for (profile, row) in shipped["node_types"].as_array().unwrap().iter()
                .filter_map(|kind| kind["job_materials"].as_object()).flatten()
            {
                assert!(profile == "35" || row["drop_table"].as_array().unwrap().iter()
                    .all(|drop| drop["collection_entry_id"] != 1615), "job {profile}");
            }
            // Before the clusters are done, and with the string in hand, it is only the entry.
            for counts in [[5, 0, 0], [6, 1, 0]] {
                let mut early = hunt(&counts, false);
                let before = early.state();
                let reply = raw_click(&mut early, node.guid, &who, 600);
                assert_eq!(entry_packet(&reply), Some(&add_entry(1615)), "{counts:?}");
                assert_eq!(state_delta(&before, &early.state()), [], "{counts:?}");
            }
            // A full bag keeps the spot and everything else for a later click.
            let mut laden = hunt(&[6, 0, 0], true);
            let before = snapshot(&laden);
            let reply = raw_click(&mut laden, node.guid, &who, 600);
            assert!(said(&reply.replies, "Your bag is full"));
            assert!(!reply.changed && !removed(&reply.replies, node.guid));
            assert_eq!(snapshot(&laden), before);
            assert!(laden.npc_model(node.guid).is_some());

            let mut hunter = hunt(&[6, 0, 0], false);
            let before = hunter.state();
            let reply = raw_click(&mut hunter, node.guid, &who, 600);
            assert!(reply.changed && removed(&reply.replies, node.guid));
            assert_eq!(entry_packet(&reply), Some(&add_entry(1615)));
            assert_eq!(state_delta(&before, &hunter.state()), [(45094, 1)]);
            // "You receive 1 Bow String": the reward line, not the chest's panel (kind 16).
            let line = reply.replies.iter().find(|packet| packet.starts_with(&[50, 0, 1, 1])).unwrap();
            assert_eq!(line[16..20], [0; 4]);
            assert_eq!(hunter.inventory_state().coins, before.inventory.coins);
            assert_eq!(npc_quest_chain::counts(&hunter, 3010032), [6, 1, 0]);
            let paid = hunter.state();
            assert!(!raw_click(&mut hunter, node.guid, &who, 610).changed, "one string per spot");
            assert_eq!(hunter.state().inventory, paid.inventory);
        }
        let before = game.state();
        let reply = raw_click(&mut game, node.guid, &who, 600);
        assert!(reply.changed && removed(&reply.replies, node.guid));
        assert_eq!(entry_packet(&reply), Some(&add_entry(entry)));
        assert!(collected(&game, entry));
        let mut expected = if item == 0 { Vec::new() } else { vec![(item, 1)] };
        if site == 1403401 {
            expected.push((55815, 1)); // completing Ninja Magical Sword Essences
        }
        let paid = game.state();
        assert_eq!(state_delta(&before, &paid), expected);
        assert_eq!(paid.inventory.coins, before.inventory.coins, "not a treasure chest");
        assert!(!raw_click(&mut game, node.guid, &who, 610).changed);
        assert_eq!(game.state().inventory, paid.inventory);

        if site == 1403401 {
            // A zone reload keeps the run. A full reconnect abandons it at the door.
            game.initialize_world(&who, 700).unwrap();
            view(&mut game, &who);
            assert!(game.npc_model(node.guid).is_none());
            assert!(game.npc_model(collection_node_guid(1403402)).is_some());
            assert!(!raw_click(&mut game, node.guid, &who, 800).changed);
            let saved = serde_json::to_vec(&paid).unwrap();
            let mut reopened = Gameplay::load(fixture.path(), Some(serde_json::from_slice(&saved).unwrap())).unwrap();
            assert_eq!(reopened.abandon_battle_for_reconnect().unwrap().position, door.at);
            assert!(collected(&reopened, entry));
            assert!(!raw_click(&mut reopened, node.guid, &who, 850).changed);

            let instance = paid.encounter.unwrap().active.unwrap().instance_id;
            let mut leave = vec![41, 0, 109, 0, 0, 0, 0, 0];
            leave.extend(instance.to_le_bytes());
            assert!(game.handle_in_world(&leave, &who, 900).unwrap().zoning.is_some());
            assert!(game.npc_model(collection_node_guid(1403402)).is_none());
            enter_material_room(&mut game, door, node, 1_000);
            assert_eq!(game.npc_model(node.guid), Some(model as u32));
            view(&mut game, &who);
            game.seed_collection_rolls(1);
            let repeat = raw_click(&mut game, node.guid, &who, 1_400);
            assert!(repeat.changed && entry_packet(&repeat).is_none());
            assert_eq!(state_delta(&before, &game.state()), [(item, 2), (55815, 1)]);
        }
    }
}

#[test]
fn a_jobless_player_gets_the_pinned_item_and_its_entry_through_the_real_click() {
    let fixture = PickupFixture::new("collect-node");
    define_water_drops(&fixture);
    let state = fixture.jobless();
    let profiles = state.profiles.as_ref().expect("the opening profiles");
    assert!(
        !profiles.unlocked.contains(&MINER_PROFILE_ID)
            && !profiles.unlocked.contains(&CHEF_PROFILE_ID),
        "the canary needs neither gather job unlocked"
    );
    let mut game = fixture.load(Some(state));
    let node = node(WATER_NODE);
    let who = at(node.position);
    let before = game.state();
    assert_eq!(
        seeded_item(ROLL_SEED, WATER_NODE),
        WATER_ITEM,
        "the pinned seed's first draw moved"
    );
    game.seed_collection_rolls(ROLL_SEED);
    let out = click(&mut game, node.guid, &who, 1_000);

    assert!(out.changed, "the pickup is a saved change");
    // Exactly one item, the one the seeded stream pinned.
    assert_eq!(
        state_delta(&before, &game.state()),
        vec![(WATER_ITEM, 1)],
        "exactly one item definition changed"
    );
    assert!(
        pool_drops(WATER_NODE).contains(&(WATER_ITEM as u32)),
        "item {WATER_ITEM} is not in the pool table"
    );
    // The item grant precedes the entry tick (38/10).
    let item_at = item_packet(&out).expect("the item grant packet");
    let entry_at = entry_packet_index(&out).expect("the 38/10 entry packet");
    assert!(
        item_at < entry_at,
        "the 38/10 did not follow the item grant"
    );
    // 38/10 carries the catalogue row for the item's entry, exactly once.
    let entry = catalogue()
        .entry_for_item(WATER_ITEM)
        .expect("every shipped drop item maps to one entry");
    assert!(collected(&game, entry));
    let mut add_entry_out = out
        .replies
        .iter()
        .filter(|packet| packet.starts_with(&[38, 0, 10, 0]));
    assert_eq!(add_entry_out.next(), Some(&add_entry(entry)));
    assert!(add_entry_out.next().is_none(), "two 38/10 packets");
    assert!(!said(&out.replies, "You need to be a"), "a job gate ran");
    assert!(
        !said(&out.replies, "You don't need that"),
        "the pickup fell through"
    );
    // The node hides for this player in the same click.
    assert!(removed(&out.replies, node.guid), "the node was not hidden");
}

#[test]
fn a_second_node_with_the_same_item_grants_it_and_records_nothing() {
    let fixture = PickupFixture::new("collect-node-repeat");
    define_water_drops(&fixture);
    let mut game = fixture.load(Some(fixture.jobless()));
    let first = node(SAME_ITEM_A);
    let second = node(SAME_ITEM_B);
    // The two pools hold the same 18-item table, so the same seed draws the same item on both.
    let first_item = seeded_item(ROLL_SEED, SAME_ITEM_A);
    assert_eq!(first_item, seeded_item(ROLL_SEED, SAME_ITEM_B));

    let before = game.state();
    game.seed_collection_rolls(ROLL_SEED);
    let first_out = click(&mut game, first.guid, &at(first.position), 1_000);
    assert!(
        entry_packet(&first_out).is_some(),
        "the first find records its entry"
    );
    let entry = catalogue().entry_for_item(first_item).expect("entry");
    assert!(collected(&game, entry));

    let after_first = game.state();
    game.seed_collection_rolls(ROLL_SEED);
    let second_out = click(&mut game, second.guid, &at(second.position), 2_000);
    assert_eq!(
        state_delta(&after_first, &game.state()),
        vec![(first_item, 1)]
    );
    assert!(
        entry_packet(&second_out).is_none(),
        "a known entry was recorded twice"
    );
    assert!(collected(&game, entry));
    let ledger = game.state().progression_extras.unwrap().collections;
    assert_eq!(ledger.collected_count(), 1, "one entry was recorded");
    assert_eq!(state_delta(&before, &game.state()), vec![(first_item, 2)]);
}

#[test]
fn the_node_hides_now_and_returns_after_its_pool_respawn() {
    let fixture = PickupFixture::new("collect-node-respawn");
    define_water_drops(&fixture);
    let mut game = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    game.seed_collection_rolls(ROLL_SEED);
    let out = click(&mut game, node.guid, &who, 1_000);
    assert!(removed(&out.replies, node.guid), "the click hides the node");
    // Water pools respawn in 60 s.
    assert!(!added(
        &game.tick(&who, 1_000 + 59_999).unwrap().replies,
        node.guid
    ));
    let back = game.tick(&who, 1_000 + 60_000).unwrap();
    assert!(
        added(&back.replies, node.guid),
        "the node did not grow back"
    );

    // The returned node rolls afresh: the next seeded draw is granted.
    game.seed_collection_rolls(ROLL_SEED + 1);
    let expected = seeded_item(ROLL_SEED + 1, WATER_NODE);
    let before = game.state();
    click(&mut game, node.guid, &who, 1_000 + 60_100);
    assert_eq!(state_delta(&before, &game.state()), vec![(expected, 1)]);
}

#[test]
fn every_click_draws_afresh_from_the_pools_table() {
    let mut nodes = shipped_nodes();
    let spawn = busiest_pool_spawn();
    let guid = collection_node_guid(spawn);
    let table = pool_drops(spawn);
    nodes.seed_rolls(9);
    assert!(!nodes.sync(0, false).is_empty());
    let mut now = 1_000;
    let mut items = BTreeSet::new();
    for _ in 0..200 {
        let item = nodes.collect_item(guid).expect("a roll");
        assert!(table.contains(&item), "a roll {item} left the pool's table");
        assert!(
            nodes.consume(guid, now).is_some(),
            "the click did not hide the node"
        );
        now += 61_000;
        nodes.sync(now, false);
        items.insert(item);
    }
    assert!(
        items.len() > 40,
        "200 draws on one node of a {}-drop pool reached only {} items",
        table.len(),
        items.len()
    );
}

/// A scratch directory holding just the node files a test writes.
struct Scratch(PathBuf);

impl Scratch {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "osfr-{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, file: &str, value: Value) {
        fs::write(self.path().join(file), serde_json::to_vec(&value).unwrap()).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One synthetic node file: `type_key`'s type, one pool and one spawn at `position`.
fn node_file(
    type_key: &str,
    name: &str,
    model_id: u32,
    effect: u32,
    extra: &[u32],
    drops: &[(u32, u32)],
    spawn_id: u32,
) -> Value {
    json!({
        "schema_version": 1,
        "node_types": [{
            "key": type_key,
            "name": name,
            "model_id": model_id,
            "scale": 1.0,
            "composite_effect_id": effect,
            "extra_composite_effect_ids": extra,
            "interact_range": 12,
            "cursor_id": 0,
            "placement_y_offset": 0.0,
            "drop_table": [],
        }],
        "pools": [{
            "key": "pool",
            "zone_definition_id": 1,
            "node_type": type_key,
            "max_active_nodes": 1,
            "respawn_seconds": 60,
            "drop_table": drops
                .iter()
                .map(|(item, weight)| json!({"item_definition_id": item, "weight": weight}))
                .collect::<Vec<_>>(),
        }],
        "spawns": [{
            "id": spawn_id,
            "pool_key": "pool",
            "zone_definition_id": 1,
            "position": [0.0, 0.0, 0.0],
            "heading": 0.0,
        }],
    })
}

#[test]
fn closing_and_reopening_an_event_cannot_refresh_a_spent_node() {
    let scratch = Scratch::new("collect-calendar");
    let mut file = node_file("water", "Water", 271, 15381, &[5742], &[(11, 1)], 900);
    file["spawns"][0]["live_event"] = json!("summer");
    scratch.write("collection_nodes.json", file);
    let mut nodes = GatheringNodes::load(scratch.path()).unwrap().unwrap();
    let guid = collection_node_guid(900);
    let summer = BTreeSet::from(["summer".to_owned()]);
    nodes.set_running_events(&summer);
    assert!(matches!(nodes.sync(0, false).as_slice(), [NodeChange::Show(_)]));

    nodes.set_running_events(&BTreeSet::new());
    // Even before the visibility diff, the old actor cannot be claimed.
    assert_eq!(
        nodes.admit_collect(guid, 0, [0.0; 3], false),
        Err(osfr_tools::harvest_nodes::Denied::Gone)
    );
    assert!(nodes.consume(guid, 500).is_none());
    assert!(matches!(nodes.sync(500, false).as_slice(), [NodeChange::Hide { .. }]));

    nodes.set_running_events(&summer);
    nodes.sync(1_000, false);
    assert!(nodes.consume(guid, 1_000).is_some());
    nodes.set_running_events(&BTreeSet::new());
    assert!(nodes.sync(2_000, false).is_empty());
    nodes.set_running_events(&summer);
    assert!(nodes.sync(60_999, false).is_empty());
    assert!(matches!(
        nodes.sync(61_000, false).as_slice(),
        [NodeChange::Show(actor)] if actor.guid == guid && actor.companion_guid().is_some()
    ));
}

#[test]
fn the_collection_roll_follows_the_pools_weights() {
    let scratch = Scratch::new("collect-weights");
    scratch.write(
        "collection_nodes.json",
        node_file(
            "synthetic",
            "Synthetic node",
            1,
            5742,
            &[],
            &[(11, 1), (12, 2), (13, 7)],
            900,
        ),
    );
    let mut nodes = GatheringNodes::load(scratch.path())
        .unwrap()
        .expect("the synthetic collection node loads");
    let guid = collection_node_guid(900);
    let mut counts = BTreeMap::new();
    for seed in 0..20_000u64 {
        nodes.seed_rolls(seed);
        let item = nodes.collect_item(guid).expect("a roll");
        *counts.entry(item).or_insert(0u32) += 1;
    }
    for (item, weight) in [(11u32, 1u32), (12, 2), (13, 7)] {
        let share = f64::from(counts[&item]) / 20_000.0;
        let expected = f64::from(weight) / 10.0;
        assert!(
            (share - expected).abs() < 0.02,
            "item {item}: {share} vs {expected}"
        );
    }
}

/// A spawn of the pool with the most drops (the junk pools, 246+ items on a few nodes).
fn busiest_pool_spawn() -> u32 {
    let content = json::read(&bundled().join("collection_nodes.json"));
    let pool = content["pools"]
        .as_array()
        .unwrap()
        .iter()
        .max_by_key(|pool| pool["drop_table"].as_array().unwrap().len())
        .expect("a pool");
    content["spawns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spawn| spawn["pool_key"] == pool["key"])
        .expect("a spawn of the pool")["id"]
        .as_u64()
        .unwrap() as u32
}

#[test]
fn refusals_change_nothing() {
    let node = node(WATER_NODE);

    // A full bag refuses with the gathering text and keeps the item and the ledger.
    let fixture = PickupFixture::new("collect-refuse-bag");
    define_water_drops(&fixture);
    let mut state = fixture.jobless();
    fill_inventory(&mut state);
    let mut game = fixture.load(Some(state));
    let who = at(node.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    game.seed_collection_rolls(ROLL_SEED);
    let out = raw_click(&mut game, node.guid, &who, 1_000);
    assert!(said(
        &out.replies,
        "Your bag is full. Make room before gathering."
    ));
    assert!(!out.changed);
    assert_eq!(snapshot(&game), before);
    assert!(
        !removed(&out.replies, node.guid),
        "a refused click hid the node"
    );
    assert!(!collected(
        &game,
        catalogue().entry_for_item(WATER_ITEM).unwrap()
    ));

    // Out of range and off the open world refuse with the shared texts.
    let mut game = fixture.load(Some(fixture.jobless()));
    for who in [
        at([node.position[0] + 40.0, node.position[1], node.position[2]]),
        CharacterState {
            zone_id: 5,
            ..at(node.position)
        },
    ] {
        view(&mut game, &who);
        let before = snapshot(&game);
        game.seed_collection_rolls(ROLL_SEED);
        let out = raw_click(&mut game, node.guid, &who, 1_000);
        assert!(said(&out.replies, "Move closer to use that."));
        assert!(!out.changed);
        assert_eq!(snapshot(&game), before);
        assert!(!removed(&out.replies, node.guid));
    }
    // One player's busy run refuses another activity, unchanged.
    let mut state = fixture.jobless();
    let profiles = state.profiles.as_mut().unwrap();
    profiles.unlocked.insert(MINER_PROFILE_ID);
    profiles.active = MINER_PROFILE_ID;
    let mut game = fixture.load(Some(state));
    let vein = shipped_nodes()
        .actors()
        .find(|actor| actor.name == "Copper Vein")
        .expect("a copper vein")
        .clone();
    assert!(
        click(&mut game, vein.guid, &at(vein.position), 1_000).changed,
        "the mining run did not start"
    );
    let who = at(node.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    game.seed_collection_rolls(ROLL_SEED);
    let out = raw_click(&mut game, node.guid, &who, 1_100);
    assert!(said(&out.replies, "Finish what you are doing first."));
    assert!(!out.changed);
    assert_eq!(snapshot(&game), before);

    // A second click on the hidden node gets the existing Gone text and no grant.
    let mut game = fixture.load(Some(fixture.jobless()));
    let who = at(node.position);
    game.seed_collection_rolls(ROLL_SEED);
    assert!(click(&mut game, node.guid, &who, 1_000).changed);
    let before = snapshot(&game);
    let out = raw_click(&mut game, node.guid, &who, 2_000);
    assert!(said(&out.replies, "That has already been gathered."));
    assert!(!out.changed);
    assert_eq!(snapshot(&game), before);
}

/// The fixture folder is the session's NPC content root, so the click sees only the node file
/// copied here and the collection files this test supplies.
fn npc_package_with_node_file(prefix: &str, catalogue: bool) -> PickupFixture {
    let fixture = PickupFixture::npc_package(prefix);
    fs::copy(
        bundled().join("collection_nodes.json"),
        fixture.dir().join("collection_nodes.json"),
    )
    .unwrap();
    if catalogue {
        for file in ["collection_catalogue.json", "collection_coins.json"] {
            fs::copy(bundled().join(file), fixture.dir().join(file)).unwrap();
        }
    }
    fixture
}

#[test]
fn a_full_bag_refusal_preserves_the_roll_for_a_stack_that_fits() {
    let fixture = npc_package_with_node_file("collect-refused-roll", true);
    define_water_drops(&fixture);
    // The first pool needs a new slot. The normal water table's first draw
    // fits the one partial stack; do not reseed between the two requests.
    let path = fixture.dir().join("collection_nodes.json");
    let mut content = json::read(&path);
    let blocked = node(SAME_ITEM_B);
    let spawn = content["spawns"].as_array().unwrap().iter()
        .find(|spawn| spawn["id"] == SAME_ITEM_B).unwrap();
    let key = spawn["pool_key"].clone();
    let pool = content["pools"].as_array_mut().unwrap().iter_mut()
        .find(|pool| pool["key"] == key).unwrap();
    pool["drop_table"] = json!([{"item_definition_id": 3943, "weight": 1}]);
    fs::write(&path, serde_json::to_vec(&content).unwrap()).unwrap();

    let mut state = fixture.jobless();
    fill_inventory(&mut state);
    state.inventory.items.last_mut().unwrap().definition_id = WATER_ITEM;
    let mut game = fixture.load(Some(state));
    game.seed_collection_rolls(ROLL_SEED);
    let who = at(blocked.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    let refused = raw_click(&mut game, blocked.guid, &who, 1_000);
    assert!(said(&refused.replies, "Your bag is full"));
    assert_eq!(snapshot(&game), before);
    let water = node(WATER_NODE);
    let accepted = click(&mut game, water.guid, &at(water.position), 1_001);
    assert!(removed(&accepted.replies, water.guid));
    assert_eq!(state_delta(&before.0, &game.state()), vec![(WATER_ITEM, 1)]);
    let retry = click(&mut game, blocked.guid, &who, 1_002);
    assert!(said(&retry.replies, "Your bag is full"), "the refusal spent the site");
}

#[test]
fn a_missing_collection_catalogue_refuses_before_any_grant() {
    let fixture = npc_package_with_node_file("collect-no-catalogue", false);
    let mut game = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    let out = raw_click(&mut game, node.guid, &who, 1_000);
    assert!(said(&out.replies, "You cannot gather that right now."));
    assert!(!out.changed);
    assert_eq!(snapshot(&game), before);
    assert!(!removed(&out.replies, node.guid), "the node was hidden");
    assert!(state_delta(&before.0, &game.state()).is_empty());
}

/// Fix the open-world roll without adding a second payout to dungeon crates.
fn retune_drops(fixture: &PickupFixture, item: u32) {
    let path = fixture.dir().join("collection_nodes.json");
    let mut content = json::read(&path);
    for pool in content["pools"].as_array_mut().unwrap() {
        if pool["zone_definition_id"] == 1 {
            pool["drop_table"] = json!([{"item_definition_id": item, "weight": 1}]);
        }
    }
    fs::write(&path, serde_json::to_vec(&content).unwrap()).unwrap();
}

#[test]
fn a_drop_without_a_catalogue_entry_refuses_before_any_grant() {
    let fixture = npc_package_with_node_file("collect-no-entry", true);
    // Defined by the fixture's item catalogue but linked to no collection entry.
    item_catalogue::write(fixture.dir(), &[item_catalogue::sized_row(9_999_999, 64)]);
    retune_drops(&fixture, 9_999_999);
    let mut game = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    let out = raw_click(&mut game, node.guid, &who, 1_000);
    assert!(
        catalogue().entry_for_item(9_999_999).is_none(),
        "the fixture item must not have an entry"
    );
    assert!(said(&out.replies, "You cannot gather that right now."));
    assert!(!out.changed);
    assert_eq!(snapshot(&game), before);
    assert!(!removed(&out.replies, node.guid), "the node was hidden");
    assert!(state_delta(&before.0, &game.state()).is_empty());
}

#[test]
fn an_explicit_drop_cannot_redirect_a_valid_item_to_a_different_entry() {
    let fixture = npc_package_with_node_file("collect-wrong-entry", true);
    define_water_drops(&fixture);
    let path = fixture.dir().join("collection_nodes.json");
    let mut content = json::read(&path);
    let other = catalogue().entry_for_item(23_427).unwrap();
    // A dungeon's job materials have no drop table of their own.
    for pool in content["pools"].as_array_mut().unwrap().iter_mut()
        .filter(|pool| pool["drop_table"].as_array().is_some_and(|table| !table.is_empty()))
    {
        pool["drop_table"] = json!([{
            "item_definition_id": WATER_ITEM, "collection_entry_id": other, "weight": 1
        }]);
    }
    fs::write(&path, serde_json::to_vec(&content).unwrap()).unwrap();
    let mut game = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    let out = raw_click(&mut game, node.guid, &who, 1_000);
    assert!(said(&out.replies, "You cannot gather that right now."));
    assert!(!out.changed && !removed(&out.replies, node.guid));
    assert_eq!(snapshot(&game), before);
}

#[test]
fn an_undefined_drop_refuses_before_any_grant() {
    let fixture = npc_package_with_node_file("collect-undefined", true);
    retune_drops(&fixture, 9_999_998);
    let mut game = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    view(&mut game, &who);
    let before = snapshot(&game);
    let out = raw_click(&mut game, node.guid, &who, 1_000);
    assert!(said(&out.replies, "You cannot gather that right now."));
    assert!(!out.changed);
    assert_eq!(snapshot(&game), before);
    assert!(!removed(&out.replies, node.guid), "the node was hidden");
    assert!(state_delta(&before.0, &game.state()).is_empty());
}

#[test]
fn jobless_ring_and_blackspore_fossil_clicks_are_personal_and_not_harvest_games() {
    let fixture = PickupFixture::new("rings-fossils");
    let nodes = shipped_nodes();
    let content = json::read(&bundled().join("collection_nodes.json"));
    let pools = content["pools"].as_array().unwrap();
    let family = |key: &str| key.starts_with("briarwood-mushrooms") || key.starts_with("blackspore-fossils");
    let mut drops = BTreeSet::new();
    let mut respawn = BTreeMap::new();
    for pool in pools.iter().filter(|pool| family(pool["key"].as_str().unwrap())) {
        for row in pool["drop_table"].as_array().unwrap() {
            drops.insert(row["item_definition_id"].as_u64().unwrap() as u32);
        }
        for site in content["spawns"].as_array().unwrap().iter()
            .filter(|site| site["pool_key"] == pool["key"])
        {
            let guid = collection_node_guid(site["id"].as_u64().unwrap() as u32);
            respawn.insert(guid, pool["respawn_seconds"].as_u64().unwrap() * 1_000);
        }
    }
    let rows: Vec<_> = drops.into_iter().map(|item| item_catalogue::sized_row(item, 64)).collect();
    item_catalogue::write(fixture.dir(), &rows);
    let mut fresh = fixture.load(Some(fixture.jobless()));
    let mut seen = BTreeSet::new();
    for node in nodes.actors().filter(|node| respawn.contains_key(&node.guid)) {
        let mut game = fresh.clone();
        let who = at(node.position);
        let visible = game.update_npc_visibility(&who).unwrap();
        let spawn = parsed(&visible, node.guid);
        assert!(spawn.composite_effect_id > 0);
        assert!(node.presentation.notifications.is_empty(), "not a Chef activity");
        let clicked = raw_click(&mut game, node.guid, &who, 1_000);
        assert!(removed(&clicked.replies, node.guid), "{}", node.name);
        assert!(entry_packet(&clicked).is_some(), "{}", node.name);
        assert!(fresh.npc_model(node.guid).is_some(), "independent viewer");
        assert!(!raw_click(&mut game, node.guid, &who, 1_001).changed);
        let due = 1_000 + respawn[&node.guid];
        assert!(!added(&game.tick(&who, due - 1).unwrap().replies, node.guid));
        assert!(added(&game.tick(&who, due).unwrap().replies, node.guid));
        seen.insert(node.name.as_str());
    }
    for name in ["Mushroom Ring", "Rare Mushroom Ring", "Pile of Fossils", "Rare Pile of Fossils"] {
        assert!(seen.contains(name), "no live {name}");
    }
    // A quest has its own Mushrooms to pick up; those are not Chef sites.
    for chef in nodes.actors().filter(|node| {
        matches!(node.name.as_str(), "Mushrooms" | "Rare Mushrooms") && nodes.pickup_kind(node.guid).is_none()
    }) {
        assert!(chef.presentation.notifications.iter().any(|marker| marker.image_id == 160));
        assert!(!nodes.actors().any(|node| nodes.is_collect(node.guid) && node.position == chef.position));
        let refused = click(&mut fresh, chef.guid, &at(chef.position), 1_000);
        assert!(said(&refused.replies, "Chef"));
        assert!(!removed(&refused.replies, chef.guid));
    }
}

#[test]
fn the_actor_packets_carry_the_types_sparkle_and_the_water_companion() {
    let fixture = PickupFixture::new("collect-actor-packets");
    let mut game = fixture.load(None);
    let nodes = shipped_nodes();
    let find = |name: &str| {
        nodes
            .actors()
            .find(|actor| nodes.is_collect(actor.guid) && actor.name == name)
            .unwrap_or_else(|| panic!("a {name} collect node"))
            .clone()
    };

    // Flowers: the common pixie dust on a normal interactable actor.
    let flowers = find("Pile of Flowers");
    let packets = game.update_npc_visibility(&at(flowers.position)).unwrap();
    let spawn = parsed(&packets, flowers.guid);
    assert_eq!(spawn.model_id, 248);
    assert_eq!(spawn.composite_effect_id, 5742, "PFX_pixie_dust_small");
    assert_eq!(spawn.interact_range, 12);
    assert_eq!(spawn.sub_text_name_string_id, -1);
    assert_eq!(spawn.is_interactable, 1);
    assert!(companion(&packets, &flowers).is_none());

    // Rare flowers: the big effect and the Rare Collection subtitle.
    let rare = find("Rare Pile of Flowers");
    let packets = game.update_npc_visibility(&at(rare.position)).unwrap();
    let spawn = parsed(&packets, rare.guid);
    assert_eq!(spawn.model_id, 670);
    assert_eq!(spawn.composite_effect_id, 5740);
    assert_eq!(spawn.sub_text_name_string_id, RARE_SUBTITLE);

    // Sparkling water: the water effect on the node, pixie dust on an invisible
    // non-interactable companion (tag 4) at the same spot.
    let water = find("Sparkling Water");
    let packets = game.update_npc_visibility(&at(water.position)).unwrap();
    let spawn = parsed(&packets, water.guid);
    assert_eq!(spawn.model_id, 271);
    assert_eq!(spawn.composite_effect_id, 15381, "water bubbles");
    let companion = companion(&packets, &water).expect("the water companion");
    assert_eq!(companion.model_id, 271, "invisible cube");
    assert_eq!(companion.composite_effect_id, 5742);
    assert_eq!(companion.is_interactable, 0);
    assert_eq!(
        companion.position,
        [water.position[0], water.position[1], water.position[2], 1.0]
    );

    // Chef mushrooms now show Harvesting, not the job-free Mushroom Ring label.
    // The captured integer field and the subtitle do not determine prompt range.
    let mushroom = nodes
        .actors()
        .find(|actor| actor.name == "Mushrooms")
        .expect("a mushroom node")
        .clone();
    let packets = game.update_npc_visibility(&at(mushroom.position)).unwrap();
    let spawn = parsed(&packets, mushroom.guid);
    assert_eq!(spawn.composite_effect_id, 5742);
    assert_eq!(spawn.name_string_id, 31_023);
    assert_eq!(spawn.interact_range, 100);
    assert_eq!(spawn.sub_text_name_string_id, -1);
    let ore = nodes
        .actors()
        .find(|actor| actor.name == "Copper Vein")
        .expect("a copper vein")
        .clone();
    let packets = game.update_npc_visibility(&at(ore.position)).unwrap();
    let spawn = parsed(&packets, ore.guid);
    assert_eq!(spawn.composite_effect_id, 0);
    assert_eq!(spawn.interact_range, 100);
}

fn parsed(packets: &[Vec<u8>], guid: u64) -> osfr_tools::startup_world::NpcSpawn {
    packets
        .iter()
        .filter_map(|packet| parse_add_npc(packet).ok())
        .find(|spawn| spawn.actor_id == guid)
        .unwrap_or_else(|| panic!("no AddNpc for {guid:#x}"))
}

/// The tag-4 companion of a collection node, when it has one.
fn companion(packets: &[Vec<u8>], node: &NodeActor) -> Option<osfr_tools::startup_world::NpcSpawn> {
    let companion = node.companion_guid()?;
    packets
        .iter()
        .filter_map(|packet| parse_add_npc(packet).ok())
        .find(|spawn| spawn.actor_id == companion)
}

#[test]
fn hiding_a_non_collect_node_keeps_the_water_companion_visible() {
    // A quest node and a water collection node share spawn id 900, so their tag-4 companion
    // guid is the same; hiding the quest node must not remove the water companion.
    let scratch = Scratch::new("collect-companion");
    scratch.write(
        "quest_nodes.json",
        node_file("tin-ore", "Tin Ore", 611, 5386, &[], &[], 900),
    );
    scratch.write(
        "collection_nodes.json",
        node_file(
            "sparkling-water",
            "Sparkling Water",
            271,
            15381,
            &[5742],
            &[(11, 1)],
            900,
        ),
    );
    let mut nodes = GatheringNodes::load(scratch.path())
        .unwrap()
        .expect("both synthetic node files load");
    let quest = nodes
        .actors()
        .find(|actor| actor.name == "Tin Ore")
        .expect("the quest node")
        .guid;
    let water = nodes
        .actors()
        .find(|actor| actor.name == "Sparkling Water")
        .expect("the water node")
        .clone();
    let companion = water.companion_guid().expect("the water companion");

    let mut visibility = NpcVisibility::default();
    nodes.set_pickup_objectives(BTreeSet::from(["tin-ore".to_owned()]));
    apply_node_changes(&mut visibility, nodes.sync(0, false));
    let packets = visibility.update(0, [0.0, 0.0, 0.0]).unwrap();
    assert!(added(&packets, companion), "the companion was not drawn");

    let hide = nodes
        .consume(quest, 1_000)
        .expect("the quest node is shown");
    assert!(
        matches!(
            hide,
            NodeChange::Hide {
                companion: None,
                ..
            }
        ),
        "a quest node carried a companion"
    );
    apply_node_changes(&mut visibility, vec![hide]);
    let after = visibility.update(0, [0.0, 0.0, 0.0]).unwrap();
    assert!(removed(&after, quest), "the quest node did not hide");
    assert!(
        !removed(&after, companion),
        "hiding the quest node removed the water companion"
    );
    assert!(
        visibility.visible().contains(&companion),
        "the water companion is no longer tracked"
    );
}

/// The shared actor readers match the client field layouts (35/2 `0x00921a10`: guid at
/// `4..12`; 35/3 `0x008d69f0`: `u16` at `4..6`, guid at `6..14`). A loose any-window match
/// would also accept a guid in another field, which a future 35/3 variant could carry.
#[test]
fn the_shared_actor_readers_read_the_client_guid_fields() {
    let guid = 0x1122_3344_5566_7788_u64;

    let mut add = vec![35, 0, 2, 0];
    add.extend(guid.to_le_bytes());
    assert!(added(&[add], guid), "the 35/2 guid at 4..12 was not read");
    let mut shifted_add = vec![35, 0, 2, 0, 0, 0];
    shifted_add.extend(guid.to_le_bytes());
    assert!(
        !added(&[shifted_add], guid),
        "the 35/2 reader matched the guid outside 4..12"
    );

    let mut removal = vec![35, 0, 3, 0];
    removal.extend(1_u16.to_le_bytes());
    removal.extend(guid.to_le_bytes());
    assert!(
        removed(&[removal], guid),
        "the 35/3 guid at 6..14 was not read"
    );
    let mut shifted_removal = vec![35, 0, 3, 0];
    shifted_removal.extend(guid.to_le_bytes());
    shifted_removal.extend([0; 17]);
    assert!(
        !removed(&[shifted_removal], guid),
        "the 35/3 reader matched the guid outside 6..14"
    );
}

#[test]
fn relog_keeps_the_entry_and_shows_every_node_again() {
    let fixture = PickupFixture::new("collect-node-relog");
    define_water_drops(&fixture);
    let mut game = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    game.seed_collection_rolls(ROLL_SEED);
    assert!(click(&mut game, node.guid, &who, 1_000).changed);
    let entry = catalogue().entry_for_item(WATER_ITEM).unwrap();
    assert!(collected(&game, entry));

    let mut relog = fixture.load(Some(game.state()));
    assert!(collected(&relog, entry), "the saved ledger lost the entry");
    // Nodes are personal and never saved: every one is shown again.
    let packets = relog.update_npc_visibility(&who).unwrap();
    assert!(added(&packets, node.guid));
    relog.seed_collection_rolls(ROLL_SEED);
    assert!(click(&mut relog, node.guid, &who, 2_000).changed);
    assert!(collected(&relog, entry));
}

#[test]
fn a_pickup_is_personal_to_the_player() {
    let fixture = PickupFixture::new("collect-node-personal");
    define_water_drops(&fixture);
    let mut first = fixture.load(Some(fixture.jobless()));
    let mut second = fixture.load(Some(fixture.jobless()));
    let node = node(WATER_NODE);
    let who = at(node.position);
    first.seed_collection_rolls(ROLL_SEED);
    assert!(click(&mut first, node.guid, &who, 1_000).changed);
    second.seed_collection_rolls(ROLL_SEED);
    let out = click(&mut second, node.guid, &who, 1_000);
    assert!(out.changed, "the second player could not pick the node");
    assert!(entry_packet(&out).is_some(), "the second ledger was empty");
}

/// The gateway dispatch: 26/8 reaches the collect handler and the outcome is saved. The roll is
/// the server's own entropy stream here (no gateway seed hook), so the item is read back from
/// the save and checked against the pool/catalogue rather than pinned.
#[test]
fn the_gateway_click_route_grants_and_records() {
    let fixture = PickupFixture::new("collect-gateway");
    define_water_drops(&fixture);
    let reference = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../lab/references/rust-gateway-reference");
    let node = node(WATER_NODE);
    let mut character: CharacterState = Gateway::reference_state(&reference).unwrap();
    character.zone_id = 0;
    character.position = node.position;
    let mut gateway =
        gateway_vendor::connect_with(&reference, character, fixture.dir(), fixture.jobless());
    let before = gateway.snapshot().gameplay.expect("gameplay").inventory;
    let outcome = gateway
        .handle_at(
            &gateway_vendor::wrap(&gateway_vendor::interact(node.guid)),
            11_000,
        )
        .expect("the gateway handles the click");
    assert!(
        outcome.gameplay_changed,
        "the gateway did not persist the pickup"
    );
    let after = gateway.snapshot().gameplay.expect("gameplay");
    let gained = delta(&before.items, &after.inventory.items);
    assert_eq!(gained.len(), 1, "one definition changed: {gained:?}");
    let (item, count) = gained[0];
    assert_eq!(count, 1);
    assert!(
        pool_drops(WATER_NODE).contains(&(item as u32)),
        "item {item} is not in the click's pool table"
    );
    let entry = catalogue()
        .entry_for_item(item)
        .expect("shipped drop entry");
    assert!(
        after
            .progression_extras
            .is_some_and(|extras| extras.collections.is_collected(entry)),
        "the gateway route did not record the entry"
    );
    let replies = gateway_vendor::inner_packets(&outcome);
    assert!(
        replies.iter().any(|packet| packet == &add_entry(entry)),
        "the 38/10 did not reach the client"
    );
    assert!(
        removed(&replies, node.guid),
        "the node removal did not reach the client"
    );
}

/// T524 review: a mining node type that declares an extra effect is refused, because only the
/// collection kind draws a tag-4 companion.
#[test]
fn a_non_collect_extra_effect_is_refused_at_load() {
    let scratch = Scratch::new("collect-extra-effect");
    scratch.write(
        "mining_nodes.json",
        node_file("copper-vein", "Copper Vein", 259, 0, &[5742], &[], 1),
    );
    let error = GatheringNodes::load(scratch.path())
        .err()
        .expect("a mining type must not declare an extra effect")
        .to_string();
    assert!(error.contains("extra composite effect"), "{error}");
}
