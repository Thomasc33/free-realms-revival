//! T889: what two clients on one shared gateway get from a field enemy click, from the derby
//! trainer, from the kart race NPC and from Pirate's Plunder's line. Every packet takes the socket path
//! (`Session::dispatch_message`, the shared-field step) through `test_support::Table`; nothing
//! calls an internal.
#[path = "fishing_fixtures.rs"]
#[allow(dead_code)] // the shared fixtures module also ships builders this test does not use
mod fixtures;
#[path = "../../../tests/support/pickup_packets.rs"]
mod pickup_packets;
#[path = "../../../tests/common/round70_content.rs"]
#[allow(dead_code)] // this test uses the paths, not the fixture builder
mod round70_content;
use super::test_support::{self, Scratch, Table};
use super::*;
use fixtures::{fish_option, npc};
use osfr_tools::{
    character_store::CharacterState,
    gameplay::{Gameplay, GameplayState},
};
use pickup_packets::said as says;

const HOOLIGAN: u64 = 100000004667;
const HOOLIGAN_AT: [f32; 3] = [-2033.0, -34.1, 634.0];
const ARCHER: u64 = 100000004675;
const ARCHER_AT: [f32; 3] = [-2090.0, -25.9, 694.0];
const WOLF: u64 = 131000102001;
const THUG: u64 = 100000003966;
const THUG_AT: [f32; 3] = [502.4146, 3.399731, 2168.283];
const MAD_JACK: u64 = 9000000391;
const MAD_JACK_AT: [f32; 3] = [-2253.199, -17.16412, 590.1331];
const JOHNNY: u64 = 9500000911;
const JOHNNY_AT: [f32; 3] = [-2255.642, -16.61412, 579.8773];
/// L096: the Wildwood Speedway turnstile actors the live server spawned (kart race, derby).
const KART_GATE: u64 = 9500001020;
const DERBY_GATE: u64 = 9500001021;
const TURNSTILE_AT: [f32; 3] = [-2268.808, -16.374, 586.806];
const BRAWLER: i32 = 43;
/// A job the opening ability table has no basic attack for (the starting job).
const NO_BASIC: i32 = 1;
/// "Demo Derby": the solo match's row on a gate that also lists the lobby (`derby_lobby.json`).
const DERBY_LABEL: u32 = 382_789;
/// "Demo Derby Lobby": the game lobby's row, lobby type 2.
const DERBY_LOBBY_LABEL: u32 = 3053;
const DERBY_LOBBY: u32 = 2;
const LEARN_LABEL: u32 = 412342;
const RACE_LABEL: u32 = 3052;
const MOVE_CLOSER: &str = "Move closer to attack.";
const SWITCH_JOB: &str = "Switch to a combat job before attacking.";

/// A fresh character (guid `guid`) standing at `at` in the open world on job `profile`.
fn player(
    content: &Path,
    guid: u64,
    at: [f32; 3],
    profile: i32,
) -> (CharacterState, GameplayState) {
    let mut character = Gateway::reference_state(&round70_content::reference()).unwrap();
    character.guid = guid;
    character.zone_id = 0;
    character.position = at;
    let mut game = Gameplay::load(content, None).unwrap();
    game.initialize_world(&character, 0).unwrap();
    let mut saved = game.state();
    let profiles = saved.profiles.as_mut().unwrap();
    profiles.unlocked.extend([NO_BASIC, BRAWLER]);
    profiles.active = profile;
    (character, saved)
}

/// Clients at `at`, one on each of `jobs`, entered and settled.
fn table<const N: usize>(tag: &str, at: [f32; 3], jobs: [i32; N]) -> Option<Table> {
    if !test_support::bin_test_target("t889") {
        return None;
    }
    let scratch = Scratch::new(tag);
    let content = test_support::repo_and_runtime_content(&scratch, &round70_content::source());
    let players: Vec<_> = jobs
        .iter()
        .enumerate()
        .map(|(index, job)| player(&content, index as u64 + 1, at, *job))
        .collect();
    let mut table = Table::new(scratch, &content, &round70_content::reference(), &players)?;
    table.tick(1_000);
    Some(table)
}

fn near_thug(metres: f32) -> [f32; 3] {
    [THUG_AT[0] + metres, THUG_AT[1], THUG_AT[2]]
}

fn menu(replies: &[Vec<u8>]) -> bool {
    replies
        .iter()
        .any(|reply| reply.starts_with(&[26, 0, 9, 0]))
}

fn health(table: &Table, guid: u64) -> u32 {
    table.field().health(guid).expect("the field enemy exists")
}

#[test]
fn both_clients_can_open_the_wolf_instance_but_neither_can_hit_its_starter() {
    let Some(mut table) = table("t889-fight", [-1898.204, -50.59, 307.902], [BRAWLER, BRAWLER]) else {
        return;
    };
    for index in 0..2 {
        let now = 2_000 + index as u64 * 1_000;
        let before = health(&table, WOLF);
        let opened = table.send(index, &npc(8, WOLF, None), now);
        assert!(!menu(&opened));
        assert!(opened.iter().any(|p| p.starts_with(&[41, 0, 107, 0])));
        table.send(index, &npc(10, WOLF, Some(103)), now + 100);
        assert_eq!(health(&table, WOLF), before, "a stale Attack must not hit a starter");
    }
}

#[test]
fn a_job_without_a_basic_attack_is_told_why_on_the_shared_field() {
    let Some(mut table) = table("t889-nobasic", near_thug(1.0), [BRAWLER, NO_BASIC]) else {
        return;
    };
    let before = health(&table, THUG);
    // Client 1 is on a job with no basic attack; it used to get silence for the Attack choice.
    assert!(menu(&table.send(1, &npc(8, THUG, None), 2_000)));
    let refused = table.send(1, &npc(10, THUG, Some(103)), 2_100);
    assert!(
        says(&refused, SWITCH_JOB),
        "the Attack choice says why: {refused:?}"
    );
    // The key-1 cast (36/10, bar 1, slot 0, kind 0, target) gets the client's cast failure.
    let mut cast = vec![36, 0, 10, 0];
    for word in [1_i32, 0, 0] {
        cast.extend(word.to_le_bytes());
    }
    cast.extend(THUG.to_le_bytes());
    let refused = table.send(1, &cast, 2_200);
    assert_eq!(
        refused,
        vec![osfr_tools::abilities::unsupported_cast_failure()],
        "the cast answers the client's own failure"
    );
    assert_eq!(
        health(&table, THUG),
        before,
        "a refused attack hurts nothing"
    );
    // The other client's fight is untouched by it.
    table.send(0, &npc(10, THUG, Some(103)), 3_000);
    assert!(health(&table, THUG) < before, "the brawler still fights in Sunstone");
}

