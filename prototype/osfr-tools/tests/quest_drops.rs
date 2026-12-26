//! Quest drops (combat design section 12): an enemy kind drops a quest's item only for a
//! player whose quest is on the step that collects it.
//!
//! Field tests kill enemies through the real 26/8 menu and 26/10 Attack path
//! (`kill_field_enemy`) over a scratch content copy: one synthetic quest in the production
//! split catalogue and `quest_drops` rows added to the copied `field_kill_rewards.json`. A
//! chance of 100 makes "it dropped" and "it did not" exact; the roll itself is the engine's
//! existing power-up random source.
#[path = "common/combat_scale.rs"]
mod combat_scale;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[path = "support/quest_battle.rs"]
mod quest_battle;
#[path = "support/quest_loadout.rs"]
mod quest_loadout;

use npc_quest_chain::{
    CHARACTER, FILLER_ITEM, Fixture, character_at_for, content_dir, counts, fill_bag,
    kill_field_enemy, npc_interact, objective_complete, objective_update, quest_abandon,
    read_json, removed, seed_active_profile, seed_quest, send,
};
use osfr_tools::{
    encounter::{director, director::entrances::Table, is_pickup_guid},
    gameplay::{Gameplay, GameplayState, Outcome},
    inventory::{InventoryItem, MAX_ITEMS},
    quest_engine::{CharacterEligibility, QuestEngine, QuestEvent, QuestStatus},
    startup_world::{NpcSpawn, parse_add_npc},
};
use serde_json::{Value, json};
use std::fs;

const A: u64 = CHARACTER;
const BRAWLER: i32 = 43;
const QUEST: u32 = 9_200_201;
const GIVER: u64 = 9_000_200_201;
const WOLF: u32 = 940_301;
const FIRST_GUID: u64 = 1_791_001;
/// A catalogued bag item (the fixture's bag filler).
const FANG: i32 = FILLER_ITEM;
/// An id no item catalogue defines: a counter with no bag item.
const TALLY: i32 = 987_654_321;

fn source() -> Value {
    json!([{"kind": "reconstructed", "evidence": "(R) scratch quest drop"}])
}

fn spot(index: u64) -> [f32; 3] {
    [index as f32 * 30.0, 0.0, 0.0]
}

fn wolf(index: u64) -> Value {
    json!({
        "guid": FIRST_GUID + index,
        "definition_id": WOLF,
        "model_id": 3,
        "name_id": 100,
        "name": "Synthetic wolf",
        "texture_alias": "",
        "position": spot(index),
        "max_health": combat_scale::authored_for(combat_scale::strike(BRAWLER, 1), 1),
        "damage": 1,
        "boss": false,
        "level": 1,
        "respawn_seconds": 600,
        "aggro_range": 8.0,
        "leash_radius": 12.0,
        "behaviour": {"mode":"stationary","reach":2.5,"attack_ms":1000},
        "quest_ids": []
    })
}

/// `wolves` field wolves, a quest "defeat one wolf, then collect two of `item`", and one drop
/// row for it.
fn fixture(wolves: u64, item: i32, chance: u32, drop_quest: u32) -> Fixture {
    let enemies: Vec<Value> = (0..wolves).map(wolf).collect();
    let fixture = Fixture::for_character(A).with_field_enemies(&enemies);
    let catalogue = fixture.quest_catalogue();
    let record = json!({
        "id": QUEST,
        "title_string_id": 700_020,
        "giver_npc_id": GIVER,
        "prerequisite_quest_ids": [],
        "objectives": [
            {"kind": "defeat", "id": 1, "model_id": WOLF, "count": 1, "source": source()},
            {"kind": "collect_item", "id": 2, "item_id": item, "quantity": 2, "source": source()},
        ],
        "rewards": [{"coins": 5, "items": [], "job_xp": {}, "source": source()}],
        "source": source(),
    });
    fs::write(
        catalogue.join("quests/quest-drops.json"),
        serde_json::to_vec(&json!({"schema_version": 1, "records": [record]})).unwrap(),
    )
    .unwrap();
    let jobs_path = catalogue.join("jobs.json");
    let mut jobs = read_json(&jobs_path);
    jobs["records"][0]["quest_ids"]
        .as_array_mut()
        .unwrap()
        .push(json!(QUEST));
    fs::write(&jobs_path, serde_json::to_vec(&jobs).unwrap()).unwrap();

    let rewards_path = fixture.path().join("field_kill_rewards.json");
    let mut rewards = read_json(&rewards_path);
    rewards["quest_drops"] = json!([{
        "definition_id": WOLF, "item_id": item, "chance": chance, "quest_id": drop_quest,
        "source": source(),
    }]);
    fs::write(&rewards_path, serde_json::to_vec(&rewards).unwrap()).unwrap();
    fixture
}

