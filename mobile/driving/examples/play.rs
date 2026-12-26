//! Play races and derbies against the real solo server, without a screen:
//! `play <game folder> <work folder> <MiniGameData row>`. The work folder keeps the save and must be this
//! program's own. Kart rows: 28, 37, 38, 567, 578; derby rows: 39, 40, 41.
mod support;
use fr_assets::Packs;
use fr_driving::{
    car::{Controls, Event as Happened},
    derby::{self, Derby},
    pilot::{Pilot, Ram},
    race::{self, Race},
    world::World,
};
use freerealms_net::{
    wire::{derby as derby_wire, portal},
    *,
};
use glam::Vec3;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (game, work) = (PathBuf::from(&args[0]), PathBuf::from(&args[1]));
    let row: u32 = args[2].parse().unwrap();
    // The Games window numbers its rows itself (`activity_catalogue.json`).
    let rows = [(28, 62), (37, 63), (38, 64), (567, 228), (578, 231), (39, 65), (40, 67), (41, 68)];
    let activity = rows.iter().find(|(game, _)| *game == row).expect("a row with a race or a match").1;
    let config = SoloConfig {
        content: game.join("server/content"),
        terrain: Some(game.join("server/terrain")),
        client: game.join("client"),
        state: work.join("state"),
        device: work.join("device"),
    };
    std::fs::create_dir_all(&work).unwrap();
    let packs = Packs::open(&config.client).unwrap();
    let solo = Solo::start(&config).expect("the solo server");
    let new = new_character(&config.client, StartingLook::HumanFemale, "Willow", "Tester").unwrap();
    let client = Client::connect(solo.realm(), Character::FirstOrNew(new)).unwrap();
    let home = zone(&client, Duration::from_secs(60)).expect("a zone");
    println!("{row}: at home in {}", home.name);
    settle(&client, 3.0);
    client.send(&portal::play(activity as i32));
    let arena = zone(&client, Duration::from_secs(30)).expect("the server refused Play");
    println!("{row}: in {}", arena.name);
    let (world, failures) = World::load(&packs, &arena.name);
    println!("{row}: {} triangles, {} gates, unread {failures:?}", world.triangles(), world.gates());
    let ok = if arena.name.contains("_kt_") {
        race(&client, &config, &arena.name, &world, row)
    } else {
        derby(&client, &world, row)
    };
    let back = zone(&client, Duration::from_secs(30));
    println!("{row}: back in {:?}", back.as_ref().map(|zone| &zone.name));
    let fine = ok && back.is_some_and(|zone| zone.name == home.name);
    client.leave();
    let _ = solo.stop();
    println!("RESULT {row} {}", if fine { "ok" } else { "FAILED" });
    std::process::exit(if fine { 0 } else { 1 });
}

fn packet(client: &Client, wait: Duration) -> Option<Event> {
    let event = client.next_event(wait)?;
    assert!(!matches!(event, Event::Expired | Event::Disconnected(_)), "{event:?}");
    Some(event)
}

fn zone(client: &Client, wait: Duration) -> Option<Zone> {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        match packet(client, Duration::from_millis(50)) {
            Some(Event::Zone(zone)) => return Some(zone),
            Some(Event::System(line)) => println!("  server: {line}"),
            _ => {}
        }
    }
    None
}

fn settle(client: &Client, seconds: f32) {
    let end = Instant::now() + Duration::from_secs_f32(seconds);
    while Instant::now() < end {
        packet(client, Duration::from_millis(20));
    }
}

/// Real time in frames of a sixtieth: `frame` gets what came and the seconds since the last one, and
/// says when it is over.
fn frames(client: &Client, limit: f32, mut frame: impl FnMut(Vec<Vec<u8>>, f32, &mut Vec<Vec<u8>>) -> bool) -> bool {
    let (began, mut last) = (Instant::now(), Instant::now());
    while began.elapsed().as_secs_f32() < limit {
        std::thread::sleep(Duration::from_millis(16).saturating_sub(last.elapsed()));
        let dt = last.elapsed().as_secs_f32();
        last = Instant::now();
        let mut came = Vec::new();
        while let Some(event) = packet(client, Duration::ZERO) {
            if let Event::Packet(bytes) = event {
                came.push(bytes);
            }
        }
        let mut send = Vec::new();
        let over = frame(came, dt, &mut send);
        send.iter().for_each(|message| client.send(message));
        if over {
            return true;
        }
    }
    false
}

