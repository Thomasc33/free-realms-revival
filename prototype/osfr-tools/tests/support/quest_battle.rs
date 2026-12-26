//! A field selector's 26/8 → battle card → Go → arena kills → return, for quest suites.
#[path = "../common/field_battle_fixture.rs"]
pub(super) mod battle;

use super::npc_quest_chain::{Fixture, content_dir, copy_tree, counts, enemy_hp, npc_interact, npc_select, send};
use osfr_tools::{
    character_store::CharacterState,
    encounter::{EncounterPhase, EnemyState},
    gameplay::{Gameplay, Outcome},
};

pub(super) fn add_battles(fixture: &Fixture) {
    copy_tree(&content_dir().join("fights"), &fixture.path().join("fights"));
    for file in ["opening-abilities.json", "job_abilities.json", "enemies.json", "instance_pacing.json",
                 "behaviours.json", "attacks.json", "entrances.json", "status_effects.json"] {
        fixture.copy_content(file);
    }
}

/// Opening the card and entering must not advance a defeat objective.
pub fn enter(
    game: &mut Gameplay,
    at: &CharacterState,
    selector: u64,
    quest: u32,
    now: &mut u64,
) -> CharacterState {
    let (arena, before) = enter_with_progress(game, at, selector, quest, now);
    assert_eq!(counts(game, quest), before, "arrival is not a kill");
    arena
}

/// Return the counters from before Go for quests with an explicit entry step.
pub fn enter_with_progress(
    game: &mut Gameplay,
    at: &CharacterState,
    selector: u64,
    quest: u32,
    now: &mut u64,
) -> (CharacterState, Vec<u32>) {
    let before = counts(game, quest);
    *now += 100;
    let card = send(game, at, &npc_interact(selector), *now);
    let details = card.replies.iter().find(|p| p.starts_with(&[41, 0, 114, 0]))
        .unwrap_or_else(|| panic!("selector {selector} did not open a battle"));
    assert_eq!(counts(game, quest), before, "a card is not a kill");
    *now += 100;
    let go = send(game, at, &battle::go(details), *now);
    let zone = go.zoning.unwrap_or_else(|| {
        let replies: Vec<_> = go.replies.iter().map(|p| String::from_utf8_lossy(p)).collect();
        panic!("quest {quest}, selector {selector}: Go refused: {replies:?}")
    });
    let mut arena = at.clone();
    arena.zone_id = zone.zone_id;
    arena.position = zone.position;
    *now += 100;
    game.initialize_world(&arena, *now).expect("arena loads");
    (arena, before)
}

pub fn target(game: &Gameplay) -> EnemyState {
    let active = game.state().encounter.unwrap().active.expect("in an arena");
    assert_eq!(active.phase, EncounterPhase::Fighting);
    active.enemies.into_iter().find(|e| e.health > 0 && !e.dormant)
        .expect("a living arena enemy")
}

/// Return the actual lethal attack, not the later victory or exit packets.
pub fn kill(game: &mut Gameplay, arena: &mut CharacterState, now: &mut u64) -> Outcome {
    let enemy = target(game);
    kill_target(game, arena, now, &enemy)
}

/// Kill a specific living actor when a quest distinguishes members of a pack.
pub fn kill_target(
    game: &mut Gameplay,
    arena: &mut CharacterState,
    now: &mut u64,
    enemy: &EnemyState,
) -> Outcome {
    arena.position = enemy.position;
    *now += 100;
    send(game, arena, &npc_interact(enemy.guid), *now);
    let attack = npc_select(enemy.guid, 103);
    for _ in 0..100 {
        *now += 700;
        let hit = send(game, arena, &attack, *now);
        if enemy_hp(&hit.replies, enemy.guid) == Some(0) {
            return hit;
        }
    }
    panic!("arena enemy {} did not die", enemy.guid);
}

/// Leave a partially cleared pack (41/109) or close the results (26/42). With the exit door open the
/// leave shows the results first, and their Close is the same packet again.
pub fn leave(game: &mut Gameplay, arena: &CharacterState, now: &mut u64) {
    let active = game.state().encounter.unwrap().active.unwrap();
    let mut leave = [41, 0, 109, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let packet: &[u8] = match active.phase {
        EncounterPhase::Fighting => {
            leave[8..].copy_from_slice(&active.instance_id.to_le_bytes());
            &leave
        }
        EncounterPhase::Won => &[26, 0, 42, 0],
        other => panic!("unexpected battle phase {other:?}"),
    };
    *now += 100;
    let mut left = send(game, arena, packet, *now);
    if left.zoning.is_none() && active.phase == EncounterPhase::Fighting {
        *now += 100;
        left = send(game, arena, packet, *now);
    }
    let back = left.zoning.expect("return to the field");
    assert_eq!(back.zone_id, active.return_location.zone_id);
    *now += 100;
    game.initialize_world(&active.return_location, *now).expect("world return");
}