fn state(fixture: &Fixture, with_quest: bool) -> GameplayState {
    let mut state = Gameplay::load(fixture.path(), None).unwrap().state();
    let eligibility = CharacterEligibility {
        player_level: 20,
        nonmember_quest_limit: 30,
        member_quest_limit: 30,
        ..Default::default()
    };
    let mut engine =
        QuestEngine::from_split_content(&fixture.quest_catalogue(), A, eligibility, None).unwrap();
    if with_quest {
        assert!(engine.offer(QUEST, GIVER).changed);
        assert!(engine.accept(QUEST).changed);
    }
    state.npc_quests = Some(engine.state().clone());
    let profiles = state.profiles.as_mut().unwrap();
    profiles.active = BRAWLER;
    profiles.unlocked.insert(BRAWLER);
    state
}

fn play(fixture: &Fixture, state: GameplayState) -> Gameplay {
    let mut game = fixture.game_as(A, Some(state));
    game.initialize_world(&character_at_for(A, 0, spot(0)), 0)
        .unwrap();
    game
}

fn kill(game: &mut Gameplay, index: u64, now: &mut u64) {
    assert!(kill_field_enemy(game, spot(index), FIRST_GUID + index, now));
}

fn held(game: &Gameplay, item: i32) -> u32 {
    game.state()
        .inventory
        .items
        .iter()
        .filter(|row| row.definition_id == item)
        .map(|row| row.count)
        .sum()
}

#[test]
fn a_quest_item_drops_only_while_its_collect_step_is_open() {
    let fixture = fixture(4, FANG, 100, QUEST);
    let mut game = play(&fixture, state(&fixture, true));
    let mut now = 0;

    // The kill that finishes "defeat one" was made before the collect step: no fang.
    kill(&mut game, 0, &mut now);
    assert_eq!(counts(&game, QUEST), [1, 0]);
    assert_eq!(
        held(&game, FANG),
        0,
        "nothing drops before the collect step"
    );

    // Each kill on the collect step drops one fang into the bag, and the bag credits it.
    kill(&mut game, 1, &mut now);
    assert_eq!((held(&game, FANG), counts(&game, QUEST)), (1, vec![1, 1]));
    kill(&mut game, 2, &mut now);
    assert_eq!((held(&game, FANG), counts(&game, QUEST)), (2, vec![1, 2]));

    // The step is full: the same enemy drops nothing more.
    kill(&mut game, 3, &mut now);
    assert_eq!(held(&game, FANG), 2, "nothing drops after the collect step");
}

#[test]
fn a_player_without_the_quest_never_gets_the_drop() {
    let fixture = fixture(2, FANG, 100, QUEST);
    let mut game = play(&fixture, state(&fixture, false));
    let mut now = 0;
    kill(&mut game, 0, &mut now);
    kill(&mut game, 1, &mut now);
    assert_eq!(held(&game, FANG), 0);
}

#[test]
fn a_drop_row_for_another_quest_does_not_feed_this_one() {
    // The row names a quest this player does not have; their own collect step gets nothing.
    let fixture = fixture(3, FANG, 100, QUEST + 1);
    let mut game = play(&fixture, state(&fixture, true));
    let mut now = 0;
    for index in 0..3 {
        kill(&mut game, index, &mut now);
    }
    assert_eq!((held(&game, FANG), counts(&game, QUEST)), (0, vec![1, 0]));
}

#[test]
fn a_shared_enemy_outside_the_required_fight_cannot_pay_its_quest_item() {
    let fixture = fixture(3, FANG, 100, QUEST);
    let path = fixture.path().join("field_kill_rewards.json");
    let mut table = read_json(&path);
    table["quest_drops"][0]["in_fight"] = json!(14043);
    fs::write(&path, serde_json::to_vec(&table).unwrap()).unwrap();
    let mut game = play(&fixture, state(&fixture, true));
    let mut now = 0;
    for index in 0..3 {
        kill(&mut game, index, &mut now);
    }
    assert_eq!((held(&game, FANG), counts(&game, QUEST)), (0, vec![1, 0]));
    table["quest_drops"][0]["in_fight"] = json!(0);
    fs::write(&path, serde_json::to_vec(&table).unwrap()).unwrap();
    assert!(Gameplay::load(fixture.path(), None).is_err());
}