fn race(client: &Client, config: &SoloConfig, scene: &str, world: &World, row: u32) -> bool {
    let track = support::track(&config.content, scene);
    let mut race = Race::new(client.guid());
    let mut line = Pilot::new(&track.round, true, 20.0);
    let mut approach = (track.approach.len() > 1).then(|| Pilot::new(&track.approach, false, 20.0));
    line.between_walls(world);
    approach.iter_mut().for_each(|line| line.between_walls(world));
    let (mut top, mut rival_top, mut outs, mut walls, mut shown, mut ready) = (0.0f32, 0.0f32, 0, 0, 0.0, 0.0);
    let mut stage = race.stage;
    let done = frames(client, 660.0, |came, dt, send| {
        came.iter().for_each(|packet| race.hear(packet));
        let mut controls = Controls::default();
        if let Some(car) = &race.car {
            if approach.as_ref().is_some_and(Pilot::finished) {
                approach = None;
                line.start_near(car.pose().position);
            }
            controls = approach.as_mut().unwrap_or(&mut line).drive(car, world, dt);
            top = top.max(car.velocity().length());
        }
        for rival in race.rivals.values() {
            rival_top = rival_top.max(rival.other().velocity.length());
        }
        if race.waiting_for_start() {
            ready += dt;
            if ready > 1.5 {
                println!("{row}: {} rivals on the grid, map {}", race.rivals.len(), race.map);
                race.go(send);
            }
        }
        if controls.steer.abs() < 0.3 {
            shown += dt;
            if shown > 2.0 {
                shown = 0.0;
                race.use_item(send);
            }
        }
        race.update(dt, &controls, Some(world), send);
        if race.stage != stage {
            stage = race.stage;
            println!("{row}: {stage:?} at {:.1} s", race.time);
        }
        for news in race.news.drain(..) {
            match news {
                race::News::Lap(lap) => println!("{row}: lap {lap} at {:.1} s", race.time),
                race::News::Got(item) => println!("{row}:   got {item:?}"),
                race::News::Used(item) => println!("{row}:   used {item:?}"),
                race::News::Car(Happened::Out) => outs += 1,
                race::News::Car(Happened::Wall(speed)) if speed > 5.0 => walls += 1,
                _ => {}
            }
        }
        race.stage == race::Stage::Done
    });
    println!(
        "{row}: top {top:.1} m/s, rivals {rival_top:.1} m/s, out {outs}, walls {walls}, {} gates claimed; the server's own lap: {:.1} s",
        race.claims, track.ai_lap
    );
    for place in race.board() {
        let who = if place.guid == client.guid() { "ME" } else { "" };
        println!("{row}:   {} {:?} laps {}/{} best {:?} total {:?} {who}", place.place, place.guid, place.laps_done, place.laps, place.best_lap, place.total);
    }
    let mut send = Vec::new();
    race.leave(&mut send);
    send.iter().for_each(|message| client.send(message));
    done && race.own_standing().laps_done >= race.own_standing().laps
}

fn derby(client: &Client, world: &World, row: u32) -> bool {
    let mut game: Option<Derby> = None;
    let mut ram = Ram::default();
    let (mut top, mut hits, mut hardest, mut outs, mut ready) = (0.0f32, 0, 0.0f32, 0, 0.0);
    let mut stage = None;
    let done = frames(client, 330.0, |came, dt, send| {
        for packet in &came {
            if let Some(instance) = derby_wire::offered(packet) {
                game.get_or_insert_with(|| Derby::new(client.guid(), instance));
            }
            if let Some(game) = &mut game {
                game.hear(packet, send);
            }
        }
        let Some(game) = &mut game else { return false };
        if game.waiting_for_start() {
            ready += dt;
            if ready > 1.5 {
                game.start(send);
            }
        }
        let mut controls = Controls::default();
        if let Some(car) = &game.car {
            let here = car.pose().position;
            let near = |at: &Vec3| at.distance(here);
            let rivals = game.rivals.values().map(|rival| rival.pose().position);
            if let Some(target) = rivals.min_by(|a, b| near(a).total_cmp(&near(b))) {
                controls = ram.drive(car, target, dt);
            }
            top = top.max(car.velocity().length());
        }
        game.update(dt, &controls, Some(world), send);
        if stage != Some(game.stage) {
            stage = Some(game.stage);
            println!("{row}: {:?} at {:.1} s, {} rivals", game.stage, game.time, game.rivals.len());
        }
        for news in game.news.drain(..) {
            match news {
                derby::News::Car(Happened::Hit { impact, .. }) => (hits, hardest) = (hits + 1, hardest.max(impact)),
                derby::News::Car(Happened::Out) => outs += 1,
                derby::News::Car(_) => {}
                other => println!("{row}:   {:.1} s {other:?}", game.time),
            }
        }
        game.stage == derby::Stage::Done
    });
    let Some(game) = game else { return false };
    println!("{row}: top {top:.1} m/s, {hits} hits, the hardest {hardest:.0} N·s, out {outs}");
    for score in game.board() {
        println!("{row}:   {score:?} {}", if score.guid == client.guid() { "ME" } else { "" });
    }
    let mut send = Vec::new();
    game.leave(&mut send);
    send.iter().for_each(|message| client.send(message));
    done && game.own_score().points > 0
}