#[test]
fn a_click_beyond_reach_says_to_move_closer() {
    let Some(mut table) = table("t889-reach", near_thug(8.0), [BRAWLER, BRAWLER]) else {
        return;
    };
    for index in 0..2 {
        let replies = table.send(index, &npc(8, THUG, None), 2_000 + index as u64);
        assert!(!menu(&replies), "client {index}: no menu from 8 m");
        assert!(
            says(&replies, MOVE_CLOSER),
            "client {index}: told to move closer: {replies:?}"
        );
    }
}

#[test]
fn the_derby_trainer_grants_the_job_and_the_lobby_becomes_ready_for_both_clients() {
    let Some(mut table) = table("t889-derby", MAD_JACK_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    for index in 0..2 {
        let now = 2_000 + index as u64 * 10_000;
        let opened = table.send(index, &npc(8, MAD_JACK, None), now);
        let learn = fish_option(&opened, LEARN_LABEL).expect("the trainer offers the Learn row");
        let derby = fish_option(&opened, DERBY_LABEL).expect("the trainer offers the derby row");
        // "Become a Demo Derby driver" grants the job.
        let learned = table.send(index, &npc(10, MAD_JACK, Some(learn)), now + 100);
        assert!(
            says(&learned, "You learned the Demo Derby Driver job"),
            "{learned:?}"
        );
        // The lobby: the 39/16 offer, then the 41/107 that turns "Loading..." into Go.
        table.send(index, &npc(8, MAD_JACK, None), now + 200);
        let mut lobby = table.send(index, &npc(10, MAD_JACK, Some(derby)), now + 300);
        // L931: the choice zones into the arena; the offer waits for its load (Ready, Loaded).
        lobby.extend(table.send(index, &[13, 0], now + 301));
        lobby.extend(table.send(index, &[10, 0], now + 302));
        let offer = lobby
            .iter()
            .position(|reply| reply.starts_with(&[39, 0, 16]))
            .expect("the derby lobby offers its start dialog");
        let ready = lobby
            .iter()
            .position(|reply| reply.starts_with(&[41, 0, 107, 0]))
            .expect("the start dialog gets its ready signal");
        assert!(offer < ready, "the ready follows the offer");
        let (game, instance) = (&lobby[offer][11..15], &lobby[offer][3..7]);
        assert_eq!(
            &lobby[ready][4..8],
            game,
            "the ready names the offered game"
        );
        assert_eq!(
            &lobby[ready][8..12],
            instance,
            "the ready names the offered instance"
        );
        // Go is still answered (39/5 -> 39/17): the ready did not disturb the start.
        let mut go = vec![39, 0, 5];
        go.extend_from_slice(instance);
        go.extend((-1_i32).to_le_bytes());
        go.extend((-1_i32).to_le_bytes());
        let started = table.send(index, &go, now + 400);
        assert!(
            started.iter().any(|reply| reply.starts_with(&[39, 0, 17])),
            "{started:?}"
        );
    }
}

#[test]
fn the_kart_race_option_enters_the_race_zone_for_each_client() {
    let Some(mut table) = table("t889-race", TURNSTILE_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    for index in 0..2 {
        let now = 2_000 + index as u64 * 10_000;
        let opened = table.send(index, &npc(8, KART_GATE, None), now);
        let race = fish_option(&opened, RACE_LABEL).expect("the turnstile offers the race row");
        let entered = table.send(index, &npc(10, KART_GATE, Some(race)), now + 100);
        assert!(
            entered
                .iter()
                .any(|reply| reply.starts_with(&[31, 0, 11, 0])),
            "client {index}: the race zone load begins: {entered:?}"
        );
        assert!(
            entered
                .iter()
                .any(|reply| reply.starts_with(&[41, 0, 114, 0])),
            "client {index}: the kart session opens: {entered:?}"
        );
        let session = &table.server.sessions[&table.keys[index]];
        assert_eq!(session.gateway.state().zone_id, 48000001);
    }
}

/// A zone change whose save fails ends that session like any other failed save, in the old place.
#[test]
fn a_failed_save_at_a_zone_change_ends_the_session_in_the_old_place() {
    let Some(mut table) = table("t889-zonesave", TURNSTILE_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    let opened = table.send(0, &npc(8, KART_GATE, None), 2_000);
    let race = fish_option(&opened, RACE_LABEL).expect("the turnstile offers the race row");
    let key = table.keys[0];
    let server = &mut table.server;
    let mut session = server.sessions.remove(&key).unwrap();
    let good = session.state_path.clone();
    let position = session.gateway.state().position;
    session.state_path = good.join("blocked.json");
    let error = session
        .dispatch_message(
            &fixtures::wrap(&npc(10, KART_GATE, Some(race))),
            &server.options,
            2_100,
            &mut server.world,
            &mut server.membership,
            &mut server.sessions,
            None,
        )
        .expect_err("a failed save at a zone change ends the session");
    assert!(error.to_string().contains("os error"), "the save's own error: {error}");
    assert_eq!(session.gateway.state().zone_id, 0);
    // What `Server::step` does with that error, once the disk works again.
    session.state_path = good.clone();
    server.end_session(key, session, &error.to_string());
    assert_eq!(server.sessions.len(), 1, "the other player stays");
    assert!(server.membership.player_location(1).is_none());
    let saved = osfr_tools::game_store::read_snapshot(&good).unwrap();
    assert_eq!(saved.character.zone_id, 0, "the save is the old zone");
    assert_eq!(saved.character.position, position, "and the old place");
}

/// The zone change reached the character file, a later write of the same message failed, and so did
/// the last save at the end. The waiting pose names the old zone: it must not lock the player out.
#[test]
fn a_waiting_pose_from_the_old_zone_never_refuses_the_next_login() {
    let Some(mut table) = table("t889-oldpose", TURNSTILE_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    let key = table.keys[0];
    let server = &mut table.server;
    let session = server.sessions.remove(&key).unwrap();
    let path = session.state_path.clone();
    let mut newer = session.gateway.snapshot();
    newer.character.zone_id = 48000001;
    // A folder in the file's place refuses the save, whoever runs the test.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    server.end_session(key, session, "test");
    assert_eq!(server.world.pending_placements.len(), 1, "the old pose waits");
    fs::remove_dir(&path).unwrap();
    osfr_tools::game_store::save(&path, &newer).unwrap();

    server.world.recover_placement(&path).expect("the login goes on");
    assert!(server.world.pending_placements.is_empty());
    let saved = osfr_tools::game_store::read_snapshot(&path).unwrap();
    assert_eq!(saved.character.zone_id, 48000001, "the saved zone change stays");
}

/// L096 (owner 2026-11-01: the speedway gates, not NPCs, let you into the races): the two actors
/// the live server stood on the Wildwood turnstile offer the race and the derby; the racer who
/// stood in for the gate (Johnny Thunder) no longer offers the race.
#[test]
fn the_wildwood_turnstile_offers_the_race_and_the_derby() {
    let Some(mut gates) = table("t889-turnstile", TURNSTILE_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    let kart = gates.send(0, &npc(8, KART_GATE, None), 2_000);
    assert!(fish_option(&kart, RACE_LABEL).is_some(), "{kart:?}");
    let derby = gates.send(0, &npc(8, DERBY_GATE, None), 3_000);
    assert!(fish_option(&derby, DERBY_LABEL).is_some(), "{derby:?}");
    assert!(fish_option(&derby, RACE_LABEL).is_none());

    let Some(mut johnny) = table("t889-no-stand-in", JOHNNY_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    let menu = johnny.send(0, &npc(8, JOHNNY, None), 2_000);
    assert!(fish_option(&menu, RACE_LABEL).is_none(), "{menu:?}");
}

#[test]
fn both_clients_see_one_clickable_hooligan_per_body_without_field_health() {
    for (body, at) in [(HOOLIGAN, HOOLIGAN_AT), (ARCHER, ARCHER_AT)] {
        let Some(mut table) = table("t889-tent", [at[0] + 1.0, at[1], at[2]], [BRAWLER, BRAWLER])
        else {
            return;
        };
        table.tick(2_000);
        for index in 0..2 {
            let added: Vec<_> = table.seen[index]
                .iter()
                .filter(|reply| {
                    reply.starts_with(&[35, 0, 2, 0]) && reply[4..12] == body.to_le_bytes()
                })
                .collect();
            assert_eq!(added.len(), 1, "client {index} is shown {body} once");
            assert_eq!(
                i32::from_le_bytes(added[0][77..81].try_into().unwrap()),
                1,
                "client {index} should not see a hostile copy of {body}"
            );
            let now = 3_000 + index as u64 * 1_000;
            let before = health(&table, body);
            let opened = table.send(index, &npc(8, body, None), now);
            assert!(opened.iter().any(|p| p.starts_with(&[41, 0, 107, 0])));
            let card = opened.iter().find(|p| p.starts_with(&[41, 0, 114, 0])).unwrap();
            assert_eq!(&card[51..55], &674_i32.to_le_bytes(), "Hooligan panel for {body}");
            table.send(index, &npc(10, body, Some(103)), now + 100);
            assert_eq!(health(&table, body), before);
            assert!(!table.seen[index].iter().any(|p| {
                (p.starts_with(&[35, 0, 5, 0]) || p.starts_with(&[35, 0, 35, 0]))
                    && p[4..12] == body.to_le_bytes()
            }));
        }
    }
}

/// The sparkling plant near the Hooligan tent (collection spawn 830, `collection_nodes.json`):
/// each client within reach is shown it and a click gathers it. The server side of the click is
/// sound; whether the tent hides it from the pointer is a placement question for the client.
#[test]
fn the_collection_plant_near_the_hooligan_tent_is_shown_and_gathered_by_both_clients() {
    let at = [-2047.9564, -25.932749, 682.0194];
    let Some(mut table) = table("t889-plant", at, [BRAWLER, BRAWLER]) else {
        return;
    };
    table.tick(2_000);
    for index in 0..2 {
        let known = &table.server.sessions[&table.keys[index]].known_npcs;
        let plant = known
            .iter()
            .copied()
            .find(|guid| guid >> 40 == 0x4e_4f_44 && guid & 0xffff_ffff == 830)
            .expect("the plant is shown");
        let gathered = table.send(index, &npc(8, plant, None), 3_000 + index as u64 * 1_000);
        assert!(
            gathered
                .iter()
                .any(|reply| reply.starts_with(&[38, 0, 2, 0])),
            "client {index}: the click gathers the plant: {gathered:?}"
        );
    }
}

/// Opt-in, no timing assertions on a shared host. Includes one movement per client, staged
/// gameplay, interest, server-side saves, client ticks and queue drains; not kernel UDP latency.
#[test]
#[ignore = "private content load probe; use --nocapture --test-threads=1"]
fn busy_gateway_sweep() {
    use std::time::Instant;
    fn measure<const N: usize>() {
        let Some(mut clients) = table("busy-gateway", TURNSTILE_AT, [BRAWLER; N]) else {
            return;
        };
        let poses: Vec<_> = clients.keys.iter().map(|key| {
            let state = clients.server.sessions[key].gateway.state();
            [0.125, 0.0].map(|dx| {
                let mut body = vec![125, 0];
                body.extend(state.guid.to_le_bytes());
                let mut position = state.position;
                position[0] += dx;
                for value in position.into_iter().chain(state.rotation) {
                    body.extend(value.to_le_bytes());
                }
                body.extend([2, 255]);
                body
            })
        }).collect();
        let mut samples = Vec::with_capacity(40);
        for step in 0..42 {
            let now = 2_000 + step as u64 * 50;
            let start = Instant::now();
            for (index, frames) in poses.iter().enumerate() {
                clients.send(index, &frames[step % 2], now);
            }
            for index in 0..N {
                tick_client(&mut clients, index, now);
            }
            clients.tick(now);
            let elapsed = start.elapsed().as_micros();
            if step >= 2 {
                samples.push(elapsed);
            }
            for key in &clients.keys {
                let position = clients.server.sessions[key].gateway.state().position;
                assert_eq!(position[0], TURNSTILE_AT[0] + [0.125, 0.0][step % 2]);
            }
            for seen in &mut clients.seen {
                seen.clear();
            }
        }
        samples.sort_unstable();
        println!("busy clients={N} ticks={} p50_us={} p95_us={} max_us={} over_50ms={}",
            samples.len(), samples[19], samples[37], samples[39],
            samples.iter().filter(|&&us| us > 50_000).count());
    }
    measure::<2>();
    measure::<6>();
    measure::<16>();
}

/// One `Session::tick` of client `index`, as `Server::step` runs it.
pub(super) fn tick_client(table: &mut Table, index: usize, now: u64) {
    let key = table.keys[index];
    let server = &mut table.server;
    let mut session = server.sessions.remove(&key).unwrap();
    let result = session.tick(
        &server.options,
        now,
        &mut server.world,
        &mut server.membership,
        &mut server.sessions,
    );
    server.sessions.insert(key, session);
    result.unwrap();
}

fn lobby_request(sub: u8, words: &[u32]) -> Vec<u8> {
    let mut packet = vec![101, 0, sub];
    for word in words {
        packet.extend(word.to_le_bytes());
    }
    packet
}

#[test]
fn soccer_lobby_starts_one_match_with_two_or_six_players() {
    use osfr_tools::soccer_entry::SOCCER_LOBBY;

    fn start<const N: usize>() {
        let gate = 9_500_001_022;
        let Some(mut table) = table("frx243", [-154.305, -5.306, 248.930], [BRAWLER; N]) else {
            return;
        };
        for index in 0..N {
            let guid = index as u64 + 1;
            let id = table.server.sessions[&table.keys[index]].id;
            let first = ["April", "Beth", "Colin", "Dana", "Eli", "Fiona"][index];
            let world = &mut table.server.world;
            world.identities.insert(guid, SocialIdentity {
                account_id: guid + 10_000,
                character_guid: guid,
                name: SocialName::new(first, "Tester").unwrap(),
            });
            world.active_sessions.insert(guid, id);
            world.joined.insert(id);
            let opened = table.send(index, &npc(8, gate, None), 2_000);
            let lobby = fish_option(&opened, 3212).expect("Soccer Lobby");
            let list = table.send(index, &npc(10, gate, Some(lobby)), 2_100);
            assert!(list.iter().any(|r| r.starts_with(&[101, 0, 6])));
        }
        // Six seats, Snowhill, manual start (the captured 102/2 settings).
        let create = lobby_request(5, &[1, 0, SOCCER_LOBBY, 3, 16, 3, 17, 31, 13, 15]);
        table.send(0, &create, 3_000);
        let room = table.server.world.rooms.room_of(1).unwrap();
        let id = room.id;
        assert_eq!(room.capacity, 6);
        table.send(1, &lobby_request(1, &[id, DERBY_LOBBY]), 3_050);
        assert!(table.server.world.rooms.room_of(2).is_none());
        for index in 1..N {
            table.send(index, &lobby_request(1, &[id, SOCCER_LOBBY]), 3_100);
        }
        table.send(0, &lobby_request(3, &[id, SOCCER_LOBBY]), 3_200);
        room_routing::tick(&mut table.server, 8_300);
        for index in (0..N).rev() {
            let guid = index as u64 + 1;
            assert!(table.server.world.tables[&id].seated(guid));
            assert_eq!(table.server.world.rooms.watching(guid), None);
            tick_client(&mut table, index, 8_350);
            let zone = table.drain(index, 8_350);
            assert!(zone.iter().any(|p| p.starts_with(&[31, 0])), "seat {index}");
            table.send(index, &[13, 0], 8_400);
            let loaded = table.send(index, &[10, 0], 8_401);
            let offer = loaded.iter().find(|p| p.starts_with(&[39, 0, 16])).expect("soccer offer");
            assert_eq!(&offer[11..15], &43i32.to_le_bytes());
            assert_eq!(table.server.sessions[&table.keys[index]].gateway.hosted_table(), Some(u64::from(id)));
        }
        let membership = &table.server.membership;
        let arena = membership.player_location(1).unwrap().instance_id;
        assert_ne!(arena, 0);
        for guid in 1..=N as u64 {
            let member = membership.player_location(guid).unwrap();
            assert!(member.ready);
            assert_eq!(member.instance_id, arena, "one private pitch for the room");
        }
        table.server.world.leave_rooms(2);
        let game = &table.server.world.tables[&id];
        assert!(!game.seated(2) && game.seated(1));
    }
    start::<2>();
    start::<6>();
}

/// The Demo Derby Lobby over the socket path: both clients open the list at the gate, one creates
/// a two-seat room, the other joins, the host starts, and after the countdown each client's own
/// tick zones it into the arena with one shared match. The cars are made for both when the second
/// client registers, and a client that leaves the world gives its car up to the other.
#[test]
fn two_clients_start_one_derby_from_the_lobby() {
    use osfr_tools::derby::{DerbyMessage, DerbyPhase, ParticipantKey, encode_inner};
    let Some(mut table) = table("t889-derby-room", MAD_JACK_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    let has = |replies: &[Vec<u8>], head: [u8; 3]| replies.iter().any(|r| r.starts_with(&head));
    // The rig's login stops short of `join_player`: name each character and its session, as the
    // world entry does, so the lobby can seat and reach them.
    for index in 0..2 {
        let (guid, id) = (index as u64 + 1, table.server.sessions[&table.keys[index]].id);
        let identity = SocialIdentity {
            account_id: guid + 10_000,
            character_guid: guid,
            name: SocialName::new(["Alpha", "Beta"][index], "Tester").unwrap(),
        };
        table.server.world.identities.insert(guid, identity);
        table.server.world.active_sessions.insert(guid, id);
        // Joined, as `join_player` leaves a session (the rig has its registry row already): a
        // zone change then runs `zone_out` and `leave_player`.
        assert!(table.server.world.players.get(id).is_some(), "the rig registered the player");
        table.server.world.joined.insert(id);
    }
    for index in 0..2 {
        let opened = table.send(index, &npc(8, MAD_JACK, None), 2_000);
        let lobby = fish_option(&opened, DERBY_LOBBY_LABEL).expect("the gate lists its lobby");
        let list = table.send(index, &npc(10, MAD_JACK, Some(lobby)), 2_100);
        assert!(has(&list, [101, 0, 6]), "client {index}: the lobby's list opens");
    }
    // Max Players 2, Enable AI yes, Total Time 120 s, as the panel's 101/5 carries them.
    let create = lobby_request(5, &[1, 0, DERBY_LOBBY, 3, 1, 1, 8, 14, 10, 19]);
    assert!(has(&table.send(0, &create, 3_000), [101, 0, 1]), "the host is seated");
    assert!(has(&table.drain(1, 3_000), [101, 0, 4]), "the other list gets the row");
    let id = table.server.world.rooms.room_of(1).unwrap().id;
    assert_eq!(table.server.world.rooms.room(id).unwrap().capacity, 2, "the host's Max Players");
    assert!(has(&table.send(1, &lobby_request(1, &[id, DERBY_LOBBY]), 3_100), [101, 0, 1]));
    assert!(has(&table.send(0, &lobby_request(3, &[id, DERBY_LOBBY]), 3_200), [101, 0, 3]));
    assert!(has(&table.drain(1, 3_200), [101, 0, 3]), "both seats count down");

    room_routing::tick(&mut table.server, 8_300);
    assert!(table.server.world.tables.contains_key(&id), "the countdown opened the match");
    let register = |guid: u64| {
        let key = ParticipantKey(guid);
        encode_inner(&DerbyMessage::RegisterPlayer { key, unknown_key: 0 }).unwrap()
    };
    let phase = |table: &Table| match table.server.world.tables.get(&id) {
        Some(osfr_tools::hosted_table::HostedTable::Derby(derby)) => Some(derby.service().phase()),
        _ => None,
    };
    // 101/7 destroys the object the stock launch callbacks test. Keep it through zoning.
    for index in 0..2 {
        let closed = table.drain(index, 8_300);
        assert!(!closed.contains(&osfr_tools::lobby_wire::close()));
        assert!(!closed.iter().any(|packet| packet.starts_with(&[31, 0])));
    }
    // The guest can load and register before the host even starts loading.
    let mut instances = Vec::new();
    for index in [1, 0] {
        tick_client(&mut table, index, 8_350);
        for guid in [1, 2] {
            let seated = table.server.world.tables[&id].seated(guid);
            assert!(seated, "client {index} zoning in: driver {guid} keeps the seat");
            assert_eq!(table.server.world.rooms.watching(guid), None, "the list stays closed");
        }
        assert_eq!(phase(&table), Some(DerbyPhase::Starting), "no setup before both registered");
        let mut start = table.drain(index, 8_350);
        assert!(start.iter().any(|packet| packet.starts_with(&[31, 0])), "the seat zones in");
        assert!(!has(&start, [39, 0, 16]), "the match state waits for Loaded");
        start.extend(table.send(index, &[13, 0], 8_400));
        assert!(!has(&start, [101, 0, 7]), "the lobby survives the zone transition");
        let loaded = table.send(index, &[10, 0], 8_401);
        let offer = loaded.iter().position(|r| r.starts_with(&[39, 0, 16])).expect("register state");
        let go = loaded.iter().position(|r| r.starts_with(&[39, 0, 17])).expect("GameIsLaunching");
        let close = loaded.iter().position(|r| r.as_slice() == [101, 0, 7]).expect("close list");
        assert!(offer < go && go < close,
            "client {index}: launch the registered game before destroying its lobby");
        assert_eq!(&loaded[go][3..15], &loaded[offer][3..15], "launch this instance, not another");
        instances.push(loaded[offer][3..7].to_vec());
        if index == 1 {
            table.send(1, &register(2), 8_500);
        }
    }
    assert_eq!(instances[0], instances[1], "one match");
    let heads = |replies: &[Vec<u8>]| -> Vec<Vec<u8>> {
        replies.iter().map(|reply| reply[..reply.len().min(3)].to_vec()).collect()
    };
    // The match is set up when the second client registers: state 3 goes to both, the sender in
    // its own replies and the client that waited through the relay.
    table.drain(1, 9_000);
    let own = table.send(0, &register(1), 9_100);
    assert_eq!(phase(&table), Some(DerbyPhase::WaitingForState(3)));
    assert_eq!(own.iter().filter(|r| r.starts_with(&[34, 0, 1])).count(), 1, "the sender's own setup, once: {:?}", heads(&own));
    let relayed = table.drain(1, 9_100);
    assert_eq!(relayed.iter().filter(|r| r.starts_with(&[34, 0, 1])).count(), 1, "the same for the client that waited, once: {:?}", heads(&relayed));
    // Each state gate takes both clients' acknowledgements, whichever comes last.
    let ack = |guid: u64| encode_inner(&DerbyMessage::PlayerPhase { key: ParticipantKey(guid), phase: 3 }).unwrap();
    table.send(1, &ack(2), 9_200);
    assert_eq!(phase(&table), Some(DerbyPhase::WaitingForState(3)));
    table.send(0, &ack(1), 9_300);
    assert_eq!(phase(&table), Some(DerbyPhase::WaitingForState(4)));

    // A client that leaves the world gives its car up; the other is told, and the room is its own.
    let gone = table.server.world.leave_rooms(2);
    assert!(!gone.is_empty(), "the other driver hears the car go");
    assert!(table.server.world.tables.contains_key(&id));
    assert!(table.server.world.rooms.room_of(2).is_none());
    table.server.world.leave_rooms(1);
    assert!(!table.server.world.tables.contains_key(&id), "the last driver out closes the match");
}

/// A room whose only driver never registers: the start times out on them in the real room tick,
/// the settled match leaves the World, and the driver's own next tick takes them out of the game
/// and the seat.
#[test]
fn a_start_that_times_out_on_its_only_driver_leaves_no_table_and_frees_them() {
    let Some(mut table) = table("t889-derby-timeout", MAD_JACK_AT, [BRAWLER, BRAWLER]) else {
        return;
    };
    let id = table.server.sessions[&table.keys[0]].id;
    let name = SocialName::new("Alpha", "Tester").unwrap();
    let identity = SocialIdentity { account_id: 10_001, character_guid: 1, name };
    table.server.world.identities.insert(1, identity);
    table.server.world.active_sessions.insert(1, id);
    let opened = table.send(0, &npc(8, MAD_JACK, None), 2_000);
    let lobby = fish_option(&opened, DERBY_LOBBY_LABEL).expect("the gate lists its lobby");
    table.send(0, &npc(10, MAD_JACK, Some(lobby)), 2_100);
    table.send(0, &lobby_request(5, &[1, 0, DERBY_LOBBY, 2, 1, 16, 8, 14]), 3_000);
    let room = table.server.world.rooms.room_of(1).unwrap().id;
    table.send(0, &lobby_request(3, &[room, DERBY_LOBBY]), 3_200);
    room_routing::tick(&mut table.server, 8_300);
    tick_client(&mut table, 0, 8_350);
    table.drain(0, 8_350);
    table.send(0, &[13, 0], 8_400);
    table.send(0, &[10, 0], 8_401);
    let gateway = |table: &Table| table.server.sessions[&table.keys[0]].gateway.clone();
    assert!(gateway(&table).gameplay().unwrap().derby_active());

    room_routing::tick(&mut table.server, 8_500);
    assert!(table.server.world.tables.contains_key(&room), "inside the deadline");
    room_routing::tick(&mut table.server, 8_500 + 120_000);
    assert!(!table.server.world.tables.contains_key(&room), "the settled match is removed");
    assert!(table.server.world.rooms.room(room).is_none(), "and its room");

    tick_client(&mut table, 0, 129_000);
    let out = table.drain(0, 129_000);
    assert!(out.iter().any(|reply| reply.starts_with(&[39, 0, 19])), "the client's game goes");
    assert!(!gateway(&table).gameplay().unwrap().derby_active(), "the driver is out");
    assert_eq!(gateway(&table).hosted_table(), None);
}

/// A client's UpdateShipPhysics (94/16, 113 bytes after the header): its ship at `at`, bow north,
/// standing still, as `00ca7350` writes it.
fn ship_report(guid: u64, at: [f32; 3]) -> Vec<u8> {
    let mut packet = vec![94, 0, 16, 0];
    packet.extend(guid.to_le_bytes());
    packet.extend([0; 9]);
    let rows = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    for value in rows.into_iter().chain([at[0], at[1], at[2], 1.0]) {
        packet.extend(f32::to_le_bytes(value));
    }
    packet.extend([0; 32]);
    packet
}

#[test]
fn two_clients_sail_one_pirates_match_from_the_line() {
    sail_one_pirates_match::<2>("t889-pirates-partial");
}

#[test]
fn four_clients_sail_one_pirates_match_from_the_line() {
    sail_one_pirates_match::<4>("t889-pirates-four");
}

#[test]
fn five_clients_sail_one_pirates_match_from_the_line() {
    sail_one_pirates_match::<5>("t889-pirates-full");
}

/// A full queue starts immediately. A partial one waits; both run the real
/// shared gateway, character transactions, roster and per-session relays.
fn sail_one_pirates_match<const N: usize>(tag: &str) {
    let Some(mut table) = table(tag, MAD_JACK_AT, [BRAWLER; N]) else {
        return;
    };
    let has = |replies: &[Vec<u8>], head: &[u8]| replies.iter().any(|r| r.starts_with(head));
    for index in 0..N {
        let (guid, id) = (index as u64 + 1, table.server.sessions[&table.keys[index]].id);
        let identity = SocialIdentity {
            account_id: guid + 10_000,
            character_guid: guid,
            name: SocialName::new(["Alpha", "Beta", "Gamma", "Delta", "Echo"][index], "Tester").unwrap(),
        };
        table.server.world.identities.insert(guid, identity);
        table.server.world.active_sessions.insert(guid, id);
        table.server.world.joined.insert(id);
    }
    let content = osfr_tools::ship_combat::Content::load(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content"))
        .unwrap()
        .expect("the shipped arenas");
    let rules = content.queue.clone().expect("the shipped queue");
    let mut request = vec![141, 0, 1, 0];
    request.extend(1_u64.to_le_bytes());
    let listed = table.exchange_complete(0, &request, 1_900);
    let headers = |packets: &[Vec<u8>]| packets.iter()
        .map(|p| (p.len(), p[..p.len().min(4)].to_vec())).collect::<Vec<_>>();
    let list = listed.iter().find(|p| p.starts_with(&[141, 0, 2, 0]))
        .unwrap_or_else(|| panic!("expected queue list, received {:?}", headers(&listed)));
    let list = osfr_tools::matchmaking::QueueListResponse::decode(list).unwrap();
    let slot = list.rows.iter().position(|row| row.queue_id() == rules.queue_id).expect("Plunder");
    let row = &list.rows[slot];
    // IZ4GPcc7vXk at 104 s: Room for 4 more; Min Players 1, Max Players 5.
    assert_eq!(row.wire_dwords[3..=4], [1, 5]);
    let stats = |table: &mut Table, now| {
        use osfr_tools::matchmaking::{QueueStatsRequest, QueueStatsResponse};
        let request = QueueStatsRequest { session_key: 29 }.encode();
        let replies = table.exchange_complete(0, &request, now);
        let packet = replies.iter().find(|p| p.starts_with(&[141, 0, 14, 0])).expect("queue stats");
        let counts = QueueStatsResponse::decode(packet).unwrap();
        assert_eq!(counts.session_key, 29);
        (counts.values_a[slot], counts.values_b[slot])
    };
    for index in 0..N {
        let play = if index == 0 {
            let mut join = vec![141, 0, 3, 0];
            join.extend([0; 12]);
            join.extend(rules.queue_id.to_le_bytes());
            join
        } else {
            test_support::portal_play(1059)
        };
        let joined = table.send(index, &play, 2_000 + index as u64);
        let row = joined.iter().find(|r| r.starts_with(&[141, 0, 4, 0]))
            .unwrap_or_else(|| panic!("expected join, received {:?}", headers(&joined)));
        assert_eq!(row[4 + 12..4 + 16], rules.queue_id.to_le_bytes(), "client {index}: the queue");
        assert_eq!(row[4 + 16..4 + 24], (index as u64 + 1).to_le_bytes(), "client {index}: its own");
        if index == 0 {
            let mut cancel = vec![141, 0, 6, 0];
            cancel.extend(&row[4..12]);
            assert!(!has(&table.send(1, &cancel, 2_000), &[141, 0, 5, 0]));
            assert!(has(&table.send(0, &cancel, 2_000), &[141, 0, 5, 0]));
            let again = table.send(0, &play, 2_000);
            let replacement = again.iter().find(|p| p.starts_with(&[141, 0, 4, 0])).unwrap();
            assert_ne!(replacement[4..12], row[4..12], "rejoin gets a new request");
        }
    }
    assert_eq!(stats(&mut table, 2_050), (N as u32, 0));
    let formed = if N == rules.max_players {
        2_100
    } else {
        let deadline = 2_000 + u64::from(rules.wait_seconds) * 1000;
        room_routing::tick(&mut table.server, deadline - 1);
        assert!(table.server.world.tables.is_empty(), "partial queue waits");
        deadline
    };
    room_routing::tick(&mut table.server, formed);
    assert!(table.server.world.pirate_queue.is_empty());
    let ids: Vec<u32> = table.server.world.tables.keys().copied().collect();
    assert_eq!(ids.len(), 1, "one match for both");
    let id = ids[0];
    for index in 0..N {
        assert!(has(&table.drain(index, formed), &[141, 0, 5, 0]), "client {index}: the row clears");
        assert!(table.server.world.tables[&id].seated(index as u64 + 1));
    }
    let arena = match table.server.world.tables.get(&id) {
        Some(osfr_tools::hosted_table::HostedTable::Pirates(pirates)) => pirates.fleet.arena,
        other => panic!("not a pirates match: {other:?}"),
    };
    let place = content.arenas[arena].clone();
    let scene = place.scene.as_bytes();
    let mut starts = Vec::new();
    for index in 0..N {
        tick_client(&mut table, index, formed + 50);
        let zoned = table.drain(index, formed + 50);
        assert!(zoned.iter().any(|r| r.windows(scene.len()).any(|w| w == scene)), "client {index}: into {}", place.scene);
        let mut loaded = table.exchange_complete(index, &[13, 0], formed + 100);
        loaded.extend(table.exchange_complete(index, &[10, 0], formed + 101));
        let offer = loaded.iter().find(|r| r.starts_with(&[39, 0, 16])).expect("the offer on load").clone();
        let mut go = vec![39, 0, 5];
        go.extend(&offer[3..7]);
        go.extend([255; 8]);
        starts.push(table.exchange_complete(index, &go, formed + 200 + index as u64));
    }
    for (index, start) in starts.iter().enumerate() {
        let ships: Vec<u64> = (start.iter().filter(|r| r.starts_with(&[94, 0, 9, 0])))
            .map(|r| u64::from_le_bytes(r[4..12].try_into().unwrap()))
            .collect();
        for guid in 1..=N as u64 {
            assert_eq!(ships.iter().filter(|&&ship| ship == guid).count(), 1, "client {index}: {ships:?}");
        }
        let tints = [0xffd7_7373_u32, 0xffa0_e1be, 0xff91_afe6, 0xffff_dca0, 0xffb4_a0d2];
        for (player, tint) in tints.iter().take(N).enumerate() {
            let guid = (player as u64 + 1).to_le_bytes();
            assert!(start.iter().any(|p| p.starts_with(&[94, 0, 8, 0])
                && p[4..12] == guid && p[12..16] == 0x18_u32.to_le_bytes()
                && p.ends_with(&tint.to_le_bytes())), "client {index}: player {player} flag and name");
        }
        let count = start.iter().find(|r| r.starts_with(&[94, 0, 7, 0])).expect("SetPlayerCount");
        assert_eq!(count[4..8], (N as u32).to_le_bytes(), "human players");
        assert_eq!(count[8..12], ((place.docks.len() - N) as u32).to_le_bytes(), "AI fill only vacant docks");
    }
    // No player can begin the countdown before the last report.
    let ready = [94, 0, 3, 0, 0x1a, 0, 0, 0];
    let state = |replies: &[Vec<u8>], value: u32| {
        let mut packet = vec![94, 0, 2, 0];
        packet.extend(value.to_le_bytes());
        replies.iter().any(|r| *r == packet)
    };
    for index in 0..N - 1 {
        let heard = table.send(index, &ready, formed + 300 + index as u64);
        assert!(!state(&heard, 5), "must wait for the last client");
    }
    let last = table.send(N - 1, &ready, formed + 400);
    assert!(state(&last, 5));
    for index in 0..N - 1 {
        assert!(state(&table.drain(index, formed + 400), 5), "client {index}: shared readiness");
    }
    let countdown = u64::from(content.countdown_seconds) * 1000;
    let playing = formed + 400 + countdown + 100;
    for index in 0..N {
        tick_client(&mut table, index, playing);
    }
    for index in 0..N {
        let heard = table.drain(index, playing);
        assert!(state(&table.seen[index], 10) || state(&heard, 10), "client {index}: Playing");
    }
    // Client 1 sails from its pad; client 2 sees the ship where client 1's client put it.
    let home = place.docks[0].bank;
    table.send(0, &ship_report(1, home), playing + 100);
    let seen = table.drain(1, playing + 100);
    let relayed = seen.iter().find(|r| r.starts_with(&[94, 0, 16, 0])).expect("client 2 hears client 1's ship");
    assert_eq!(relayed[4..12], 1_u64.to_le_bytes());
    let mut turn = ship_report(1, home);
    turn[53..57].copy_from_slice(&1.0_f32.to_le_bytes());
    turn[61..65].copy_from_slice(&0.0_f32.to_le_bytes());
    table.send(0, &turn, playing + 120);
    assert!(table.drain(1, playing + 120).iter().any(|p| p.starts_with(&[94, 0, 16, 0]) && p[53..65] == turn[53..65]), "stationary heading");
    turn[53..57].copy_from_slice(&f32::NAN.to_le_bytes());
    table.send(0, &turn, playing + 130);
    assert!(!has(&table.drain(1, playing + 130), &[94, 0, 16, 0, 1, 0, 0, 0]), "invalid basis stays local");
    table.send(1, &ship_report(2, place.docks[1].bank), playing + 150);
    // A chest client 1 takes is gone for client 2 too.
    let chest = place.pickups[0];
    let leg = (chest[0] - home[0]).hypot(chest[2] - home[2]) / content.treasure.max_speed;
    let later = playing + 100 + (leg.ceil() as u64 + 1) * 1000;
    let took = table.send(0, &ship_report(1, chest), later);
    let gone = |replies: &[Vec<u8>]| has(replies, &[94, 0, 29, 0, 1, 0, 0, 0]);
    assert!(gone(&took), "client 1 takes chest 1");
    for index in 1..N {
        assert!(gone(&table.drain(index, later)), "client {index} sees the chest go");
    }
    // Client 2 departs without ending the match for the others.
    let left = table.server.world.leave_rooms(2);
    assert!(!left.is_empty(), "client 1 is told");
    assert!(table.server.world.tables[&id].seated(1));
    assert!(!table.server.world.tables[&id].seated(2));
    if N > 2 {
        // One client advances the match to Game Over. The others can close
        // immediately, without another supervision tick on their own session.
        let over = playing + (content.zone_config["PlayTime"] * 1000.0) as u64;
        tick_client(&mut table, 0, over);
        for index in (0..N).filter(|&i| i != 1) {
            let heard = table.drain(index, over);
            assert!(state(&heard, 12), "client {index}: results");
            let close = [94, 0, 3, 0, 0, 8, 0, 0];
            let ended = table.send(index, &close, over + 10);
            assert!(state(&ended, 13), "client {index}: exiting");
            assert_eq!(ended.iter().filter(|p| p.starts_with(&[39, 0, 45])).count(), 1,
                       "client {index}: one wheel");
            assert!(!has(&table.send(index, &close, over + 20), &[39, 0, 45]));
            table.send(index, &[26, 0, 42, 0], over + 30);
            tick_client(&mut table, index, over + 5_000);
            assert!(table.server.sessions[&table.keys[index]].gateway.hosted_table().is_none());
        }
        assert!(!table.server.world.tables.contains_key(&id), "last close releases the fleet");
        // Back at the dock, the same session can request another match, without retaining a seat.
        table.exchange_complete(0, &[13, 0], over + 5_100);
        table.exchange_complete(0, &[10, 0], over + 5_101);
        let seconds = if N == rules.max_players { 0 } else { rules.wait_seconds };
        assert_eq!(stats(&mut table, over + 5_200), (0, seconds));
        let replay = table.send(0, &test_support::portal_play(1059), over + 5_300);
        assert!(has(&replay, &[141, 0, 4, 0]), "can queue again after collecting the prize");
        assert_eq!(stats(&mut table, over + 5_400), (1, seconds));
        return;
    }
    // Leave via the actual client quit path. The last exit must not pay a wheel.
    for index in (0..N).rev().filter(|&i| i != 1) {
        let quit = table.send(index, &[26, 0, 42, 0], later + 100);
        assert!(state(&quit, 13));
        tick_client(&mut table, index, later + 200);
        let heard = table.drain(index, later + 200);
        assert!(!has(&heard, &[39, 0, 45]));
        let Some(osfr_tools::hosted_table::HostedTable::Pirates(game)) = table.server.world.tables.get(&id) else { panic!("still on end screen") };
        assert!(!game.fleet.sailor(index as u64 + 1).unwrap().settled, "forfeit cannot settle");
    }
}

/// Escape on a battle's start screen sends 41/124 (`00938fe0`) at once; X sends 26/42 first and
/// 41/124 when the screen has slid away, each in a bundle with that frame's telemetry. Only 41/121 makes the client forget
/// the game (`009bd240`); until then its menu offers Equipment and Store alone. The answer goes to
/// the player who closed the offer; the other player's offer stays open.
#[test]
fn closing_a_battle_offer_gives_the_menu_back_and_leaves_the_other_players_offer() {
    const RING: u64 = 100_000_124_000;
    let at = [-1908.926, -39.4, 410.698];
    let Some(mut table) = table("t889-offer-close", at, [BRAWLER, BRAWLER]) else {
        return;
    };
    let open = |table: &mut Table, index: usize, now: u64| {
        let opened = table.send(index, &npc(8, RING, None), now);
        let card = opened.iter().find(|p| p.starts_with(&[41, 0, 114, 0])).expect("the offer");
        <[u8; 8]>::try_from(&card[4..12]).unwrap()
    };
    let close = |table: &mut Table, index: usize, offer: [u8; 8], now: u64| {
        let telemetry = [194, 0, 2, 1, 0, 0, 0, 0x58, 0, 0, 0];
        let frame = [&telemetry[..], &[&[41, 0, 124, 0], &offer[..]].concat()].map(wrap_application);
        table.dispatch(index, &osfr_tools::soe::group(&frame), now);
        let replies = table.collect_replies(index, now, true);
        replies.into_iter().filter(|p| p.starts_with(&[41, 0, 121, 0])).collect::<Vec<_>>()
    };
    let go = |offer: [u8; 8]| [&[41, 0, 108, 0], &offer[..]].concat();
    let ended = |offer: [u8; 8]| vec![[&[41, 0, 121, 0], &offer[..], &[0]].concat()];

    // Escape.
    let (first, other) = (open(&mut table, 0, 2_000), open(&mut table, 1, 2_100));
    assert_eq!(close(&mut table, 0, first, 3_000), ended(first));
    // The ring offers again, and X: 26/42 has already ended the offer here.
    let first = open(&mut table, 0, 3_300);
    table.send(0, &[26, 0, 42, 0], 3_400);
    assert_eq!(close(&mut table, 0, first, 3_600), ended(first));

    // A late cancel of the old offer must not close the new one.
    let second = open(&mut table, 0, 4_000);
    assert_ne!(second, first);
    assert!(close(&mut table, 0, first, 4_500).is_empty());
    let zone = |table: &Table, index: usize| {
        table.server.sessions[&table.keys[index]].gateway.state().zone_id
    };
    table.send(0, &go(second), 5_000);
    let arena = zone(&table, 0);
    assert_ne!(arena, 0, "the new offer still starts");
    table.send(1, &go(other), 5_500);
    assert_eq!(zone(&table, 1), arena, "the other player's offer still starts");

    // A cancel during the battle does not end it.
    assert!(close(&mut table, 0, second, 6_000).is_empty());
    assert_eq!(zone(&table, 0), arena);
}
