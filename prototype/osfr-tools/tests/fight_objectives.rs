//! Fight goals (piece `combat-jobs`, P5 the director): each objective kind, the primary chain
//! and a bonus goal in a dungeon excerpt, the fight script, the shared knockout allowance and
//! the score arithmetic. The runs are replayed from facts; the knockout test also walks the
//! engine (damage, the knockout window, the client's stand-up request).
use osfr_tools::encounter::{
    EncounterEngine, EncounterOutcome, EncounterPhase, FightFact,
    brain::Act,
    director::{DirectorAct, Signal, fight::GoalState},
};
use serde_json::{Value, json};

#[path = "support/fight_kit.rs"]
mod fight_kit;
use fight_kit::*;

fn fight(id: u32, extra: Value) -> Value {
    let mut fight = json!({"schema_version": 1, "id": id, "kind": "battle", "place": arena(),
                           "kinds": kinds(), "source": source()});
    fight
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    fight
}

fn state(replay: &Replay, goal: &str) -> (GoalState, u32, u32) {
    replay
        .run
        .goal(goal)
        .unwrap_or_else(|| panic!("no goal {goal}"))
}

/// The design's dungeon excerpt: two rooms, a chain of three goals in order, a bonus goal.
#[test]
fn a_dungeon_chain_completes_in_order_with_its_bonus_goal() {
    let dungeon = parse(&json!({
        "schema_version": 1, "id": 601, "kind": "dungeon",
        "place": {"zone": 9611, "arena": "sg_bixie_hive", "arrive": [0, 0, 0], "exit_door": [75, 0, 0],
                  "rooms": [{"id": "gate", "box": [-20, -5, -20, 20, 10, 20]},
                            {"id": "hall", "box": [20, -5, -20, 80, 10, 20]}]},
        "kinds": kinds(),
        "actors": {"g1": {"definition": "grunt", "at": [30, 0, 4], "room": "hall", "tags": ["guards"]},
                   "g2": {"definition": "grunt", "at": [32, 0, 4], "room": "hall", "tags": ["guards"]},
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
        "script": [{"id": "hello", "when": {"room_entered": {"id": "hall"}}, "once": true,
                    "do": [{"say": {"text": "Intruders!", "how": "red"}, "on": "guards"}]},
                   {"id": "boss_in", "when": {"objective_done": {"id": "waves"}}, "do": [{"wake": {"tag": "actor:fauzz"}}]}],
        "source": source()
    }));
    let mut run = Replay::start(&dungeon, 1);
    assert_eq!(state(&run, "guards"), (GoalState::Active, 0, 2));
    assert_eq!(
        state(&run, "waves").0,
        GoalState::Waiting,
        "one primary goal at a time"
    );
    assert_eq!(
        state(&run, "free").0,
        GoalState::Active,
        "a bonus goal is open from the start"
    );

    // Walking into the hall makes both guards shout, once.
    let (g1, g2, cocoon, boss) = (
        run.guid("g1"),
        run.guid("g2"),
        run.guid("cocoon1"),
        run.guid("fauzz"),
    );
    let shout = run.fact(Signal::Reached {
        place: "hall".into(),
    });
    let said = |guid| DirectorAct::Actor {
        guid,
        act: Act::Say(osfr_tools::encounter::wire::Line {
            text_id: None,
            text: Some("Intruders!".into()),
            how: osfr_tools::encounter::wire::How::Red,
            text_ids: Vec::new(),
        }),
    };
    assert_eq!(shout, [said(g1), said(g2)]);
    run.fact(Signal::Reached {
        place: "left:hall".into(),
    });
    assert!(
        run.fact(Signal::Reached {
            place: "hall".into()
        })
        .is_empty(),
        "once"
    );

    // The captive cannot be freed while a guard lives.
    run.talk(cocoon);
    assert_eq!(state(&run, "free"), (GoalState::Active, 0, 1));
    run.kill(g1);
    assert_eq!(state(&run, "guards"), (GoalState::Active, 1, 2));
    assert!(run.waves().is_empty());
    run.kill(g2);
    assert_eq!(state(&run, "guards").0, GoalState::Done);
    assert_eq!(state(&run, "waves"), (GoalState::Active, 0, 6));
    assert_eq!(run.waves(), ["m1"], "the first goal brings the first wave");
    let freed = run.talk(cocoon);
    assert!(
        freed.contains(&DirectorAct::Fact(FightFact::Freed {
            kind: 7005,
            guid: cocoon
        })),
        "{freed:?}"
    );
    assert_eq!(state(&run, "free").0, GoalState::Done);

    assert_eq!(run.clear("wave:m1"), 3);
    assert_eq!(run.waves(), ["m1", "m2"]);
    assert_eq!(
        run.run.life(boss),
        Some(osfr_tools::encounter::director::Life::Waiting)
    );
    assert_eq!(run.clear("wave:m2"), 3);
    assert_eq!(state(&run, "waves").0, GoalState::Done);
    assert_eq!(
        run.living("actor:fauzz"),
        [boss],
        "the second goal wakes the boss"
    );
    assert!(!run.run.exit_is_open());
    run.kill(boss);
    assert_eq!(state(&run, "boss").0, GoalState::Done);
    assert_eq!(
        run.count(&DirectorAct::OpenExit),
        1,
        "the door opens at the end of the chain"
    );
    assert_eq!(run.run.outcome(), None, "and the fight ends at the door");
    assert_eq!(run.leave(), [DirectorAct::Win]);

    // The goals were reported in order, each finishing before the next began.
    let done: Vec<String> = run
        .goal_facts()
        .into_iter()
        .filter(|(_, done, of)| done == of)
        .map(|(goal, _, _)| goal)
        .collect();
    assert_eq!(done, ["guards", "free", "waves", "boss"]);
    let card = run.run.score(run.now);
    assert_eq!((card.goals, card.bonus_goals, card.enemies), (3, 1, 9));
}

#[test]
fn destroy_collect_reach_and_survive_goals() {
    let fight = parse(&fight(
        610,
        json!({
            "actors": {"c1": {"definition": "crate", "at": [5, 0, 5], "tags": ["crates"]},
                       "c2": {"definition": "crate", "at": [6, 0, 5], "tags": ["crates"]},
                       "c3": {"definition": "crate", "at": [7, 0, 5], "tags": ["crates"]}},
            "points": {"shrine": [[40, 0, 40]]},
            "objectives": [
                {"id": "smash", "kind": "destroy", "target": {"tag": "crates"}, "count": 2},
                {"id": "keys", "kind": "collect", "target": {"pickup": "key"}, "count": 2},
                {"id": "go", "kind": "reach", "target": {"point": "shrine"}, "radius": 4},
                {"id": "hold", "kind": "survive", "ms": 10000}
            ]
        }),
    ));
    let mut run = Replay::start(&fight, 1);
    // Reaching the shrine early does not finish a goal that is not open yet.
    run.fact(Signal::Reached {
        place: "shrine".into(),
    });
    run.fact(Signal::Reached {
        place: "left:shrine".into(),
    });
    assert_eq!(state(&run, "go").0, GoalState::Waiting);
    run.kill(run.guid("c1"));
    run.kill(run.guid("c3"));
    assert_eq!(
        state(&run, "smash"),
        (GoalState::Done, 2, 2),
        "two of the three crates is enough"
    );
    run.fact(Signal::Collected {
        pickup: "coin".into(),
    });
    run.fact(Signal::Collected {
        pickup: "key".into(),
    });
    assert_eq!(state(&run, "keys"), (GoalState::Active, 1, 2));
    run.fact(Signal::Collected {
        pickup: "key".into(),
    });
    assert_eq!(state(&run, "go"), (GoalState::Active, 0, 1));
    run.fact(Signal::Reached {
        place: "shrine".into(),
    });
    assert_eq!(state(&run, "go").0, GoalState::Done);
    assert_eq!(state(&run, "hold"), (GoalState::Active, 0, 1));
    run.step(9_900);
    assert_eq!(
        state(&run, "hold").0,
        GoalState::Active,
        "ten seconds from when it opened"
    );
    assert!(run.step(100).contains(&DirectorAct::OpenExit));
}

fn camp() -> Value {
    json!({
        "schema_version": 1, "id": 604, "kind": "quest_fight",
        "place": {"open_world": true, "centre": [-640, 0, 2280], "radius": 30},
        "kinds": kinds(), "points": {"ring": [[-620, 0, 2280], [-660, 0, 2280]]},
        "actors": {"camp": {"definition": "tent", "at": [-640, 0, 2280], "tags": ["ward"]}},
        "waves": [{"id": "a", "when": {"fight_started": {"after_ms": 3000}}, "repeat": {"times": 5, "every_ms": 12000},
                   "spawn": [{"definition": "grunt", "count": 4, "at": "ring"}]}],
        "objectives": [{"id": "hold", "kind": "defend", "target": {"actor": "camp"},
                        "until": {"defeated": {"definition": "grunt", "count": 20}},
                        "pressure": {"within": 6.0, "damage": 5, "every_ms": 2300}}],
        "source": source()
    })
}

/// "Defend the camp against 20 Tarantula Ambushers": won at the twentieth kill.
#[test]
fn a_defend_fight_wins_at_twenty_kills() {
    let mut run = Replay::start(&parse(&camp()), 1);
    let mut kills = 0;
    for wave in 0..5 {
        run.step(if wave == 0 { 3_000 } else { 12_000 });
        assert_eq!(
            run.waves().len(),
            wave + 1,
            "a wave of four every twelve seconds"
        );
        kills += run.clear("wave:a");
        assert_eq!(state(&run, "hold").1, kills as u32);
        assert_eq!(run.run.outcome(), (kills == 20).then_some(true));
    }
    assert_eq!(kills, 20);
    // The open world has no door: the last goal is the win.
    assert_eq!(run.count(&DirectorAct::Win), 1);
    assert_eq!(run.count(&DirectorAct::OpenExit), 0);
    assert_eq!(run.goal_facts().last(), Some(&("hold".to_owned(), 20, 20)));
}

/// The same fight is lost the moment the ward falls.
#[test]
fn a_defend_fight_fails_when_the_ward_dies() {
    let mut run = Replay::start(&parse(&camp()), 1);
    run.step(3_000);
    assert_eq!(run.clear("wave:a"), 4);
    let lost = run.kill(run.guid("camp"));
    assert!(lost.contains(&DirectorAct::Lose), "{lost:?}");
    assert_eq!(state(&run, "hold").0, GoalState::Failed);
    assert_eq!(run.run.outcome(), Some(false));
    // Nothing more happens in a lost run.
    assert!(run.step(60_000).is_empty());
    assert_eq!(run.waves().len(), 1);
    assert_eq!(run.run.kills, 4, "the ward is not an enemy defeated");
}

#[test]
fn an_escort_arrives_or_is_lost() {
    let escort = parse(&fight(
        611,
        json!({
            "points": {"road": [[0, 0, 10], [0, 0, 40]]},
            "actors": {"vip": {"definition": "captive", "at": [0, 0, 0]},
                       "thug": {"definition": "grunt", "at": [0, 0, 30]}},
            "objectives": [{"id": "walk", "kind": "escort", "target": {"actor": "vip"}, "route": "road", "speed": 2.0}]
        }),
    ));
    let mut safe = Replay::start(&escort, 1);
    safe.fact(Signal::Named("arrived:vip".into()));
    assert_eq!(state(&safe, "walk").0, GoalState::Done);
    assert!(safe.run.exit_is_open());
    let mut lost = Replay::start(&escort, 1);
    assert!(lost.kill(lost.guid("vip")).contains(&DirectorAct::Lose));
}

/// Signals, phases, conditions, waits and the fight-only actions.
#[test]
fn the_fight_script_runs_in_the_behaviour_language() {
    let scripted = parse(&fight(
        612,
        json!({
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]},
                       "add1": {"definition": "grunt", "at": [3, 0, 10], "dormant": true, "tags": ["adds"]},
                       "add2": {"definition": "grunt", "at": [-3, 0, 10], "dormant": true, "tags": ["adds"]}},
            "points": {"ring": [[9, 0, 9]]},
            "waves": [{"id": "late", "spawn": [{"definition": "mage", "count": 2, "at": "ring"}]}],
            "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}},
                           {"id": "style", "kind": "collect", "target": {"pickup": "never"}, "count": 3, "bonus": true}],
            "script": [
                {"id": "half", "when": {"health_below": {"tag": "actor:boss", "pct": 50}}, "once": true,
                 "do": [{"say": {"text_id": 4242}, "on": "actor:boss"}, {"phase": {"n": 2}},
                        {"wake": {"tag": "adds"}, "wait_ms": 1500}, {"signal": {"name": "enraged"}}]},
                {"id": "more", "when": {"signal": {"name": "enraged"}}, "if": [{"phase": 2}, {"tag_alive": {"tag": "adds", "min": 2}}],
                 "do": [{"spawn_wave": {"id": "late"}}, {"credit": {"id": "style", "n": 3}}]},
                {"id": "pulse", "when": {"every": {"ms": 1000, "first_ms": 500}}, "max": 2, "do": [{"signal": {"name": "pulse"}}]},
                {"id": "pity", "when": {"tag_dead": {"tag": "adds", "left": 0}}, "do": [{"open_exit": {}}]}
            ]
        }),
    ));
    let mut run = Replay::start(&scripted, 1);
    let boss = run.guid("boss");
    run.step(3_000);
    assert_eq!(
        run.count(&DirectorAct::Signal("pulse".into())),
        2,
        "`max` stops the timer rule"
    );
    run.run.set_health(boss, 60);
    assert!(run.step(100).is_empty());
    run.run.set_health(boss, 40);
    let at_half = run.step(100);
    assert_eq!(
        at_half.len(),
        1,
        "the line now, the rest after the wait: {at_half:?}"
    );
    assert!(
        matches!(&at_half[0], DirectorAct::Actor { guid, act: Act::Say(line) } if *guid == boss && line.text_id == Some(4242))
    );
    assert!(run.living("adds").is_empty());
    run.step(1_400);
    assert!(
        run.living("adds").is_empty(),
        "the wake waits a second and a half"
    );
    let woke = run.step(100);
    assert_eq!(run.living("adds").len(), 2);
    assert!(woke.contains(&DirectorAct::Signal("enraged".into())));
    assert!(
        woke.contains(&DirectorAct::Wave("late".into())),
        "phase 2 with both adds up: {woke:?}"
    );
    assert_eq!(
        state(&run, "style").0,
        GoalState::Done,
        "`credit` finished the bonus goal"
    );
    // The health trigger fired once, though the boss stays under half.
    run.run.set_health(boss, 10);
    run.step(5_000);
    assert_eq!(run.waves(), ["late"]);
    // Both adds down opens the exit although the boss lives; the door then wins the fight.
    run.clear("adds");
    assert!(run.run.exit_is_open());
    assert_eq!(state(&run, "boss").0, GoalState::Active);
    assert_eq!(run.leave(), [DirectorAct::Win]);
}