#[test]
fn a_drop_with_no_bag_item_credits_the_step_directly() {
    let fixture = fixture(3, TALLY, 100, QUEST);
    let mut game = play(&fixture, state(&fixture, true));
    let mut now = 0;
    kill(&mut game, 0, &mut now);
    let bag_before = game.state().inventory.items.len();
    kill(&mut game, 1, &mut now);
    kill(&mut game, 2, &mut now);
    assert_eq!(
        counts(&game, QUEST),
        [1, 2],
        "the kills count as the collect"
    );
    assert_eq!(
        game.state().inventory.items.len(),
        bag_before,
        "and nothing is put in the bag"
    );
}

#[test]
fn a_full_bag_loses_the_drop_and_says_so_without_crediting() {
    // A catalogued item the character does not hold, so it cannot join a stack in the full bag.
    let probe = Fixture::for_character(A);
    let owned = Gameplay::load(probe.path(), None)
        .unwrap()
        .state()
        .inventory;
    let text = fs::read_to_string(probe.path().join("inventory.json")).unwrap();
    let other = text
        .split("\"definition_id\":")
        .skip(1)
        .filter_map(|rest| {
            let digits: String = rest
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse::<i32>().ok()
        })
        // The fixture's own item table always has this quest crystal, whatever the start folder.
        .chain([45_090])
        .find(|id| *id != FANG && owned.items.iter().all(|row| row.definition_id != *id))
        .expect("the fixture catalogue has an item the character does not hold");

    // Control: with room in the bag the same row drops and credits.
    let roomy = fixture(2, other, 100, QUEST);
    let mut game = play(&roomy, state(&roomy, true));
    let mut now = 0;
    kill(&mut game, 0, &mut now);
    kill(&mut game, 1, &mut now);
    assert_eq!((held(&game, other), counts(&game, QUEST)), (1, vec![1, 1]));

    let full = fixture(2, other, 100, QUEST);
    let mut saved = state(&full, true);
    // The bag's own ceiling is `inventory::MAX_ITEMS` rows: fill every one.
    fill_bag(&mut saved);
    let filler = saved.inventory.items.last().unwrap().clone();
    for id in saved.inventory.items.len()..MAX_ITEMS {
        saved.inventory.items.push(InventoryItem {
            id: 200_000 + id as i32,
            ..filler.clone()
        });
    }
    saved.inventory.next_instance_id = Some(200_000 + MAX_ITEMS as i64);
    let mut game = play(&full, saved);
    let mut now = 0;
    kill(&mut game, 0, &mut now);
    kill(&mut game, 1, &mut now);
    assert_eq!(counts(&game, QUEST), [1, 0], "no item, no credit");
    assert_eq!(held(&game, other), 0);
}

const RETURN_TO_SENDER: u32 = 3_957_502;

fn cellar_fixture() -> Fixture {
    let fixture = Fixture::new().with_bulk_quests();
    let dir = content_dir();
    npc_quest_chain::copy_tree(&dir.join("fights"), &fixture.path().join("fights"));
    for file in [
        "opening-abilities.json", "job_abilities.json", "enemies.json", "instance_pacing.json",
        "behaviours.json", "attacks.json", "entrances.json", "status_effects.json",
    ] {
        fixture.copy_content(file);
    }
    for file in ["job_xp_curve.json", "item-table-supplement.json"] {
        fs::copy(dir.with_file_name("release").join(file), fixture.path().join(file)).unwrap();
    }
    // Keep the shipped eligibility rules, forcing only the roll in this private copy.
    let mut rewards = read_json(&dir.join("field_kill_rewards.json"));
    let drops = rewards["quest_drops"].as_array_mut().unwrap();
    drops.retain(|row| row["quest_id"] == RETURN_TO_SENDER);
    for row in drops.iter_mut() {
        row["chance"] = json!(100);
    }
    let rewards = json!({"schema_version": 1, "level_rewards": [], "quest_drops": drops});
    fs::write(
        fixture.path().join("field_kill_rewards.json"),
        serde_json::to_vec(&rewards).unwrap(),
    ).unwrap();
    fixture
}

