//! The Soccer Star, Fisherman, Demo Derby and Adventurer quests that were switched off and are
//! playable now: each one is walked from its shipped record, offer to reward.
//!
//! The walk reads the goals from `data/content/quests`, so a content change is walked as it ships.
//! Everything goes through the production seams: the 26/8 -> 26/10 -> 26/6 Talk, the 49/1, 49/2,
//! 49/13 and 49/14 handshake, 26/8 on pickups and actors, a played soccer match and a played derby.
//! Three things are stood in for: prerequisites are seeded as completed, `realm give` puts the
//! caught fish or bought lure in the bag (the same grant path), and `realm level` raises the job.
//! The soccer match is the short synthetic one of `soccer_rows`; its rows are the shipped ones.

#[allow(dead_code)] // only `copy_release` is used here
#[path = "common/content_copy.rs"]
mod content_copy;
#[path = "support/derby_play.rs"]
mod derby_play;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[path = "support/soccer_play.rs"]
mod soccer_play;

use npc_quest_chain::{
    QUEST_CHOICE, accept, character_at_for, click_from, coins, content_dir, counts, dialogue_choice,
    has_family, interact, menu_option, npc_location, npc_select, offer, pick,
    pickups, profile_xp, quest_end_reply, quest_status, read_json, realm_level, seed_active_profile,
    seed_quest, send, talk,
};
use osfr_tools::{
    account_store::AccountRole,
    character_store::CharacterState,
    chat,
    derby::{DerbyMessage, DerbyPhase, ParticipantKey, decode_inner},
    gameplay::{Gameplay, GameplayState, Outcome},
    quest_engine::QuestStatus,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::PathBuf, sync::OnceLock};

const PLAYER: u64 = 412_001;
const ADVENTURER: i32 = 1;
const SOCCER_STAR: i32 = 52;
const FISHERMAN: i32 = 137;
const DERBY_DRIVER: i32 = 49;
const SNOWHILL_SOCCER: u32 = 43;
const MAD_JACK: u64 = 9_000_000_391;
/// Mad Jack's solo match; his 3053 row opens the game lobby.
const DERBY_LABEL: u32 = 382_789;

/// The merged content an installed server reads, with a short soccer match.
fn content() -> &'static PathBuf {
    static CONTENT: OnceLock<PathBuf> = OnceLock::new();
    CONTENT.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("closed-quest-lines");
        let _ = fs::remove_dir_all(&dir);
        content_copy::copy_release(&dir);
        let mut soccer = read_json(&dir.join("soccer.json"));
        for game in soccer["games"].as_array_mut().unwrap() {
            // The synthetic pitch stands at the origin, on no arena.
            game.as_object_mut().unwrap().remove("arena");
        }
        soccer["match_config"] = json!({
            "bounds": {"half_x": 10.0, "half_z": 50.0, "goal_half_width": 8.0, "goal_height": 5.0},
            "physics": {
                "gravity": 0.0, "max_position_step": 10.0, "max_speed": 40.0,
                "control_radius": 2.0, "max_kick_power": 4.0, "pass_radius": 40.0, "max_tick": 0.25
            },
            "ball": {"drag": 0.0, "friction": 0.0, "linear_friction": 0.0},
            "half_seconds": 30.0,
            "kickoff_spawn": [0.0, 0.0, 0.0],
            "half_policy": "keep_sides",
            "adapter": {"max_power": 4.0, "charge_floor": 0.01, "min_direction_norm": 0.001},
            "entry_position": [0.0, 0.0, 0.0, 1.0],
            "entry_rotation": [0.0, 0.0, 1.0, 0.0]
        });
        fs::write(dir.join("soccer.json"), soccer.to_string()).unwrap();
        dir
    })
}

/// Every shipped quest record by id.
fn records() -> &'static BTreeMap<u32, Value> {
    static RECORDS: OnceLock<BTreeMap<u32, Value>> = OnceLock::new();
    RECORDS.get_or_init(|| {
        let mut records = BTreeMap::new();
        for file in fs::read_dir(content_dir().join("quests")).unwrap() {
            for record in read_json(&file.unwrap().path())["records"].as_array().unwrap() {
                records.insert(record["id"].as_u64().unwrap() as u32, record.clone());
            }
        }
        records
    })
}

