//! Trail of Betrayal: a tower needs one surviving captain, not one particular captain.
#[path = "support/fight_kit.rs"]
mod fight_kit;

use fight_kit::*;
use osfr_tools::encounter::{
    EncounterEngine,
    director::{DirectorAct, Life, Run, Signal, fight::GoalState},
};
use serde_json::{Value, json};

// A short, right-angled road makes a skipped bend, double step or reset to spawn visible.
fn trail() -> Value {
    let mut kinds = kinds();
    kinds["captive"]["max_health"] = json!(100);
    kinds["captive"]["damage"] = json!(500);
    kinds["crate"]["max_health"] = json!(100);
    kinds["crate"]["damage"] = json!(0);
    let towers: Vec<_> = (1..=4).map(|n| json!({
        "id": format!("tower_{n}"), "kind":"escort", "target":{"tag":"captains"},
        "route":format!("road_{n}"), "speed":4, "follow_m":21, "primary":true,
        "text_id":91016+n, "heal_percent":25
    })).collect();
    let mut fight = json!({
        "schema_version":1, "id":13050, "kind":"dungeon", "place":arena(),
        "source":source(), "kinds":kinds,
        "actors":{
            "captain_1":{"definition":"captive", "at":[0,0,0], "tags":["captains"]},
            "captain_2":{"definition":"captive", "at":[0,0,-1], "tags":["captains"]},
            "captain_3":{"definition":"captive", "at":[0,0,-2], "tags":["captains"], "max_health":10},
            "captain_4":{"definition":"captive", "at":[0,0,-3], "tags":["captains"]},
            "guard":{"definition":"crate", "at":[0,0,2], "tags":["trolls"]}
        },
        "points":{
            "road_1":[[0,0,2],[0,0,4],[0,0,6]], "road_2":[[6,0,6]],
            "road_3":[[6,0,10]], "road_4":[[10,0,10]]
        },
        "objectives":towers
    });
    fight["objectives"][0]["pressure"] = json!({"within":10,"damage":40,"every_ms":1000});
    fight
}

fn enter_trail(fight: Value) -> EncounterEngine {
    let (dir, mut engine) = engine_with(&[fight]);
    engine.set_player_guid(77);
    let mut player = home();
    player.guid = 77;
    engine.begin(13050, player, BRAWLER).unwrap();
    engine.on_zone_ready(BRAWLER, 1000).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    engine
}

fn guid(engine: &EncounterEngine, key: &str) -> u64 {
    let fight = engine.fight_run().unwrap().definition();
    fight.guid(Some(fight.roster.iter().position(|s| s.key == key).unwrap()))
}

fn moved(packets: &[Vec<u8>], guid: u64) -> Option<[f32; 3]> {
    packets.iter().rev().find(|p| p.starts_with(&[125, 0]) && p[2..10] == guid.to_le_bytes())
        .map(|p| std::array::from_fn(|i| f32::from_le_bytes(p[10+i*4..14+i*4].try_into().unwrap())))
}

fn hp(packets: &[Vec<u8>], guid: u64) -> Option<u32> {
    packets.iter().rev().find(|p| p.starts_with(&[35, 0, 5, 0]) && p[4..12] == guid.to_le_bytes())
        .map(|p| u32::from_le_bytes(p[20..24].try_into().unwrap()))
}