fn mail(out: &Outcome) -> Option<NpcSpawn> {
    out.replies.iter()
        .filter(|p| p.starts_with(&[35, 0, 2, 0]))
        .filter_map(|p| parse_add_npc(p).ok())
        .find(|s| s.name_string_id == 46_768 && s.model_id == 27)
}

#[test]
fn cellar_mail_is_a_private_click_at_the_kill_not_an_automatic_tally() {
    let fixture = cellar_fixture();
    let cellar = director::load_dir(&content_dir()).unwrap().into_iter()
        .find(|f| f.id == 14_043).unwrap();
    let target = |game: &Gameplay, kind: u32| {
        game.state().encounter.unwrap().active.unwrap().enemies.into_iter()
            .find(|e| e.health > 0 && !e.dormant && cellar.roster.iter().enumerate()
                .any(|(i, a)| a.definition_id == kind && cellar.guid(Some(i)) == e.guid))
            .unwrap_or_else(|| panic!("no live enemy of definition {kind} in Tavern Cellar"))
    };
    let doors = Table::load(fixture.path()).unwrap().unwrap();
    let door = doors.entrances.iter().find(|d| d.fight == Some(14_043)).unwrap();
    let at = character_at_for(A, 0, door.at);
    let mut saved = fixture.game(None).state();
    seed_active_profile(&mut saved, BRAWLER, &[]);
    quest_loadout::equip_weapon(&mut saved, BRAWLER);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    saved.profiles.as_mut().unwrap().experience.insert(BRAWLER, curves[&BRAWLER].xp_for(20));
    let quests = read_json(&fixture.quest_catalogue().join("quests/wiki_quests.json"));
    let quest = quests["records"].as_array().unwrap().iter()
        .find(|q| q["id"] == RETURN_TO_SENDER).unwrap();
    let required = quest["objectives"][0]["quantity"].as_u64().unwrap() as u32;
    let before = required - 2;
    seed_quest(&mut saved, RETURN_TO_SENDER, QuestStatus::Active, &[before, 0]);
    let mut game = Box::new(fixture.game(Some(saved)));
    game.initialize_world(&at, 0).unwrap();
    let mut now = 0;
    let mut arena = quest_battle::enter(&mut game, &at, door.guid, RETURN_TO_SENDER, &mut now);
    // Brawlers share the Initiate model but are not one of the two qualifying kinds.
    let brawler = target(&game, 1_404_302);
    let hit = quest_battle::kill_target(&mut game, &mut arena, &mut now, &brawler);
    assert!(mail(&hit).is_none());
    // Pull an Initiate off its home spot before dealing the killing blow.
    let mut first = target(&game, 1_404_301);
    let home = first.position;
    arena.position = home;
    arena.position[2] += 5.;
    for _ in 0..20 {
        now += 100;
        game.tick(&arena, now).unwrap();
        first = target(&game, 1_404_301);
        if first.position != home {
            break;
        }
    }
    let mut member = game.clone();
    let hit = quest_battle::kill_target(&mut game, &mut arena, &mut now, &first);
    let pile = mail(&hit).expect("the guaranteed roll placed a Stolen Pile of Mail");
    let guid = pile.actor_id;
    assert!(is_pickup_guid(guid), "arena fan-out must exclude this actor");
    assert!(hit.replies.iter().any(|p| p.starts_with(&[35, 0, 12, 0])
        && p[8..16] == guid.to_le_bytes() && p[16..] == [1, 17, 0]));
    let effect = hit.replies.iter().find(|p| p.starts_with(&[35, 0, 41, 0])
        && p[4..12] == guid.to_le_bytes()).expect("private interaction effect");
    let shared = game.open_arena(A).unwrap();
    let dead = shared.enemies().iter().find(|e| e.guid == first.guid).unwrap();
    assert_eq!(dead.health, 0);
    assert_eq!(pile.position[..3], dead.position);
    assert_ne!(dead.position, home, "exercise a death away from home");
    assert_eq!(counts(&game, RETURN_TO_SENDER), [before, 0]);
    let request = npc_interact(guid);
    now += 100;
    game.tick(&arena, now).unwrap();
    assert_eq!(counts(&game, RETURN_TO_SENDER), [before, 0], "walking over mail");
    let mut outside = arena.clone();
    outside.zone_id = 0;
    let mut distant = arena.clone();
    distant.position[1] += 30.;
    let mut stranger = arena.clone();
    stranger.guid += 1;
    for wrong in [&outside, &distant, &stranger] {
        let denied = send(&mut game, wrong, &request, now);
        assert!(!removed(&denied, guid));
        assert_eq!(counts(&game, RETURN_TO_SENDER), [before, 0]);
    }
    {
        let mut down = game.clone();
        down.receive_arena_damage(u32::MAX, now).unwrap();
        assert_eq!(down.state().encounter.unwrap().player_health, 0);
        assert!(!removed(&send(&mut down, &arena, &request, now), guid));
        assert_eq!(counts(&down, RETURN_TO_SENDER), [before, 0]);
    }

    // Another member's last view still has the enemy alive. Its roll must use
    // the shared death pose, not that stale view, and its click is independent.
    assert!(!removed(&send(&mut member, &arena, &request, now), guid));
    let kill = game.take_group_credits().into_iter()
        .find(|event| matches!(event, QuestEvent::Kill { fact } if fact.guid == first.guid))
        .unwrap();
    let rolled = member.receive_group_credit(kill, Some(&shared)).unwrap();
    assert!(rolled.changed, "the shared host must commit this private drop");
    let other = mail(&rolled).unwrap();
    assert_eq!(other.position, pile.position);
    let abandoned = send(&mut member, &arena, &quest_abandon(RETURN_TO_SENDER), now);
    assert!(removed(&abandoned, other.actor_id));
    let hit = quest_battle::kill_target(&mut member, &mut arena, &mut now, &first);
    assert!(mail(&hit).is_none(), "the abandoned quest cannot drop mail");

    arena.position = dead.position;
    let picked = send(&mut game, &arena, &request, now);
    assert!(removed(&picked, guid));
    assert!(picked.replies.iter().any(|p| p.starts_with(&[35, 0, 42, 0])
        && p[4..16] == effect[4..16]), "detach the matching effect");
    assert!(objective_update(&picked, RETURN_TO_SENDER, 1, before + 1));
    assert!(!removed(&send(&mut game, &arena, &request, now), guid));
    assert_eq!(counts(&game, RETURN_TO_SENDER), [before + 1, 0]);
    assert!(game.take_group_credits().is_empty(), "collecting is not a party event");

    let archer = target(&game, 930_012);
    let spare = mail(&quest_battle::kill_target(&mut game, &mut arena, &mut now, &archer)).unwrap();
    let next = target(&game, 1_404_301);
    let last = mail(&quest_battle::kill_target(&mut game, &mut arena, &mut now, &next)).unwrap();
    let click = npc_interact(last.actor_id);
    {
        let mut reset = game.clone();
        reset.reset_session();
        assert_eq!(reset.pickup_count(), 0);
    }
    {
        let mut reload = game.clone();
        let id = reload.state().encounter.unwrap().active.unwrap().instance_id;
        reload.bind_run_instance(id, true).unwrap();
        assert!(!removed(&send(&mut reload, &arena, &click, now), last.actor_id));
        assert_eq!(counts(&reload, RETURN_TO_SENDER), [before + 1, 0]);
    }
    {
        let mut left = game.clone();
        quest_battle::leave(&mut left, &arena, &mut now);
        assert_eq!(left.pickup_count(), 0);
        assert_eq!(counts(&left, RETURN_TO_SENDER), [before + 1, 0]);
    }

    let done = send(&mut game, &arena, &click, now);
    assert!(objective_complete(&done, RETURN_TO_SENDER, 1));
    assert!(removed(&done, spare.actor_id) && removed(&done, last.actor_id));
    assert_eq!(counts(&game, RETURN_TO_SENDER), [required, 0]);
    assert_eq!(held(&game, 96_000_002), 0);
    let extra = target(&game, 930_012);
    let hit = quest_battle::kill_target(&mut game, &mut arena, &mut now, &extra);
    assert!(mail(&hit).is_none(), "the return-to-Serge step is not a collection");
}

#[test]
fn bad_drop_rows_refuse_to_load() {
    for (chance, quest) in [(0, QUEST), (101, QUEST), (50, 0)] {
        let fixture = fixture(1, FANG, chance, quest);
        assert!(
            Gameplay::load(fixture.path(), None).is_err(),
            "chance {chance} for quest {quest} must not load"
        );
    }
}
