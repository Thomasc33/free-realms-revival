//! Fights as JSON (piece `combat-jobs`, P5 the director): the loader and its refusals, every
//! fight shape of the combat design written as a file, the shipped files, and the rows of
//! `field_battles.json` that have no fight file still playing as before.
use osfr_tools::encounter::{
    EncounterEngine, EncounterPhase, FightFact,
    brain::Act,
    director::{self, DirectorAct, fight::{Action, GoalState, Kind, Trigger}},
};
use serde_json::{Value, json};

#[path = "support/fight_kit.rs"]
mod fight_kit;
#[path = "common/gateway_packets.rs"]
mod gateway_packets;
use fight_kit::*;

/// A two-wave battle that loads; each refusal test breaks one thing in it.
fn battle() -> Value {
    json!({
        "schema_version": 1, "id": 500, "kind": "battle", "title_id": 12, "description_id": 13,
        "place": arena(), "kinds": kinds(),
        "actors": {"chief": {"definition": "chief", "at": [0, 0, 30], "tags": ["leaders"]}},
        "points": {"ring": [[10, 0, 10], [-10, 0, 10]]},
        "waves": [
            {"id": "w1", "when": {"fight_started": {"after_ms": 1000}},
             "spawn": [{"definition": "grunt", "count": 2, "at": "ring"}]},
            {"id": "w2", "when": {"wave_left": {"wave": "w1", "left": 0}}, "or_after_ms": 5000,
             "spawn": [{"definition": "grunt", "count": 3, "at": "ring"}]}
        ],
        "objectives": [{"id": "all", "kind": "defeat", "text_id": 14, "target": {"all": true}, "primary": true}],
        "source": source()
    })
}

fn broken(change: impl FnOnce(&mut Value)) -> String {
    let mut fight = battle();
    change(&mut fight);
    refusal(&fight)
}

#[test]
fn a_well_formed_fight_loads_with_its_roster_in_order() {
    let fight = parse(&battle());
    let keys: Vec<&str> = fight.roster.iter().map(|slot| slot.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "chief", "w1.0.0.0", "w1.0.0.1", "w2.0.0.0", "w2.0.0.1", "w2.0.0.2"
        ]
    );
    assert!(fight.roster[0].start && !fight.roster[1].start);
    assert!(fight.roster[0].tags.iter().any(|t| t == "actor:chief"));
    assert!(fight.roster[0].tags.iter().any(|t| t == "boss"));
    assert!(fight.roster[1].tags.iter().any(|t| t == "wave:w1"));
    assert_ne!(fight.roster[1].spot, fight.roster[2].spot, "wave skipped every other spawn");
    assert_eq!(fight.knockouts(), 10, "a battle allows ten knockouts");
    // Guids are one block per fight: the door, then the roster.
    assert_eq!(fight.guid(Some(0)), fight.guid(None) + 1);
    assert_ne!(
        fight.guid(None) >> 8,
        parse(&{
            let mut other = battle();
            other["id"] = json!(501);
            other
        })
        .guid(None)
            >> 8
    );
}

#[test]
fn traveler_effects_reject_unbound_sources_and_missing_targets() {
    let message = broken(|f| {
        f["actors"]["traveler"] = json!({"definition":"grunt", "side":"ally", "at":[0,0,1],
            "pose":{"effect":15223, "effect_from":"absent"}});
    });
    assert!(message.contains("/actors/traveler/pose/effect_from"), "{message}");
    let message = broken(|f| {
        f["script"] = json!([{"id":"burst", "when":{"fight_started":{"after_ms":0}},
            "once":true, "do":[{"effect":{"id":15972}}]}]);
    });
    assert!(message.contains("/on: effect needs an actor tag"), "{message}");
    let message = broken(|f| {
        f["script"] = json!([{"id":"cast", "when":{"fight_started":{"after_ms":0}},
            "once":true, "do":[{"on":"actor:chief", "effect":{"id":5332, "attach":"false"}}]}]);
    });
    assert!(message.contains("effect attach must be a boolean"), "{message}");
}

#[test]
fn an_idle_route_needs_two_ends_in_this_fight() {
    for points in [None, Some(json!([[0, 0, 1]]))] {
        let reason = broken(|f| {
            f["actors"]["chief"]["behaviour"] = json!({"stance": {"move": "route", "id": "trail"}});
            if let Some(points) = points { f["points"]["trail"] = points; }
        });
        assert!(reason.contains("patrol route"), "{reason}");
    }
}

fn flight_fight() -> Value {
    let mut file = battle();
    file["kind"] = json!("dungeon");
    file["waves"] = json!([]);
    file["actors"]["chief"]["behaviour"] = json!({"notice": 5, "rules": [
        {"id":"engage", "when":{"engaged":{}}, "once":true, "do":[{"signal":{"name":"engaged"}}]}
    ]});
    file["actors"]["runner"] = json!({"definition":"captive", "at":[0,0,0],
        "flee":{"route":"flight","speed":4,"until":"engaged","animation":2100}});
    file["points"]["flight"] = json!([[0,0,0],[0.75,0,0],[0.75,0,0.75],[0,0,0.75],[0,0,0]]);
    file["script"] = json!([{"id":"coach", "when":{"signal":{"name":"engaged"}}, "once":true,
        "do":[{"phase":{"n":1}}, {"on":"actor:runner","animation":{"id":5021}}]}]);
    file
}

#[test]
fn flight_requires_a_moving_ally_and_valid_coaching_conditions() {
    for (key, value) in [
        ("route", json!("missing")), ("speed", json!(0)), ("speed", json!(21)),
        ("until", json!("")), ("animation", json!(-1)),
    ] {
        let mut file = flight_fight();
        file["actors"]["runner"]["flee"][key] = value;
        assert!(refusal(&file).contains("/actors/runner/flee"), "{key}");
    }
    let mut file = flight_fight();
    file["actors"]["runner"]["side"] = json!("enemy");
    assert!(refusal(&file).contains("/actors/runner/flee"));
    let mut file = flight_fight();
    file["points"]["flight"] = json!([[0,0,0],[0,1,0]]);
    assert!(refusal(&file).contains("/actors/runner/flee/route"));
    let mut file = flight_fight();
    file["script"][0]["if"] = json!([{"player_health_below":101}]);
    assert!(refusal(&file).contains("/script/0/if"));
}

