//! The owner's instance pacing (rc-0136, 2026-11-11): every instance fight a player enters
//! from the overworld (a battle starter's fight, or a field battle's own marker) is won solo
//! at its recommended level in 60 to 150 seconds, by the simulator's player with the job's
//! real rotation (`EncounterEngine::simulate_clear`, as `realm sim` runs it), on the shipped
//! engine and the job's shipped bar (`opening-abilities.json`, `job_abilities.json`).
//! "Won" is the run's own verdict: a fight file lets a knocked-out player get up (its
//! `knockouts`), a `field_battles.json` row ends at the first. Dungeons keep their own pace
//! and carry no `instance_pacing.json` row. The table of every fight's time, the health left,
//! the hearts taken and the knockouts prints with `--nocapture`.
use osfr_tools::{
    character_store::CharacterState,
    encounter::{EncounterEngine, pacing::PacingTable, sim::SimEnd},
    opening_abilities::OpeningAbilities,
};
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::PathBuf};

const BRAWLER: i32 = 43;
/// Seconds one player should need, lowest and highest (the owner, 2026-11-11).
const BAND: (f32, f32) = (60.0, 150.0);

fn content() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content")
}

fn json(rel: &str) -> Value {
    serde_json::from_slice(&fs::read(content().join(rel)).unwrap()).unwrap()
}

/// Recommended level: the fight's own gate, or level 1 where it gives none.
fn level(gate: &Value) -> u32 {
    gate.as_u64().unwrap_or(0).max(1) as u32
}

/// (fight id, name, recommended level) of every overworld-entered instance fight that runs
/// today: each battle starter's fight file or battle row, and every `field_battles.json` row
/// whose own marker stands (no entrance runs or counts as it).
fn overworld_fights() -> Vec<(u32, String, u32)> {
    let battles = json("field_battles.json");
    let rows = battles["battles"].as_array().unwrap();
    let row = |id: u64| rows.iter().find(|b| b["id"].as_u64() == Some(id));
    let entrances = json("entrances.json");
    let entrances = entrances["entrances"].as_array().unwrap();
    let mut fights = Vec::new();
    for e in entrances.iter().filter(|e| e["kind"] == "starter") {
        let Some(id) = e["fight"].as_u64() else {
            continue;
        };
        // A starter that runs a battle row runs it under its own encounter id, as a click on it
        // does.
        let run = if row(id).is_some() { e["encounter_id"].as_u64().unwrap() } else { id };
        let file = content().join(format!("fights/{id}.json"));
        let gate = if let Some(b) = row(id).filter(|_| !file.is_file()) {
            b["required_combat_level"].clone()
        } else if file.is_file() {
            let fight: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            fight["entry"]["min_combat_level"].clone()
        } else {
            continue; // a starter whose fight is not built yet stands closed
        };
        fights.push((run as u32, e["title"].as_str().unwrap().to_owned(), level(&gate)));
    }
    let taken: BTreeSet<u64> = (entrances.iter())
        .flat_map(|e| [e["fight"].as_u64(), e["counts_as"].as_u64()])
        .flatten()
        .collect();
    for b in rows.iter().filter(|b| !taken.contains(&b["id"].as_u64().unwrap())) {
        let name = format!("battle {}", b["id"]);
        fights.push((b["id"].as_u64().unwrap() as u32, name, level(&b["required_combat_level"])));
    }
    fights
}

/// The shipped engine as `Gameplay::load` builds it: behaviours, field enemies, camps, battles.
fn engine() -> EncounterEngine {
    let dir = content();
    let mut engine = EncounterEngine::load(&dir, None).unwrap_or_else(|e| panic!("{e}"));
    engine.load_behaviours(&dir.join("behaviours.json")).unwrap();
    engine.load_field_enemies(&dir.join("field_enemies.json")).unwrap();
    engine.load_field_camps(&dir).unwrap();
    engine.load_field_battles(&dir.join("field_battles.json")).unwrap();
    engine.load_power_ups(&dir.join("power_ups.json")).unwrap();
    engine
}

/// The job's bar at a level, as the server gives it (slots 1 to 7).
fn bar(abilities: &OpeningAbilities, job: i32, level: u32) -> Vec<osfr_tools::opening_abilities::JobAbility> {
    (1..=7)
        .filter_map(|slot| abilities.job_slot(job, slot, level).cloned())
        .collect()
}

fn home() -> CharacterState {
    let world = json("encounters.json");
    let at = |v: &Value| [0, 1, 2].map(|i| v[i].as_f64().unwrap() as f32);
    CharacterState {
        guid: 1,
        zone_id: world["world"]["zone_id"].as_u64().unwrap_or(0) as u32,
        position: at(&world["world"]["position"]),
        rotation: [0.0, 0.0, 1.0],
    }
}

