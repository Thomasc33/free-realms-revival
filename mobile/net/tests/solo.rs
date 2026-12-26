//! The solo server and the client together, on real content: start, create a character, walk among
//! NPCs, talk, save, copy the save, stop, and find everything again after a restart.
//!
//! `FREEREALMS_NET_FIXTURE` names a folder with copies of an installed game's `content`, `terrain`
//! and `client` (`Resources`, `locale`, `FreeRealms.exe`), and of a save in `state` if there is one.
//! Nothing in it is written: the test plays on copies. Without the variable it skips.
use freerealms_net::*;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().map(Result::unwrap) {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Every file with its size and time.
fn listing(dir: &Path, out: &mut BTreeMap<PathBuf, (u64, std::time::SystemTime)>) {
    for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
        let data = entry.metadata().unwrap();
        if data.is_dir() {
            listing(&entry.path(), out);
        } else {
            out.insert(entry.path(), (data.len(), data.modified().unwrap()));
        }
    }
}

/// Events for `time`, or until `stop` says so.
fn listen(client: &Client, time: Duration, mut stop: impl FnMut(&Event) -> bool) -> Vec<Event> {
    let end = Instant::now() + time;
    let mut seen = Vec::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let Some(event) = client.next_event(left.min(Duration::from_millis(50))) else { continue };
        assert!(!matches!(event, Event::Expired | Event::Disconnected(_)), "{event:?}");
        let done = stop(&event);
        seen.push(event);
        if done {
            break;
        }
    }
    seen
}

fn place(events: &[Event]) -> [f32; 3] {
    let last = events.iter().rev().find_map(|event| match event {
        Event::SelfMoved { position, .. } => Some(*position),
        _ => None,
    });
    last.expect("the server placed the player")
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (a[0] - b[0]).hypot(a[2] - b[2]) < 0.5
}

fn summary(events: &[Event]) -> String {
    let mut kinds = BTreeMap::<String, usize>::new();
    for event in events {
        let kind = match event {
            Event::Packet(bytes) => format!("raw {}/{}", bytes[0], bytes.get(2).copied().unwrap_or(0)),
            Event::Added(actor) => format!("added {:?}", actor.kind),
            other => format!("{other:?}").split([' ', '(']).next().unwrap_or_default().to_owned(),
        };
        *kinds.entry(kind).or_default() += 1;
    }
    format!("{kinds:?}")
}