#[test]
fn flight_rounds_corners_and_stops_in_place_for_the_engagement_script() {
    let file = flight_fight();
    let def = parse(&file);
    let runner = def.guid(Some(1));
    let (dir, mut engine) = engine_with(&[file]);
    let body = |packets: &[Vec<u8>]| {
        let packet = packets.iter().find(|p| p.starts_with(&[35, 0, 2, 0])
            && p[4..12] == runner.to_le_bytes()).unwrap();
        osfr_tools::startup_world::parse_add_npc(packet).unwrap()
    };
    let moved = |p: &Vec<u8>| p.starts_with(&[125, 0]) && p[2..10] == runner.to_le_bytes();
    let arrival = enter(&mut engine, 500, 1000);
    assert_eq!(body(&arrival).stand_animation_id, 2100);
    for (now, x, z) in [(1250, 0.75, 0.25), (1500, 0.25, 0.75), (1750, 0., 0.), (2000, 0.75, 0.25)] {
        let packets = engine.tick([0.; 3], BRAWLER, now).unwrap().replies;
        let packet = packets.iter().find(|p| moved(p)).expect("runner moved");
        let at = |offset: usize| f32::from_le_bytes(packet[offset..offset + 4].try_into().unwrap());
        assert_eq!((at(10), at(18)), (x, z));
    }
    let mut contact = engine.tick([0., 0., 30.], BRAWLER, 2125).unwrap().replies;
    let next = engine.tick([0.; 3], BRAWLER, 2250).unwrap().replies;
    assert!(!next.iter().any(moved));
    contact.extend(next);
    let animations = contact.iter().filter(|p| p.starts_with(&[35, 0, 8, 0])
        && p[4..12] == runner.to_le_bytes())
        .map(|p| (i32::from_le_bytes(p[12..16].try_into().unwrap()), p[20])).collect::<Vec<_>>();
    assert_eq!(animations, [(1, 1), (5021, 0)], "stand before coaching");
    let reload = body(&engine.on_zone_ready(BRAWLER, 2300).unwrap().replies);
    assert_eq!(reload.position[..3], [0.75, 0., 0.75]);
    assert_eq!(reload.stand_animation_id, 1);
    let later = engine.tick([0.; 3], BRAWLER, 3000).unwrap().replies;
    assert!(!later.iter().any(moved));
    assert!(director::Run::restore(&def, &engine.fight_run().unwrap().save(), 4000).is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn coaching_checks_the_living_players_current_health_and_energy() {
    let mut file = flight_fight();
    file["script"] = json!([
        {"id":"heal", "when":{"every":{"ms":250,"first_ms":250}}, "once":true,
         "if":[{"player_health_below":50}], "do":[{"on":"actor:runner","animation":{"id":5021}}]},
        {"id":"cast", "when":{"every":{"ms":250,"first_ms":250}}, "once":true,
         "if":[{"full_energy":true}], "do":[{"on":"actor:runner","animation":{"id":5022}}]}
    ]);
    let (dir, mut engine) = engine_with(&[file]);
    enter(&mut engine, 500, 1000);
    let runner = engine.fight_run().unwrap().definition().guid(Some(1));
    let skill = serde_json::from_value(json!({"slot":1, "definition_id":62000, "name_id":1,
        "icon_id":1, "min_level":1, "cooldown_ms":0, "heal":1, "energy_cost":20})).unwrap();
    engine.job_ability(&skill, 0, [0.; 3], BRAWLER, 1100).unwrap();
    engine.receive_arena_damage(engine.player_health().1 / 2, 1200);
    let cues = |engine: &mut EncounterEngine, now| {
        engine.tick([0.; 3], BRAWLER, now).unwrap().replies.iter()
            .filter(|p| p.starts_with(&[35, 0, 8, 0]) && p[4..12] == runner.to_le_bytes() && p[20] == 0)
            .map(|p| i32::from_le_bytes(p[12..16].try_into().unwrap())).collect::<Vec<_>>()
    };
    assert!(cues(&mut engine, 1250).is_empty());
    engine.receive_arena_damage(engine.player_health().0 - 1, 1400);
    assert_eq!(cues(&mut engine, 1500), [5021]);
    engine.restore_player_energy_percent(100);
    assert_eq!(cues(&mut engine, 1750), [5022]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_scripted_animation_needs_an_actor_and_a_positive_slot() {
    for (step, reason) in [
        (json!({"animation":{"id":5021}}), "animation needs an actor tag"),
        (json!({"animation":{"id":0},"on":"actor:chief"}), "animation needs a positive id"),
        (json!({"animation":{"id":4294967297_u64},"on":"actor:chief"}), "animation needs a positive id"),
    ] {
        let message = broken(|f| {
            f["script"] = json!([{"id":"call", "when":{"fight_started":{}}, "once":true, "do":[step]}]);
        });
        assert!(message.contains(reason), "{message}");
    }
}

#[test]
fn a_jump_needs_a_real_rail_and_a_bounded_arc() {
    for (end, span, height) in [(0, 5, 2), (12, 0, 2), (12, 5, 20)] {
        let error = broken(|f| f["place"]["jump_rail"] = json!({
            "from": [0, 0, 0], "to": [end, 0, 0], "span": span, "height": height
        }));
        assert!(error.contains("/place/jump_rail"), "{error}");
    }
}

#[test]
fn an_arena_barrier_needs_a_real_actor_and_cannot_seal_the_spawn() {
    for key in ["absent", "chief"] {
        let error = broken(|f| {
            f["place"]["arrive"] = if key == "chief" { json!([2, 2, 2]) } else { json!([8, 2, 2]) };
            f["place"]["rooms"] = json!([{"id":"gate", "box":[0,0,0,5,5,5], "blocked_by":key}]);
        });
        assert!(error.contains("/place/rooms/0/blocked_by"), "{error}");
    }
}

#[test]
fn a_drop_cannot_land_in_itself_or_another_drop() {
    for x in [2, 12] {
        let error = broken(|f| f["place"]["rooms"] = json!([
            {"id":"first", "box":[0,0,0,5,5,5], "landing":{"at":[x,2,2], "heading":[1,0,0]}},
            {"id":"second", "box":[10,0,0,15,5,5], "landing":{"at":[27,2,2], "heading":[1,0,0]}}
        ]));
        assert!(error.contains("/place/rooms/0/landing"), "{error}");
    }
}

#[test]
fn an_unknown_tag_is_refused_with_its_pointer() {
    let error = broken(|f| f["objectives"][0]["target"] = json!({"tag": "nobody"}));
    assert!(
        error.contains("/objectives/0/target/tag") && error.contains("unknown tag 'nobody'"),
        "{error}"
    );
    let error = broken(|f| {
        f["script"] =
            json!([{"id": "r", "when": {"tag_dead": {"tag": "ghosts"}}, "do": [{"win": {}}]}]);
    });
    assert!(
        error.contains("/script/0/when") && error.contains("unknown tag 'ghosts'"),
        "{error}"
    );
    let error = broken(|f| f["actors"]["chief"]["guarded_by"] = json!("sentries"));
    assert!(
        error.contains("guarded_by") && error.contains("sentries"),
        "{error}"
    );
    let error = broken(|f| {
        f["script"] = json!([{"id": "r", "when": {"clock": {"ms": 1000}}, "do": [{"wake": {"tag": "sleepers"}}]}]);
    });
    assert!(
        error.contains("/script/0/do/0") && error.contains("sleepers"),
        "{error}"
    );
}

#[test]
fn an_objective_nobody_can_finish_is_refused() {
    // A dormant actor nothing wakes.
    let error = broken(|f| f["actors"]["chief"]["dormant"] = json!(true));
    assert!(
        error.contains("unreachable objective") && error.contains("chief"),
        "{error}"
    );
    // More to defeat than the fight holds.
    let error = broken(|f| f["objectives"][0]["count"] = json!(7));
    assert!(error.contains("unreachable objective"), "{error}");
    // A place that does not exist.
    let error = broken(|f| {
        f["objectives"][0] = json!({"id": "go", "kind": "reach", "target": {"point": "nowhere"}});
    });
    assert!(
        error.contains("unreachable objective") && error.contains("nowhere"),
        "{error}"
    );
    // A ward that enemies could be told to defeat.
    let error = broken(|f| {
        f["objectives"][0] =
            json!({"id": "hold", "kind": "defend", "target": {"actor": "chief"}, "ms": 5000});
    });
    assert!(
        error.contains("unreachable objective") && error.contains("ally"),
        "{error}"
    );
    // Only bonus goals: the fight could never end.
    let error = broken(|f| f["objectives"][0]["bonus"] = json!(true));
    assert!(error.contains("primary"), "{error}");
}

#[test]
fn a_wave_that_cannot_fire_is_refused() {
    let error = broken(|f| f["waves"][1]["when"] = json!({"wave_left": {"wave": "w9"}}));
    assert!(
        error.contains("/waves/1/when") && error.contains("unknown wave 'w9'"),
        "{error}"
    );
    // Two waves that wait on each other.
    let error = broken(|f| f["waves"][0]["when"] = json!({"wave_left": {"wave": "w2"}}));
    assert!(error.contains("can never fire"), "{error}");
    // No trigger and no rule that spawns it.
    let error = broken(|f| {
        f["waves"][0].as_object_mut().unwrap().remove("when");
        f["waves"][1]["when"] = json!({"clock": {"ms": 4000}});
    });
    assert!(error.contains("wave 'w1' can never fire"), "{error}");
    // The same wave is fine once a rule spawns it.
    let mut fight = battle();
    fight["waves"][0].as_object_mut().unwrap().remove("when");
    fight["script"] = json!([{"id": "go", "when": {"clock": {"ms": 2000}}, "do": [{"spawn_wave": {"id": "w1"}}]}]);
    parse(&fight);
}

#[test]
fn dormant_wave_slots_share_the_fight_guid_block_and_count_toward_capacity() {
    let mut f = battle();
    f["waves"][0]["repeat"] = json!({"times": 31, "every_ms": 1000});
    // One chief, 31 files of eight, then six: the last nonzero low byte.
    f["waves"][0]["spawn"][0]["count"] = json!(8);
    f["waves"][1]["spawn"][0]["count"] = json!(6);
    let fight = parse(&f);
    let last = fight.roster.len() - 1;
    assert_eq!(fight.guid(Some(last)), fight.guid(None) | u64::from(u8::MAX));
    assert!(!fight.roster[last].start);
    f["waves"][1]["spawn"][0]["count"] = json!(7);
    assert!(refusal(&f).contains("/actors: a fight holds"));
}

#[test]
fn limits_and_loops_are_refused() {
    let error = broken(|f| f["waves"][0]["spawn"][0]["count"] = json!(33));
    assert!(error.contains("count"), "{error}");
    let error = broken(|f| f["waves"][0]["repeat"] = json!({"times": 33, "every_ms": 1000}));
    assert!(error.contains("repeat"), "{error}");
    let error = broken(|f| f["waves"][0]["repeat"] = json!({"times": 2, "every_ms": 100}));
    assert!(error.contains("repeat"), "{error}");
    let error = broken(|f| {
        f["script"] =
            json!([{"id": "r", "when": {"every": {"ms": 50}}, "do": [{"signal": {"name": "x"}}]}]);
    });
    assert!(error.contains("250"), "{error}");
    // A rule that raises the signal that starts it, with nothing to slow it down.
    let looping = |extra: Value| {
        let mut fight = battle();
        let mut rule = json!({"id": "r", "when": {"signal": {"name": "again"}}, "do": [{"signal": {"name": "again"}}]});
        rule.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        fight["script"] = json!([rule]);
        try_parse(&fight)
    };
    let error = looping(json!({})).unwrap_err();
    assert!(error.contains("cooldown"), "{error}");
    looping(json!({"cooldown_ms": 1000})).unwrap();
    looping(json!({"once": true})).unwrap();
    let error = broken(|f| {
        f["script"] = json!([{"id": "r", "when": {"clock": {"ms": 1}}, "do": [{"dance": {}}]}]);
    });
    assert!(error.contains("unknown action 'dance'"), "{error}");
    let error = broken(|f| f["source"] = json!([{"kind": "wiki", "evidence": "a page"}]));
    assert!(error.contains("/source"), "{error}");
    let error = broken(|f| f["surprise"] = json!(1));
    assert!(error.contains("surprise"), "{error}");
}

#[test]
fn target_radius_must_be_bounded_even_on_unused_kinds() {
    for radius in [-0.1, 5.1] {
        let error = broken(|f| f["kinds"]["crate"]["target_radius"] = json!(radius));
        assert!(error.contains("/kinds/crate/target_radius"), "{error}");
    }
}

fn enemy_hp(engine: &EncounterEngine, guid: u64) -> u32 {
    engine
        .state()
        .active
        .as_ref()
        .unwrap()
        .enemies
        .iter()
        .find(|s| s.guid == guid)
        .unwrap()
        .health
}

fn guardian_fight(percent: u32) -> Value {
    let mut file = battle();
    file["waves"] = json!([]);
    file["actors"] = json!({
        "chief": {"definition":"chief", "at":[0,0,0], "max_health":2000,
            "protection":{"tag":"greater", "damage_percent":percent}},
        "first": {"definition":"grunt", "at":[0,0,1], "max_health":1, "tags":["greater"]},
        "second": {"definition":"grunt", "at":[0,0,2], "max_health":1, "tags":["greater"]}
    });
    file
}

#[test]
fn a_guardian_ward_needs_a_distinct_enemy_and_less_than_full_damage() {
    for file in [
        guardian_fight(100),
        {
            let mut file = guardian_fight(0);
            file["actors"]["chief"]["tags"] = json!(["greater"]);
            file
        },
    ] {
        assert!(refusal(&file).contains("/actors/chief/protection"));
    }
}

#[test]
fn a_full_ward_stops_melee_and_skills_until_the_last_live_guardian_falls() {
    let mut file = guardian_fight(0);
    // Neither a waiting guard nor an ally sharing the tag keeps the shield up.
    file["actors"]["waiting"] = json!({"definition":"grunt", "at":[0,0,4],
        "tags":["greater"], "dormant":true});
    file["actors"]["witness"] = json!({"definition":"captive", "at":[0,0,5], "tags":["greater"]});
    file["objectives"][0]["target"] = json!({"actor":"chief"});
    let (dir, mut engine) = engine_with(&[file]);
    engine.set_player_guid(8);
    enter(&mut engine, 500, 1_000);
    let def = engine.fight_run().unwrap().definition();
    let [chief, first, second] = [0, 1, 2].map(|i| def.guid(Some(i)));
    let shielded = |e: &EncounterEngine| e.standing_enemies().into_iter().find(|s| s.0 == chief).unwrap().2;
    let hp = enemy_hp(&engine, chief);
    let skill = serde_json::from_value(json!({"slot":1, "definition_id":62000, "name_id":1,
        "icon_id":1, "min_level":1, "cooldown_ms":0, "damage_multiplier":2.0})).unwrap();
    let blocked = |packets: &[Vec<u8>]| {
        let hit = packets.iter().find(|p| p.starts_with(&[32, 0, 7, 0])
            && p[20..28] == chief.to_le_bytes()).expect("the shield absorbed a real strike");
        assert_eq!(hit[28..32], 0_u32.to_le_bytes());
    };
    assert!(shielded(&engine));
    blocked(&engine.attack(chief, [0.; 3], BRAWLER, 0, 2_000).unwrap().replies);
    // The self-centred toolbar basic picks the nearest vulnerable enemy instead.
    engine.handle(&gateway_packets::melee(8), 8, [0.; 3], BRAWLER, 3_000).unwrap();
    assert_eq!(enemy_hp(&engine, first), 0);
    assert!(shielded(&engine));
    blocked(&engine.job_ability(&skill, chief, [0.; 3], BRAWLER, 4_000).unwrap().replies);
    assert_eq!(enemy_hp(&engine, chief), hp);
    engine.attack(second, [0.; 3], BRAWLER, 0, 5_000).unwrap();
    assert!(!shielded(&engine), "the killing action drops the ward, without a tick");
    engine.job_ability(&skill, chief, [0.; 3], BRAWLER, 6_000).unwrap();
    assert!(hp - enemy_hp(&engine, chief) > 1, "no lingering one-point cap");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn healing_tether_attaches_to_the_patient_without_making_it_immune() {
    let mut file = guardian_fight(100);
    file["actors"].as_object_mut().unwrap().remove("second");
    file["actors"]["chief"]["protection"]["effect"] = json!(15860);
    file["actors"]["chief"]["protection"]["effect_on_recipient"] = json!(true);
    let (dir, mut engine) = engine_with(&[file]);
    let arrival = enter(&mut engine, 500, 1_000);
    let def = engine.fight_run().unwrap().definition();
    let [chief, source] = [0, 1].map(|i| def.guid(Some(i)));
    assert!(arrival.iter().any(|p| p.starts_with(&[35, 0, 41, 0])
        && p[4..12] == chief.to_le_bytes() && p[16..20] == 15860_i32.to_le_bytes()
        && p[20..28] == source.to_le_bytes()));
    let before = enemy_hp(&engine, chief);
    engine.attack(chief, [0.; 3], BRAWLER, 0, 2_000).unwrap();
    assert!(before - enemy_hp(&engine, chief) > 1);
    let gone = engine.attack(source, [0.; 3], BRAWLER, 0, 3_000).unwrap();
    assert!(gone.replies.iter().any(|p| p.starts_with(&[35, 0, 42, 0]) && p[4..12] == chief.to_le_bytes()));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Battle 500 gets a door in the world: only a battle with an entrance can be shared.
fn open_gate(dir: &std::path::Path, engine: &mut EncounterEngine) {
    let battles = dir.join("field_battles.json");
    std::fs::write(&battles, r#"{"schema_version":1,"battles":[]}"#).unwrap();
    std::fs::write(dir.join("entrances.json"), json!({
        "schema_version":1, "job_switch_text_id":1, "closed_text_id":1,
        "fight_menu":{"event_id":1,"icon_id":1,"name_id":1,"entry_type":1},
        "scenes":[], "entrances":[{"id":"gate","kind":"door","title":"Gate","guid":8800,
            "encounter_id":500,"fight":500,"name":"Gate","name_id":1,"model_id":3,
            "scale":1,"at":[0,0,0],"heading":0,"roam":0}]
    }).to_string()).unwrap();
    engine.load_field_battles(&battles).unwrap();
}

#[test]
fn guardian_beams_and_immunity_follow_zone_reload_and_group_join() {
    let mut file = guardian_fight(0);
    file["actors"]["chief"]["protection"]["effect"] = json!(5574);
    let (dir, mut host) = engine_with(&[file]);
    open_gate(&dir, &mut host);
    let mut guest = host.clone();
    let arrival = enter(&mut host, 500, 1_000);
    let def = host.fight_run().unwrap().definition();
    let [chief, first, second] = [0, 1, 2].map(|i| def.guid(Some(i)));
    let beams = |packets: &[Vec<u8>]| packets.iter().filter(|p| p.starts_with(&[35, 0, 41, 0])
        && p[16..20] == 5574_i32.to_le_bytes() && p[20..28] == chief.to_le_bytes())
        .map(|p| u64::from_le_bytes(p[4..12].try_into().unwrap())).collect::<Vec<_>>();
    assert_eq!(beams(&arrival), [first, second]);
    host.attack(first, [0.; 3], BRAWLER, 0, 2_000).unwrap();
    // Instanced battles return to the gate on full logout; a zone reload keeps the run.
    assert_eq!(beams(&host.on_zone_ready(BRAWLER, 3_000).unwrap().replies), [second]);
    assert!(host.standing_enemies().iter().any(|s| s.0 == chief && s.2));

    let mut arena = host.open_arena(8).unwrap();
    guest.begin(500, home(), BRAWLER).unwrap();
    assert!(guest.enter_arena(&arena, 9));
    assert_eq!(beams(&guest.on_zone_ready(BRAWLER, 3_000).unwrap().replies), [second]);
    let hp = enemy_hp(&guest, chief);
    guest.attack(chief, [0.; 3], BRAWLER, 0, 4_000).unwrap();
    assert_eq!(enemy_hp(&guest, chief), hp);
    let ko = guest.attack(second, [0.; 3], BRAWLER, 0, 5_000).unwrap();
    assert!(ko.replies.iter().any(|p| p.starts_with(&[35, 0, 42, 0]) && p[4..12] == second.to_le_bytes()));
    guest.leave_arena(&mut arena);
    assert!(host.enter_arena(&arena, 8));
    host.attack(chief, [0.; 3], BRAWLER, 0, 6_000).unwrap();
    assert!(enemy_hp(&host, chief) < hp);
    host.leave_arena(&mut arena);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pacing_clears_guardians_before_an_immune_chief() {
    let mut file = guardian_fight(0);
    file["actors"]["chief"]["max_health"] = json!(1);
    let (dir, engine) = engine_with(&[file]);
    let clear = engine.simulate_clear(500, 1, BRAWLER, &[], home()).unwrap();
    assert_eq!(clear.end, osfr_tools::encounter::sim::SimEnd::Won);
    std::fs::remove_dir_all(dir).unwrap();
}

fn venomous_frogs() -> EncounterEngine {
    let mut engine = EncounterEngine::load(&content(), None).unwrap();
    engine.load_field_battles(&content().join("field_battles.json")).unwrap();
    engine.set_player_job(BRAWLER, 20);
    engine.set_player_guid(8);
    engine
}

#[test]
fn venomous_frogs_island_starter_credits_only_the_two_hostile_kinds() {
    let mut engine = venomous_frogs();
    let starter = engine.entrances().unwrap().entrances.iter()
        .find(|row| row.guid == 100003100033).unwrap();
    assert_eq!(starter.encounter_id, 13116);
    assert_eq!(starter.at, [-1798., -32.213, 1083.]);
    let (fight, open) = engine.entrance(starter.guid).unwrap();
    assert!(open);
    assert_eq!(fight, 14106);
    let zone = engine.begin(fight, home(), BRAWLER).unwrap().zoning.unwrap();
    assert_eq!((zone.zone_id, zone.name.as_str()), (1249, "bs_random_encounter_01"));
    engine.on_zone_ready(BRAWLER, 0).unwrap();
    assert!(engine.standing_enemies().is_empty());
    let mut kills = Vec::new();
    let mut position = zone.position;
    for now in (100..=180_000).step_by(100) {
        engine.tick(position, BRAWLER, now).unwrap();
        if engine.open_exit().is_some() {
            break;
        }
        if let Some((guid, at, _)) = engine.standing_enemies().first().copied() {
            position = at;
            let hit = engine.attack(guid, at, BRAWLER, 0, now).unwrap();
            for kill in hit.kills {
                assert_eq!((kill.fight, kill.zone), (Some(14106), 1249));
                kills.push(kill.kind);
            }
        }
    }
    assert!(engine.open_exit().is_some(), "hostiles alone must open the exit");
    assert_eq!(kills.iter().filter(|&&kind| kind == 1410602).count(), 6);
    assert_eq!(kills.iter().filter(|&&kind| kind == 1410603).count(), 14);
    assert_eq!(kills.len(), 20);
}

#[test]
fn venomous_frogs_croaker_stops_only_the_nearby_clickers_current_poison() {
    let mut host = venomous_frogs();
    // Level 20 Resilience heals 1% on every hit, masking the initial toxin damage.
    host.set_player_job(BRAWLER, 19);
    let arrival = enter(&mut host, 14106, 0);
    let def = host.fight_run().unwrap().definition();
    let actor = |key: &str| {
        let i = def.roster.iter().position(|s| s.key == key).unwrap();
        (def.guid(Some(i)), def.roster[i].spot)
    };
    let (croaker, at) = actor("croaker");
    let (friendly, other) = actor("friendly");
    let mut hover = vec![35, 0, 12, 0, 1, 0, 0, 0];
    hover.extend(croaker.to_le_bytes());
    hover.extend([1, 17, 0]);
    assert!(arrival.contains(&hover));
    let now = (100..=15_000).step_by(100).find(|&t| {
        host.tick(at, BRAWLER, t).unwrap();
        host.has_status(8, "poison", t)
    }).expect("an actual frog hit must poison the player");
    assert!(host.player_health().0 < host.player_health().1);
    let goal = host.fight_run().unwrap().goal("waves").unwrap();
    assert_eq!((goal.1, goal.2), (0, 20));
    host.handle(&click(friendly), 8, other, BRAWLER, now).unwrap();
    let far = [at[0] + 3.5, at[1], at[2]];
    host.handle(&click(croaker), 8, far, BRAWLER, now).unwrap();
    assert!(host.has_status(8, "poison", now));

    // Both members start with the same hit. Tick only their personal effects
    // between shared enemy swings; the uncured member must still take damage.
    let mut guest = host.clone();
    guest.set_player_guid(9);
    let mut arena = host.open_arena(8).unwrap();
    arena.members.insert(9);
    assert!(host.enter_arena(&arena, 8));
    assert!(host.apply_status(8, "bleed", 5000, now, &mut Default::default()));
    let hp = host.player_health().0;
    let cure = host.handle(&click(croaker), 8, at, BRAWLER, now).unwrap();
    assert!(cure.kills.is_empty() && cure.facts.is_empty() && cure.rewards.is_empty());
    assert!(!host.has_status(8, "poison", now));
    assert!(host.has_status(8, "bleed", now));
    assert_eq!(host.player_health().0, hp);
    assert_eq!(host.fight_run().unwrap().goal("waves"), Some(goal));
    let clean = host.handle(&click(croaker), 8, at, BRAWLER, now).unwrap();
    assert!(!clean.changed && clean.rewards.is_empty());
    host.tick(at, BRAWLER, now + 1000).unwrap();
    assert_eq!(host.player_health().0, hp);
    host.leave_arena(&mut arena);
    assert!(guest.enter_arena(&arena, 9));
    guest.tick(at, BRAWLER, now + 1000).unwrap();
    assert!(guest.has_status(9, "poison", now + 1000));
    assert!(guest.player_health().0 < hp);
    guest.leave_arena(&mut arena);

    assert!(host.enter_arena(&arena, 8));
    host.receive_arena_damage(1, now + 1100);
    assert_eq!(host.player_health().0, hp - 1);
    assert!(host.apply_status(8, "poison", 4000, now + 1100, &mut Default::default()));
    host.handle(&click(croaker), 8, at, BRAWLER, now + 1100).unwrap();
    assert!(!host.has_status(8, "poison", now + 1100));
}

#[test]
fn hive_bars_belong_to_enemies_and_only_the_tunnels_get_the_red_arrow() {
    let mut engine = EncounterEngine::load(&content(), None).unwrap();
    let packets = enter(&mut engine, 13003, 1_000);
    let mut marked = 0;
    let mut ordinary = 0;
    for packet in packets.iter().filter(|p| p.starts_with(&[35, 0, 2, 0])) {
        let spawn = osfr_tools::startup_world::parse_add_npc(packet).unwrap();
        let hp = packets.iter().any(|p| p.starts_with(&[35, 0, 5, 0]) && p[4..12] == packet[4..12]);
        assert_eq!(spawn.unknown_flag_41, u8::from(hp), "{}", spawn.npc_name);
        let scale = if hp { engine.wire_data().enemy_name_scale } else { 0.0 };
        assert_eq!(spawn.name_scale, scale, "{}", spawn.npc_name);
        let arrows = packets.iter().filter(|p| p.starts_with(&[35, 0, 41, 0])
            && p[4..12] == packet[4..12] && p[16..20] == 16391_i32.to_le_bytes()).count();
        if spawn.model_id == 1906 {
            assert!(hp);
            assert_eq!(arrows, 1);
            marked += 1;
        } else {
            assert_eq!(arrows, 0);
            ordinary += usize::from(hp);
        }
    }
    assert_eq!(marked, 2);
    assert!(ordinary > 0);
}

#[test]
fn each_bixie_pair_emerges_with_one_spray_from_the_mouth_not_the_back_wall() {
    for key in ["tunnel_1", "tunnel_2"] {
        let mut engine = EncounterEngine::load(&content(), None).unwrap();
        let arrival = enter(&mut engine, 13003, 1000);
        engine.toggle_god();
        let fight = engine.fight_run().unwrap().definition();
        let i = fight.roster.iter().position(|s| s.key == key).unwrap();
        let guid = fight.guid(Some(i));
        let at = fight.roster[i].spot;
        let body = arrival.iter().find(|p| p.starts_with(&[35, 0, 2, 0])
            && p[4..12] == guid.to_le_bytes()).unwrap();
        let [fx, _, fz, _] = osfr_tools::startup_world::parse_add_npc(body).unwrap().rotation;
        let honey = |p: &&Vec<u8>| p.starts_with(&[35, 0, 16, 0]) && p[20..24] == 16303_i32.to_le_bytes();
        assert!(!arrival.iter().any(|p| honey(&p)));
        let mut batches = 0;
        for step in 1..=40 {
            let packets = engine.tick(at, BRAWLER, 1000 + 500 * step).unwrap().replies;
            let drones: Vec<_> = packets.iter().filter(|p| p.starts_with(&[35, 0, 2, 0])
                && p[16..20] == 220_i32.to_le_bytes()).collect();
            let mut sprays = packets.iter().filter(honey);
            if drones.is_empty() {
                assert!(sprays.next().is_none(), "{key}: empty or suppressed summon");
                continue;
            }
            batches += 1;
            assert_eq!(drones.len(), 2);
            let spray = sprays.next().expect("honey on emergence");
            assert!(sprays.next().is_none());
            assert_eq!(spray[4..12], guid.to_le_bytes());
            assert_eq!(spray[32..44], [0; 12], "actor-relative, not world XYZ");
            let casts = packets.iter().filter(|p| p.starts_with(&[35, 0, 8, 0])
                && p[4..12] == guid.to_le_bytes()).map(|p| i32::from_le_bytes(p[12..16].try_into().unwrap()));
            assert!(casts.eq([2001]), "{key}: use the actual tunnel clip");
            let mut sides = Vec::new();
            for drone in drones {
                let [x, y, z, _] = osfr_tools::startup_world::parse_add_npc(drone).unwrap().position;
                // The second mound's pivot is buried. A drop beside its mouth lands
                // at 82.85, not on the overlapping rock underneath at 81.6.
                let lip = if key == "tunnel_2" { 82.85 } else { 80.1 };
                assert!((y - lip).abs() < 0.2, "{key}: drone missed the lip at {y}");
                let (dx, dz) = (x - at[0], z - at[2]);
                assert!((1.6..1.9).contains(&(dx * fx + dz * fz)), "{key}: behind the opening");
                sides.push(dx * fz - dz * fx);
            }
            assert!(sides[0] * sides[1] < 0.0 && sides.iter().all(|s| s.abs() < 0.8));
        }
        assert_eq!(batches, 1, "{key}: both live so no second pair");
        let reload = engine.on_zone_ready(BRAWLER, 21500).unwrap();
        assert!(!reload.replies.iter().any(|p| honey(&p)), "no cast on rejoin");
    }
}

#[test]
fn bixie_tunnel_click_and_basic_reach_the_rim_but_not_beyond_it() {
    let mut engine = EncounterEngine::load(&content(), None).unwrap();
    enter(&mut engine, 13003, 1_000);
    let reach = engine.kit_of(BRAWLER).unwrap().0.slot(0).unwrap().range;
    // Native run 20261212T225557Z: the refused 26/8 at 253426 ms and the successful
    // slot 0 at 296726 ms, relative to the two tunnel origins (including the slope).
    for (key, [dx, dy, dz], now) in [
        ("tunnel_1", [-4.9313, -0.4061, -2.1958], 2_000),
        ("tunnel_2", [-0.6264, -0.7405, 4.6569], 4_000),
    ] {
        let fight = engine.fight_run().unwrap().definition();
        let i = fight.roster.iter().position(|s| s.key == key).unwrap();
        let guid = fight.guid(Some(i));
        let [x, y, z] = fight.roster[i].spot;
        let far = [x + reach + fight.roster[i].target_radius + 0.1, y, z];
        let edge = [x + dx, y + dy, z + dz];
        let hp = enemy_hp(&engine, guid);
        let click = gateway_packets::interact(guid);
        let attack = if key == "tunnel_1" {
            gateway_packets::select(guid, 103)
        } else {
            gateway_packets::melee(8)
        };
        let refused = engine.handle(&click, 8, far, BRAWLER, now).unwrap();
        assert_eq!(refused.feedback.as_deref(), Some("Move closer to attack."));
        engine.handle(&attack, 8, far, BRAWLER, now).unwrap();
        assert_eq!(enemy_hp(&engine, guid), hp);

        let menu = engine.handle(&click, 8, edge, BRAWLER, now).unwrap();
        assert!(menu.replies.iter().any(|p| p.starts_with(&[26, 0, 9, 0])));
        engine.handle(&attack, 8, edge, BRAWLER, now).unwrap();
        assert!(enemy_hp(&engine, guid) < hp, "{key} from {edge:?}");
    }
}

fn assert_death_burst(replies: &[Vec<u8>], guid: u64, effect: i32, killed: bool) {
    let mut removals = replies.iter().enumerate().filter(|(_, p)| {
        p.starts_with(&[35, 0, 3, 0, 1, 0]) && p[6..14] == guid.to_le_bytes()
    });
    let mut bursts = replies.iter().enumerate().filter(|(_, p)| {
        p.starts_with(&[35, 0, 16, 0]) && p[4..12] == guid.to_le_bytes()
            && p[20..24] == effect.to_le_bytes()
    });
    if killed {
        let (removed, removal) = removals.next().expect("graceful removal");
        let (played, burst) = bursts.next().expect("destruction burst");
        assert_eq!(removal[23..27], [0; 4], "inline effect doubles the warm burst");
        assert!(played > removed, "removal clears earlier bursts");
        assert_eq!(burst[32..44], [0; 12], "world XYZ drops the cold burst");
    }
    assert!(removals.next().is_none(), "early or duplicate removal of {guid}");
    assert!(bursts.next().is_none(), "early or duplicate burst on {guid}");
}

#[test]
fn bixie_tunnels_survive_the_filmed_opening_hits_before_the_dirt_burst() {
    use osfr_tools::encounter::kits::WeaponFacts;

    // 5_U-uAzDuR4 at 63–66 s and 105–108 s. Compare the overhead bar, not an inferred HP constant.
    for (key, at, opening) in [
        ("tunnel_1", [239.94, 80.23, 348.51], &[(0, 79_u32), (1, 25)][..]),
        ("tunnel_2", [195.83, 81.74, 297.31], &[(1, 44)][..]),
    ] {
        let mut engine = EncounterEngine::load(&content(), None).unwrap();
        engine.set_player_guid(77);
        engine.set_player_job(BRAWLER, 10);
        engine.equip_weapon(BRAWLER, WeaponFacts { item_id: 75040, power: 3, ..Default::default() });
        enter(&mut engine, 13003, 1000);
        let fight = engine.fight_run().unwrap().definition();
        let i = fight.roster.iter().position(|slot| slot.key == key).unwrap();
        let guid = fight.guid(Some(i));
        // A ranged super alone would still hit a misplaced tunnel. Check the
        // interaction prompt from the actual filmed spot, not the actor's origin.
        let menu = engine.handle(&gateway_packets::interact(guid), 77, at, BRAWLER, 1500).unwrap();
        assert!(menu.replies.iter().any(|p| p.starts_with(&[26, 0, 9, 0])), "{key} at {at:?}");
        let full = enemy_hp(&engine, guid);
        for (step, &(slot, percent)) in opening.iter().enumerate() {
            let hit = engine.cast_slot(slot, guid, at, BRAWLER, 2000 + 1500 * step as u64).unwrap();
            let remaining = enemy_hp(&engine, guid);
            assert!((100 * remaining / full).abs_diff(percent) <= 2, "{key} hit {step}: {remaining}/{full}");
            assert_death_burst(&hit.replies, guid, 16302, false);
        }
    }
}

/// A line of the client's own table as a notice (103).
fn notices(packets: &[Vec<u8>], text_id: i32) -> usize {
    packets.iter().filter(|p| p.starts_with(&[103, 0]) && p[2..6] == text_id.to_le_bytes()).count()
}

/// The last goal of 14091 is its chest, which a new player looked for for minutes: one minimap
/// dot leads there once shamans and trolls are down, and the claim ends the battle. With the
/// shamans down first, a line names the trolls and the next ones do not keep the player waiting.
#[test]
fn the_chest_that_ends_a_battle_gets_its_dot_when_it_can_be_claimed() {
    let mut engine = EncounterEngine::load(&content(), None).unwrap();
    let mut packets = enter(&mut engine, 14091, 1_000);
    engine.toggle_god();
    let fight = engine.fight_run().unwrap().definition();
    let guid = |key: &str| fight.guid(Some(fight.roster.iter().position(|slot| slot.key == key).unwrap()));
    let chest = guid("treasure");
    let chest_spot = fight.roster.iter().find(|slot| slot.key == "treasure").unwrap().spot;
    let foes = fight.roster.iter().filter(|slot| slot.key != "treasure").count() as u32;
    let shamans = ["shaman_1", "shaman_2", "shaman_3"].map(guid);
    let dots = |packets: &[Vec<u8>]| packets.iter()
        .filter(|p| p.starts_with(&[35, 0, 10, 0, 1, 0, 0, 0]) && p[8..16] == chest.to_le_bytes()).count();
    // Too early, the click is told why, and a hammered button is not told every time.
    for (at, answers) in [(1_100, 1), (1_200, 0), (2_700, 1)] {
        let told = engine.handle(&gateway_packets::interact(chest), 77, chest_spot, BRAWLER, at).unwrap();
        assert_eq!(notices(&told.replies, 1887), answers, "at {at}");
    }
    let (mut now, mut at, mut quiet) = (3_000, chest_spot, 0);
    while dots(&packets) == 0 {
        now += 500;
        assert!(now < 900_000, "the last guard never fell");
        packets.extend(engine.tick(at, BRAWLER, now).unwrap().replies);
        let standing = engine.standing_enemies();
        let shaman_left = standing.iter().any(|e| shamans.contains(&e.0));
        assert_eq!(notices(&packets, 1887), usize::from(!shaman_left), "once, after the last shaman");
        if let Some(foe) = standing.iter().min_by_key(|e| !shamans.contains(&e.0)) {
            (at, quiet) = (foe.1, 0);
            packets.extend(engine.attack(foe.0, at, BRAWLER, 0, now + 100).unwrap().replies);
        } else {
            quiet += 500;
            assert!(quiet <= 4_000, "nobody to fight for {quiet} ms");
        }
    }
    assert_eq!(engine.fight_run().unwrap().kills, foes, "a guard is still to come");
    packets.extend(engine.tick(at, BRAWLER, now + 500).unwrap().replies);
    assert_eq!(dots(&packets), 1);
    assert_eq!(notices(&packets, 423_069), 1, "the shield is down, said by nobody");
    assert!(!engine.fight_run().unwrap().exit_is_open());
    engine.handle(&gateway_packets::interact(chest), 77, chest_spot, BRAWLER, now + 1_000).unwrap();
    engine.tick(chest_spot, BRAWLER, now + 1_500).unwrap();
    assert!(engine.fight_run().unwrap().exit_is_open());
}

/// Only the tick's packets reach a whole group, so a line one member's hit sets off waits for it.
/// Alone it comes with the hit.
#[test]
fn a_line_set_off_by_one_member_reaches_the_group() {
    let mut file = battle();
    file["waves"] = json!([]);
    file["actors"]["chief"]["at"] = json!([0, 0, 18]);
    file["actors"]["first"] = json!({"definition": "grunt", "at": [0, 0, 2]});
    file["kinds"]["grunt"]["max_health"] = json!(1);
    file["script"] = json!([{"id": "lines", "when": {"died": {"tag": "actor:first"}}, "do": [
        {"say": {"text_id": 1887, "how": "notice_yellow"}},
        {"on": "actor:chief", "say": {"text_id": 4321, "how": "red"}}]},
        {"id": "sign", "when": {"talked": {"tag": "actor:sign"}}, "do": [
            {"say": {"text_id": 1888, "how": "notice_green"}}]}]);
    file["actors"]["sign"] = json!({"definition": "captive", "at": [2, 0, 0]});
    let (dir, mut alone) = engine_with(&[file]);
    open_gate(&dir, &mut alone);
    enter(&mut alone, 500, 1_000);
    let run = alone.fight_run().unwrap().definition();
    let [first, sign] = ["first", "sign"]
        .map(|key| run.guid(Some(run.roster.iter().position(|slot| slot.key == key).unwrap())));
    let lines = |packets: &[Vec<u8>]| {
        let spoken = packets.iter().filter(|p| p.starts_with(&[15, 0, 4, 0]) && p[12..16] == 4321_i32.to_le_bytes());
        (notices(packets, 1887), spoken.count())
    };
    let me = [0.0; 3];
    let mut pair = alone.clone();
    let arena = pair.open_arena(77).unwrap();
    assert!(pair.enter_arena(&arena, 77));
    let members = [77, 78].map(|guid| pair.arena_participant(guid, me).unwrap());
    pair.tick_shared_run(&members, 1_100);
    let hit = pair.attack(first, me, BRAWLER, 0, 2_000).unwrap().replies;
    assert_eq!(lines(&hit), (0, 0), "only the one who struck would see them");
    assert_eq!(lines(&pair.tick_shared_run(&members, 2_100)), (1, 1));
    assert_eq!(lines(&pair.tick_shared_run(&members, 2_200)), (0, 0));
    let read = pair.handle(&gateway_packets::interact(sign), 77, me, BRAWLER, 2_250).unwrap();
    assert_eq!(notices(&read.replies, 1888), 1, "a sign answers its reader");
    assert_eq!(notices(&pair.tick_shared_run(&members, 2_300), 1888), 0, "and nobody else");

    alone.tick(me, BRAWLER, 1_100).unwrap();
    assert_eq!(lines(&alone.attack(first, me, BRAWLER, 0, 2_000).unwrap().replies), (1, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn each_bixie_tunnel_bursts_once_on_the_hit_that_destroys_it() {
    check_spawner_bursts(13003, &["tunnel_1", "tunnel_2"], 16302);
}

#[test]
fn wolf_houses_burst_once_on_the_lethal_hit() {
    check_spawner_bursts(14016, &[
        "ridge_east_house", "ridge_west_house", "bridge_house", "firepit_house", "hut_house",
    ], 16364);
}

#[test]
fn cracked_claw_frog_logs_burst_once_on_the_lethal_hit() {
    check_spawner_bursts(14007, &["tunnel", "tunnel_2", "tunnel_4"], 16297);
}

#[test]
fn snarling_hedges_statues_burst_once_on_the_lethal_hit() {
    check_spawner_bursts(14042, &["statue_1", "statue_2", "statue_3", "statue_4", "statue_5", "statue_6"], 16366);
}

#[test]
fn haunted_mines_breaking_one_clutch_during_the_wiggle_spares_its_other_brood() {
    let mut engine = EncounterEngine::load(&content(), None).unwrap();
    engine.set_player_job(BRAWLER, 20);
    enter(&mut engine, 14072, 1000);
    let fight = engine.fight_run().unwrap().definition();
    let at = fight.roster.iter().find(|s| s.key == "crates1_egg1").unwrap().spot;
    engine.tick(at, BRAWLER, 2000).unwrap();
    // Both neighbouring groups started. A party breaks only the near shells before release.
    let mut replay = Replay {
        run: engine.fight_run().unwrap().clone(), now: 2000, acts: Vec::new(), plain: Vec::new(),
    };
    assert_eq!(replay.clear("crates1_eggs"), 5);
    replay.step(2000);
    assert!(replay.living("crates1_young").is_empty());
    assert_eq!(replay.living("crates2_young"), [replay.guid("crates_2")]);
    assert!(!replay.run.exit_is_open());
}

#[test]
fn haunted_mines_five_distinct_graves_burst_only_on_each_lethal_hit() {
    check_spawner_bursts(14072, &["remains_1", "remains_4", "remains_2", "remains_3", "remains_5"], 16319);
}

fn check_spawner_bursts(id: u32, keys: &[&str], effect: i32) {
    let mut engine = EncounterEngine::load(&content(), None).unwrap();
    engine.set_player_job(BRAWLER, 20);
    enter(&mut engine, id, 1_000);
    engine.set_player_guid(8);
    let mut now = 1_000;
    for &key in keys {
        let fight = engine.fight_run().unwrap().definition();
        let i = fight.roster.iter().position(|s| s.key == key).unwrap();
        let guid = fight.guid(Some(i));
        let slot = &fight.roster[i];
        let at = slot.spot;
        assert_eq!(fight.resolved[&slot.kind].death_effect_id, Some(effect), "{key}");
        loop {
            now += 1_000;
            assert!(now < 240_000, "{key} never fell");
            let hit = engine.attack(guid, at, BRAWLER, 0, now).unwrap();
            let killed = hit.kills.iter().any(|kill| kill.guid == guid);
            assert_death_burst(&hit.replies, guid, effect, killed);
            if killed {
                break;
            }
        }
        now += 1_000;
        let replay = engine.attack(guid, at, BRAWLER, 0, now).unwrap();
        assert_death_burst(&replay.replies, guid, effect, false);
    }
}

#[test]
fn a_lethal_hit_on_the_spawn_deadline_only_releases_the_explicit_death_wave() {
    let mut fight = battle();
    fight["waves"] = json!([]);
    fight["kinds"]["crate"]["death_effect_id"] = json!(11);
    // A summoned helper is not a required kill. Keep the fight live after the box breaks.
    fight["objectives"][0]["target"] = json!({"actor": "chief"});
    fight["actors"] = json!({
        "chief": {"definition": "chief", "at": [0, 0, 30]},
        "box": {
            "definition": "crate", "at": [0, 0, 2], "max_health": 10,
            "behaviour": {"mode": "stationary", "rules": [
                {"id": "regular", "when": {"every": {"ms": 1000}},
                 "do": [{"summon": {"kind": "grunt"}}]},
                {"id": "last", "when": {"died": {}},
                 "do": [{"summon": {"kind": "mage"}}]}
            ]}
        },
        "regular": {"definition": "grunt", "at": [0, 0, 2], "dormant": true},
        "last": {"definition": "mage", "at": [0, 0, 2], "dormant": true}
    });
    let (dir, mut engine) = engine_with(&[fight]);
    let guid = spawned(&enter(&mut engine, 500, 1_000))[0];
    let fight = engine.fight_run().unwrap().definition();
    let by_key = |key: &str| fight.guid(Some(fight.roster.iter().position(|s| s.key == key).unwrap()));
    let (regular, last) = (by_key("regular"), by_key("last"));
    engine.tick([0.; 3], BRAWLER, 1_500).unwrap();
    let live = engine.clone().tick([0.; 3], BRAWLER, 2_500).unwrap();
    assert_eq!(spawned(&live.replies), [regular]);
    let lethal = engine.attack(guid, [0.; 3], BRAWLER, 0, 2_500).unwrap();
    assert_death_burst(&lethal.replies, guid, 11, true);
    assert_eq!(spawned(&lethal.replies), [last]);
    let retry = engine.attack(guid, [0.; 3], BRAWLER, 0, 3_500).unwrap();
    assert!(retry.kills.is_empty() && spawned(&retry.replies).is_empty());
    assert_death_burst(&retry.replies, guid, 11, false);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_kind_override_waits_for_death_even_if_the_actor_revives() {
    for id in [0, -1] {
        let error = broken(|f| f["kinds"]["crate"]["death_effect_id"] = json!(id));
        assert!(error.contains("/kinds/crate/death_effect_id"), "{error}");
    }
    let mut fight = battle();
    fight["kinds"]["crate"]["death_effect_id"] = json!(11);
    fight["actors"] = json!({"box": {
        "definition": "crate", "at": [0, 0, 2], "max_health": 10,
        "behaviour": {"rules": [{"id": "second_life", "when": {"died": {}},
            "once": true, "do": [{"revive": {"pct": 100}}]}]}
    }});
    let (dir, mut engine) = engine_with(&[fight]);
    let guid = spawned(&enter(&mut engine, 500, 1_000))[0];
    let first = engine.attack(guid, [0.0; 3], BRAWLER, 0, 2_000).unwrap();
    assert!(enemy_hp(&engine, guid) > 0 && first.kills.is_empty());
    assert_death_burst(&first.replies, guid, 11, false);
    // The arena clock, not another attack, clears the downed guard.
    engine.tick([0.0; 3], BRAWLER, 3_000).unwrap();
    let last = engine.attack(guid, [0.0; 3], BRAWLER, 0, 4_000).unwrap();
    assert!(last.kills.iter().any(|kill| kill.guid == guid));
    assert_death_burst(&last.replies, guid, 11, true);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn legacy_basic_uses_only_the_targeted_kinds_radius() {
    let mut fight = battle();
    fight["kinds"]["crate"]["target_radius"] = json!(2);
    fight["kinds"]["crate"]["max_health"] = json!(20000);
    fight["actors"] = json!({
        "chief": {"definition": "chief", "at": [0, 0, 4]},
        "crate": {"definition": "crate", "at": [0, 0, 5]}
    });
    let (dir, mut engine) = engine_with(&[fight]);
    enter(&mut engine, 500, 1_000);
    let def = engine.fight_run().unwrap().definition();
    let (chief, crate_id) = (def.guid(Some(0)), def.guid(Some(1)));
    let (chief_hp, crate_hp) = (enemy_hp(&engine, chief), enemy_hp(&engine, crate_id));
    let attack = gateway_packets::select(crate_id, 103);
    let basic = gateway_packets::melee(8);
    for packet in [&attack, &basic] {
        engine
            .handle(packet, 8, [0.0, 0.0, -0.1], BRAWLER, 2_000)
            .unwrap();
    }
    assert_eq!(enemy_hp(&engine, crate_id), crate_hp);
    engine.handle(&basic, 8, [0.0; 3], BRAWLER, 2_000).unwrap();
    let hit = enemy_hp(&engine, crate_id);
    assert!(hit < crate_hp);
    assert_eq!(
        enemy_hp(&engine, chief),
        chief_hp,
        "the nearer chief is still out of reach"
    );
    engine.handle(&attack, 8, [0.0; 3], BRAWLER, 4_000).unwrap();
    assert!(enemy_hp(&engine, crate_id) < hit);
    let _ = std::fs::remove_dir_all(dir);
}

/// Every fight shape of the design's section 11 as a file the loader accepts.
#[test]
fn every_fight_shape_is_expressible() {
    // A dungeon: rooms, a three-goal chain, a bonus goal, fifteen knockouts.
    let dungeon = parse(&json!({
        "schema_version": 1, "id": 601, "kind": "dungeon", "difficulty": 2,
        "place": {"zone": 9611, "arena": "sg_bixie_hive", "arrive": [0, 0, 0],
                  "rooms": [{"id": "gate", "box": [-20, -5, -20, 20, 10, 20]},
                            {"id": "hall", "box": [20, -5, -20, 80, 10, 20]}]},
        "kinds": kinds(),
        "actors": {"g1": {"definition": "grunt", "at": [30, 0, 4], "room": "hall", "tags": ["guards"]},
                   "cocoon1": {"definition": "captive", "at": [44, 0, -8], "tags": ["cocoon"], "guarded_by": "guards"},
                   "fauzz": {"definition": "chief", "at": [70, 0, 0], "boss": true, "dormant": true}},
        "points": {"door": [[60, 0, 0]]},
        "waves": [{"id": "m1", "when": {"objective_done": {"id": "guards"}},
                   "spawn": [{"definition": "mage", "count": 1, "at": "door"}, {"definition": "grunt", "count": 2, "at": "door"}]},
                  {"id": "m2", "when": {"wave_left": {"wave": "m1", "left": 0}},
                   "spawn": [{"definition": "mage", "count": 1, "at": "door"}, {"definition": "grunt", "count": 2, "at": "door"}]}],
        "objectives": [{"id": "guards", "kind": "defeat", "target": {"tag": "guards"}, "primary": true},
                       {"id": "waves", "kind": "defeat", "target": {"waves": ["m1", "m2"]}, "primary": true},
                       {"id": "boss", "kind": "defeat", "target": {"actor": "fauzz"}, "primary": true},
                       {"id": "free", "kind": "free", "target": {"tag": "cocoon"}, "bonus": true}],
        "script": [{"id": "boss_in", "when": {"objective_done": {"id": "waves"}}, "do": [{"wake": {"tag": "actor:fauzz"}}]}],
        "source": source()
    }));
    assert_eq!((dungeon.kind, dungeon.knockouts()), (Kind::Dungeon, 15));

    // An open-world named boss: attack to start, a chest for taking part.
    let named = parse(&json!({
        "schema_version": 1, "id": 602, "kind": "world_boss",
        "place": {"open_world": true, "centre": [100, 0, 100], "radius": 40},
        "kinds": kinds(),
        "actors": {"boss": {"definition": "chief", "at": [100, 0, 100], "boss": true}},
        "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}, "primary": true}],
        "rewards": {"participation_chest": {"coins": 100}},
        "source": source()
    }));
    assert!(!named.instanced() && named.knockouts() == 0);

    // A seasonal world boss: a timetable, a route, a banner, a borrowed weapon.
    let seasonal = parse(&json!({
        "schema_version": 1, "id": 603, "kind": "world_boss",
        "place": {"open_world": true, "centre": [0, 0, 0], "radius": 60},
        "schedule": {"every_s": 900, "towns": ["snowhill", "seaside"], "route": "march", "banner": "The Snowman King marches!"},
        "rules": {"power_up": "snowball_launcher"},
        "kinds": kinds(), "points": {"march": [[0, 0, 0], [50, 0, 0]]},
        "actors": {"king": {"definition": "chief", "at": "march", "boss": true}},
        "objectives": [{"id": "king", "kind": "defeat", "target": {"actor": "king"}, "primary": true}],
        "script": [{"id": "taunt", "when": {"every": {"ms": 48000, "first_ms": 5000}},
                    "do": [{"telegraph": {"say": {"text": "Brrr!", "how": "red"}, "ms": 2000, "attack": "blizzard"}, "on": "actor:king"}]}],
        "source": source()
    }));
    assert_eq!(seasonal.schedule.as_ref().map(|s| s.every_s), Some(900));

    // A quest fight: defend the camp until twenty attackers are down.
    let quest = parse(&defend_the_camp());
    assert_eq!(quest.kind, Kind::QuestFight);
    assert_eq!(quest.roster.len(), 21, "the tent and five waves of four");

    // An NPC duel: one enemy, one player.
    let duel = parse(&json!({
        "schema_version": 1, "id": 605, "kind": "duel", "place": arena(), "rules": {"solo": true},
        "kinds": kinds(),
        "actors": {"bullseye": {"definition": "chief", "at": [0, 0, 10]}},
        "objectives": [{"id": "win", "kind": "defeat", "text_id": 382960, "target": {"actor": "bullseye"}, "primary": true}],
        "source": source()
    }));
    assert_eq!((duel.group_max(), duel.knockouts()), (1, 0));
    let error = refusal(&json!({
        "schema_version": 1, "id": 606, "kind": "duel", "place": arena(), "kinds": kinds(),
        "actors": {"a": {"definition": "chief", "at": [0, 0, 10]}},
        "objectives": [{"id": "win", "kind": "defeat", "target": {"actor": "a"}}],
        "source": source()
    }));
    assert!(error.contains("one on one"), "{error}");
}

fn defend_the_camp() -> Value {
    json!({
        "schema_version": 1, "id": 604, "kind": "quest_fight",
        "entry": {"quest_ids": [3050021], "interact": {"npc_guid": 100000012345_u64}},
        "place": {"open_world": true, "centre": [-640, 0, 2280], "radius": 30},
        "kinds": kinds(), "points": {"ring": [[-620, 0, 2280], [-660, 0, 2280]]},
        "actors": {"camp": {"definition": "tent", "at": [-640, 0, 2280], "tags": ["ward"]}},
        "waves": [{"id": "a", "when": {"fight_started": {"after_ms": 3000}}, "repeat": {"times": 5, "every_ms": 12000},
                   "spawn": [{"definition": "grunt", "count": 4, "at": "ring"}]}],
        "objectives": [{"id": "hold", "kind": "defend", "target": {"actor": "camp"},
                        "until": {"defeated": {"definition": "grunt", "count": 20}}, "primary": true}],
        "source": source()
    })
}

/// The files the repository ships load through the same loader the engine uses.
#[test]
fn the_shipped_fights_load() {
    let fights = director::load_dir(&content()).unwrap_or_else(|e| panic!("{e}"));
    let ids: Vec<(u32, bool)> = fights.iter().map(|f| (f.id, f.is_enabled())).collect();
    // File order: the names sort as text. 12365 is the captured battle, 96 the conversion that
    // waits for its native run; the 14xxx files are the fights the combat quests stand on. Fix
    // F5: the 13xxx files are dungeon doors' own fights (they ran clearing battles before), and
    // 14008, 14029, 14037, 14043 and 14045 are dungeons built from their fork battles.
    assert_eq!(ids.first(), Some(&(12365, true)));
    assert_eq!(ids.last(), Some(&(96, false)));
    // Every file in fights/ loads (no id list to keep in step: L1197 added thirteen doors).
    let files: std::collections::BTreeSet<u32> = (std::fs::read_dir(content().join("fights")).unwrap())
        .filter_map(|e| e.ok()?.path().file_stem()?.to_str()?.parse().ok())
        .collect();
    let loaded: std::collections::BTreeSet<u32> = ids.iter().map(|(id, _)| *id).collect();
    assert_eq!(loaded, files, "every fight file loads");
    assert!(ids[1..ids.len() - 1].iter().all(|(_, enabled)| *enabled));
    for fight in &fights {
        assert!(fight.roster.len() <= director::fight::MAX_ACTORS);
        // A required goal without a text shows no row: every row can be ticked with the fight still
        // on. So the fight says a line then, on the goal before it or with what opens the goal.
        for (i, goal) in fight.objectives.iter().enumerate().filter(|(_, o)| !o.bonus && o.text_id == 0) {
            let before = fight.objectives[..i].iter().rfind(|o| !o.bonus).map(|o| &o.id);
            let actor = goal.target.actor.as_ref().map(|key| format!("actor:{key}"));
            let announced = fight.script.iter().any(|rule| {
                let does = |wanted: &dyn Fn(&Action) -> bool| rule.steps.iter().any(|step| wanted(&step.action));
                does(&|a| matches!(a, Action::Brain(Act::Say(_))))
                    && (matches!(&rule.when, Trigger::ObjectiveDone { id } if Some(id) == before)
                        || does(&|a| match a {
                            Action::Brain(Act::Wake(tag)) => Some(tag) == actor.as_ref(),
                            Action::SetObjective { id, state } => *id == goal.id && *state == GoalState::Active,
                            _ => false,
                        }))
            });
            assert!(announced, "fight {}: nothing tells of the goal {:?}, which has no row", fight.id, goal.id);
        }
        // Texts that say all: opponents, robgoblins, hooligans, Thugawug Bandits. Their bosses are
        // of the same side, so the row may not be ticked while one stands.
        for goal in fight.objectives.iter().filter(|o| [76355, 42068, 75441, 101373].contains(&o.text_id)) {
            let counted = fight.targets(&goal.target);
            let left_out = (fight.roster.iter().enumerate()).find(|(i, slot)| slot.boss && !counted.contains(i));
            assert!(left_out.is_none(), "fight {}: goal {} leaves out {:?}", fight.id, goal.id, left_out.map(|(_, s)| &s.key));
        }
        // A fight that takes over a battle row has that row.
        if fight.entry.battle_row {
            let battles: Value = serde_json::from_slice(
                &std::fs::read(content().join("field_battles.json")).unwrap(),
            )
            .unwrap();
            let rows = battles["battles"].as_array().unwrap();
            assert!(
                rows.iter().any(|row| row["id"] == fight.id),
                "fight {} has no battle row",
                fight.id
            );
        }
    }
    // Battle 96 as a fight: the same seven actors, the helpers asleep until the ladder.
    let troll = fights.iter().find(|f| f.id == 96).unwrap();
    assert_eq!(troll.roster.iter().filter(|slot| slot.start).count(), 1);
    assert_eq!(troll.roster.len(), 7);
    let mut replay = Replay::start(troll, 1);
    let summoner = replay.guid("summoner");
    for (pct, standing) in [(80, 0), (74, 2), (49, 4), (24, 6)] {
        replay.run.set_health(summoner, pct);
        replay.step(100);
        assert_eq!(replay.living("helpers").len(), standing, "at {pct}%");
    }
    replay.kill(summoner);
    assert!(replay.run.exit_is_open(), "the goal is the summoner alone");
}

/// A directory with a bad fight refuses the engine load and names the file.
#[test]
fn the_engine_refuses_a_bad_fight_file_and_names_it() {
    let (dir, _) = engine_with(&[]);
    let mut fight = battle();
    fight["objectives"][0]["target"] = json!({"tag": "nobody"});
    std::fs::write(dir.join("fights/500.json"), fight.to_string()).unwrap();
    let error = EncounterEngine::load(&dir, None)
        .err()
        .expect("loaded")
        .to_string();
    assert!(
        error.contains("fights/500.json") && error.contains("unknown tag"),
        "{error}"
    );
    // A file named after another id, and one that reuses the cave's id.
    std::fs::write(dir.join("fights/500.json"), battle().to_string()).unwrap();
    std::fs::rename(dir.join("fights/500.json"), dir.join("fights/77.json")).unwrap();
    let error = EncounterEngine::load(&dir, None)
        .err()
        .expect("loaded")
        .to_string();
    assert!(error.contains("named after its id"), "{error}");
    let mut cave = battle();
    cave["id"] = json!(411);
    std::fs::remove_file(dir.join("fights/77.json")).unwrap();
    std::fs::write(dir.join("fights/411.json"), cave.to_string()).unwrap();
    let error = EncounterEngine::load(&dir, None)
        .err()
        .expect("loaded")
        .to_string();
    assert!(error.contains("encounter"), "{error}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_scripted_transformation_retires_the_old_body_without_a_kill() {
    let mut f = battle();
    f["waves"] = json!([]);
    f["actors"]["risen"] = json!({"definition":"mage", "at":[10,0,10], "dormant":true, "tags":["risen"]});
    f["objectives"][0]["target"] = json!({"actor":"risen"});
    f["script"] = json!([{"id":"change", "once":true, "when":{"clock":{"ms":1000}},
        "do":[{"become":{"definition":"risen", "health_pct":100}, "on":"leaders"}]}]);
    let (dir, mut engine) = engine_with(&[f]);
    std::fs::remove_dir_all(dir).unwrap();
    enter(&mut engine, 500, 1000);
    let def = engine.fight_run().unwrap().definition();
    let (chief, risen) = (def.guid(Some(0)), def.guid(Some(1)));
    assert_eq!(engine.standing_enemies()[0].0, chief);
    for now in (1100..=2200).step_by(100) {
        engine.tick([0.; 3], BRAWLER, now).unwrap();
    }
    let run = engine.fight_run().unwrap();
    assert_eq!(run.life(chief), Some(director::Life::Gone));
    assert_eq!(run.life(risen), Some(director::Life::Alive));
    assert_eq!(run.kills, 0);
    assert!(!run.exit_is_open());
    assert_eq!(engine.standing_enemies()[0].0, risen);
}

#[test]
fn wave_patrol_joins_locally_loops_and_releases_on_a_chase_order() {
    let mut f = battle();
    f["kinds"]["grunt"]["behaviour"] = json!({"move_speed":10.0});
    f["script"] = json!([
        {"id":"walk", "once":true, "when":{"fight_started":{"after_ms":1000}},
         "do":[{"stance":{"move":"route", "id":"ring"}, "on":"wave:w1"}]},
        {"id":"spring", "once":true, "when":{"clock":{"ms":6000}},
         "do":[{"stance":{"move":"chase", "attack":"melee"}, "on":"wave:w1"}]}
    ]);
    let (dir, mut engine) = engine_with(&[f]);
    std::fs::remove_dir_all(dir).unwrap();
    enter(&mut engine, 500, 1000);
    engine.toggle_god();
    let def = engine.fight_run().unwrap().definition();
    let ids = [def.guid(Some(1)), def.guid(Some(2))];
    let mut now = 1000;
    let mut until = |end| {
        while now < end {
            now += 100;
            engine.tick([0.; 3], BRAWLER, now).unwrap();
        }
        let alive = engine.standing_enemies();
        ids.map(|id| alive.iter().find(|a| a.0 == id).unwrap().1)
    };
    let start = until(2200);
    let turn = until(4000);
    let repeat = until(6000);
    for i in 0..2 {
        assert!(start[i][0] * turn[i][0] < 0.0 && turn[i][0] * repeat[i][0] < 0.0);
        assert_eq!(repeat[i][2], 10.0, "chased before the order");
    }
    assert!(until(7800).iter().all(|p| p[2] < 9.0), "chase never started");
}

#[test]
fn script_patrol_rejects_missing_and_degenerate_loops() {
    for path in [Value::Null, json!([[1,0,1]]), json!([[1,0,1],[2,0,2],[1,3,1]])] {
        let err = broken(|f| {
            if !path.is_null() { f["points"]["patrol"] = path; }
            f["script"] = json!([{"id":"walk", "when":{"fight_started":{}}, "once":true,
                "do":[{"stance":{"move":"route", "id":"patrol"}, "on":"leaders"}]}]);
        });
        assert!(err.contains("route 'patrol'"), "{err}");
    }
}

#[test]
fn a_new_exit_accepts_the_first_crossing_but_not_a_player_already_inside() {
    let mut file = battle();
    file["waves"] = json!([]);
    // Both players can reach the chief, who stands inside the exit radius.
    file["actors"]["chief"]["at"] = json!([0, 0, 18]);
    file["kinds"]["chief"]["max_health"] = json!(1);
    let (dir, mut engine) = engine_with(&[file]);
    enter(&mut engine, 500, 1000);
    let door = engine.fight_run().unwrap().definition().exit_spot();
    let boss = engine.standing_enemies()[0].0;
    let outside = [0.0, 0.0, 16.0];
    for from in [door, outside] {
        let mut run = engine.clone();
        run.tick(from, BRAWLER, 1100).unwrap();
        let kill = run.attack(boss, from, BRAWLER, 0, 2000).unwrap();
        assert!(kill.kills.iter().any(|k| k.guid == boss), "from {from:?}");
        assert!(run.fight_run().unwrap().exit_is_open());
        assert_eq!(kill.win_completed, None);
        if from == door {
            assert_eq!(run.tick(door, BRAWLER, 2100).unwrap().win_completed, None);
            assert_eq!(run.tick(outside, BRAWLER, 2500).unwrap().win_completed, None);
            // Its new door stands elsewhere, so this is the place's own way out.
            assert_eq!(run.tick(door, BRAWLER, 2900).unwrap().win_completed, Some(500));
            continue;
        }
        // Whoever runs on into the new door after the last kill still gets to read the message.
        assert_eq!(run.tick(door, BRAWLER, 2900).unwrap().win_completed, None);
        // Running on past the door counts as well, turning back for the loot does not.
        for (to, won) in [([0.0, 0.0, 28.0], Some(500)), (outside, None)] {
            let mut ran = run.clone();
            assert_eq!(ran.tick(to, BRAWLER, 3300).unwrap().win_completed, None);
            assert_eq!(ran.tick(to, BRAWLER, 5100).unwrap().win_completed, won, "{to:?}");
        }
        assert_eq!(run.tick(door, BRAWLER, 5100).unwrap().win_completed, Some(500));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Whoever wins at the place's own exit reads the message and walks straight to the new door,
/// which stands so near that the way never leaves both: the door still takes them (14093).
#[test]
fn a_winner_at_the_old_exit_walks_straight_out_of_the_new_door() {
    let mut file = battle();
    file["waves"] = json!([]);
    file["actors"]["chief"]["at"] = json!([0, 0, 24]);
    file["kinds"]["chief"]["max_health"] = json!(1);
    let (dir, mut engine) = engine_with(&[file]);
    enter(&mut engine, 500, 1000);
    let boss = engine.standing_enemies()[0].0;
    let me = [0.0, 0.0, 22.0];
    engine.tick(me, BRAWLER, 1100).unwrap();
    engine.attack(boss, me, BRAWLER, 0, 2000).unwrap();
    let door = engine.open_exit().unwrap();
    assert!((14.0..=16.0).contains(&door[2]), "beyond the old exit at 20: {door:?}");
    let mut now = 2000;
    while now < 5500 {
        now += 100;
        assert_eq!(engine.tick(me, BRAWLER, now).unwrap().win_completed, None, "still reading");
    }
    let mut at = me;
    let mut won = None;
    while won.is_none() && at[2] > door[2] {
        now += 100;
        at[2] = (at[2] - 0.8).max(door[2]);
        won = engine.tick(at, BRAWLER, now).unwrap().win_completed;
    }
    assert_eq!(won, Some(500));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Alone, a new player faces three swings at a time; a group faces the whole pack.
#[test]
fn only_a_lone_player_is_spared_the_whole_pack() {
    let mut file = battle();
    file["waves"] = json!([]);
    for (i, [x, z]) in [[2, 0], [-2, 0], [0, 2], [0, -2], [1, 1], [-1, -1]].into_iter().enumerate() {
        file["actors"][format!("g{i}")] = json!({"definition": "grunt", "at": [x, 0, z]});
    }
    let (dir, mut engine) = engine_with(&[file]);
    open_gate(&dir, &mut engine);
    enter(&mut engine, 500, 1000);
    let mut pair = engine.clone();
    let arena = pair.open_arena(77).unwrap();
    assert!(pair.enter_arena(&arena, 77));
    let members = [([0.0; 3], 77), ([0.0, 0.0, 90.0], 78)].map(|(at, guid)| pair.arena_participant(guid, at).unwrap());
    let full = engine.player_health().0;
    let mut together = 0;
    for now in (1100..2300).step_by(100) {
        engine.tick([0.0; 3], BRAWLER, now).unwrap();
        together += pair.tick_arena_enemies(&members, now, 100).iter().map(|hit| hit.1).sum::<u32>();
    }
    let alone = full - engine.player_health().0;
    assert!(alone > 0 && alone < together, "{alone} alone, {together} together");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A door across the arena took a new player minutes to find: it opens near the winner, says so,
/// and answers a click from too far.
#[test]
fn the_exit_opens_near_the_player_who_won() {
    let mut file = battle();
    file["waves"] = json!([]);
    file["place"]["exit_door"] = json!([0, 0, -40]);
    file["actors"]["chief"]["at"] = json!([0, 0, 18]);
    file["kinds"]["chief"]["max_health"] = json!(1);
    let (dir, mut engine) = engine_with(&[file]);
    open_gate(&dir, &mut engine);
    enter(&mut engine, 500, 1000);
    let boss = engine.standing_enemies()[0].0;
    // No spot of the way is 6 to 8 m off: the door stands on the straight line to a known one.
    let me = [0.0, 0.0, 16.0];
    let mut sprint = engine.clone();
    sprint.tick(me, BRAWLER, 1100).unwrap();
    sprint.attack(boss, me, BRAWLER, 0, 2000).unwrap();
    let door = sprint.open_exit().unwrap();
    assert!((6.0..=8.0).contains(&(me[2] - door[2])), "{door:?}");
    let mut now = 1000;
    for z in 0..=16 {
        now += 100;
        engine.tick([0.0, 0.0, z as f32], BRAWLER, now).unwrap();
    }
    // Together: one door for both, and the far player still leaves by the place's own way out.
    let mut pair = engine.clone();
    let arena = pair.open_arena(77).unwrap();
    assert!(pair.enter_arena(&arena, 77));
    let mut members = [77, 78].map(|guid| pair.arena_participant(guid, me).unwrap());
    // Every spot near the winner is where a teammate lies knocked out: the door keeps its own place,
    // or it would end the battle for both before the loot is picked up.
    let mut lying = pair.clone();
    members[1].position = [0.0, 0.0, 9.0];
    lying.tick_shared_run(&members, now + 100);
    lying.tick_shared_run(&members[..1], now + 200);
    lying.attack(boss, me, BRAWLER, 0, now + 1000).unwrap();
    lying.tick_shared_run(&members[..1], now + 1100);
    assert_eq!(lying.open_exit(), Some([0.0, 0.0, -40.0]));
    lying.tick_shared_run(&members, now + 5000);
    assert_eq!(lying.fight_run().unwrap().outcome(), None);
    members[1].position = [0.0, 0.0, -30.0];
    pair.tick_shared_run(&members, now + 100);
    pair.attack(boss, me, BRAWLER, 0, now + 1000).unwrap();
    pair.tick_shared_run(&members, now + 1100);
    let shared = pair.open_exit().unwrap();
    assert!((6.0..=8.0).contains(&(me[2] - shared[2]).abs()), "{shared:?}");
    assert_eq!(pair.fight_run().unwrap().outcome(), None);
    // One of them running through and on does not end it for the other.
    let mut early = pair.clone();
    for (at, ms) in [(shared, 1200), ([0.0, 0.0, 2.0 * shared[2] - me[2]], 1300), ([0.0, 0.0, 2.0 * shared[2] - me[2]], 5000)] {
        members[0].position = at;
        early.tick_shared_run(&members, now + ms);
    }
    assert_eq!(early.fight_run().unwrap().outcome(), None);
    members[0].position = me;
    members[1].position = [0.0, 0.0, -40.0];
    pair.tick_shared_run(&members, now + 1200);
    assert_eq!(pair.fight_run().unwrap().outcome(), Some(true));

    let kill = engine.attack(boss, me, BRAWLER, 0, now + 1000).unwrap();
    let told = |out: &[Vec<u8>]| out.iter().filter_map(|p| osfr_tools::chat::broadcast_text(p)).count();
    assert_eq!(told(&kill.replies), 1);
    let door = engine.open_exit().unwrap();
    assert!((6.0..=8.0).contains(&(me[2] - door[2]).abs()), "{door:?}");
    let click = click(engine.fight_run().unwrap().definition().guid(None));
    let far = engine.handle(&click, 1, [30.0, 0.0, 16.0], BRAWLER, now + 1100).unwrap();
    assert_eq!((far.win_completed, far.feedback.as_deref()), (None, Some("Move closer to the Exit door.")));
    assert_eq!(engine.handle(&click, 1, me, BRAWLER, now + 1200).unwrap().win_completed, Some(500));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A fight file plays in the engine: the start actors stand at arrival, the wave comes on its
/// trigger, and the engine's old single-goal win does not end the run.
#[test]
fn a_fight_file_runs_in_the_engine() {
    let (dir, mut engine) = engine_with(&[battle()]);
    assert_eq!(engine.fight_ids(), [500]);
    let arrival = enter(&mut engine, 500, 1_000);
    let run = engine.fight_run().expect("a fight file's run");
    let chief = run.definition().guid(Some(0));
    assert_eq!(
        spawned(&arrival),
        [chief],
        "only the start actor stands at arrival"
    );
    engine.toggle_god();
    // One second in: wave one, two grunts.
    let mut now = 1_000;
    let mut waves = Vec::new();
    while now < 2_500 {
        now += 100;
        let out = engine.tick([0.0; 3], BRAWLER, now).unwrap();
        if !spawned(&out.replies).is_empty() {
            waves.push(spawned(&out.replies).len());
        }
    }
    assert_eq!(waves, [2]);
    // The chief falls first: the old engine would have called that the win.
    let mut facts = Vec::new();
    for _ in 0..5_000 {
        now += 700;
        let standing = engine.standing_enemies();
        let Some((guid, at, _)) = standing.iter().find(|e| e.0 == chief).or(standing.first())
        else {
            break;
        };
        let hit = engine.attack(*guid, *at, BRAWLER, 0, now).unwrap();
        let tick = engine.tick(*at, BRAWLER, now + 100).unwrap();
        facts.extend(hit.facts.into_iter().chain(tick.facts));
        assert_eq!(
            engine.run_phase(),
            Some(EncounterPhase::Fighting),
            "the door ends it, not a kill"
        );
    }
    let run = engine.fight_run().unwrap();
    assert_eq!(
        run.kills, 6,
        "the chief, two grunts, then the three of wave two"
    );
    assert!(run.exit_is_open());
    assert!(
        facts.contains(&FightFact::Goal {
            fight: 500,
            goal: "all".into(),
            done: 6,
            of: 6
        }),
        "{facts:?}"
    );
    // Quit at the open door settles the win in this very request. It is not
    // a Close from a score screen that already released the native combat row.
    let mut quit = vec![41, 0, 109, 0, 0, 0, 0, 0];
    quit.extend(engine.state().active.as_ref().unwrap().instance_id.to_le_bytes());
    let left = engine.handle(&quit, 1, [0.0; 3], BRAWLER, now + 200).unwrap();
    let mut verdicts = left.replies.iter().filter(|p| p.starts_with(&[39, 0, 18]));
    assert_eq!(verdicts.next().unwrap()[15], 1);
    assert!(verdicts.next().is_none(), "no second loss after the win");
    // The client that quit opens no score screen at 39/19, so the script opens it and the battle
    // stays until its Close.
    assert!(!left.replies.iter().any(|p| p.starts_with(&[39, 0, 19]) || p.starts_with(&[41, 0, 121, 0])));
    let script = |p: &Vec<u8>| p.windows(16).any(|w| w == b"ScoreScreen.Show");
    assert_eq!(left.replies.iter().filter(|p| script(p)).count(), 1);
    assert!(engine.state().active.is_some());
    let closed = engine.handle(&quit, 1, [0.0; 3], BRAWLER, now + 300).unwrap();
    assert!(closed.rewards.is_empty(), "the win pays once");
    assert!(closed.zoning.is_some(), "Close goes home");
    assert!(closed.replies.iter().any(|p| p.starts_with(&[41, 0, 121, 0])), "the client drops the battle");
    assert!(engine.state().active.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_nearby_eaters_gain_the_cake_and_consuming_it_does_not_finish_the_fight() {
    let file = std::fs::read(content().join("fights/14113.json")).unwrap();
    let mut fight: Value = serde_json::from_slice(&file).unwrap();
    let actors = fight["actors"].as_object_mut().unwrap();
    actors.retain(|name, _| matches!(name.as_str(), "batch_1_1" | "batch_1_2" | "batch_2_1" | "cake_1"));
    let cake = &mut actors["cake_1"];
    cake["consume"]["pressure"]["damage"] = json!(50);
    cake["consume"]["by"] = json!("batch_1_1");
    let (dir, _) = engine_with(&[]);
    std::fs::copy(content().join("status_effects.json"), dir.join("status_effects.json")).unwrap();
    std::fs::write(dir.join("fights/14113.json"), fight.to_string()).unwrap();
    let mut engine = EncounterEngine::load(&dir, None).unwrap();
    enter(&mut engine, 14113, 1000);
    let def = engine.fight_run().unwrap().definition();
    let guid = |key| def.guid(def.roster.iter().position(|s| s.key == key));
    let (eater, other, far) = (guid("batch_1_1"), guid("batch_1_2"), guid("batch_2_1"));
    let mut growth = Vec::new();
    for now in (1000..=4500).step_by(100) {
        for packet in engine.tick([0.0; 3], BRAWLER, now).unwrap().replies {
            if packet.starts_with(&[35, 0, 13, 0]) {
                growth.push(packet);
            } else if packet.starts_with(&[35, 0, 3, 0]) {
                assert_ne!(packet[6..14], eater.to_le_bytes(), "do not despawn the eater");
            }
        }
        if now < 4000 {
            assert!(!engine.has_status(eater, "super_size", now));
        }
    }
    assert_eq!(growth, [osfr_tools::consumable_effects::encode_update_scale(eater, 1.65)]);
    assert!(engine.has_status(eater, "super_size", 4500));
    assert_eq!(engine.enemy_dealt_factor(eater), 1.2);
    assert_eq!(engine.enemy_dealt_factor(other), 1.0, "not the designated eater");
    assert_eq!(engine.enemy_dealt_factor(far), 1.0, "outside the radius");
    let run = engine.fight_run().unwrap();
    assert!(!run.exit_is_open());
    assert_eq!(run.kills, 0, "no credit for eating a prop");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_enemy_power_bonus_changes_the_hit_that_lands_on_the_player() {
    let mut fight = battle();
    fight["waves"] = json!([]);
    fight["actors"]["chief"]["at"] = json!([0, 0, 2]);
    fight["kinds"]["chief"]["damage"] = json!(100);
    let (dir, _) = engine_with(&[fight]);
    std::fs::copy(content().join("status_effects.json"), dir.join("status_effects.json")).unwrap();
    let first_hit = |fed: bool| {
        let mut engine = EncounterEngine::load(&dir, None).unwrap();
        enter(&mut engine, 500, 1000);
        let chief = engine.standing_enemies()[0].0;
        if fed {
            assert!(engine.apply_status(chief, "cake_power", 0, 1000, &mut Default::default()));
        }
        let before = engine.state().player_health;
        for now in (1100..=11000).step_by(100) {
            engine.tick([0.0; 3], BRAWLER, now).unwrap();
            if engine.state().player_health < before {
                return before - engine.state().player_health;
            }
        }
        panic!("the nearby boss did not hit the player");
    };
    let (normal, powered) = (first_hit(false), first_hit(true));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(powered, (normal as f32 * 1.1).round() as u32);
}

#[test]
fn consumables_refuse_missing_eaters_and_conflicting_defend_goals() {
    let file = std::fs::read(content().join("fights/14114.json")).unwrap();
    let mut fight: Value = serde_json::from_slice(&file).unwrap();
    fight["actors"]["last_cake"]["consume"]["by"] = json!("missing");
    assert!(refusal(&fight).contains("/actors/last_cake/consume/by"));
    fight["actors"]["last_cake"]["consume"]["by"] = json!("monster");
    fight["objectives"][0] = json!({"id":"save","kind":"defend","target":{"actor":"last_cake"},"ms":1000});
    assert!(refusal(&fight).contains("/actors/last_cake/consume"));
}

/// A run of the pure director asks for each wave once, in order.
#[test]
fn repeating_files_keep_their_cadence_without_bursting_after_a_stall() {
    let mut f = battle();
    f["waves"][0]["repeat"] = json!({"times": 7, "every_ms": 400});
    let fight = parse(&f);
    for tick in [100, 112, 150, 200, 250] {
        let mut run = Replay::start(&fight, 1);
        run.step(1000);
        let mut last = 0;
        for t in (tick..=2400 + tick).step_by(tick as usize) {
            let out = run.step(tick);
            if !out.is_empty() {
                assert_eq!(out, [DirectorAct::Wave("w1".into())]);
                assert!(t - last >= 250);
                last = t;
                if run.waves().len() == 7 { break; }
            }
        }
        assert_eq!(run.living("wave:w1").len(), 14, "tick {tick}: stretched file");
        assert!((2400..2400 + tick).contains(&last));
        run.step(4999);
        assert!(run.living("wave:w2").is_empty(), "early relative to the last actual release");
        assert_eq!(run.step(1), [DirectorAct::Wave("w2".into())]);
    }
    let mut run = Replay::start(&fight, 1);
    run.step(1000);
    for dt in [447, 1800, 400] {
        assert_eq!(run.step(dt), [DirectorAct::Wave("w1".into())]);
        assert!(run.step(0).is_empty());
        assert!(run.step(100).is_empty(), "a stalled tick released a backlog");
    }
}

#[test]
fn waves_fire_on_their_trigger_or_their_clock() {
    let fight = parse(&battle());
    // Clear wave one: wave two comes at once.
    let mut fast = Replay::start(&fight, 1);
    assert!(fast.step(900).is_empty(), "not before its second");
    assert_eq!(fast.step(100), [DirectorAct::Wave("w1".into())]);
    assert_eq!(fast.clear("wave:w1"), 2);
    assert_eq!(fast.waves(), ["w1", "w2"]);
    // Leave wave one standing: wave two comes five seconds after it.
    let mut slow = Replay::start(&fight, 1);
    slow.step(1_000);
    slow.step(4_900);
    assert_eq!(slow.waves(), ["w1"]);
    slow.step(100);
    assert_eq!(slow.waves(), ["w1", "w2"]);
    slow.step(60_000);
    assert_eq!(slow.waves(), ["w1", "w2"], "each wave once");
    assert_eq!(slow.living("wave:w2").len(), 3);
}

/// A `field_battles.json` row with no fight file plays as it always did: its run only reports.
#[test]
fn a_battle_row_without_a_fight_file_plays_as_before() {
    let (dir, mut engine) = engine_with(&[battle()]);
    engine
        .load_field_battles(&content().join("field_battles.json"))
        .unwrap();
    let arrival = enter(&mut engine, 96, 1_000);
    assert!(
        engine.fight_run().is_none(),
        "battle 96 has no enabled fight file"
    );
    assert_eq!(
        spawned(&arrival),
        [100_000_096_001],
        "the summoner alone, helpers asleep"
    );
    let won = engine.debug_win(2_000).unwrap();
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Won));
    assert_eq!((won.rewards.len(), won.win_completed), (1, Some(96)));
    assert!(
        won.replies.iter().any(|r| r.starts_with(&[39, 0, 47])),
        "the old results card"
    );
    // Ten knockouts are allowed, as in a fight file (wiki combat guide); the next one loses it.
    engine.exit().unwrap();
    enter(&mut engine, 96, 3_000);
    let mut now = 4_000;
    for taken in 1..=10 {
        let down = engine.receive_arena_damage(u32::MAX, now);
        assert_eq!(engine.run_phase(), Some(EncounterPhase::Fighting), "knockout {taken}");
        assert!(down.replies.iter().any(|r| r.starts_with(&[41, 0, 125])), "the knockout window");
        engine.tick([0.0; 3], 43, now + 12_000).unwrap();
        assert!(engine.state().player_health > 0, "back up after knockout {taken}");
        now += 80_000; // past any fight grace
    }
    engine.receive_arena_damage(u32::MAX, now);
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Lost));
    let _ = std::fs::remove_dir_all(dir);
}