#[test]
fn the_script_can_fail_win_and_set_goals_and_a_clock_can_run_out() {
    let timed = parse(&fight(
        613,
        json!({
            "rules": {"time_limit_s": 60},
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}}],
            "script": [{"id": "mercy", "when": {"signal": {"name": "spared"}}, "do": [{"set_objective": {"id": "boss", "state": "done"}}]},
                       {"id": "flee", "when": {"signal": {"name": "fled"}}, "do": [{"fail": {}}]},
                       {"id": "gift", "when": {"signal": {"name": "gift"}}, "do": [{"win": {}}]}]
        }),
    ));
    let mut spared = Replay::start(&timed, 1);
    spared.fact(Signal::Named("spared".into()));
    assert_eq!(state(&spared, "boss"), (GoalState::Done, 1, 1));
    assert!(spared.run.exit_is_open());
    let mut fled = Replay::start(&timed, 1);
    assert_eq!(fled.fact(Signal::Named("fled".into())), [DirectorAct::Lose]);
    let mut gift = Replay::start(&timed, 1);
    assert_eq!(gift.fact(Signal::Named("gift".into())), [DirectorAct::Win]);
    let mut slow = Replay::start(&timed, 1);
    assert!(slow.step(59_900).is_empty());
    assert_eq!(
        slow.step(100),
        [DirectorAct::Lose],
        "the fight's clock ran out"
    );
}

