//! A realm event's enemies in the shared field: the shipped pack's events, moved to the test's
//! place. They appear when the event opens, say their lines, are hurt and fall, and the next wave
//! comes; a field that starts anew has them as strong as before.
use super::shared_field_save_failure::{AT, table_with};
use super::*;
use osfr_tools::world_events::WorldEventCommand;
use world_event_routing::realm_routing;

#[test]
fn event_enemies_appear_speak_and_fall_in_the_shared_field() {
    if !test_support::bin_test_target("fieldrealm") {
        return;
    }
    // From the second wave on: the tantrums always say something.
    let Some((mut table, mut now)) = at_event("wrong_jar", 1) else { return };
    let first = up(&table);
    assert!(!first.is_empty(), "the first wave is up");
    for key in &table.keys {
        assert!(first.is_subset(&table.server.sessions[key].known_npcs), "and on every screen");
    }

    // The field starts anew in the middle of the event: its enemies are as strong as before.
    let health = |table: &test_support::Table| -> Vec<Option<u32>> {
        first.iter().map(|guid| table.field().health(*guid)).collect()
    };
    let strong = health(&table);
    table.server.membership.restart_field(0);
    assert_ne!(health(&table), strong, "the new field knows of no event");
    run(&mut table, &mut now, 100);
    assert_eq!(health(&table), strong, "the realm puts them up again");

    for blow in 0..600 {
        let Some(target) = up(&table).into_iter().find(|guid| first.contains(guid)) else { break };
        table.send(blow % 4, &attack(target), now);
        run(&mut table, &mut now, 200);
    }
    assert!(up(&table).is_disjoint(&first), "the first wave fell");
    let line = |guid: &u64| [&[15, 0, 1, 0][..], &[0, 0], &guid.to_le_bytes()].concat();
    let lines: Vec<_> = first.iter().map(line).collect();
    for seen in &table.seen {
        assert!(seen.iter().any(|packet| lines.iter().any(|line| packet.starts_with(line))), "their words are heard");
    }
    for _ in 0..100 {
        run(&mut table, &mut now, 100);
    }
    assert!(!up(&table).is_empty(), "the next wave comes");
}

/// The Big Quiet loses its share for a cheer and nothing for a blow, in a field started anew too.
#[test]
fn an_enemy_that_only_minds_noise_loses_the_same_share_after_a_restart() {
    if !test_support::bin_test_target("fieldrealm") {
        return;
    }
    let Some((mut table, mut now)) = at_event("big_quiet", 0) else { return };
    let quiet = up(&table).pop_first().expect("it is up");
    let mut lost = Vec::new();
    for restart in [false, true] {
        if restart {
            table.server.membership.restart_field(0);
            run(&mut table, &mut now, 100);
        }
        let full = table.field().health(quiet).unwrap();
        table.send(0, &attack(quiet), now);
        assert_eq!(table.field().health(quiet), Some(full), "a blow does nothing");
        realm_routing::noise(&table.server.world, 1, ChatChannel::Say);
        run(&mut table, &mut now, 100);
        lost.push((full, full - table.field().health(quiet).unwrap()));
        run(&mut table, &mut now, 10_000); // past the wait between two cheers
    }
    assert_eq!(lost[0], lost[1]);
    let (full, share) = lost[0];
    assert!(share > 1 && share < full / 10, "{share} of {full}");
}

/// Four players at event `key`, its first `skip` waves left out and the next one up.
fn at_event(key: &str, skip: usize) -> Option<(test_support::Table, u64)> {
    let mut folder = PathBuf::new();
    let table = table_with(|content| {
        let world = content.with_extension("world");
        let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/plus-events-lively-days");
        osfr_tools::mods::build(&content, &[pack], &world).unwrap();
        let file = world.join("realm_events.json");
        let mut events: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        events["rotations"] = json!([]);
        let list = events["events"].as_array_mut().unwrap();
        list.retain(|event| event["key"] == key);
        let places = list[0]["places"].as_array_mut().unwrap();
        places.truncate(1);
        let from: Vec<f64> = serde_json::from_value(places[0]["position"].clone()).unwrap();
        let moved = |spot: &mut serde_json::Value| {
            for axis in 0..3 {
                spot[axis] = json!(spot[axis].as_f64().unwrap() - from[axis] + f64::from(AT[axis]));
            }
        };
        moved(&mut places[0]["position"]);
        moved(&mut places[0]["bell"]);
        places[0]["spots"].as_array_mut().unwrap().iter_mut().for_each(moved);
        list[0]["goal"]["waves"]["waves"].as_array_mut().unwrap().drain(..skip);
        fs::write(&file, events.to_string()).unwrap();
        folder.clone_from(&world);
        world
    });
    let mut table = table?;
    let options = Options {
        content: Some(folder.clone()),
        account_store: Some(folder.with_extension("accounts.json")),
        ..test_support::options(folder.with_extension("state.json"))
    };
    world_event_routing::schedule(&mut table.server.world, &options);
    let mut now = 1_000;
    run(&mut table, &mut now, 100);
    assert!(up(&table).is_empty(), "nothing before the event");

    let mut host = table.server.sessions.remove(&table.keys[0]).unwrap();
    world_event_routing::apply(&mut host, &mut table.server.world, now, WorldEventCommand::Start(key.into())).unwrap();
    table.server.sessions.insert(table.keys[0], host);
    for _ in 0..100 {
        run(&mut table, &mut now, 100);
    }
    Some((table, now))
}

fn run(table: &mut test_support::Table, now: &mut u64, ms: u64) {
    *now += ms;
    realm_routing::tick(&mut table.server, *now, *now);
    table.tick(*now);
}

/// The event enemies that are up.
fn up(table: &test_support::Table) -> BTreeSet<u64> {
    let stages = world_event_routing::running_events(&table.server.world, 0);
    stages.iter().filter_map(|key| key.strip_prefix("realm:")?.parse().ok()).collect()
}

fn attack(target: u64) -> Vec<u8> {
    [&[26, 0, 10, 0][..], &target.to_le_bytes(), &103_i32.to_le_bytes()].concat()
}
