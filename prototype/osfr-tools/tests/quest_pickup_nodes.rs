//! T503: quest-only pickup nodes with a counted `collect_node` goal, proved end to end
//! by A Booming Problem (`3000361`, Heddy Heathcliff, 5 tin ore).
//!
//! Every test drives the production router: a 26/8 click through `Gameplay::handle_in_world`,
//! the split quest loader through `Fixture::game_as`, the offer/accept/turn-in packets of
//! `tests/support/npc_quest_chain.rs` (49/1, 49/2, 26/3/26/6, 49/13, 49/14) and the 49/9
//! objective update. The node content is `data/content/quest_nodes.json`, copied into the
//! private fixture so `GatheringNodes::load` reads it the way a session does.
//!
//! Client wire, unchanged (the pickup adds no packet):
//! - 26/8 interact: constructor `0x008b6bc0` (two caller words = u64 target, one flag byte),
//!   sender `0x0092efe0`; decoded by `decode_npc_interact_26_8`.
//! - 49/9 objective update: reader `0x00c7af60` reads quest, objective and current counters,
//!   then the progress float, a notification byte and one unresolved dword; encoded by
//!   `QuestMessage::encode_exact`.
//! - 35/2 add and 35/3 remove: the existing node visibility path (`NpcVisibility::refresh`).

#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[path = "support/pickup_packets.rs"]
mod pickup_packets;

