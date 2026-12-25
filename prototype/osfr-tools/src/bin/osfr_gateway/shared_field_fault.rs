//! A rule that breaks in a shared field: for one player it ends that player only; for all of them
//! the field freezes and starts anew once it is empty.
use super::shared_field_save_failure::{ENEMY, attack, table, tick_and_step};
use super::super::shared_field_tick::{FRAME_PANICS, PANIC_IN_FRAME, PANIC_IN_VIEW};
use super::*;

fn break_for(guids: &[u64]) {
    PANIC_IN_FRAME.set(guids.iter().copied().collect());
}

#[test]
fn a_broken_player_leaves_alone_and_a_broken_field_starts_anew_when_empty() {
    if !test_support::bin_test_target("fieldfault") {
        return;
    }
    let Some(mut table) = table() else { return };
    let full = table.field().health(ENEMY).unwrap();
    table.tick(1_000);
    table.send(0, &attack(), 1_700);
    let hurt = table.field().health(ENEMY).unwrap();
    assert!(hurt < full, "the blow lands");
    let [first, second, third, fourth] = table.keys[..] else { panic!("four players") };
    let server = &mut table.server;

    break_for(&[2]);
    tick_and_step(server, 2_500);
    assert!(!server.sessions.contains_key(&second), "the broken player leaves");
    assert_eq!(server.sessions.len(), 3, "and nobody else");
    assert!(server.membership.frozen_field(0).is_none(), "the field goes on");
    assert_eq!(server.membership.field(0).unwrap().health(ENEMY), Some(hurt));

    // Broken for everybody: that is the field, and sending them all away would lock them out.
    break_for(&[1, 3, 4]);
    tick_and_step(server, 3_000);
    assert_eq!(server.sessions.len(), 3, "nobody is sent away");
    assert!(server.membership.frozen_field(0).is_some(), "the field freezes");
    break_for(&[]);
    tick_and_step(server, 3_500);
    assert!(server.membership.frozen_field(0).is_some(), "while somebody is in it");

    for (key, guid) in [(first, 1), (third, 3)] {
        let session = server.sessions.remove(&key).unwrap();
        server.end_session(key, session, "test");
        assert!(server.membership.player_location(guid).is_none());
    }
    assert!(server.membership.leave(4, 3_500));
    tick_and_step(server, 4_000);
    assert!(server.membership.frozen_field(0).is_none(), "empty, it starts anew");
    assert_eq!(server.membership.field(0).unwrap().health(ENEMY), Some(full));

    server.membership.enter_public(4, 0, osfr_tools::world::WorldPose::ORIGIN, 4_000).unwrap();
    tick_and_step(server, 4_500);
    assert!(server.sessions.contains_key(&fourth));
    let mut field = server.membership.field(0).unwrap().clone();
    assert_eq!(u64::MAX - field.due(u64::MAX).unwrap(), 4_500, "and runs for the next player");
}

#[test]
fn a_field_frozen_by_a_lone_broken_player_runs_again_when_a_healthy_one_arrives() {
    if !test_support::bin_test_target("fieldfault") {
        return;
    }
    let Some(mut table) = table() else { return };
    let [first, second, third, fourth] = table.keys[..] else { panic!("four players") };
    for key in [third, fourth] {
        let session = table.server.sessions.remove(&key).unwrap();
        table.server.end_session(key, session, "test");
    }
    assert!(table.server.membership.leave(2, 900));
    break_for(&[1]);
    FRAME_PANICS.set(0);
    for now in [1_000, 1_500, 2_000] {
        table.server.tick_shared_fields(now);
    }
    assert!(table.server.membership.frozen_field(0).is_some());
    assert!(table.server.sessions.contains_key(&first), "a lone player is not sent away");
    assert_eq!(FRAME_PANICS.get(), 1, "tried once, not on every tick");

    // The frozen enemy cannot hit back, so a blow does nothing.
    let full = table.field().health(ENEMY);
    table.send(0, &attack(), 2_100);
    assert_eq!(table.field().health(ENEMY), full);

    // A whole server step also brings the second player in.
    let server = &mut table.server;
    for now in [2_500, 3_000, 3_500] {
        tick_and_step(server, now);
    }
    assert!(!server.sessions.contains_key(&first), "now the broken one is found and leaves");
    assert!(server.sessions.contains_key(&second), "the healthy one stays");
    assert!(server.membership.frozen_field(0).is_none(), "and the field runs");
    assert_eq!(FRAME_PANICS.get(), 2);
}