#[test]
fn first_arrival_heals_survivors_and_the_rear_still_rounds_the_bend_after_reload() {
    let mut engine = enter_trail(trail());
    let lead = guid(&engine, "captain_1");
    let rear = guid(&engine, "captain_2");
    let fallen = guid(&engine, "captain_3");
    let first = engine.tick([0.; 3], BRAWLER, 1250).unwrap().replies;
    assert_eq!(moved(&first, lead), Some([0., 0., 1.]));
    assert_eq!(moved(&first, rear), None);
    for t in [1500, 1750, 2000, 2250] {
        engine.tick([0.; 3], BRAWLER, t).unwrap();
    }
    let arrival = engine.tick([0.; 3], BRAWLER, 2500).unwrap().replies;
    assert_eq!(moved(&arrival, lead), Some([0., 0., 6.]));
    assert_eq!(moved(&arrival, rear), Some([0., 0., 4.]));
    assert_eq!(hp(&arrival, lead), Some(85));
    assert_eq!(hp(&arrival, rear), Some(85));
    assert_eq!(hp(&arrival, fallen), None);
    let run = engine.fight_run().unwrap();
    let save = engine.state().active.as_ref().unwrap().run_save.as_ref().unwrap();
    let saved = serde_json::from_value(serde_json::to_value(save).unwrap()).unwrap();
    let resumed = Run::restore(run.definition(), &saved, 9000).unwrap();
    let rear_slot = run.definition().roster.iter().position(|s| s.key == "captain_2").unwrap().to_string();
    let checkpoint = serde_json::to_value(resumed.save()).unwrap();
    assert_eq!(checkpoint["spots"][&rear_slot][0], json!([0., 0., 4.]));
    assert_eq!(checkpoint["wounded_allies"][&rear_slot], 85);
    assert_eq!(resumed.life(fallen), Some(Life::Dead));
    assert_eq!(resumed.goal("tower_1"), Some((GoalState::Done, 1, 1)));
    assert_eq!(resumed.goal("tower_2"), Some((GoalState::Active, 0, 1)));
    assert!(run.is_inside("escort:tower_1") && resumed.is_inside("escort:tower_1"));
    assert!(!run.is_inside("escort:captain_1"));
    let reload = engine.on_zone_ready(BRAWLER, 2500).unwrap().replies;
    assert_eq!(hp(&reload, rear), Some(85));
    assert!(!spawned(&reload).contains(&fallen));
    let step = engine.tick([0.; 3], BRAWLER, 2750).unwrap().replies;
    assert_eq!(moved(&step, lead), Some([1., 0., 6.]));
    assert_eq!(moved(&step, rear), Some([0., 0., 5.]));
    for t in (3000..=6000).step_by(250) {
        engine.tick([0.; 3], BRAWLER, t).unwrap();
    }
    assert!(engine.fight_run().unwrap().exit_is_open());
}

#[test]
fn a_rider_far_uphill_does_not_stop_an_escort_that_never_waits() {
    let mut fight = trail();
    fight["objectives"][0]["follow_m"] = json!(2000);
    let mut engine = enter_trail(fight);
    let lead = guid(&engine, "captain_1");
    let step = engine.tick([0., 40., 60.], BRAWLER, 1250).unwrap().replies;
    assert_eq!(moved(&step, lead), Some([0., 0., 1.]));
    // An ordinary escort still waits for a player on another floor.
    let mut engine = enter_trail(trail());
    let step = engine.tick([0., 40., 0.], BRAWLER, 1250).unwrap().replies;
    assert_eq!(moved(&step, lead), None);
}