/// Where a client clicks a quest's NPC or actor id, and as which actor: its drawn extra spawn,
/// else the NPC's own row.
fn standing_at(id: u64) -> (u64, CharacterState) {
    static SPAWNS: OnceLock<Value> = OnceLock::new();
    let spawns = SPAWNS.get_or_init(|| read_json(&content_dir().join("npc_spawns_extra.json")));
    let extra = (spawns["records"].as_array().unwrap().iter())
        .find(|row| row["content_key"] == id || row["spawn_guid"] == id);
    let (guid, zone, position) = match extra {
        Some(row) => (
            row["spawn_guid"].as_u64().unwrap(),
            row["zone_id"].as_u64().unwrap_or(0) as u32,
            serde_json::from_value(row["position"].clone()).unwrap(),
        ),
        None => {
            let (zone, position) = npc_location(id);
            (id, zone, position)
        }
    };
    (guid, character_at_for(PLAYER, zone, position))
}

fn load(state: Option<GameplayState>) -> Gameplay {
    let mut game = Gameplay::load(content(), state).unwrap();
    game.bind_npc_quest_catalogue(&content_dir(), PLAYER).unwrap();
    game
}

/// A player with `job` active who has finished what the quest asks for first, and every other
/// quest of its giver, so the giver has this one to offer.
fn player(quest: u32, job: i32) -> Gameplay {
    let record = &records()[&quest];
    static FRESH: OnceLock<GameplayState> = OnceLock::new();
    let mut state = FRESH.get_or_init(|| load(None).state()).clone();
    seed_active_profile(&mut state, job, &[ADVENTURER]);
    for (id, other) in records() {
        let first = (record["prerequisite_quest_ids"].as_array().unwrap()).contains(&json!(id));
        if *id == quest || !(first || other["giver_npc_id"] == record["giver_npc_id"]) {
            continue;
        }
        if other["enabled"] == false {
            assert!(!first, "quest {quest} waits for {id}, which is off");
            continue;
        }
        let done: Vec<u32> = (other["objectives"].as_array().into_iter().flatten())
            .map(|goal| {
                let size = ["count", "quantity"].iter().find_map(|key| goal[*key].as_u64());
                size.unwrap_or(1) as u32
            })
            .collect();
        seed_quest(&mut state, *id, QuestStatus::Completed, &done);
    }
    load(Some(state))
}

fn give(game: &mut Gameplay, item: &Value, count: u64, now: u64) -> Outcome {
    let (_, here) = standing_at(MAD_JACK);
    game.set_dev_tools(true);
    game.set_role(AccountRole::Admin);
    let asked = chat::local_request(&format!("realm give {item} {count}"));
    send(game, &here, &asked, now)
}

/// Play the derby the open goal names, from Mad Jack's menu to the closed results.
fn play_derby(game: &mut Gameplay, now: &mut u64) -> Outcome {
    let (jack, here) = standing_at(MAD_JACK);
    let menu = interact(game, &here, jack, *now);
    let chosen = npc_select(jack, menu_option(&menu, DERBY_LABEL));
    let mut entered = send(game, &here, &chosen, *now + 100);
    if let Some(scene) = &entered.scene_zoning {
        let mut arena = here.clone();
        arena.zone_id = scene.id as u32;
        let loaded = game.initialize_world(&arena, *now + 150).unwrap();
        entered.replies.extend(loaded.replies);
    }
    let instance = soccer_play::offer_instance(&entered.replies);
    let key = ParticipantKey(PLAYER);
    send(game, &here, &derby_play::start_request(instance), *now + 200);
    *now += 300;
    let setup = send(game, &here, &derby_play::register_for(key), *now);
    let rivals: Vec<ParticipantKey> = (setup.replies.iter())
        .filter_map(|packet| match decode_inner(packet) {
            Ok(DerbyMessage::CreateVehicle(vehicle)) if vehicle.key != key => Some(vehicle.key),
            _ => None,
        })
        .collect();
    for phase in 3..=8 {
        *now += 10;
        send(game, &here, &derby_play::phase_for(key, phase), *now);
    }
    for count in (0..=4).rev() {
        *now += 10;
        send(game, &here, &derby_play::countdown_for(key, count), *now);
    }
    let started = *now;
    for rival in rivals {
        let at = game.derby_driver_position(rival).unwrap();
        derby_play::ram_to_ko(
            key,
            rival,
            at,
            now,
            0,
            |packet, at| match packet {
                Some(packet) => send(game, &here, packet, at),
                None => game.tick(&here, at).unwrap(),
            },
            |out| &out.replies,
        );
    }
    *now = started + 241_000;
    let mut over = game.tick(&here, *now).unwrap();
    assert_eq!(game.derby_phase(), Some(DerbyPhase::Results));
    *now += 10_100;
    over.replies.extend(game.tick(&here, *now).unwrap().replies);
    over.replies.extend(send(game, &here, &[26, 0, 42, 0], *now).replies);
    game.initialize_world(&here, *now + 100).unwrap();
    over
}