#[test]
fn a_broken_view_ends_only_that_player() {
    if !test_support::bin_test_target("fieldfault") {
        return;
    }
    let Some(mut table) = table() else { return };
    table.tick(1_000);
    let server = &mut table.server;
    for session in server.sessions.values_mut() {
        session.npc_visibility_revision = None; // everybody's view is built again
    }
    PANIC_IN_VIEW.set([2].into());
    tick_and_step(server, 2_000);
    PANIC_IN_VIEW.set(Default::default());
    let left: Vec<_> = server.sessions.values().map(|session| session.character_guid).collect();
    assert_eq!(left, [1, 3, 4]);
    assert!(server.membership.player_location(2).is_none());
    assert!(server.membership.frozen_field(0).is_none(), "the field goes on");
}

/// What one player is told about the enemy: `None` for its removal, else the health it is shown with.
fn told(seen: &[Vec<u8>]) -> Vec<Option<u32>> {
    let removal = osfr_tools::encounter::SharedFieldState::removal(ENEMY);
    let health = [&[35, 0, 5, 0][..], &ENEMY.to_le_bytes()].concat();
    seen.iter()
        .filter_map(|p| match p {
            p if *p == removal => Some(None),
            p if p.starts_with(&health) => Some(Some(u32::from_le_bytes(p[20..24].try_into().unwrap()))),
            _ => None,
        })
        .collect()
}

#[test]
fn a_field_that_runs_again_shows_its_enemies_as_they_are() {
    if !test_support::bin_test_target("fieldfault") {
        return;
    }
    let Some(mut table) = table() else { return };
    let mut now = 1_000;
    table.tick(now);
    let mut freeze_and_run = |table: &mut test_support::Table, now: &mut u64, leaver: usize| {
        break_for(&[1, 2, 3, 4]);
        *now += 700;
        table.tick(*now);
        assert!(table.server.membership.frozen_field(0).is_some());
        break_for(&[]);
        table.seen[0].clear();
        let key = table.keys.remove(leaver);
        table.seen.remove(leaver);
        let session = table.server.sessions.remove(&key).unwrap();
        table.server.end_session(key, session, "test");
        *now += 700;
        table.tick(*now);
        assert!(table.server.membership.frozen_field(0).is_none());
    };

    // Hurt, in the middle of a fight: taken away once, shown once with its real health, and the
    // fight goes on.
    now += 700;
    table.send(0, &attack(), now);
    let hurt = table.field().health(ENEMY).unwrap();
    freeze_and_run(&mut table, &mut now, 3);
    assert_eq!(told(&table.seen[0]), [None, Some(hurt)]);
    now += 700;
    table.send(0, &attack(), now);
    assert!(table.field().health(ENEMY).unwrap() < hurt, "the next blow lands");

    // Beaten just before the field froze: it is gone, not left standing.
    for blow in 0..300 {
        now += 700;
        table.send(blow % 3, &attack(), now);
        if table.field().health(ENEMY) == Some(0) {
            break;
        }
    }
    assert_eq!(table.field().health(ENEMY), Some(0));
    freeze_and_run(&mut table, &mut now, 2);
    assert_eq!(told(&table.seen[0]), [None]);
    assert!(!table.server.sessions[&table.keys[0]].known_npcs.contains(&ENEMY));
}

/// A view that does not change is not built, so the settled players are no proof against the one
/// who has just come: all views are broken here, and nobody may be sent away for it.
#[test]
fn a_view_broken_for_everybody_blames_the_field_though_only_one_is_built() {
    if !test_support::bin_test_target("fieldfault") {
        return;
    }
    let Some(mut table) = table() else { return };
    let newcomer = table.keys[3];
    let server = &mut table.server;
    for now in [1_000, 1_500, 2_000] {
        tick_and_step(server, now);
    }
    PANIC_IN_VIEW.set([1, 2, 3, 4].into());
    tick_and_step(server, 2_500);
    assert!(server.membership.frozen_field(0).is_none(), "settled views are not built");
    server.sessions.get_mut(&newcomer).unwrap().npc_view_position = None;
    tick_and_step(server, 3_000);
    PANIC_IN_VIEW.set(Default::default());
    assert_eq!(server.sessions.len(), 4, "nobody is sent away");
    assert!(server.membership.frozen_field(0).is_some(), "the field freezes");
}