/// Ten knockouts are allowed in a battle and shared by the group; the eleventh loses it.
#[test]
fn bullseye_ends_the_duel_on_the_first_knockout() {
    let duel = osfr_tools::encounter::director::load_dir(&content()).unwrap()
        .into_iter().find(|f| f.id == 14119).unwrap();
    let mut run = Replay::start(&duel, 1);
    assert_eq!(duel.group_max(), 1);
    assert_eq!(run.knock_out(), [DirectorAct::Lose]);
    assert_eq!(run.run.outcome(), Some(false));
}

#[test]
fn the_eleventh_knockout_loses_a_battle() {
    let battle = parse(&fight(
        620,
        json!({
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}}]
        }),
    ));
    let mut run = Replay::start(&battle, 2);
    for taken in 1..=10 {
        // Either member's knockout comes off the same allowance.
        let fact = Signal::PlayerDown {
            guid: 1 + taken % 2,
        };
        assert!(run.fact(fact).is_empty(), "knockout {taken} is allowed");
        assert_eq!(run.run.knockouts_left(), 10 - taken as u32);
    }
    assert_eq!(run.knock_out(), [DirectorAct::Lose]);
    assert_eq!(run.run.outcome(), Some(false));
    // A dungeon allows fifteen, a file may say otherwise, a duel none.
    let mut three = fight(
        621,
        json!({
            "rules": {"knockouts": 3},
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}}]
        }),
    );
    assert_eq!(parse(&three).knockouts(), 3);
    three["rules"] = json!({});
    three["kind"] = json!("dungeon");
    assert_eq!(parse(&three).knockouts(), 15);
}