/// Do one goal the way its kind is done, returning what its last step answered.
fn play(game: &mut Gameplay, goal: &Value, now: &mut u64) -> Outcome {
    let number = |key: &str| goal[key].as_u64().unwrap_or_else(|| panic!("no {key}: {goal}"));
    let (_, field) = standing_at(MAD_JACK);
    match goal["kind"].as_str().unwrap() {
        "talk_to_npc" => {
            let (guid, here) = standing_at(number("npc_id"));
            talk(game, &here, guid, *now)
        }
        "interact_actor" => {
            let (guid, here) = standing_at(number("actor_guid"));
            click_from(game, PLAYER, guid, here.zone_id, here.position, *now)
        }
        "collect_node" => {
            let nodes = pickups(goal["node_type"].as_str().unwrap());
            let wanted = number("quantity") as usize;
            assert!(nodes.len() >= wanted, "too few spawns: {goal}");
            let picks = nodes.iter().take(wanted);
            picks.map(|node| pick(game, PLAYER, node, now)).last().unwrap()
        }
        "collect_item" => give(game, &goal["item_id"], number("quantity"), *now),
        "any_of" => {
            let last = goal["alternatives"].as_array().unwrap().last().unwrap();
            give(game, &last["item_id"], number("count"), *now)
        }
        "job_level" => realm_level(game, &field, number("level") as u32, *now),
        "visit_position" => {
            let spot = serde_json::from_value(goal["position"].clone()).unwrap();
            let there = character_at_for(PLAYER, number("zone_id") as u32, spot);
            game.on_location(&there, *now).unwrap()
        }
        // Rows 322-333 are the soccer quest rows, 600 up the derby ones.
        "finish_minigame" if number("minigame_id") < 600 => {
            let (replies, over) = soccer_play::win_match(game, &field, SNOWHILL_SOCCER, *now);
            let closed = send(game, &field, &[26, 0, 42, 0], over + 500);
            assert!(closed.scene_zoning.is_some(), "Close returns to the world");
            game.initialize_world(&field, over + 600).unwrap();
            *now = over + 700;
            Outcome { replies, ..closed }
        }
        "finish_minigame" => play_derby(game, now),
        other => panic!("no walk for a {other} goal"),
    }
}