#[test]
fn an_escort_crosses_a_bridge_the_ground_data_does_not_know() {
    use osfr_tools::terrain::{HeightGrid, Terrain};
    let mut fight = trail();
    fight["objectives"][0].as_object_mut().unwrap().remove("pressure");
    fight["points"]["road_1"] = json!([[0,0,2],[0,0,40]]);
    fight["points"]["road_2"] = json!([[0,0,42]]);
    let mut engine = enter_trail(fight);
    let lead = guid(&engine, "captain_1");
    // Banks a little above the road, and a gorge whose side falls 1 m per metre between them.
    let mut grid = HeightGrid::new([-4., -8.], [4., 48.], 1.).unwrap();
    for (from, to) in [([-8., 0.5], [10., 0.5]), ([10., 0.5], [22., -12.]), ([22., -12.], [34., 0.5]), ([34., 0.5], [48., 0.5])] {
        let corner = |x: f32, [z, y]: [f32; 2]| [x, y, z];
        grid.add_triangle([corner(-4., from), corner(4., from), corner(4., to)]);
        grid.add_triangle([corner(-4., from), corner(4., to), corner(-4., to)]);
    }
    let dir = std::env::temp_dir().join(format!("osfr-escort-bridge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let zone = engine.fight_run().unwrap().definition().place.zone;
    std::fs::write(dir.join(format!("zone_{zone}.hgt")), grid.to_bytes()).unwrap();
    engine.set_terrain(Some(std::sync::Arc::new(Terrain::load(&dir).unwrap())));
    std::fs::remove_dir_all(&dir).unwrap();
    let (mut at, mut low, mut high) = ([0.; 3], 0f32, 0f32);
    for t in (1250..=12_000).step_by(250) {
        if let Some(next) = moved(&engine.tick([0., 0., at[2]], BRAWLER, t).unwrap().replies, lead) {
            at = next;
            (low, high) = (low.min(at[1]), high.max(at[1]));
        }
    }
    assert!(at[2] >= 40., "stopped on the bridge: {at:?}");
    assert!(low >= -3., "walked down the gorge to {low}");
    assert!((high - 0.5).abs() < 0.11, "no longer stands on the real ground: {high}");
}

#[test]
fn the_time_limit_stops_counting_once_the_way_out_is_open() {
    let mut fight = trail();
    fight["rules"] = json!({"time_limit_s": 60});
    let fight = parse(&fight);
    for won in [false, true] {
        let mut run = Replay::start(&fight, 1);
        for n in 1..=if won { 4 } else { 3 } {
            run.fact(Signal::Named(format!("arrived:tower_{n}")));
        }
        assert_eq!(run.run.exit_is_open(), won);
        assert_eq!(run.step(61_000).contains(&DirectorAct::Lose), !won);
    }
}

#[test]
fn losing_the_last_captain_only_fails_before_the_final_tower() {
    let fight = parse(&trail());
    for secured in [false, true] {
        let mut run = Replay::start(&fight, 1);
        let mut captains = run.living("captains");
        let last = captains.pop().unwrap();
        for guid in captains { run.kill(guid); }
        run.fact(Signal::Named("arrived:captain_4".into()));
        assert_eq!(run.run.goal("tower_1"), Some((GoalState::Active, 0, 1)));
        for n in 1..=if secured { 4 } else { 3 } {
            run.fact(Signal::Named(format!("arrived:tower_{n}")));
        }
        assert_eq!(run.run.outcome(), None);
        assert_eq!(run.kill(last).contains(&DirectorAct::Lose), !secured);
        assert_eq!(run.run.exit_is_open(), secured);
    }
}

#[test]
fn tag_assistance_picks_one_nearby_live_enemy_per_interval_but_cannot_clear_the_pack() {
    let mut fight = trail();
    // Isolate assist targeting. Three adjacent attackers otherwise kill the
    // captain on the second tick (3 x 40 pressure against 100 HP).
    fight["objectives"][0].as_object_mut().unwrap().remove("pressure");
    fight["actors"]["captain_1"]["assist"] = json!({
        "target":"trolls", "reach":4, "interval_ms":2300, "animation":1001
    });
    for (key, x, dormant) in [("distant", 8, false), ("near", 1, false), ("asleep", 0, true)] {
        fight["actors"][key] = json!({"definition":"crate", "at":[x,0,0], "tags":["trolls"], "dormant":dormant});
    }
    let mut engine = enter_trail(fight);
    let health = |engine: &EncounterEngine, key: &str| {
        let id = guid(engine, key);
        engine.state().active.as_ref().unwrap().enemies.iter().find(|e| e.guid == id).unwrap().health
    };
    let away = [40., 0., 0.];
    engine.tick(away, BRAWLER, 1250).unwrap();
    assert_eq!(health(&engine, "near"), 1);
    assert_eq!(health(&engine, "asleep"), 100);
    engine.tick(away, BRAWLER, 3450).unwrap();
    assert_eq!(health(&engine, "guard"), 100);
    engine.tick(away, BRAWLER, 3550).unwrap();
    assert_eq!(health(&engine, "guard"), 1);
    assert_eq!(health(&engine, "distant"), 100);
    assert_eq!(engine.fight_run().unwrap().kills, 0);
}

#[test]
fn tag_escorts_refuse_hostiles_and_invalid_checkpoint_healing() {
    let mut fight = trail();
    fight["objectives"][0]["heal_percent"] = json!(101);
    assert!(refusal(&fight).contains("heal_percent"));
    fight["objectives"][0]["heal_percent"] = json!(25);
    fight["actors"]["guard"]["tags"] = json!(["trolls", "captains"]);
    assert!(refusal(&fight).contains("escort tag"));
}