/// The same limit through the engine: damage knocks the player out, the window opens, the
/// client's request stands the player up where they fell, and the eleventh ends the run.
#[test]
fn knockouts_in_the_engine_stand_the_player_up_until_the_allowance_is_gone() {
    let (dir, mut engine) = engine_with(&[fight(
        620,
        json!({
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14, "target": {"actor": "boss"}}]
        }),
    )]);
    enter(&mut engine, 620, 1_000);
    let mut now = 1_000;
    // Each knockout lands after the last stand-up's fight grace (at most a minute) is over.
    for taken in 1..=10_u32 {
        now += 61_000;
        let down = engine.receive_arena_damage(u32::MAX, now);
        assert_eq!(
            engine.run_phase(),
            Some(EncounterPhase::Fighting),
            "knockout {taken}"
        );
        assert_eq!(engine.player_health().0, 0);
        let window = down
            .replies
            .iter()
            .find(|r| r.starts_with(&[41, 0, 125, 0]))
            .expect("the knockout window");
        assert_eq!(
            window[12..16],
            10_000_i32.to_le_bytes(),
            "ten seconds to recover"
        );
        assert_eq!(
            window[16..20],
            0_i32.to_le_bytes(),
            "and no price inside a fight"
        );
        assert_eq!(engine.fight_run().unwrap().knockouts_left(), 10 - taken);
        // L1236: the knocked-out state (35/20) goes ahead of the window, live's 0x81 (knocked out,
        // still alive), so the client shows the player down.
        let state_at = |replies: &[Vec<u8>]| -> Option<(usize, u32)> {
            let at = replies.iter().position(|r| r.starts_with(&[35, 0, 20, 0]))?;
            Some((at, u32::from_le_bytes(replies[at][12..16].try_into().unwrap())))
        };
        let (at, bits) = state_at(&down.replies).expect("the knocked-out state");
        assert_eq!(bits, 0x81);
        let window_at = (down.replies.iter()).position(|r| r.starts_with(&[41, 0, 125, 0]));
        assert!(Some(at) < window_at, "the state before the window");
        // The fight goes on around a player who is down.
        assert!(down.replies.iter().all(|r| !r.starts_with(&[39, 0, 18])));
        let up = engine
            .handle(&stand_up(), 1, [0.0; 3], BRAWLER, now + 500)
            .unwrap();
        assert_eq!(
            engine.player_health().0,
            engine.player_health().1,
            "full health"
        );
        assert!(
            up.replies.iter().any(|r| r.starts_with(&[41, 0, 126, 0])),
            "the window closes"
        );
        let (_, bits) = state_at(&up.replies).expect("the standing state");
        assert_eq!(bits & 0x81, 0x1, "alive and no longer knocked out: {bits:#x}");
        assert!(up.zoning.is_none(), "where they fell, not at the safe spot");
    }
    let last = engine.receive_arena_damage(u32::MAX, now + 61_000);
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Lost));
    assert!(last.facts.contains(&FightFact::Lost { fight: 620 }));
    assert!(
        last.replies.iter().any(|r| r.starts_with(&[39, 0, 18])),
        "game over"
    );
    let rows = score_rows(&last.replies);
    assert_eq!(
        rows["scorePlayerKnockouts"],
        (0, 10, 0),
        "none left of ten, and no points"
    );
    assert_eq!(rows["scoreTotalScore"].2, 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// Owner 2026-11-13: "add an identifier for enemies spawned in dungeons and inside instances
/// that they don't get the ui interact menu pop up". Every hostile the engine spawns in an
/// instance draws no press-X reach, whatever its numbers: a kind that states no hit (a prop to
/// destroy, a dummy) had a 3 m reach under the old "a hostile that hits" rule.
/// L1213 (A43): the instance values are live's reach 100 with the fight cursor (Cursors.txt 11),
/// which keeps press-X off (native, 2026-11-14); reach 0 made the enemy unclickable.
#[test]
fn an_instance_enemy_draws_no_press_x_even_without_a_hit() {
    let (dir, mut engine) = engine_with(&[fight(
        622,
        json!({
            "kinds": {
                "chief": {"definition_id": 7003, "name": "Chief", "name_id": 1, "model_id": 3, "rank": "boss", "boss": true},
                "post": {"definition_id": 7004, "name": "Post", "name_id": 2, "model_id": 3, "rank": "object", "damage": 0}
            },
            "actors": {
                "boss": {"definition": "chief", "at": [0, 0, 10]},
                "post": {"definition": "post", "at": [3, 0, 10]}
            },
            "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14, "target": {"actor": "boss"}}]
        }),
    )]);
    let replies = enter(&mut engine, 622, 1_000);
    let hostile: Vec<_> = (replies.iter())
        .filter(|r| r.starts_with(&[35, 0, 2, 0]))
        .map(|r| osfr_tools::startup_world::parse_add_npc(r).unwrap())
        .filter(|npc| npc.disposition == 0)
        .collect();
    assert_eq!(hostile.len(), 2, "the chief and the post are drawn hostile");
    let cursor = |guid: u64| {
        (replies.iter().filter(|r| r.starts_with(&[35, 0, 12, 0]))).find_map(|r| {
            (r[8..].chunks_exact(11)).find(|e| e[..8] == guid.to_le_bytes()).map(|e| e[9])
        })
    };
    for npc in hostile {
        assert_eq!(npc.interact_range, 100, "{}: live's instance reach", npc.npc_name);
        assert_eq!(npc.is_interactable, 1, "{}: still clickable", npc.npc_name);
        assert_eq!(cursor(npc.actor_id), Some(11), "{}: the fight cursor", npc.npc_name);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Owner 2026-11-13: "when running out of knockouts it doesn't send you back to the over world".
/// A lost run waits on its results card; when the card is never closed, the tick sends the player
/// back to the world after `combat_rules.json` `revive.lost_exit_ms` (at most ten minutes).
#[test]
fn a_lost_run_returns_to_the_world_when_its_card_is_never_closed() {
    let (dir, mut engine) = engine_with(&[fight(
        623,
        json!({
            "rules": {"knockouts": 1},
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14, "target": {"actor": "boss"}}]
        }),
    )]);
    enter(&mut engine, 623, 1_000);
    engine.receive_arena_damage(u32::MAX, 2_000);
    engine
        .handle(&stand_up(), 1, [0.0; 3], BRAWLER, 2_500)
        .unwrap();
    // Past any fight grace (at most a minute): the second knockout loses the run.
    let lost = engine.receive_arena_damage(u32::MAX, 70_000);
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Lost));
    assert!(lost.replies.iter().any(|r| r.starts_with(&[39, 0, 18])), "game over");
    let waiting = engine.tick([0.0; 3], BRAWLER, 70_001).unwrap();
    assert!(waiting.zoning.is_none(), "the card stays up a while");
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Lost));
    let back = engine.tick([0.0; 3], BRAWLER, 70_001 + 600_001).unwrap();
    assert!(back.zoning.is_some(), "back to the world");
    assert_eq!(engine.run_phase(), None, "the run is closed");
    assert!(
        back.replies.iter().any(|r| r.starts_with(&[41, 0, 121, 0])),
        "the client lets go of the battle too, or it refuses the group's next one"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A one-hit fight won by a click on its exit door: the time of the win, the door's guid and
/// place. The win was paid in that click, once.
fn won_at_the_door(engine: &mut EncounterEngine, id: u32) -> (u64, u64, [f32; 3]) {
    enter(engine, id, 1_000);
    let boss = engine.standing_enemies()[0].0;
    engine.attack(boss, [0.0; 3], BRAWLER, 0, 2_000).unwrap();
    let def = engine.fight_run().unwrap().definition();
    let (door, at) = (def.guid(None), def.exit_spot());
    let won = engine.handle(&click(door), 1, at, BRAWLER, 3_000).unwrap();
    assert_eq!((won.win_completed, won.rewards.len()), (Some(id), 1), "paid by the door");
    assert!(won.zoning.is_none(), "the results card comes first");
    assert!(engine.tick(at, BRAWLER, 3_100).unwrap().zoning.is_none());
    (3_100, door, at)
}

/// The way home from a won run: into the world, the client's battle let go, nothing paid again.
fn assert_home(back: &EncounterOutcome, engine: &EncounterEngine) {
    assert!(back.zoning.is_some(), "back to the world");
    let at = |head: &[u8]| back.replies.iter().position(|r| r.starts_with(head)).unwrap();
    assert!(at(&[47, 0, 7]) < at(&[41, 0, 121, 0]), "an open card closes before its row goes");
    assert!(back.rewards.is_empty() && back.win_completed.is_none(), "paid once");
    assert_eq!(engine.run_phase(), None, "the run is closed");
}

/// 0.6.0 play test: a new player won, the results card never opened and nothing led home. The
/// tick (`won_exit_ms`) and another click on the door both do now; the second half of a double
/// click (`won_door_ms`) does not skip the card.
#[test]
fn a_won_run_returns_to_the_world_when_its_card_is_never_closed() {
    let (dir, mut engine) = engine_with(&[fight(
        631,
        json!({
            "kinds": {"weak": {"definition_id": 7003, "name": "Weak", "name_id": 1, "model_id": 3,
                               "max_health": 1}},
            "actors": {"boss": {"definition": "weak", "at": [0, 0, 1]}},
            "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14, "target": {"actor": "boss"}}]
        }),
    )]);
    let (shown, door, at) = won_at_the_door(&mut engine, 631);
    let mut waiting = engine.clone();
    let early = waiting.tick(at, BRAWLER, shown + 30_000).unwrap();
    assert!(early.zoning.is_none(), "time to read the card and turn the wheel");
    let back = waiting.tick(at, BRAWLER, shown + 600_001).unwrap();
    assert_home(&back, &waiting);

    let twice = engine.handle(&click(door), 1, at, BRAWLER, shown + 200).unwrap();
    assert!(twice.zoning.is_none(), "a double click leaves the card alone");
    let far = [at[0] + 50.0, at[1], at[2]];
    let distant = engine.handle(&click(door), 1, far, BRAWLER, shown + 60_001).unwrap();
    assert!(distant.zoning.is_none(), "only from beside the door");
    let back = engine.handle(&click(door), 1, at, BRAWLER, shown + 60_001).unwrap();
    assert_home(&back, &engine);
    let _ = std::fs::remove_dir_all(dir);
}

/// Owner 2026-11-13: "3-4 seconds of invincibility after a combat knockout". A player who
/// stands up takes no enemy damage for the fight grace (`combat_rules.json`
/// `revive.fight_grace_ms`, at most a minute), and is hit again once it is over.
#[test]
fn a_player_who_stands_up_takes_no_damage_for_the_fight_grace() {
    let (dir, mut engine) = engine_with(&[fight(
        621,
        json!({
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14, "target": {"actor": "boss"}}]
        }),
    )]);
    enter(&mut engine, 621, 1_000);
    let down = engine.receive_arena_damage(u32::MAX, 2_000);
    assert_eq!(engine.player_health().0, 0, "knocked out");
    let instance = engine.state().active.as_ref().unwrap().instance_id;
    // The client leaves with the instance of the last 41 packet: a zero here broke Leave.
    let battle = [621_u32.to_le_bytes(), instance.to_le_bytes()].concat();
    let names_the_run = |out: &EncounterOutcome, sub: u8| {
        out.replies.iter().any(|r| r.starts_with(&[41, 0, sub, 0]) && r[4..12] == battle)
    };
    assert!(names_the_run(&down, 125));
    // The window's click blocker goes again, and Leave takes a player home who still lies there.
    let clickable = osfr_tools::base_ui::execute_script("ClickBlockerHighZ.Hide", &[]).unwrap();
    let at = |packet: &dyn Fn(&Vec<u8>) -> bool| down.replies.iter().position(packet);
    assert!(at(&|r| r.starts_with(&[41, 0, 125, 0])) < at(&|r| *r == clickable));
    let mut leaving = engine.clone();
    let quit = [&[41, 0, 109, 0][..], &battle].concat();
    let home = leaving.handle(&quit, 1, [0.0; 3], BRAWLER, 2_100).unwrap();
    assert!(names_the_run(&home, 126) && home.zoning.is_some());
    assert_eq!(leaving.player_health().0, leaving.player_health().1, "home on their feet");
    for (encounter, run) in [(620_u32, instance), (621, instance + 1)] {
        let mut stale = stand_up();
        stale[4..8].copy_from_slice(&encounter.to_le_bytes());
        stale[8..12].copy_from_slice(&run.to_le_bytes());
        let ignored = engine.handle(&stale, 1, [0.0; 3], BRAWLER, 2_400).unwrap();
        assert!(!ignored.changed && ignored.replies.is_empty() && ignored.zoning.is_none());
        assert_eq!(engine.player_health().0, 0, "a previous run cannot revive this one");
    }
    let up = engine
        .handle(&stand_up(), 1, [0.0; 3], BRAWLER, 2_500)
        .unwrap();
    assert!(names_the_run(&up, 126));
    let full = engine.player_health();
    assert_eq!(full.0, full.1, "stands up at full health");
    let guarded = engine.receive_arena_damage(u32::MAX, 2_501);
    assert_eq!(engine.player_health(), full, "no damage right after standing up");
    assert!(
        guarded.replies.iter().all(|r| !r.starts_with(&[41, 0, 125, 0])),
        "and no knockout"
    );
    assert_eq!(engine.fight_run().unwrap().knockouts_left(), 9);
    engine.receive_arena_damage(full.1 / 2, 2_500 + 60_001);
    assert!(engine.player_health().0 < full.1, "hit again after the grace");
    assert_eq!(engine.run_phase(), Some(EncounterPhase::Fighting));
    let _ = std::fs::remove_dir_all(dir);
}