fn walk(quest: u32, job: i32) {
    let record = &records()[&quest];
    assert_ne!(record["enabled"], false, "quest {quest} is switched off");
    let mut game = player(quest, job);
    let mut now = 10_000;
    let giver_key = record["giver_npc_id"].as_u64().unwrap();
    let (giver, at_giver) = standing_at(giver_key);
    offer(&mut game, &at_giver, giver, quest, now);
    accept(&mut game, &at_giver, quest, now + 10);

    let goals = record["objectives"].as_array().unwrap();
    let mut last = Outcome::default();
    for (index, goal) in goals.iter().enumerate() {
        now += 100;
        let before = counts(&game, quest);
        last = play(&mut game, goal, &mut now);
        let after = counts(&game, quest);
        let step = index + 1;
        assert!(after[index] > before[index], "quest {quest} goal {step} did not count: {goal}");
        assert!(after[step..].iter().all(|n| *n == 0), "quest {quest} skipped past goal {step}");
    }

    // The final Talk holds the end screen for the 26/6 answer; a goal done away from an NPC
    // either shows it at once or is handed in to the giver.
    now += 100;
    let ended = |out: &Outcome| {
        out.replies.iter().any(|packet| has_family(packet, 49, 13, Some(quest)))
    };
    let (guid, at) = standing_at(goals.last().unwrap()["npc_id"].as_u64().unwrap_or(giver_key));
    let answer = dialogue_choice(QUEST_CHOICE);
    let shown = ended(&last)
        || ended(&send(&mut game, &at, &answer, now))
        || ended(&talk(&mut game, &at, guid, now + 10))
        || ended(&send(&mut game, &at, &answer, now + 20));
    assert!(shown, "quest {quest} never showed its end screen");
    let reward = &record["rewards"][0];
    let xp: u32 = reward["job_xp"][job.to_string()].as_u64().unwrap_or(0) as u32;
    let bag = |game: &Gameplay, item: &Value| -> u64 {
        let id = item["definition_id"].as_i64().unwrap();
        (game.state().inventory.items.iter())
            .filter(|held| i64::from(held.definition_id) == id)
            .map(|held| u64::from(held.count))
            .sum()
    };
    let items = reward["items"].as_array().unwrap();
    let held: Vec<u64> = items.iter().map(|item| bag(&game, item)).collect();
    let before = (coins(&game), profile_xp(&game, job));
    let done = send(&mut game, &at, &quest_end_reply(quest), now + 100);
    assert!(done.replies.iter().any(|packet| has_family(packet, 49, 4, Some(quest))));
    assert_eq!(quest_status(&game, quest), QuestStatus::Completed);
    let paid = reward["coins"].as_u64().unwrap() as u32;
    assert!(paid > 0);
    let after = (coins(&game), profile_xp(&game, job));
    assert_eq!(after, (before.0 + paid, before.1 + xp), "quest {quest} pays its reward");
    for (item, held) in items.iter().zip(held) {
        let paid = item["count"].as_u64().unwrap();
        assert_eq!(bag(&game, item), held + paid, "quest {quest} pays {item}");
    }
}

/// Walk every quest of a line and name each one that breaks.
fn walk_all(job: i32, quests: &[u32]) {
    let broken: Vec<u32> = (quests.iter().copied())
        .filter(|quest| std::panic::catch_unwind(|| walk(*quest, job)).is_err())
        .collect();
    assert!(broken.is_empty(), "quests that cannot be finished: {broken:?}");
}

#[test]
fn the_soccer_star_line_plays_from_offer_to_reward() {
    walk_all(
        SOCCER_STAR,
        &[
            3_140_012, 3_140_013, 3_140_015, 3_140_016, 3_140_018, 3_140_019, 3_140_020,
            3_140_022, 3_140_023, 3_140_024, 3_140_026, 3_140_029, 3_140_030,
        ],
    );
}

#[test]
fn the_fisherman_line_plays_from_offer_to_reward() {
    walk_all(
        FISHERMAN,
        &[
            3_070_006, 3_070_008, 3_070_016, 3_070_023, 3_070_027, 3_070_028, 3_070_029,
            3_070_036, 3_070_044, 3_070_046, 3_070_047, 3_070_048, 3_070_050,
        ],
    );
}

#[test]
fn the_demo_derby_line_plays_from_offer_to_reward() {
    walk_all(
        DERBY_DRIVER,
        &[3_060_019, 3_060_022, 3_060_023, 3_060_026, 3_060_044, 3_060_046],
    );
}

#[test]
fn the_adventurer_errands_play_from_offer_to_reward() {
    walk_all(
        ADVENTURER,
        &[3_000_030, 3_000_031, 3_000_046, 3_000_047, 3_000_052, 3_000_054],
    );
}