#[test]
fn a_player_walks_saves_and_comes_back() {
    let Some(fixture) = std::env::var_os("FREEREALMS_NET_FIXTURE").map(PathBuf::from) else {
        eprintln!("skipped: FREEREALMS_NET_FIXTURE is not set");
        return;
    };
    let root = std::env::temp_dir().join(format!("freerealms-net-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let config = SoloConfig {
        content: fixture.join("content"),
        terrain: Some(fixture.join("terrain")),
        client: fixture.join("client"),
        state: root.join("state"),
        device: root.join("device"),
    };
    let mut before = BTreeMap::new();
    listing(&fixture, &mut before);

    // A new player on an empty save.
    let began = Instant::now();
    let solo = Solo::start(&config).unwrap();
    println!("started in {:?}", began.elapsed());
    assert!(solo.running());
    // Another program on the device finds no login to use up, and cannot keep the player out of the
    // world either; the player may log in as often as they like.
    assert!(solo.realm().login.ip().is_loopback());
    assert!(server_identity(solo.realm().broker).is_err(), "no key broker");
    let strangers: Vec<_> =
        (0..100).map(|_| std::net::UdpSocket::bind("127.0.0.1:0").unwrap()).collect();
    for (id, stranger) in (0u32..).zip(&strangers) {
        let hello = [&[0, 1, 0, 0, 0, 3][..], &id.to_be_bytes(), &[0, 0, 2, 0], b"CGAPI_527\0"].concat();
        stranger.send_to(&hello, solo.realm().login).unwrap();
    }
    for _ in 0..60 {
        characters(solo.realm()).unwrap();
    }
    assert!(Solo::start(&config).is_err(), "one solo server at a time");
    assert!(characters(solo.realm()).unwrap().is_empty());
    let mut stranger = solo.realm().clone();
    stranger.key[0] ^= 1;
    assert!(characters(&stranger).is_err(), "another key does not get in");
    let mut impostor = solo.realm().clone();
    impostor.server_id[0] ^= 1;
    assert!(characters(&impostor).is_err(), "another server is refused");

    for (look, first) in [
        (StartingLook::HumanFemale, "Willow"),
        (StartingLook::HumanMale, "Rowan"),
        (StartingLook::PixieFemale, "Clover"),
        (StartingLook::PixieMale, "Bramble"),
    ] {
        let new = new_character(&config.client, look, first, "Tester").unwrap();
        let client = Client::connect(solo.realm(), Character::New(new)).unwrap();
        assert!(client.connected(), "{look:?}");
    }
    let rows = characters(solo.realm()).unwrap();
    println!("characters: {rows:?}");
    assert_eq!(rows.len(), 4);
    assert_eq!((rows[0].name.as_str(), rows[0].model), ("Willow Tester", 60));

    let began = Instant::now();
    let client = Client::connect(solo.realm(), Character::First).unwrap();
    println!("in the world after {:?}", began.elapsed());
    assert_eq!(client.guid(), rows[0].guid);
    let arrival = listen(&client, Duration::from_secs(4), |_| false);
    println!("arrival: {}", summary(&arrival));
    assert!(arrival.iter().any(|event| matches!(event, Event::Zone(zone) if !zone.name.is_empty())));
    let npcs: Vec<&Actor> = arrival
        .iter()
        .filter_map(|event| match event {
            Event::Added(actor) if actor.kind == ActorKind::Npc => Some(&**actor),
            _ => None,
        })
        .collect();
    for npc in npcs.iter().filter(|npc| !npc.name.is_empty()).take(5) {
        println!("npc {} {:?} model {} at {:?}", npc.guid, npc.name, npc.model, npc.position);
    }
    assert!(npcs.iter().any(|npc| npc.model != 0 && !npc.name.is_empty()), "named NPCs in view");

    // Walk 60 m as a frame loop would, at 6 m/s, then talk to the nearest NPC.
    let start = place(&arrival);
    let mut here = start;
    let mut walked = Vec::new();
    for step in 1..=600 {
        here = [start[0] + step as f32 * 0.1, start[1], start[2]];
        client.walk(here, std::f32::consts::FRAC_PI_2);
        walked.extend(listen(&client, Duration::from_millis(16), |_| false));
    }
    println!("walk: {}", summary(&walked));
    assert!(!walked.iter().any(|event| matches!(event, Event::SelfMoved { .. })), "not put back");
    let target = npcs
        .iter()
        .filter(|npc| npc.interactable)
        .min_by_key(|npc| ((npc.position[0] - here[0]).hypot(npc.position[2] - here[2]) * 10.0) as i64)
        .expect("somebody to talk to");
    let beside = [target.position[0] + 1.0, target.position[1], target.position[2]];
    client.walk(beside, 0.0);
    client.interact(target.guid);
    client.chat("hello from the phone");
    let answers = listen(&client, Duration::from_secs(3), |_| false);
    println!("answers of {:?}: {}", target.name, summary(&answers));

    // About to be suspended: the pose is on disk at once, not at the next five-second save.
    let spot = [beside[0] + 2.0, beside[1], beside[2]];
    client.walk(spot, 0.0);
    listen(&client, Duration::from_millis(400), |_| false);
    let began = Instant::now();
    solo.save().unwrap();
    println!("saved in {:?}", began.elapsed());
    let copy = root.join("copy");
    solo.save_copy(&copy).unwrap();
    assert!(solo.save_copy(&copy).is_err(), "a copy never overwrites");
    let saved = |state: &Path| {
        fs::read_to_string(state.join("characters").join(format!("{}.json", client.guid()))).unwrap()
    };
    assert_eq!(saved(&copy), saved(&config.state));
    assert!(copy.join("identity.accounts.json").is_file());
    assert!(!copy.join("identity.accounts.json.lock").exists());

    // Stopped with the player still in the world, a little further on.
    let last = [spot[0] + 2.0, spot[1], spot[2]];
    client.walk(last, 0.0);
    listen(&client, Duration::from_millis(400), |_| false);
    let began = Instant::now();
    solo.stop().unwrap();
    println!("stopped in {:?}", began.elapsed());
    drop(client);
    let other = SoloConfig { state: root.join("other/state"), ..config.clone() };
    assert!(Solo::start(&other).is_err(), "one save folder per process");

    // The same process starts again and the player stands where they stopped.
    let began = Instant::now();
    let solo = Solo::start(&config).unwrap();
    println!("started again in {:?}", began.elapsed());
    let client = Client::connect(solo.realm(), Character::First).unwrap();
    let back = place(&listen(&client, Duration::from_secs(2), |_| false));
    println!("left {last:?}, back at {back:?}");
    assert!(near(last, back));
    client.leave();
    solo.stop().unwrap();

    // The save the copy holds is a whole one: it plays, at the place of the copy.
    fs::remove_dir_all(&config.state).unwrap();
    copy_tree(&copy, &config.state);
    let solo = Solo::start(&config).unwrap();
    let client = Client::connect(solo.realm(), Character::First).unwrap();
    assert!(near(spot, place(&listen(&client, Duration::from_secs(2), |_| false))));
    drop(client);
    drop(solo);

    // A damaged save: the server starts, does not let the character in, and the player is told so.
    let characters = config.state.join("characters");
    for file in fs::read_dir(&characters).unwrap().map(|file| file.unwrap().path()) {
        if file.extension().is_none_or(|kind| kind != "json") {
            fs::remove_file(file).unwrap();
            continue;
        }
        let mut save: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        if let Some(inventory) = save.pointer_mut("/gameplay/inventory") {
            inventory["next_instance_id"] = 0.into();
            fs::write(file, save.to_string()).unwrap();
        }
    }
    let solo = Solo::start(&config).unwrap();
    assert_eq!(Client::connect(solo.realm(), Character::First).err().as_deref(), Some(NOT_LET_IN));
    drop(solo);

    // A save from a PC: another device's key is in it, and its character is still there.
    if fixture.join("state").is_dir() {
        fs::remove_dir_all(&config.state).unwrap();
        copy_tree(&fixture.join("state"), &config.state);
        let solo = Solo::start(&config).unwrap();
        let client = Client::connect(solo.realm(), Character::First).unwrap();
        let seen = listen(&client, Duration::from_secs(3), |_| false);
        println!("the PC's save: {}", summary(&seen));
        place(&seen);
        client.leave();
        solo.stop().unwrap();
    }

    let mut after = BTreeMap::new();
    listing(&fixture, &mut after);
    assert!(before == after, "content, terrain and client stay as they were");
    fs::remove_dir_all(&root).unwrap();
}