#[test]
fn a_pack_can_hit_together_without_bypassing_individual_cooldowns() {
    let engine = engine();
    for id in [14021, 14038, 12311] {
        let mut fight = engine.clone();
        fight.set_player_job(BRAWLER, 13);
        let center = fight.begin(id, home(), BRAWLER).unwrap().zoning.unwrap().position;
        fight.on_zone_ready(BRAWLER, 0).unwrap();
        let mut hits = std::collections::BTreeMap::new();
        let mut first = None;
        let mut repeated = false;
        let mut together = BTreeSet::new();
        for now in (50..=8000).step_by(50) {
            for packet in fight.tick(center, BRAWLER, now).unwrap().replies {
                if packet.starts_with(&[32, 0, 7, 0]) {
                    let guid = u64::from_le_bytes(packet[4..12].try_into().unwrap());
                    if now - *first.get_or_insert(now) < 1000 {
                        together.insert(guid);
                    }
                    if let Some(last) = hits.insert(guid, now) {
                        assert!(now - last >= 2300, "{id}: attacker {guid} repeated too soon");
                        repeated = true;
                    }
                }
            }
        }
        assert!(together.len() >= 2, "{id}: one attacker monopolized the pack");
        assert!(repeated, "{id}: pack stopped attacking");
        assert!(fight.player_health().0 < fight.player_health().1, "{id}: no damage");
    }
}

#[test]
fn incoming_groups_follow_the_current_player_not_the_door_or_previous_kill() {
    let e = engine();
    let settings = json("instance_pacing.json");
    let radius = settings["groups"]["radius_m"].as_f64().unwrap() as f32;
    let gap = settings["groups"]["max_gap_ms"].as_u64().unwrap();
    for id in [14021, 14038, 12311] {
        let mut fight = e.clone();
        fight.set_player_job(BRAWLER, 13);
        let entry = fight.begin(id, home(), BRAWLER).unwrap().zoning.unwrap().position;
        fight.on_zone_ready(BRAWLER, 0).unwrap();
        let mut now = 0;
        let mut center = entry;
        let mut cleared = 0;
        for round in 0..2 {
            while fight.standing_enemies().is_empty() && now - cleared <= gap + 2000 {
                now += 50;
                fight.tick(center, BRAWLER, now).unwrap();
            }
            let pack = fight.standing_enemies();
            assert!(pack.len() >= 2, "{id} group {round} missing");
            if round == 1 {
                assert!((gap..=gap + 200).contains(&(now - cleared)), "{id}: {}", now - cleared);
            }
            for (i, (_, p, _)) in pack.iter().enumerate() {
                let r = (p[0] - center[0]).hypot(p[2] - center[2]);
                assert!((radius - 1.0..=radius + 0.1).contains(&r), "{id} group {round}: {r}");
                for (_, q, _) in &pack[..i] {
                    assert!((p[0] - q[0]).hypot(p[2] - q[2]) > 1.0, "{id} stacked");
                }
            }
            if round == 0 {
                for _ in 0..90 {
                    let Some((guid, at, _)) = fight.standing_enemies().first().copied() else { break };
                    now += 800;
                    fight.attack(guid, at, BRAWLER, 0, now).unwrap();
                    fight.tick(at, BRAWLER, now).unwrap();
                }
                assert!(fight.standing_enemies().is_empty(), "{id}: first group alive");
                cleared = now;
                center[0] -= 16.0;
            }
        }
    }
}

#[test]
fn pixie_hunters_keeps_its_solo_clear_budget_with_independent_attackers() {
    let engine = engine();
    let mut abilities = OpeningAbilities::load(&content()).unwrap();
    abilities.load_job_abilities(&content().join("job_abilities.json")).unwrap();
    // The captured clearing (difficulty 2, no entry gate), and the authored level-3 starter.
    for (id, level) in [(12311, 1), (14085, 3)] {
        let sim = engine.simulate_clear(id, level, BRAWLER, &bar(&abilities, BRAWLER, level), home()).unwrap();
        println!("{id}: {:?} at {} s, health {}/{}", sim.end, sim.seconds, sim.health, sim.max_health);
        assert!(sim.end == SimEnd::Won && (BAND.0..=BAND.1).contains(&sim.seconds),
            "{id}: {:?} in {} s", sim.end, sim.seconds);
    }
}

/// Bristlewood Glade goes easier on a player alone, never on a group (`alone_damage_percent`).
#[test]
fn a_battle_is_eased_for_a_player_alone_only() {
    let mut fight = engine();
    fight.set_player_job(BRAWLER, 5);
    fight.begin(13007, home(), BRAWLER).unwrap();
    fight.on_zone_ready(BRAWLER, 0).unwrap();
    let full = fight.player_health().0;
    fight.receive_arena_damage(100, 100);
    assert_eq!(fight.player_health().0, full - 75, "alone");
    let arena = fight.open_arena(1).unwrap();
    assert!(fight.enter_arena(&arena, 1));
    fight.receive_arena_damage(100, 200);
    assert_eq!(fight.player_health().0, full - 175, "in a group");
}