/// A39 (owner 2026-11-13): the Bixie Workers could not be freed. The client makes an actor
/// clickable only through its 35/12 hover cursor, and no ally ever got one. A captive a `free`
/// goal targets now gets the talk cursor (5) when it appears and a click frees it; its
/// `interact` toggle switches that off, and then a click frees nobody.
#[test]
fn a_captive_gets_the_talk_cursor_and_its_toggle_switches_it_off() {
    let captive_fight = |id: u32, interact: Value| {
        fight(
            id,
            json!({
                "kind": "dungeon",
                "actors": {
                    "boss": {"definition": "chief", "at": [0, 0, 40]},
                    "worker": {"definition": "captive", "at": [0, 0, 5], "tags": ["captive"],
                               "interact": interact}
                },
                "objectives": [
                    {"id": "boss", "kind": "defeat", "text_id": 14, "target": {"actor": "boss"},
                     "primary": true},
                    {"id": "bonus", "kind": "free", "text_id": 15, "target": {"tag": "captive"},
                     "count": 1, "bonus": true}
                ]
            }),
        )
    };
    for (id, interact, cursor) in [(625, Value::Null, true), (626, json!({"enabled": false}), false)] {
        let (dir, mut engine) = engine_with(&[captive_fight(id, interact)]);
        let replies = enter(&mut engine, id, 1_000);
        let worker = (replies.iter())
            .filter(|r| r.starts_with(&[35, 0, 2, 0]))
            .map(|r| osfr_tools::startup_world::parse_add_npc(r).unwrap())
            .find(|npc| npc.npc_name == "Captive")
            .expect("the captive is drawn")
            .actor_id;
        let mut hover = vec![35, 0, 12, 0, 1, 0, 0, 0];
        hover.extend(worker.to_le_bytes());
        hover.extend([1, 5, 0]);
        assert_eq!(replies.contains(&hover), cursor, "fight {id}: the talk cursor");
        engine.handle(&click(worker), 1, [0.0, 0.0, 5.0], BRAWLER, 2_000).unwrap();
        let freed = engine.fight_run().unwrap().goal("bonus").unwrap().1;
        assert_eq!(freed, u32::from(cursor), "fight {id}: the click frees the captive");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A40 (owner 2026-11-13: "when killing enemies they have a chance to drop gold stacks, but our
/// enemies don't"): an instance enemy's coin pile pays the coins of its fight's tier, and a fight
/// with no difficulty counts as tier 1.
#[test]
fn an_instance_coin_pile_pays_the_coins_of_the_fights_tier() {
    let shipped: Value =
        serde_json::from_str(include_str!("../data/content/power_ups.json")).unwrap();
    for (id, difficulty) in [(627_u32, 0_u64), (628, 3)] {
        let mut kinds = kinds();
        kinds["grunt"]["power_up_table"] = json!("t_coins");
        kinds["grunt"]["max_health"] = json!(1);
        let coin_fight = fight(
            id,
            json!({
                "kind": "dungeon", "difficulty": difficulty, "kinds": kinds,
                "actors": {
                    "boss": {"definition": "chief", "at": [0, 0, 40]},
                    "grunt": {"definition": "grunt", "at": [0, 0, 3]}
                },
                "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14,
                                "target": {"actor": "boss"}, "primary": true}]
            }),
        );
        let (dir, mut engine) = engine_with(&[coin_fight]);
        let mut power_ups = shipped.clone();
        power_ups["tables"]["t_coins"] =
            json!({"guaranteed": ["coins_small"], "source": "test table"});
        let path = dir.join("power_ups.json");
        std::fs::write(&path, power_ups.to_string()).unwrap();
        engine.load_power_ups(&path).unwrap();
        enter(&mut engine, id, 1_000);
        let nearest = |engine: &osfr_tools::encounter::EncounterEngine| {
            (engine.standing_enemies().into_iter())
                .filter(|e| e.1[2] < 20.0)
                .map(|e| (e.0, e.1))
                .next()
        };
        let (mut now, mut spot) = (2_000, [0.0; 3]);
        while let Some((grunt, at)) = nearest(&engine) {
            assert!(now < 60_000, "fight {id}: the grunt falls");
            spot = at;
            engine.attack(grunt, at, BRAWLER, 0, now).unwrap();
            now += 700;
        }
        let landing = power_ups["kinds"]["coins_small"]["duration_ms"].as_u64().unwrap();
        let picked = engine.tick(spot, BRAWLER, now + landing).unwrap();
        let tier = difficulty.max(1) as usize - 1;
        let coins = shipped["kinds"]["coins_small"]["coins_by_tier"][tier].as_u64().unwrap();
        let paid: Vec<u64> = picked.rewards.iter().map(|r| u64::from(r.coins)).collect();
        assert_eq!(paid, [coins], "fight {id}: tier {}", tier + 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// L1242 (tester notes, dungeons 10: "coins from earlier kills left floating after leaving"): a
/// coin pile still on the ground when the player leaves the run is removed from the client.
#[test]
fn leaving_a_run_removes_the_coin_piles_left_on_the_ground() {
    let mut kinds = kinds();
    kinds["grunt"]["power_up_table"] = json!("t_coins");
    kinds["grunt"]["max_health"] = json!(1);
    let id = 629;
    let coin_fight = fight(
        id,
        json!({
            "kind": "dungeon", "kinds": kinds,
            "actors": {
                "boss": {"definition": "chief", "at": [0, 0, 40]},
                "grunt": {"definition": "grunt", "at": [0, 0, 3]}
            },
            "objectives": [{"id": "boss", "kind": "defeat", "text_id": 14,
                            "target": {"actor": "boss"}, "primary": true}]
        }),
    );
    let (dir, mut engine) = engine_with(&[coin_fight]);
    let mut power_ups: Value =
        serde_json::from_str(include_str!("../data/content/power_ups.json")).unwrap();
    power_ups["tables"]["t_coins"] = json!({"guaranteed": ["coins_small"], "source": "test table"});
    let path = dir.join("power_ups.json");
    std::fs::write(&path, power_ups.to_string()).unwrap();
    engine.load_power_ups(&path).unwrap();
    enter(&mut engine, id, 1_000);
    let mut now = 2_000;
    let mut piles = Vec::new();
    while let Some((grunt, at)) = (engine.standing_enemies().into_iter())
        .find(|e| e.1[2] < 20.0)
        .map(|e| (e.0, e.1))
    {
        assert!(now < 60_000, "the grunt falls");
        let out = engine.attack(grunt, at, BRAWLER, 0, now).unwrap();
        piles.extend(spawned(&out.replies).into_iter().filter(|guid| guid >> 32 == 0x5057_5550));
        now += 700;
    }
    assert_eq!(piles.len(), 1, "the grunt drops one coin pile");
    assert_eq!(engine.pickup_count(), 1, "it is still on the ground");

    let left = engine.exit().unwrap();
    let guid = piles[0].to_le_bytes();
    let stop = left.replies.iter().position(|p| p.starts_with(&[35, 0, 42, 0]) && p[4..12] == guid)
        .expect("leaving mid-burst stops the effect");
    let remove = left.replies.iter().position(|p| p.starts_with(&[35, 0, 3, 0]) && p[6..14] == guid)
        .expect("leaving removes the pile from the client");
    assert!(stop < remove);
    assert!(left.rewards.is_empty());
    assert_eq!(engine.pickup_count(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// A73 (native, 2026-11-29): each battle left through 41/109 kept its goal in the Goals panel,
/// so the fifth battle listed five goals. Leaving clears the panel (47/5, `ObjectiveWindowHide`).
#[test]
fn leaving_a_run_clears_the_goals_panel() {
    let (dir, mut engine) = engine_with(&[fight(
        630,
        json!({
            "kind": "dungeon",
            "actors": {"guard": {"definition": "grunt", "at": [0, 0, 30]}},
            "objectives": [{"id": "guard", "kind": "defeat", "text_id": 14,
                            "target": {"actor": "guard"}, "primary": true}]
        }),
    )]);
    enter(&mut engine, 630, 1_000);
    let left = engine.exit().unwrap();
    assert!(
        left.replies.iter().any(|r| r.as_slice() == [47, 0, 5]),
        "leaving sends 47/5"
    );
    // 47/5 empties the rows' data but the panel's Flash list keeps them (Frida, 11-30); only the
    // client's Lua ObjectiveWindow:Clear resets it, through 47/7 ExecuteScript.
    let clear = osfr_tools::base_ui::execute_script("ObjectiveWindow.Clear", &[]).unwrap();
    assert!(left.replies.contains(&clear), "leaving runs ObjectiveWindow:Clear");
    let _ = std::fs::remove_dir_all(dir);
}

/// A26 (native, 2026-11-13): the Bixie Hive's first guards stood 32-34 m from the arrival,
/// inside the 40 m chase limit, and charged the player before they could act. In a dungeon (an
/// unpaced fight) an enemy standing there from the start waits until the player comes within
/// its `notice` (`behaviours.json`, 15 m unless a preset says otherwise) or hits it.
#[test]
fn a_dungeon_guard_waits_until_the_player_comes_close() {
    let (dir, mut engine) = engine_with(&[fight(
        624,
        json!({
            "kind": "dungeon",
            "actors": {"guard": {"definition": "grunt", "at": [0, 0, 30]}},
            "objectives": [{"id": "guard", "kind": "defeat", "text_id": 14, "target": {"actor": "guard"}}]
        }),
    )]);
    let guard = spawned(&enter(&mut engine, 624, 1_000))[0];
    let moved = |replies: &[Vec<u8>]| {
        (replies.iter()).any(|r| r.starts_with(&[125, 0]) && r[2..10] == guard.to_le_bytes())
    };
    let mut now = 1_000;
    for _ in 0..40 {
        now += 250;
        let out = engine.tick([0.0; 3], BRAWLER, now).unwrap();
        assert!(!moved(&out.replies), "30 m away the guard stands at {now} ms");
    }
    let came = (0..20).any(|_| {
        now += 250;
        moved(&engine.tick([0.0, 0.0, 18.0], BRAWLER, now).unwrap().replies)
    });
    assert!(came, "12 m away the guard notices the player");
    let _ = std::fs::remove_dir_all(dir);
}

/// The score is built from the fight's own values (packet 62's names).
#[test]
fn the_score_is_built_from_the_fights_values() {
    let scored = parse(&fight(
        630,
        json!({
            "rules": {"score": {"per_enemy": 300, "per_knockout_left": 25000, "knockout_penalty": 5000,
                                "quick_value": 100000, "quick_loss_per_s": 500, "quick_time_s": 1}},
            "actors": {"a": {"definition": "grunt", "at": [0, 0, 10]}, "b": {"definition": "grunt", "at": [1, 0, 10]},
                       "c": {"definition": "grunt", "at": [2, 0, 10]}},
            "objectives": [{"id": "all", "kind": "defeat", "target": {"all": true}},
                           {"id": "keys", "kind": "collect", "target": {"pickup": "key"}, "bonus": true}]
        }),
    ));
    let mut run = Replay::start(&scored, 1);
    run.step(21_000);
    run.knock_out();
    run.knock_out();
    run.clear("kind:grunt");
    run.leave();
    let card = run.run.score(run.now + 99_000);
    assert_eq!(card.enemy_points, 3 * 300);
    assert_eq!(
        card.time_bonus,
        100_000 - 20 * 500,
        "500 a second after the first, frozen at the win"
    );
    assert_eq!((card.knockouts_left, card.knockouts_allowed), (8, 10));
    assert_eq!(card.knockout_points, 25_000 - 2 * 5_000);
    assert_eq!(
        (
            card.goals,
            card.goal_points,
            card.bonus_goals,
            card.bonus_points
        ),
        (1, 5_000, 0, 0)
    );
    assert_eq!(card.total, 900 + 90_000 + 15_000 + 5_000);
    // Five knockouts use the whole reward up; more cost nothing further.
    let mut clumsy = Replay::start(&scored, 1);
    for _ in 0..7 {
        clumsy.knock_out();
    }
    clumsy.clear("kind:grunt");
    clumsy.leave();
    assert_eq!(clumsy.run.score(clumsy.now).knockout_points, 0);
    // A lost run keeps its kills and earns no bonus.
    let mut lost = Replay::start(&scored, 1);
    lost.kill(lost.guid("a"));
    for _ in 0..11 {
        lost.knock_out();
    }
    let card = lost.run.score(lost.now);
    assert_eq!(
        (
            card.enemy_points,
            card.time_bonus,
            card.knockout_points,
            card.total
        ),
        (300, 0, 0, 300)
    );
}

/// A group changes what an enemy is worth in health; the roster and goals stay the same.
#[test]
fn a_run_remembers_its_party_size() {
    let battle = parse(&fight(
        640,
        json!({
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}}]
        }),
    ));
    assert_eq!(Replay::start(&battle, 1).run.group, 1);
    assert_eq!(Replay::start(&battle, 3).run.group, 3);
    assert_eq!(battle.group_max(), 4);
    let small = parse(&fight(
        641,
        json!({
            "rules": {"group_max": 2},
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "boss", "kind": "defeat", "target": {"actor": "boss"}}]
        }),
    ));
    assert_eq!(small.group_max(), 2);
}

/// A relog resumes the run: what was done stays done, and nothing already answered fires again.
#[test]
fn a_saved_run_resumes_where_it_stopped() {
    use osfr_tools::encounter::director::{Run, run::Saved};
    let battle = parse(&fight(
        650,
        json!({
            "points": {"ring": [[9, 0, 9]]},
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "waves": [{"id": "w1", "when": {"fight_started": {"after_ms": 1000}},
                       "spawn": [{"definition": "grunt", "count": 3, "at": "ring"}]},
                      {"id": "w2", "when": {"wave_left": {"wave": "w1", "left": 0}},
                       "spawn": [{"definition": "grunt", "count": 2, "at": "ring"}]}],
            "objectives": [{"id": "all", "kind": "defeat", "target": {"all": true}}],
            "script": [{"id": "hello", "when": {"clock": {"ms": 500}}, "once": true, "do": [{"signal": {"name": "hello"}}]}]
        }),
    ));
    let mut before = Replay::start(&battle, 1);
    before.step(1_000);
    before.knock_out();
    let pack = before.living("wave:w1");
    before.kill(pack[0]);
    before.kill(pack[1]);
    assert_eq!(before.count(&DirectorAct::Signal("hello".into())), 1);
    // The save goes through JSON, as it does in the character file.
    let text = serde_json::to_string(&before.run.save()).unwrap();
    let saved: Saved = serde_json::from_str(&text).unwrap();
    let run = Run::restore(&battle, &saved, 900_000).expect("the save fits its fight");
    let mut after = Replay {
        run,
        now: 900_000,
        acts: Vec::new(),
        plain: Vec::new(),
    };
    assert!(
        after.step(100).is_empty(),
        "nothing already answered fires again"
    );
    assert_eq!(after.run.goal("all"), Some((GoalState::Active, 2, 6)));
    assert_eq!((after.run.kills, after.run.knockouts_left()), (2, 9));
    assert_eq!(after.living("wave:w1"), [pack[2]]);
    after.kill(pack[2]);
    assert_eq!(
        after.waves(),
        ["w2"],
        "the next wave still follows the last wolf"
    );
    // A save of another fight, or of a file that changed shape, is dropped.
    let other = parse(&fight(
        651,
        json!({
            "actors": {"boss": {"definition": "chief", "at": [0, 0, 10]}},
            "objectives": [{"id": "all", "kind": "defeat", "target": {"all": true}}]
        }),
    ));
    assert!(Run::restore(&other, &saved, 0).is_none());
    assert!(Run::restore(&battle, &Saved::default(), 0).is_none());
}