use npc_quest_chain::{
    CHARACTER, Fixture, accept, added, character_at_for, click_from, coins, collect, content_dir,
    content_position, counts, end_screen_reward, finish_quest, objective_update, offer,
    pending_turnin, pick, pickups, profile_xp, quest_abandon, quest_reply, quest_status,
    release_end_screen, removed, said, saved, seed_active_profile, seed_quest, send, shipped_nodes,
    talk, zone_player,
};
use osfr_tools::{
    gameplay::{Gameplay, Outcome},
    harvest_nodes::{GatheringNodes, NodeActor, NodeChange},
    mining::MINER_PROFILE_ID,
    quest_engine::{QuestEvent, QuestStatus},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const HEDDY: u64 = 9_500_000_588;
const QUEST: u32 = 3_000_361;
const ADVENTURER: i32 = 1;
/// A Booming Problem's fork reward (R): 40 coins and the T202 collect rung of 25 XP.
const COINS: u32 = 40;
const XP: u32 = 25;
const END_TEXT: u32 = 400_436;
const RESPAWN_MS: u64 = 30_000;
const OTHER: u64 = CHARACTER + 1;
static NEXT: AtomicU64 = AtomicU64::new(0);

fn fixture() -> Fixture {
    // The opening content is required by `Gameplay::load` whenever mining.json is
    // present (the busy case starts a real mining run), so this is `new`, not `minimal`.
    let fixture = Fixture::new();
    fixture.overlay_content(&content_dir());
    // This slice starts no Type8 harvesting, and the opening fixture's inventory has no
    // harvesting reward rows; drop the overlayed opt-in board instead of fabricating items.
    let harvesting = fixture.path().join("harvesting.json");
    if harvesting.is_file() {
        fs::remove_file(&harvesting).expect("drop the unused harvesting board");
    }
    fixture
}

fn node_named(name: &str) -> NodeActor {
    shipped_nodes()
        .actors()
        .find(|actor| actor.name == name)
        .unwrap_or_else(|| panic!("a {name} node is shipped"))
        .clone()
}

fn at(player: u64, npc: u64) -> osfr_tools::character_store::CharacterState {
    character_at_for(player, 0, content_position("seaside.json", npc))
}

/// QF: the wiki files A Booming Problem under Seaside Summer Splash (July 3-15), so its offer
/// waits for the event: the event clock is held inside it (2014-07-05 12:00 UTC).
const SUMMER_SPLASH_MS: u64 = 1_404_561_600_000;

fn open_summer_splash(game: &mut Gameplay, now: &mut u64) {
    *now += 1_100;
    game.set_event_clock(Some(SUMMER_SPLASH_MS + *now));
    tick(game, *now);
}

fn accept_booming(game: &mut Gameplay, player: u64, now: &mut u64) {
    open_summer_splash(game, now);
    let heddy = at(player, HEDDY);
    offer(game, &heddy, HEDDY, QUEST, *now);
    accept(game, &heddy, QUEST, *now + 2);
    *now += 20;
}

fn tick(game: &mut Gameplay, now: u64) -> Outcome {
    game.tick(&character_at_for(CHARACTER, 0, [0.0, 0.0, 0.0]), now)
        .unwrap_or_else(|error| panic!("tick at {now}: {error}"))
}

fn mining_active(game: &Gameplay) -> bool {
    serde_json::to_value(game.state()).unwrap()["mining"]["active"].is_object()
}

fn turn_in(game: &mut Gameplay, player: u64, now: u64) {
    let heddy = at(player, HEDDY);
    let talked = talk(game, &heddy, HEDDY, now);
    assert!(talked.changed, "the final Talk advances the talk step");
    assert_eq!(pending_turnin(game), Some(QUEST));
    let end = release_end_screen(game, &heddy, QUEST, HEDDY, END_TEXT, now + 2);
    assert_eq!(end_screen_reward(&end), (COINS, XP));
    finish_quest(game, &heddy, QUEST, ADVENTURER, COINS, XP, now + 4);
}

#[test]
fn a_booming_problem_end_to_end() {
    let fixture = fixture();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let (coins_before, xp_before) = (coins(&game), profile_xp(&game, ADVENTURER));
    let mut now = 1_000;
    accept_booming(&mut game, CHARACTER, &mut now);
    assert_eq!(counts(&game, QUEST), [0, 0]);

    collect(&mut game, CHARACTER, QUEST, 1, "tin-ore", 5, 2, &mut now);
    turn_in(&mut game, CHARACTER, now);

    assert_eq!(coins(&game), coins_before + COINS);
    assert_eq!(profile_xp(&game, ADVENTURER), xp_before + XP);
    assert_eq!(quest_status(&game, QUEST), QuestStatus::Completed);
}

#[test]
fn pickup_refused_when_not_needed() {
    let fixture = fixture();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let mut now = 1_000;
    let nodes = pickups("tin-ore");
    let first = &nodes[0];

    // 1. A guessed target before the quest is neither drawn nor collectible.
    let here = character_at_for(CHARACTER, 0, first.position);
    let initial = game.update_npc_visibility(&here).unwrap();
    assert!(!pickup_packets::added(&initial, first.guid));
    let shipped = shipped_nodes();
    for actor in shipped.actors() {
        if let Some(kind) = shipped.pickup_kind(actor.guid) {
            assert!(game.npc_model(actor.guid).is_none(), "{kind} drawn without a quest");
        }
    }
    // The ore lies inside an exploration spot; the walk there is not the click's doing.
    game.on_location(&here, now).unwrap();
    now += 10;
    let before = saved(&game);
    let refused = click_from(&mut game, CHARACTER, first.guid, 0, first.position, now);
    assert!(said(&refused, "You don't need that right now."));
    assert!(!removed(&refused, first.guid), "a refusal hid the node");
    assert_eq!(saved(&game), before, "the refusal changed the save");
    now += 10;

    // Neither an offer, a decline, nor a stale acceptance opens the pool.
    open_summer_splash(&mut game, &mut now);
    let heddy = at(CHARACTER, HEDDY);
    let offered = offer(&mut game, &heddy, HEDDY, QUEST, now);
    assert!(!added(&offered, first.guid));
    let declined = send(&mut game, &heddy, &quest_reply(QUEST, false), now + 3);
    assert!(!added(&declined, first.guid));
    let stale = send(&mut game, &heddy, &quest_reply(QUEST, true), now + 4);
    assert!(!added(&stale, first.guid));
    assert!(game.npc_model(first.guid).is_none());

    // A stationary viewer gets the actors with the acceptance, without another move.
    offer(&mut game, &heddy, HEDDY, QUEST, now + 10);
    let accepted = accept(&mut game, &heddy, QUEST, now + 13);
    assert!(added(&accepted, first.guid));
    let unchanged = game.update_npc_visibility(&here).unwrap();
    assert!(!pickup_packets::added(&unchanged, first.guid));
    now += 20;
    let picked = pick(&mut game, CHARACTER, first, &mut now);
    assert!(removed(&picked, first.guid));
    assert_eq!(counts(&game, QUEST)[0], 1);

    // 2. A full objective has no actors, even after the old cooldowns expire.
    for (index, node) in nodes.iter().enumerate().skip(1) {
        let clicked = pick(&mut game, CHARACTER, node, &mut now);
        assert!(
            objective_update(&clicked, QUEST, 1, index as u32 + 1),
            "pickup {} was not counted",
            index + 1
        );
    }
    assert_eq!(counts(&game, QUEST), [5, 0]);
    let regrown = tick(&mut game, now + RESPAWN_MS);
    for node in &nodes {
        assert!(!added(&regrown, node.guid));
        assert!(game.npc_model(node.guid).is_none());
    }
    let before = saved(&game);
    let full = click_from(
        &mut game,
        CHARACTER,
        first.guid,
        0,
        first.position,
        now + RESPAWN_MS + 10,
    );
    assert!(said(&full, "You don't need that right now."));
    assert!(!removed(&full, first.guid));
    assert_eq!(
        saved(&game),
        before,
        "the full-count refusal changed the save"
    );
    now += RESPAWN_MS + 20;

    // 3. Turn-in must not bring the actors back.
    turn_in(&mut game, CHARACTER, now);
    assert_eq!(quest_status(&game, QUEST), QuestStatus::Completed);
    assert!(nodes.iter().all(|node| game.npc_model(node.guid).is_none()));
    let second = &nodes[1];
    let before = saved(&game);
    let refused = click_from(
        &mut game,
        CHARACTER,
        second.guid,
        0,
        second.position,
        now + 30 + RESPAWN_MS,
    );
    assert!(said(&refused, "You don't need that right now."));
    assert!(!removed(&refused, second.guid));
    assert_eq!(
        saved(&game),
        before,
        "the completed-quest refusal changed the save"
    );
}

#[test]
fn pickup_refused_out_of_range_or_busy() {
    let fixture = fixture();
    let mut state = fixture.game_as(CHARACTER, None).state();
    seed_active_profile(&mut state, MINER_PROFILE_ID, &[ADVENTURER]);
    let mut game = fixture.game_as(CHARACTER, Some(state));
    let mut now = 1_000;
    accept_booming(&mut game, CHARACTER, &mut now);
    let node = pickups("tin-ore").remove(0);

    // Beyond interact_range 12.
    let far = [node.position[0] + 30.0, node.position[1], node.position[2]];
    let before = saved(&game);
    let refused = click_from(&mut game, CHARACTER, node.guid, 0, far, now);
    assert!(said(&refused, "Move closer to use that."));
    assert!(!removed(&refused, node.guid));
    assert_eq!(
        saved(&game),
        before,
        "an out-of-range refusal changed the save"
    );

    // Outside the open world (zone 0).
    let refused = click_from(&mut game, CHARACTER, node.guid, 2, node.position, now + 10);
    assert!(said(&refused, "Move closer to use that."));
    assert!(!removed(&refused, node.guid));
    assert_eq!(
        saved(&game),
        before,
        "a wrong-zone refusal changed the save"
    );

    // While another activity runs: a mining run starts on a copper vein (the same
    // production click path) and closes the shared busy gate.
    let vein = node_named("Copper Vein");
    let started = click_from(&mut game, CHARACTER, vein.guid, 0, vein.position, now + 20);
    assert!(started.changed, "the copper vein starts its Type8 run");
    assert!(mining_active(&game), "the mining run is the busy activity");
    let before = saved(&game);
    let refused = click_from(&mut game, CHARACTER, node.guid, 0, node.position, now + 30);
    assert!(said(&refused, "Finish what you are doing first."));
    assert!(!removed(&refused, node.guid));
    assert_eq!(saved(&game), before, "a busy refusal changed the save");
    assert!(
        mining_active(&game),
        "the refusal left the activity running"
    );
}

#[test]
fn picked_node_regrows_after_respawn() {
    let fixture = fixture();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let mut now = 1_000;
    accept_booming(&mut game, CHARACTER, &mut now);
    let node = pickups("tin-ore").remove(0);

    let picked_at = now + 1;
    let picked = pick(&mut game, CHARACTER, &node, &mut now);
    assert!(removed(&picked, node.guid));
    assert_eq!(counts(&game, QUEST)[0], 1);

    // A second click in the same moment is Gone, and changes nothing.
    let before = saved(&game);
    let again = click_from(&mut game, CHARACTER, node.guid, 0, node.position, now);
    assert!(said(&again, "already been gathered"));
    assert!(!removed(&again, node.guid));
    assert_eq!(saved(&game), before);

    // Not back one millisecond before the pool's respawn_seconds; back at it.
    let early = tick(&mut game, picked_at + RESPAWN_MS - 1);
    assert!(!added(&early, node.guid), "the node regrew too early");
    let back = tick(&mut game, picked_at + RESPAWN_MS);
    assert!(added(&back, node.guid), "the node regrows after 30 s");

    let second = pick(&mut game, CHARACTER, &node, &mut now);
    assert!(removed(&second, node.guid));
    assert!(objective_update(&second, QUEST, 1, 2));
    assert_eq!(counts(&game, QUEST), [2, 0]);
}

#[test]
fn count_survives_reconnect() {
    let fixture = fixture();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let mut now = 1_000;
    accept_booming(&mut game, CHARACTER, &mut now);
    let nodes = pickups("tin-ore");
    for node in nodes.iter().take(3) {
        pick(&mut game, CHARACTER, node, &mut now);
    }
    assert_eq!(counts(&game, QUEST), [3, 0]);

    let mut game = fixture.reload_serialized(&game);
    assert_eq!(quest_status(&game, QUEST), QuestStatus::Active);
    assert_eq!(counts(&game, QUEST), [3, 0], "the count is saved progress");

    // The calendar clock is session-local too. Once back in season a fresh login
    // sees still-needed nodes, including one depleted in the previous session.
    open_summer_splash(&mut game, &mut now);
    let picked_again = pick(&mut game, CHARACTER, &nodes[0], &mut now);
    assert!(removed(&picked_again, nodes[0].guid));
    assert_eq!(counts(&game, QUEST), [4, 0]);
    let last = pick(&mut game, CHARACTER, &nodes[3], &mut now);
    assert_eq!(counts(&game, QUEST), [5, 0]);
    assert!(removed(&last, nodes[3].guid));
    assert!(
        nodes.iter().all(|node| game.npc_model(node.guid).is_none()),
        "advancing retires even the unpicked siblings"
    );
    let mut game = fixture.reload_serialized(&game);
    open_summer_splash(&mut game, &mut now);
    assert!(nodes.iter().all(|node| game.npc_model(node.guid).is_none()));

    turn_in(&mut game, CHARACTER, now);
    assert_eq!(quest_status(&game, QUEST), QuestStatus::Completed);
}

#[test]
fn event_end_removes_visible_siblings_before_regrowth() {
    let fixture = fixture();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let mut now = 1_000;
    accept_booming(&mut game, CHARACTER, &mut now);
    let nodes = pickups("tin-ore");
    pick(&mut game, CHARACTER, &nodes[0], &mut now);
    let sibling = &nodes[1];
    let here = character_at_for(CHARACTER, 0, sibling.position);
    game.update_npc_visibility(&here).unwrap();
    assert!(game.npc_table().unwrap().visible().contains(&sibling.guid));

    game.set_event_clock(Some(SUMMER_SPLASH_MS + 31 * 86_400_000));
    let ended = game.tick(&here, now + RESPAWN_MS).unwrap();
    assert_eq!(quest_status(&game, QUEST), QuestStatus::Abandoned);
    assert!(removed(&ended, sibling.guid));
    assert!(!added(&ended, nodes[0].guid));
    assert!(nodes.iter().all(|node| game.npc_model(node.guid).is_none()));
    let before = saved(&game);
    now += RESPAWN_MS + 1;
    let refused = pick(&mut game, CHARACTER, sibling, &mut now);
    assert!(said(&refused, "You don't need that right now."));
    assert_eq!(saved(&game), before);
}

#[test]
fn shared_view_advances_only_the_credited_quest_and_diffs_abandonment() {
    const TOOLS: u32 = 3_000_342;
    const HOMEWORK: u32 = 3_000_302;
    let fixture = fixture();
    let mut state = fixture.game_as(CHARACTER, None).state();
    seed_active_profile(&mut state, ADVENTURER, &[ADVENTURER]);
    seed_quest(&mut state, 3_000_341, QuestStatus::Completed, &[1]);
    seed_quest(&mut state, 3_000_301, QuestStatus::Completed, &[1, 1]);
    seed_quest(&mut state, TOOLS, QuestStatus::Active, &[4, 0, 0]);
    seed_quest(&mut state, HOMEWORK, QuestStatus::Active, &[0, 0]);
    let mut game = fixture.game_as(CHARACTER, Some(state));
    game.take_shared_fields().expect("shared field runtime");
    let hammer = pickups("smashing-hammers").remove(0);
    let chisel = pickups("smashing-chisels").remove(0);
    let homework = pickups("hastis-homework").remove(0);
    let here = character_at_for(CHARACTER, 0, hammer.position);
    let (known, initial) = game.shared_npc_view(&here, &[], &BTreeSet::new()).unwrap();
    assert!(pickup_packets::added(&initial, hammer.guid));
    assert!(!known.contains(&chisel.guid));
    assert!(game.npc_model(chisel.guid).is_none());
    assert!(game.npc_model(homework.guid).is_some());

    // A group member finishes the first step while this viewer stays put.
    let credit = game
        .receive_group_credit(QuestEvent::CollectNode {
            node_type: "smashing-hammers".into(),
        }, None)
        .unwrap();
    assert!(objective_update(&credit, TOOLS, 1, 5));
    assert!(!removed(&credit, hammer.guid), "only the shared writer sends this diff");
    let (known, advanced) = game.shared_npc_view(&here, &[], &known).unwrap();
    assert!(pickup_packets::removed(&advanced, hammer.guid));
    assert!(game.npc_model(hammer.guid).is_none());
    assert!(game.npc_model(chisel.guid).is_some());
    let here = character_at_for(CHARACTER, 0, chisel.position);
    let (known, moved) = game.shared_npc_view(&here, &[], &known).unwrap();
    assert!(
        pickup_packets::added(&advanced, chisel.guid) || pickup_packets::added(&moved, chisel.guid)
    );

    let dropped = send(&mut game, &here, &quest_abandon(TOOLS), 2_000);
    assert_eq!(quest_status(&game, TOOLS), QuestStatus::Abandoned);
    assert!(!removed(&dropped, chisel.guid));
    let (known, hidden) = game.shared_npc_view(&here, &[], &known).unwrap();
    assert!(pickup_packets::removed(&hidden, chisel.guid));
    assert!(!known.contains(&chisel.guid));
    let later = game.tick(&here, 2_000 + RESPAWN_MS).unwrap();
    assert!(!added(&later, chisel.guid));
    let (_, stable) = game.shared_npc_view(&here, &[], &known).unwrap();
    assert!(!pickup_packets::added(&stable, chisel.guid));
    assert!(!pickup_packets::removed(&stable, chisel.guid));
    let there = character_at_for(CHARACTER, 0, homework.position);
    let (_, other) = game.shared_npc_view(&there, &[], &known).unwrap();
    assert!(pickup_packets::added(&other, homework.guid));
    assert_eq!(counts(&game, HOMEWORK), [0, 0]);
}

// Exercise the current reconstructed route, not a claim about retail search order.
// The alternative card sites satisfy one goal; the Planter conversation is not a node.
#[test]
fn poe_reopens_only_the_current_search_step_after_partial_relog() {
    use npc_quest_chain::objective_activated;

    const PLANTED: u32 = 3_040_010;
    const PLANTER: u64 = 9_500_001_011;
    let fixture = fixture().with_bulk_quests();
    let mut state = fixture.game(None).state();
    seed_active_profile(&mut state, 120, &[ADVENTURER]);
    seed_quest(&mut state, 3_040_009, QuestStatus::Completed, &[1, 1]);
    seed_quest(&mut state, PLANTED, QuestStatus::Active, &[0; 7]);
    let mut game = fixture.game(Some(state));
    let nodes = shipped_nodes();
    let site = |key: &str| nodes.actors().find(|n| nodes.pickup_kind(n.guid) == Some(key)).unwrap();
    let card = site("quest-card");
    let first = site("quest-planter");
    let second = site("quest-planter-3");
    let third = site("quest-planter-4");
    let last = site("quest-planter-6");
    let mut now = 1_000;
    assert!(!pick(&mut game, CHARACTER, first, &mut now).changed);
    let found = pick(&mut game, CHARACTER, card, &mut now);
    assert!(objective_update(&found, PLANTED, 1, 1));
    assert!(objective_activated(&found, PLANTED, 2));
    assert!(nodes.actors().filter(|n| nodes.pickup_kind(n.guid) == Some("quest-card"))
        .all(|n| game.npc_model(n.guid).is_none()));
    let searched = pick(&mut game, CHARACTER, first, &mut now);
    assert!(objective_activated(&searched, PLANTED, 3));

    let mut game = fixture.reload_serialized(&game);
    let here = character_at_for(CHARACTER, 0, second.position);
    let login = game.initialize_world(&here, now).unwrap();
    assert!(objective_update(&login, PLANTED, 2, 1));
    assert!(objective_activated(&login, PLANTED, 3));
    assert!(!objective_activated(&login, PLANTED, 4));
    assert!(game.npc_model(second.guid).is_some());
    for node in [card, first, third, last] {
        assert!(game.npc_model(node.guid).is_none());
        assert!(!pick(&mut game, CHARACTER, node, &mut now).changed);
    }
    assert_eq!(counts(&game, PLANTED), [1, 1, 0, 0, 0, 0, 0]);
    let mut dropped = game.clone();
    send(&mut dropped, &here, &quest_abandon(PLANTED), now);
    assert_eq!(quest_status(&dropped, PLANTED), QuestStatus::Abandoned);
    assert!(dropped.npc_model(second.guid).is_none());

    for (node, next) in [(second, 4), (third, 5)] {
        let clicked = pick(&mut game, CHARACTER, node, &mut now);
        assert!(objective_activated(&clicked, PLANTED, next));
    }
    assert!(!pick(&mut game, CHARACTER, last, &mut now).changed);
    let pot = character_at_for(CHARACTER, 0, content_position("sanctuary.json", PLANTER));
    let talked = talk(&mut game, &pot, PLANTER, now);
    assert!(objective_activated(&talked, PLANTED, 6));
    now += 10;
    let searched = pick(&mut game, CHARACTER, last, &mut now);
    assert!(objective_activated(&searched, PLANTED, 7));
    assert_eq!(counts(&game, PLANTED), [1, 1, 1, 1, 1, 1, 0]);
    assert_eq!(pending_turnin(&game), None, "return to Poe is still required");
}

#[test]
fn fisherman_pickup_effects_play_once_at_the_object_before_removal() {
    use npc_quest_chain::npc_interact;

    let fixture = fixture().with_bulk_quests();
    let mut state = fixture.game(None).state();
    seed_active_profile(&mut state, 137, &[ADVENTURER]);
    seed_quest(&mut state, 3_070_021, QuestStatus::Active, &[1, 1, 0, 0]);
    seed_quest(&mut state, 3_070_038, QuestStatus::Active, &[1, 6, 1, 2, 0]);
    let mut game = fixture.game(Some(state));
    for (kind, effect, quest, step, count) in [
        ("quest-pour-ink-q3070021", 15497_i32, 3_070_021, 3, 1),
        ("quest-ice-hole-q3070038", 5244, 3_070_038, 4, 3),
    ] {
        let node = pickups(kind).remove(0);
        let mut here = character_at_for(CHARACTER, 0, node.position);
        here.position[0] += 2.0;
        game.update_npc_visibility(&here).unwrap();
        let click = npc_interact(node.guid);
        let plays = |p: &Vec<u8>| p.starts_with(&[35, 0, 16, 0]) && p[4..12] == node.guid.to_le_bytes();
        let picked = send(&mut game, &here, &click, 1_000);
        let mut effects = picked.replies.iter().enumerate().filter(|(_, p)| plays(p));
        let (i, packet) = effects.next().expect("personal click effect");
        assert!(effects.next().is_none());
        assert_eq!(packet[20..24], effect.to_le_bytes());
        for (bytes, value) in packet[32..44].chunks_exact(4).zip(node.position) {
            assert_eq!(bytes, value.to_le_bytes());
        }
        assert!(pickup_packets::removed(&picked.replies[i + 1..], node.guid));
        assert!(objective_update(&picked, quest, step, count));
        let stale = send(&mut game, &here, &click, 1_001);
        assert!(!stale.replies.iter().any(plays));
        assert_eq!(counts(&game, quest)[step as usize - 1], count);
    }
}

#[test]
fn rehearsing_cracked_claw_cannot_spend_a_live_quest_pickup() {
    use npc_quest_chain::npc_interact;
    use osfr_tools::{account_store::AccountRole, chat};

    const CRYSTALS: u32 = 3_957_936;
    let fixture = fixture().with_bulk_quests();
    fixture.copy_content("opening-abilities.json");
    let mut state = fixture.game(None).state();
    seed_active_profile(&mut state, 43, &[ADVENTURER]);
    seed_quest(&mut state, CRYSTALS, QuestStatus::Active, &[2, 0]);
    let mut game = fixture.game(Some(state));
    game.set_dev_tools(true);
    game.set_role(AccountRole::Admin);
    let home = character_at_for(CHARACTER, 0, [17., 13., -25.]);
    let node = pickups("quest-fragments-of-crystal-q3957936").remove(0);
    let [x, y, z] = node.position;
    let command = chat::local_request(&format!("realm rehearsal 14007 {x} {y} {z}"));
    let zone = send(&mut game, &home, &command, 1_000).zoning.unwrap();
    assert_eq!(zone.zone_id, node.zone_id);
    let here = character_at_for(CHARACTER, zone.zone_id, zone.position);
    game.initialize_world(&here, 1_100).unwrap();
    assert!(game.in_rehearsal());
    game.update_npc_visibility(&here).unwrap();
    assert!(game.npc_model(node.guid).is_some());
    let denied = send(&mut game, &here, &npc_interact(node.guid), 1_200);
    assert!(said(&denied, "Finish what you are doing first."));
    assert!(!removed(&denied, node.guid));
    assert!(game.npc_model(node.guid).is_some());
    assert_eq!(counts(&game, CRYSTALS), [2, 0]);
}

#[test]
fn stoke_the_flames_draws_only_the_open_brazier_or_final_pair() {
    const STOKE: u32 = 3_955_927;
    let fixture = fixture().with_bulk_quests();
    let mut state = fixture.game_as(CHARACTER, None).state();
    seed_active_profile(&mut state, ADVENTURER, &[ADVENTURER]);
    let nodes = shipped_nodes();
    let braziers: Vec<_> = nodes.actors().filter(|node| {
        nodes.pickup_kind(node.guid).is_some_and(|key| key.starts_with("quest-brazier"))
    }).collect();
    let inactive = fixture.game_as(CHARACTER, Some(state.clone()));
    assert!(braziers.iter().all(|node| inactive.npc_model(node.guid).is_none()));
    seed_quest(&mut state, STOKE, QuestStatus::Active, &[0; 9]);
    let mut game = fixture.game_as(CHARACTER, Some(state));
    let mut now = 1_000;
    for step in 0..8 {
        let visible: Vec<_> = braziers.iter().copied()
            .filter(|node| game.npc_model(node.guid).is_some())
            .collect();
        assert_eq!(visible.len(), if step == 7 { 2 } else { 1 }, "step {}", step + 1);
        let clicked = pick(&mut game, CHARACTER, visible[0], &mut now);
        assert!(removed(&clicked, visible[0].guid));
        assert_eq!(counts(&game, STOKE)[step], 1);
        assert!(visible.iter().all(|node| game.npc_model(node.guid).is_none()));
        if step == 3 {
            game = fixture.game_as(CHARACTER, Some(game.state()));
            let mut dropped = game.clone();
            let here = character_at_for(CHARACTER, 0, visible[0].position);
            send(&mut dropped, &here, &quest_abandon(STOKE), now);
            assert_eq!(quest_status(&dropped, STOKE), QuestStatus::Abandoned);
            assert!(braziers.iter().all(|node| dropped.npc_model(node.guid).is_none()));
        }
    }
    tick(&mut game, now + RESPAWN_MS);
    assert!(braziers.iter().all(|node| game.npc_model(node.guid).is_none()));
}

#[test]
fn helgas_birthday_pickups_and_daily_reset_are_personal() {
    use npc_quest_chain::{assert_no_offer, assert_packet_changes_nothing, quest_end_reply};
    const HELGA: u64 = 9_500_000_495;
    const FEEDING: u32 = 3_954_573;
    const DAY: u64 = 86_400_000;
    const MAY_1: u64 = 1_777_593_600_000; // 2026-05-01 UTC, within Birthday Bash
    let fixture = fixture().with_bulk_quests();
    let twigs = pickups("quest-honeytwig");
    let berries = pickups("quest-bumbleberry");
    let at_helga = |id| character_at_for(id, 0, content_position("sanctuary.json", HELGA));
    let gifts = |game: &Gameplay| -> u32 {
        game.inventory_state().items.iter()
            .filter(|item| item.definition_id == 9100)
            .map(|item| item.count).sum()
    };
    let mut now = 2_000;
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let here = at_helga(CHARACTER);
    game.set_event_clock(Some(MAY_1 - 10 * DAY));
    game.tick(&here, now).unwrap();
    assert_no_offer(&mut game, &here, HELGA, &mut now, "before Birthday Bash");
    let before = gifts(&game);
    for run in 0..2 {
        now += 2_000;
        game.set_event_clock(Some(MAY_1 + run * DAY));
        game.tick(&here, now).unwrap();
        offer(&mut game, &here, HELGA, FEEDING, now);
        accept(&mut game, &here, FEEDING, now + 5);
        now += 10;
        assert_eq!(counts(&game, FEEDING), [0, 0, 0]);
        assert!(!pick(&mut game, CHARACTER, &berries[0], &mut now).changed);
        collect(&mut game, CHARACTER, FEEDING, 1, "quest-honeytwig", 5, 2, &mut now);
        for (i, berry) in berries.iter().take(5).enumerate() {
            let reply = pick(&mut game, CHARACTER, berry, &mut now);
            assert!(objective_update(&reply, FEEDING, 2, i as u32 + 1));
            assert!(!pick(&mut game, CHARACTER, berry, &mut now).changed);
        }
        assert_eq!(counts(&game, FEEDING), [5, 5, 0]);
        assert!(berries.iter().all(|node| game.npc_model(node.guid).is_none()));
        talk(&mut game, &here, HELGA, now);
        release_end_screen(&mut game, &here, FEEDING, HELGA, 428_091, now + 5);
        finish_quest(&mut game, &here, FEEDING, ADVENTURER, 5, 0, now + 10);
        assert_packet_changes_nothing(
            &mut game, &here, &quest_end_reply(FEEDING), now + 15, "duplicate gift",
        );
        assert_eq!(gifts(&game), before + run as u32 + 1);
        if run == 0 {
            game = fixture.reload_serialized(&game);
            now += 2_000;
            game.set_event_clock(Some(MAY_1 + DAY - 1));
            game.tick(&here, now).unwrap();
            assert_no_offer(&mut game, &here, HELGA, &mut now, "one ms before reset");
            let mut other = zone_player(&fixture, OTHER, ADVENTURER);
            let there = at_helga(OTHER);
            other.set_event_clock(Some(MAY_1));
            other.tick(&there, now).unwrap();
            offer(&mut other, &there, HELGA, FEEDING, now);
            accept(&mut other, &there, FEEDING, now + 5);
            now += 10;
            let picked = pick(&mut other, OTHER, &twigs[0], &mut now);
            assert!(objective_update(&picked, FEEDING, 1, 1));
        }
    }
}

#[test]
fn butterfly_fluttered_by_counts_each_personal_pick_once_and_returns_to_britta() {
    const QUEST_ID: u32 = 3_951_785;
    const BRITTA: u64 = 9_600_000_005;
    let fixture = fixture().with_bulk_quests();
    let mut state = fixture.game_as(CHARACTER, None).state();
    seed_active_profile(&mut state, ADVENTURER, &[ADVENTURER]);
    seed_quest(&mut state, QUEST_ID, QuestStatus::Active, &[0, 0]);
    let mut game = fixture.game_as(CHARACTER, Some(state));
    let butterflies = pickups("quest-butterflies-2");
    let unrelated = pickups("quest-butterflies");
    let mut now = 1_000;
    assert!(unrelated.iter().all(|node| game.npc_model(node.guid).is_none()));
    for (i, node) in butterflies.iter().take(12).enumerate() {
        let clicked = pick(&mut game, CHARACTER, node, &mut now);
        assert!(removed(&clicked, node.guid));
        assert!(objective_update(&clicked, QUEST_ID, 1, i as u32 + 1));
        assert!(!pick(&mut game, CHARACTER, node, &mut now).changed);
        if i == 5 {
            game = fixture.game_as(CHARACTER, Some(game.state()));
            assert_eq!(counts(&game, QUEST_ID), [6, 0]);
        }
    }
    assert_eq!(counts(&game, QUEST_ID), [12, 0]);
    assert!(butterflies.iter().all(|node| game.npc_model(node.guid).is_none()));
    let britta = character_at_for(CHARACTER, 0, content_position("sanctuary.json", BRITTA));
    talk(&mut game, &britta, BRITTA, now);
    assert_eq!(pending_turnin(&game), Some(QUEST_ID));
    release_end_screen(&mut game, &britta, QUEST_ID, BRITTA, 416_261, now + 2);
    send(&mut game, &britta, &npc_quest_chain::quest_end_reply(QUEST_ID), now + 4);
    assert_eq!(quest_status(&game, QUEST_ID), QuestStatus::Completed);
    tick(&mut game, now + RESPAWN_MS);
    assert!(butterflies.iter().all(|node| game.npc_model(node.guid).is_none()));
}

// Reconnect with the end screen open. Its actor must be the single newly drawn
// speaker, even when the saved quest uses a different content key.
fn resume_turnin(
    fixture: &Fixture,
    game: &Gameplay,
    here: &osfr_tools::character_store::CharacterState,
    quest: u32,
    actor: u64,
    name_id: i32,
) -> Gameplay {
    let mut resumed = fixture.save_and_reload(game, here);
    let packets = resumed.update_npc_visibility(here).unwrap();
    let mut speakers = packets.iter().filter_map(|packet| {
        let npc = osfr_tools::startup_world::parse_add_npc(packet).ok()?;
        (npc.name_string_id == name_id).then_some(npc.actor_id)
    });
    assert_eq!(speakers.next(), Some(actor));
    assert_eq!(speakers.next(), None);
    let mut screens = packets.iter().filter(|p| npc_quest_chain::has_family(p, 49, 13, Some(quest)));
    assert_eq!(screens.next().unwrap()[6..14], actor.to_le_bytes());
    assert!(screens.next().is_none());
    resumed
}

#[test]
fn missing_marty_returns_to_the_same_cavern_actor_after_reload() {
    const QUEST_ID: u32 = 3_955_866;
    const EVAN: u64 = 9_500_000_474;
    const ZOBS: u64 = 9_500_000_545;
    const MARTY: u64 = 100_000_002_467;
    const MARTY_KEY: u64 = 9_500_004_525;
    let fixture = fixture().with_bulk_quests();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let evan = character_at_for(CHARACTER, 0, content_position("sanctuary.json", EVAN));
    let zobs = character_at_for(CHARACTER, 0, content_position("sanctuary.json", ZOBS));
    let marty = character_at_for(CHARACTER, 0, content_position("quest_spawned.json", MARTY_KEY));
    offer(&mut game, &evan, EVAN, QUEST_ID, 1_000);
    accept(&mut game, &evan, QUEST_ID, 1_004);
    talk(&mut game, &marty, MARTY, 1_010);
    talk(&mut game, &zobs, ZOBS, 1_020);
    assert_eq!(counts(&game, QUEST_ID), [1, 1, 0, 0, 0, 0]);
    let mut now = 1_030;
    pick(&mut game, CHARACTER, &pickups("quest-whirlygig")[0], &mut now);
    talk(&mut game, &zobs, ZOBS, now);
    game.on_location(&marty, now + 3).unwrap();
    assert_eq!(counts(&game, QUEST_ID), [1, 1, 1, 1, 1, 0]);
    talk(&mut game, &marty, MARTY, now + 5);
    release_end_screen(&mut game, &marty, QUEST_ID, MARTY, 416_261, now + 7);
    let mut resumed = resume_turnin(&fixture, &game, &marty, QUEST_ID, MARTY, 21_430);
    finish_quest(&mut resumed, &marty, QUEST_ID, ADVENTURER, 113, 0, now + 10);
}

#[test]
fn rider_request_leaves_the_concert_stage_clear_and_reveals_the_cup_at_carrie() {
    const RIDER: u32 = 3_955_903;
    const FLYNN: u64 = 9_500_000_747;
    const LUCCA: u64 = 9_000_000_133;
    let fixture = fixture().with_bulk_quests();
    let mut game = zone_player(&fixture, CHARACTER, ADVENTURER);
    let flynn = content_position("snowhill.json", FLYNN);
    let stage = character_at_for(CHARACTER, 0, flynn);
    offer(&mut game, &stage, FLYNN, RIDER, 980);
    accept(&mut game, &stage, RIDER, 985);
    let carrie = content_position("snowhill.json", 9_500_000_734);
    let near = |node: &NodeActor, at: [f32; 3]| {
        node.position.iter().zip(at).map(|(p, x)| (p - x).powi(2)).sum::<f32>() <= 12.0 * 12.0
    };
    let penguins = pickups("quest-penguin");
    let cups = pickups("quest-cup-of-hot-chocolate");
    assert!(penguins.iter().chain(&cups).all(|node| !near(node, flynn)));
    let cup = cups.iter().find(|node| near(node, carrie)).expect("cup by Carrie");
    assert!(game.npc_model(cup.guid).is_none());
    let mut now = 1_000;
    assert!(removed(&pick(&mut game, CHARACTER, &penguins[0], &mut now), penguins[0].guid));
    assert!(game.npc_model(cup.guid).is_some());
    assert!(removed(&pick(&mut game, CHARACTER, cup, &mut now), cup.guid));
    assert_eq!(counts(&game, RIDER), [1, 1, 0, 0]);
    assert!(game.npc_model(cup.guid).is_none());

    let lucca = character_at_for(CHARACTER, 0, content_position("snowhill.json", LUCCA));
    talk(&mut game, &lucca, LUCCA, now);
    assert_eq!(counts(&game, RIDER), [1, 1, 1, 0]);
    talk(&mut game, &stage, FLYNN, now + 3);
    release_end_screen(&mut game, &stage, RIDER, FLYNN, 416_261, now + 5);
    let mut resumed = resume_turnin(&fixture, &game, &stage, RIDER, FLYNN, 5_453);
    finish_quest(&mut resumed, &stage, RIDER, ADVENTURER, 38, 0, now + 10);
}

#[test]
fn two_players_do_not_share_nodes() {
    let fixture = fixture();
    let mut a = zone_player(&fixture, CHARACTER, ADVENTURER);
    let mut b = zone_player(&fixture, OTHER, ADVENTURER);
    let mut now = 1_000;
    accept_booming(&mut a, CHARACTER, &mut now);
    let nodes = pickups("tin-ore");
    let node = &nodes[0];
    assert!(a.npc_model(node.guid).is_some());
    assert!(b.npc_model(node.guid).is_none());
    accept_booming(&mut b, OTHER, &mut now);

    let b_before = saved(&b);
    let picked = pick(&mut a, CHARACTER, node, &mut now);
    assert!(removed(&picked, node.guid));
    assert_eq!(counts(&a, QUEST), [1, 0]);
    assert_eq!(counts(&b, QUEST), [0, 0], "A's pickup credited B");
    assert_eq!(saved(&b), b_before, "A's pickup changed B");

    // The node is still shown for B: B's own click is admitted and counts.
    let b_clicked = click_from(&mut b, OTHER, node.guid, 0, node.position, now);
    assert!(removed(&b_clicked, node.guid));
    assert!(objective_update(&b_clicked, QUEST, 1, 1));
    assert_eq!(counts(&b, QUEST), [1, 0]);
    assert_eq!(counts(&a, QUEST), [1, 0], "B's pickup credited A");

    let sibling = &nodes[1];
    let here = character_at_for(OTHER, 0, sibling.position);
    b.update_npc_visibility(&here).unwrap();
    let abandoned = send(&mut b, &here, &quest_abandon(QUEST), now + 10);
    assert!(removed(&abandoned, sibling.guid));
    assert!(b.npc_model(sibling.guid).is_none());
    assert!(a.npc_model(sibling.guid).is_some());
}

/// A scratch content directory holding only `quest_nodes.json`.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "osfr-t503-quest-nodes-{}-{name}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch content directory");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, content: &Value) -> io::Result<()> {
        self.write_file("quest_nodes.json", content)
    }

    fn write_file(&self, file: &str, content: &Value) -> io::Result<()> {
        fs::write(
            self.0.join(file),
            serde_json::to_vec(content).expect("node JSON"),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn node_file(drop_table: Value, pool_key: &str) -> Value {
    json!({
        "schema_version": 1,
        "node_types": [{
            "key": "tin-ore",
            "name": "Tin Ore",
            "model_id": 611,
            "scale": 1.0,
            "composite_effect_id": 5386,
            "interact_range": 12,
            "cursor_id": 17,
            "placement_y_offset": 0.0,
            "drop_table": drop_table,
        }],
        "pools": [{
            "key": "fixture-pool",
            "zone_definition_id": 1,
            "node_type": "tin-ore",
            "max_active_nodes": 1,
            "respawn_seconds": 30,
        }],
        "spawns": [{
            "id": 1,
            "pool_key": pool_key,
            "zone_definition_id": 1,
            "position": [0.0, 0.0, 0.0],
            "heading": 0.0,
        }],
    })
}

fn load_error(scratch: &Scratch, content: &Value) -> String {
    scratch.write(content).expect("scratch quest_nodes.json");
    GatheringNodes::load(scratch.path())
        .err()
        .expect("the bad quest node file must be refused")
        .to_string()
}

/// A spawn id is unique per node file, not across files: the tag byte gives each file its
/// own guid space. Before the base's tag byte was cleared, mining (2) and quest (3) spawn 1
/// both OR-ed to the same guid and `GatheringNodes::load` refused world entry.
#[test]
fn same_spawn_id_in_the_mining_and_quest_files_stays_distinct() {
    let mut mining = node_file(json!([]), "fixture-pool");
    mining["node_types"][0]["key"] = json!("copper");
    mining["node_types"][0]["name"] = json!("Copper Vein");
    mining["node_types"][0]["drop_table"] = json!([{"item_definition_id": 2739, "weight": 100}]);
    mining["pools"][0]["node_type"] = json!("copper");
    mining["spawns"][0]["position"] = json!([5.0, 0.0, 0.0]);
    let dir = Scratch::new("tag-space");
    dir.write_file("mining_nodes.json", &mining)
        .expect("scratch mining_nodes.json");
    dir.write(&node_file(json!([]), "fixture-pool"))
        .expect("scratch quest_nodes.json");
    let nodes = GatheringNodes::load(dir.path())
        .expect("a mining spawn 1 and a quest spawn 1 must not collide")
        .expect("both files place a node");
    assert_eq!(nodes.actors().count(), 2);
    let guids: BTreeSet<u64> = nodes.actors().map(|actor| actor.guid).collect();
    assert_eq!(guids.len(), 2, "two files' spawn 1 share one guid");
    let quest = nodes
        .actors()
        .find(|actor| actor.name == "Tin Ore")
        .expect("the quest pickup is placed")
        .guid;
    let mining = nodes
        .actors()
        .find(|actor| actor.name == "Copper Vein")
        .expect("the mining node is placed")
        .guid;
    assert_eq!(
        nodes.pickup_kind(quest),
        Some("tin-ore"),
        "the quest spawn is the pickup"
    );
    assert_eq!(
        nodes.pickup_kind(mining),
        None,
        "the mining spawn is a gather site"
    );
}

/// A pick of a node that is already hidden is "no change": it must not push the node's
/// return past the deadline set by the pick that actually hid it.
#[test]
fn repeated_pick_does_not_extend_the_hide() {
    let dir = Scratch::new("repeat-pick");
    dir.write(&node_file(json!([]), "fixture-pool"))
        .expect("scratch quest_nodes.json");
    let mut nodes = GatheringNodes::load(dir.path())
        .expect("valid quest nodes load")
        .expect("one quest node is placed");
    let guid = nodes.actors().next().expect("placed node").guid;
    assert!(nodes.sync(0, false).is_empty(), "no objective at load");
    nodes.set_pickup_objectives(BTreeSet::from(["tin-ore".to_owned()]));
    assert!(matches!(
        nodes.sync(0, false).as_slice(),
        [NodeChange::Show(_)]
    ));
    assert!(matches!(
        nodes.consume(guid, 1_000),
        Some(NodeChange::Hide {
            guid: hidden,
            companion: None
        }) if hidden == guid
    ));
    assert!(
        nodes.consume(guid, 20_000).is_none(),
        "a repeat pick reported a change"
    );
    assert!(
        nodes.sync(29_999, false).is_empty(),
        "the node regrew early"
    );
    let back = nodes.sync(31_000, false);
    assert!(
        matches!(back.as_slice(), [NodeChange::Show(actor)] if actor.guid == guid),
        "the repeat pick pushed the return past the pool's respawn time"
    );
}

#[test]
fn the_bog_log_draws_its_brown_cover_and_stars_only_for_the_active_objective() {
    use osfr_tools::{harvest_nodes::apply_node_changes, world::NpcVisibility};

    let mut nodes = shipped_nodes();
    let mut view = NpcVisibility::load(&content_dir()).unwrap();
    let key = "quest-block-loblog-bog-log";
    let book = nodes.actors().find(|a| nodes.pickup_kind(a.guid) == Some(key)).unwrap();
    let (guid, at) = (book.guid, book.position);
    apply_node_changes(&mut view, nodes.sync(0, false));
    assert!(view.model_of(guid).is_none());
    nodes.set_pickup_objectives(BTreeSet::from([key.to_owned()]));
    apply_node_changes(&mut view, nodes.sync(1, false));
    let book = npc_quest_chain::seen_from(&view, at)
        .into_iter()
        .find(|npc| npc.actor_id == guid)
        .expect("Bog Log in the Sinking Graveyard");
    assert_eq!(book.model_id, 797);
    assert_eq!(book.texture_alias, "Default0");
    assert_eq!(book.tint_alias, "brown");
    assert_eq!((book.name_string_id, book.hide_nameplate), (385051, 0));
    assert_eq!(book.unknown_float_51, 4.0, "no X prompt beyond the pickup reach");
    assert_eq!(book.composite_effect_id, 5192);
    assert_eq!(book.is_interactable, 1);
    nodes.set_pickup_objectives(BTreeSet::new());
    apply_node_changes(&mut view, nodes.sync(2, false));
    assert!(view.model_of(guid).is_none());
}

#[test]
fn quest_nodes_load_rejects_bad_rows() {
    // Control: the same shape loads one placed pickup.
    let good = Scratch::new("good");
    good.write(&node_file(json!([]), "fixture-pool"))
        .expect("scratch quest_nodes.json");
    let nodes = GatheringNodes::load(good.path())
        .expect("valid quest nodes load")
        .expect("one quest node is placed");
    assert_eq!(
        nodes.pickup_kinds().into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["tin-ore"])
    );
    assert_eq!(nodes.actors().count(), 1);

    let alias = Scratch::new("alias");
    let mut item = node_file(json!([]), "fixture-pool");
    item["node_types"][0]["tint_alias"] = json!("a".repeat(121));
    assert!(load_error(&alias, &item).contains("alias"));

    // A drop table would be a second, unaudited reward path.
    let drop = Scratch::new("drop");
    let error = load_error(
        &drop,
        &node_file(
            json!([{"item_definition_id": 11082, "weight": 100}]),
            "fixture-pool",
        ),
    );
    assert!(error.contains("drop table"), "{error}");

    // A spawn naming a pool the file does not define.
    let pool = Scratch::new("pool");
    let error = load_error(&pool, &node_file(json!([]), "missing-pool"));
    assert!(error.contains("unknown pool"), "{error}");

    // A pool naming an unknown node type.
    let kind = Scratch::new("kind");
    let mut content = node_file(json!([]), "fixture-pool");
    content["pools"][0]["node_type"] = json!("missing-node");
    let error = load_error(&kind, &content);
    assert!(error.contains("unknown node type"), "{error}");

    // The loader's 4 MiB file bound (1 MiB until L1202's quests passed it).
    let big = Scratch::new("big");
    fs::write(
        big.path().join("quest_nodes.json"),
        vec![b' '; (4 << 20) + 1],
    )
    .expect("scratch oversized file");
    let error = GatheringNodes::load(big.path())
        .err()
        .expect("an oversized quest node file must be refused")
        .to_string();
    assert!(error.contains("4 MiB"), "{error}");
}

/// Two wiring batches each made a `quest-crate` pool; the merge kept one pool of six for both
/// quests, so one quest's crates counted for the other and nine spots shared six live nodes.
/// A pick-up node type (and so its pools and spots) belongs to exactly one quest.
#[test]
fn no_two_quests_share_a_pickup_node_type() {
    let mut owners = std::collections::BTreeMap::<String, BTreeSet<u64>>::new();
    for entry in fs::read_dir(content_dir().join("quests")).expect("the shipped quest files") {
        let path = entry.expect("a quest file entry").path();
        let file: Value =
            serde_json::from_slice(&fs::read(&path).expect("a quest file")).expect("quest JSON");
        for quest in file["records"].as_array().expect("quest records") {
            for goal in quest["objectives"].as_array().expect("quest objectives") {
                if goal["kind"] == "collect_node" {
                    let node_type = goal["node_type"].as_str().expect("a node type");
                    let quest = quest["id"].as_u64().expect("a quest id");
                    owners.entry(node_type.to_owned()).or_default().insert(quest);
                }
            }
        }
    }
    // Not a pin: only proof that the walk above read the shipped pick-up steps.
    assert!(owners.len() >= 200, "only {} pick-up node types read", owners.len());
    owners.retain(|_, quests| quests.len() > 1);
    assert!(owners.is_empty(), "pick-up node types shared between quests: {owners:?}");
}