#[test]
fn birthday_eaters_finish_their_meals_unless_pulled_from_the_table() {
    for (id, level, actor, status, table) in [
        (14113, 1, "batch_1_1", "super_size", [137., 0., 126.]),
        (14114, 13, "monster", "cake_power", [141., 0., 122.]),
    ] {
        for pull in [false, true] {
            let mut engine = engine();
            engine.set_player_job(BRAWLER, level);
            engine.begin(id, home(), BRAWLER).unwrap();
            engine.on_zone_ready(BRAWLER, 1000).unwrap();
            let def = engine.fight_run().unwrap().definition();
            let eater = def.guid(def.roster.iter().position(|s| s.key == actor));
            let arrival = [137., -0.1, 144.];
            // Approach without striking, then retreat. Only count hits after returning.
            if pull {
                engine.tick(table, BRAWLER, 1250).unwrap();
            }
            let before = engine.state().player_health;
            let until = if pull { 12_000 } else { 42_000 };
            for ms in (1500..=until).step_by(250) {
                engine.tick(arrival, BRAWLER, ms).unwrap();
                if engine.state().player_health < before {
                    break;
                }
            }
            if pull {
                assert!(engine.state().player_health < before, "{actor} did not follow");
            } else {
                assert!(engine.has_status(eater, status, until), "{actor} abandoned its meal");
            }
        }
    }
}

#[test]
fn every_overworld_instance_fight_takes_one_to_two_and_a_half_minutes_solo() {
    let engine = engine();
    let mut abilities = OpeningAbilities::load(&content()).unwrap();
    abilities.load_job_abilities(&content().join("job_abilities.json")).unwrap();
    let (mut table, mut bad) = (String::new(), Vec::new());
    table.push_str(
        "fight  name                        level  result   seconds  health left  hearts  knockouts\n",
    );
    let fights = overworld_fights();
    assert!(fights.len() >= 20, "{} overworld instance fights", fights.len());
    for (id, name, level) in fights {
        if id == 14112 {
            // This quest duel is on film from arrival at 14s to victory by 34s
            // (vokALCeGZqY). The ordinary multi-pack band would stretch it 3–7x.
            let sim = engine.simulate_clear(id, 10, BRAWLER, &bar(&abilities, BRAWLER, 10), home()).unwrap();
            assert_eq!(sim.end, SimEnd::Won, "{name}");
            assert!((1.0..=20.0).contains(&sim.seconds), "{name}: {}s", sim.seconds);
            continue;
        }
        if id == 14098 {
            // Docaloc's volunteers wait for one simultaneous Shock Paddles cast
            // (medic_shock_paddles.rs). A normal Brawler rotation must never win.
            let sim = engine.simulate_clear(id, level, BRAWLER, &bar(&abilities, BRAWLER, level), home()).unwrap();
            assert_eq!(sim.end, SimEnd::Timeout, "{name} should wait for the Medic");
            assert_eq!(sim.dealt, 0, "{name}: ordinary attacks hurt the volunteers");
            continue;
        }
        if matches!(id, 14125 | 14128 | 14131) {
            // Escorts: the simulator fights but neither walks with its charge nor races.
            continue;
        }
        let job = match id { 14118 => 12, 14119 => 35, _ => BRAWLER };
        let line = match engine.simulate_clear(id, level, job, &bar(&abilities, job, level), home()) {
            Err(why) => {
                let why = why.to_string();
                bad.push(format!("{id} {name}: {why}"));
                format!("{id:<6} {name:<27} {level:>5}  {why}\n")
            }
            Ok(sim) => {
                // The Club's packs come one after another as filmed, and the simulator walks to none.
                let least = if id == 14017 { 45.0 } else { BAND.0 };
                let paced = sim.end == SimEnd::Won && (least..=BAND.1).contains(&sim.seconds);
                if !paced {
                    bad.push(format!("{id} {name}: {:?} in {:.0} s", sim.end, sim.seconds));
                }
                format!(
                    "{id:<6} {name:<27} {level:>5}  {:<7} {:>7.0}  {:>5}/{:<5}  {:>6}  {:>9}\n",
                    format!("{:?}", sim.end),
                    sim.seconds,
                    sim.health,
                    sim.max_health,
                    sim.hearts,
                    sim.knockouts
                )
            }
        };
        table.push_str(&line);
    }
    println!("{table}");
    assert!(
        bad.is_empty(),
        "{} fights are not won solo in {}-{} s:\n{}",
        bad.len(),
        BAND.0,
        BAND.1,
        bad.join("\n")
    );
}

/// The owner: pacing is for the fights entered from the overworld; dungeons keep their pace.
#[test]
fn pacing_rows_are_overworld_fights_only() {
    // A starter that runs a battle row is paced under the row it counts as.
    let entrances = json("entrances.json");
    let ran: BTreeSet<u32> = (entrances["entrances"].as_array().unwrap().iter())
        .filter(|e| e["kind"] == "starter")
        .filter_map(|e| e["fight"].as_u64())
        .map(|id| id as u32)
        .collect();
    let overworld: BTreeSet<u32> = overworld_fights().into_iter().map(|f| f.0).collect();
    let overworld: BTreeSet<u32> = overworld.union(&ran).copied().collect();
    let table = PacingTable::load(&content()).unwrap();
    let ids: Vec<u32> = table.ids().collect();
    assert!(!ids.is_empty(), "the shipped table paces the overworld fights");
    for id in ids {
        assert!(overworld.contains(&id), "{id} has a pacing row but is no overworld instance fight");
    }
}
