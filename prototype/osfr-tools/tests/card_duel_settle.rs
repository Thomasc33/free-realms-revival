//! L935: a Skirmish or Scenario win the card window reports (`AccountCommand_RecordSinglePlayerGame`,
//! class 487; spec lab/autopilot/opus/minigame-notes/L935-tcg-protocol.md) credits the Games-window row
//! the player launched, once, and pays the duel purse: the row's MiniGameData id raises
//! `FinishMinigame` for the Card Duelist quest chain, the purse is the launch block's coins plus the
//! Card Duelist `activity_xp` of `job_xp_curve.json`.
//!
//! The rows are the shipped Games-window rows: activity 499 is "Poe's Tournament Deck" (MiniGameData
//! 507, the id the shipped quest 3040011 asks for) and activity 491 "Poe's Trick Deck" (504).

#[path = "support/achievement_packets.rs"]
mod achievement_packets;
#[path = "support/card_duelist.rs"]
mod card_duelist;
#[path = "support/card_packets.rs"]
mod card_packets;

use card_duelist::{
    CARD_DUELIST, CHARACTER, Fixture, POE, POES_BEST_DECK, accept, at, card_duelist_as, coins,
    counts, fixture_with, offer, profile_xp, quest_status, send,
};
use osfr_tools::{
    card_game::Win,
    card_service::SinglePlayerRecord,
    gameplay::{Gameplay, Outcome},
    quest_engine::QuestStatus,
};
use std::{fs, path::Path};

const POES_TOURNAMENT_ROW: u32 = 499;
const POES_TRICK_ROW: u32 = 491;
const WIN: i32 = SinglePlayerRecord::WON;
const SKIRMISH: i32 = SinglePlayerRecord::SKIRMISH;
const SCENARIO: i32 = SinglePlayerRecord::SCENARIO;
const TUTORIAL: i32 = SinglePlayerRecord::TUTORIAL;
/// The shipped `launch.duel` purse and the Card Duelist rate in `job_xp_curve.json`.
const WIN_COINS: u32 = 25;
const DUEL_XP: u32 = 466;
const FLOOR_MS: u64 = 60_000;

fn play(activity: u32) -> Vec<u8> {
    let mut inner = vec![167, 0, 1, 2];
    inner.extend(activity.to_le_bytes());
    inner.extend(0u32.to_le_bytes());
    inner
}

fn client(sub: u8, instance: i32) -> Vec<u8> {
    let mut packet = vec![39, 0, sub];
    for value in [instance, -1, -1] {
        packet.extend(value.to_le_bytes());
    }
    packet
}

/// The run's instance: the id inside the 39/16 offer a Play answers.
fn instance_of(out: &Outcome) -> i32 {
    let offer = out
        .replies
        .iter()
        .find(|packet| packet.starts_with(&[39, 0, 16]))
        .expect("Play offers the card run (39/16)");
    i32::from_le_bytes(offer[3..7].try_into().unwrap())
}

fn record(phase: i32, game_type: i32, result: i32, started: i32) -> SinglePlayerRecord {
    SinglePlayerRecord {
        account: osfr_tools::card_service::account_id(CHARACTER),
        phase,
        game_type,
        result,
        started,
        scenario: None,
    }
}

fn start(game: &mut Gameplay, game_type: i32, started: i32, now: u64) {
    let mut record = record(SinglePlayerRecord::STARTED, game_type, 0, started);
    if game_type == SCENARIO {
        record.scenario = game.card_scenario();
    }
    let out = game.card_single_player(CHARACTER, &record, now).unwrap();
    assert!(out.is_none(), "a start record pays nothing");
}

fn finish(
    game: &mut Gameplay,
    game_type: i32,
    result: i32,
    started: i32,
    now: u64,
) -> Option<(Win, Outcome)> {
    let mut record = record(SinglePlayerRecord::ENDED, game_type, result, started);
    if game_type == SCENARIO {
        record.scenario = game.card_scenario();
    }
    game.card_single_player(CHARACTER, &record, now).unwrap()
}

fn open_window(game: &mut Gameplay, instance: i32, now: u64) {
    let ticket = send(game, &at(POE), &client(37, instance), now);
    let ticket = card_packets::ticket_in(&ticket.replies).to_string();
    let started = send(game, &at(POE), &client(5, instance), now + 1);
    assert!(started.replies.iter().any(|p| p.starts_with(&[39, 0, 17])));
    assert_eq!(game.redeem_card_ticket(&ticket, "", now + 2), Some(Ok(CHARACTER)));
}

/// A Card Duelist on Poe's quest 3040011 (asks for MiniGameData 507) who has pressed Play on `row`
/// and opened the card window (the 39/37 ticket request).
fn launched(row: u32) -> (Fixture, Gameplay) {
    let (fixture, game, _) = launched_run(row);
    (fixture, game)
}

/// [`launched`], with the run's instance for packets that name it.
fn launched_run(row: u32) -> (Fixture, Gameplay, i32) {
    let fixture = fixture_with(&[POES_BEST_DECK]);
    // The release curve file carries the job's `activity_xp`, as in the other L927 suites.
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("data/release/job_xp_curve.json"),
        fixture.path().join("job_xp_curve.json"),
    )
    .unwrap();
    let mut game = card_duelist_as(&fixture, CHARACTER);
    let poe = at(POE);
    offer(&mut game, &poe, POE, POES_BEST_DECK, 2_000);
    accept(&mut game, &poe, POES_BEST_DECK, 2_010);
    let played = send(&mut game, &poe, &play(row), 3_000);
    let instance = instance_of(&played);
    open_window(&mut game, instance, 3_100);
    // The fixture's content directory is deleted with it, and the game reads it when it pays XP.
    (fixture, game, instance)
}

/// What the card window's close (39/6) tells the client, which picks its end screen from it.
fn closing_packets(result: i32) -> Vec<Vec<u8>> {
    let (_fixture, mut game, instance) = launched_run(POES_TOURNAMENT_ROW);
    start(&mut game, SCENARIO, 1_793_000_001, 1_000_000);
    finish(&mut game, SCENARIO, result, 1_793_000_001, 1_600_000);
    send(&mut game, &at(POE), &client(6, instance), 1_700_000).replies
}

#[test]
fn a_won_duel_reports_the_win_when_the_window_closes() {
    let replies = closing_packets(WIN);
    let result = replies.iter().find(|p| p.starts_with(&[39, 0, 18])).expect("the win's result");
    assert_eq!(result[15], 1, "won");
    // The win counts for the card and coin achievements, whose news follows the run's end.
    let run = achievement_packets::before_achievements(&replies);
    assert!(run.last().unwrap().starts_with(&[39, 0, 19]), "the run still ends");
    assert!(run.iter().any(|p| p == result), "the result comes before the end");
}

#[test]
fn a_lost_duel_closes_without_a_result() {
    let replies = closing_packets(2);
    assert_eq!(replies.len(), 1);
    assert!(replies[0].starts_with(&[39, 0, 19]));
}

#[test]
fn a_skirmish_win_credits_the_launched_row_and_pays_the_purse() {
    let (_fixture, mut game) = launched(POES_TOURNAMENT_ROW);
    let (coins_before, xp_before) = (coins(&game), profile_xp(&game, CARD_DUELIST));
    start(&mut game, SKIRMISH, 1_793_000_000, 10_000);
    assert_eq!(counts(&game, POES_BEST_DECK), [0], "a start is not a win");

    let (win, out) = finish(
        &mut game,
        SKIRMISH,
        WIN,
        1_793_000_000,
        10_000 + FLOOR_MS + 5_000,
    )
    .expect("a win after the floor settles");
    assert_eq!((win.minigame_id, win.elapsed_seconds), (507, 65));
    assert!(out.changed, "the credit and the purse are saved");
    assert_eq!(
        counts(&game, POES_BEST_DECK),
        [1],
        "MiniGameData 507 was credited"
    );
    assert_eq!(quest_status(&game, POES_BEST_DECK), QuestStatus::Active);
    assert_eq!(coins(&game) - coins_before, WIN_COINS);
    assert_eq!(profile_xp(&game, CARD_DUELIST) - xp_before, DUEL_XP);
    assert!(
        !out.replies.is_empty(),
        "the reward toast and the quest update reach the player"
    );

    // The client repeating its end record, or a replayed start and end, pays nothing more.
    let (coins_after, xp_after) = (coins(&game), profile_xp(&game, CARD_DUELIST));
    assert!(finish(&mut game, SKIRMISH, WIN, 1_793_000_000, 200_000).is_none());
    start(&mut game, SKIRMISH, 1_793_000_000, 210_000);
    assert!(finish(&mut game, SKIRMISH, WIN, 1_793_000_000, 300_000).is_none());
    assert_eq!(coins(&game), coins_after);
    assert_eq!(profile_xp(&game, CARD_DUELIST), xp_after);
}

/// A deck picked from its NPC's menu is the same run as a Games-window row: the launch survives
/// the selection, its window gets a ticket, and its win credits the quest.
#[test]
fn a_deck_picked_from_its_npc_launches_and_credits_the_quest() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content/card_game.json");
    let content: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let row = content["rows"].as_array().unwrap().iter().find(|row| row["minigame_id"] == 507);
    let label = row.expect("Poe's Tournament Deck has a row")["name_id"].as_u64().unwrap() as u32;
    let fixture = fixture_with(&[POES_BEST_DECK]);
    let mut game = card_duelist_as(&fixture, CHARACTER);
    let poe = at(POE);
    offer(&mut game, &poe, POE, POES_BEST_DECK, 2_000);
    accept(&mut game, &poe, POES_BEST_DECK, 2_010);

    let menu = card_duelist::interact(&mut game, &poe, POE, 3_000);
    let choice = card_duelist::menu_option(&menu, label);
    let picked = send(&mut game, &poe, &card_duelist::npc_select(POE, choice), 3_010);
    let instance = instance_of(&picked);
    open_window(&mut game, instance, 3_100);
    assert_eq!(game.card_scenario(), Some(8), "Poe's Tournament, not his Resource deck");

    start(&mut game, SCENARIO, 1_793_000_000, 10_000);
    let (win, _) = finish(&mut game, SCENARIO, WIN, 1_793_000_000, 10_000 + FLOOR_MS + 5_000)
        .expect("a win after the floor settles");
    assert_eq!(win.minigame_id, 507);
    assert_eq!(counts(&game, POES_BEST_DECK), [1], "MiniGameData 507 was credited");
}

#[test]
fn a_scenario_win_credits_the_row_it_was_launched_from() {
    let (_fixture, mut game) = launched(POES_TRICK_ROW);
    start(&mut game, SCENARIO, 1_793_000_100, 10_000);
    let coins_before = coins(&game);
    let (win, out) = finish(&mut game, SCENARIO, WIN, 1_793_000_100, 100_000).expect("settles");
    assert!(out.changed);
    // Row 491 is MiniGameData 504 (Poe's Trick Deck), not the 507 the quest asks for.
    assert_eq!(win.minigame_id, 504);
    assert_eq!(counts(&game, POES_BEST_DECK), [0]);
    assert_eq!(game.state().earned_cards.copies.get(&100_010_192), Some(&1), "Boot Stomp");
    assert_eq!(
        coins(&game) - coins_before,
        WIN_COINS,
        "the win still pays the purse"
    );
}

/// A scenario win pays its deck's cards once, and they survive a save; a Skirmish pays none,
/// because its record names no deck.
#[test]
fn a_deck_prize_pays_once_for_its_scenario_and_never_for_a_skirmish() {
    let (fixture, mut game) = launched(POES_TOURNAMENT_ROW);
    start(&mut game, SKIRMISH, 1_793_000_001, 1_000_000);
    assert!(finish(&mut game, SKIRMISH, WIN, 1_793_000_001, 1_600_000).is_some());
    assert!(game.earned_cards().is_empty(), "a skirmish is not the deck's fight");
    start(&mut game, SCENARIO, 1_793_000_002, 2_000_000);
    assert!(finish(&mut game, SCENARIO, WIN, 1_793_000_002, 2_600_000).is_some());
    let prize = game.earned_cards();
    assert_eq!(prize.len(), 3);
    let mut game = fixture.reload_serialized(&game);
    let cards = game.state().earned_cards;
    assert!(cards.beaten.contains(&507), "the prize is in the save");
    assert_eq!(cards.copies.get(&100_010_191), Some(&1), "Poe's Hero");
    assert!(game.card_window().is_none(), "a save never carries the login");
    let run = instance_of(&send(&mut game, &at(POE), &play(POES_TOURNAMENT_ROW), 2_700_000));
    open_window(&mut game, run, 2_700_100);
    start(&mut game, SCENARIO, 1_793_000_003, 3_000_000);
    assert!(finish(&mut game, SCENARIO, WIN, 1_793_000_003, 3_600_000).is_some());
    assert_eq!(game.earned_cards(), prize, "once per deck");
}

#[test]
fn another_challenge_cannot_spend_sams_first_win() {
    let (_fixture, mut game) = launched(498);
    assert_eq!(game.card_scenario(), Some(4), "Sam's Tournament Deck");
    let before = (coins(&game), profile_xp(&game, CARD_DUELIST));
    let mut wrong = record(SinglePlayerRecord::STARTED, SCENARIO, 0, 100);
    wrong.scenario = Some(3); // Sam's Resource Deck
    assert!(game.card_single_player(CHARACTER, &wrong, 4_000).unwrap().is_none());
    wrong.phase = SinglePlayerRecord::ENDED;
    wrong.result = WIN;
    assert!(game.card_single_player(CHARACTER, &wrong, 70_000).unwrap().is_none());
    assert_eq!((coins(&game), profile_xp(&game, CARD_DUELIST)), before);
    assert!(game.state().earned_cards.is_empty());
    start(&mut game, SCENARIO, 101, 80_000);
    let (win, _) = finish(&mut game, SCENARIO, WIN, 101, 140_000).unwrap();
    assert_eq!(win.minigame_id, 503);
    assert_eq!(game.state().earned_cards.copies.get(&100_010_187), Some(&1));
}

#[test]
fn a_replacement_offer_is_not_an_authenticated_window() {
    let (_fixture, mut game, first) = launched_run(POES_TRICK_ROW);
    let old = game.card_window().unwrap();
    send(&mut game, &at(POE), &client(6, first), 4_000);
    send(&mut game, &at(POE), &client(7, first), 4_100);
    let second = instance_of(&send(&mut game, &at(POE), &play(POES_TOURNAMENT_ROW), 5_000));
    assert!(game.card_window().is_none());
    let before = coins(&game);
    start(&mut game, SCENARIO, 1, 6_000);
    assert!(finish(&mut game, SCENARIO, WIN, 1, 70_000).is_none());
    assert_eq!(coins(&game), before);
    assert_eq!(counts(&game, POES_BEST_DECK), [0]);
    assert!(game.earned_cards().is_empty());
    open_window(&mut game, second, 71_000);
    assert_ne!(game.card_window(), Some(old));
    start(&mut game, SCENARIO, 2, 72_000);
    assert!(finish(&mut game, SCENARIO, WIN, 2, 132_000).is_some());
    assert_eq!(counts(&game, POES_BEST_DECK), [1]);
}

#[test]
fn losses_early_wins_and_tutorials_change_nothing() {
    let (_fixture, mut game) = launched(POES_TOURNAMENT_ROW);
    let before = (coins(&game), profile_xp(&game, CARD_DUELIST));
    for (kind, result, started, seconds) in [
        (SKIRMISH, 2, 1_793_000_001_i32, 600_u64),
        (SKIRMISH, WIN, 1_793_000_002, 30),
        (TUTORIAL, WIN, 1_793_000_003, 600),
    ] {
        let at = u64::from(started.unsigned_abs());
        start(&mut game, kind, started, at * 1_000);
        assert!(
            finish(
                &mut game,
                kind,
                result,
                started,
                at * 1_000 + seconds * 1_000
            )
            .is_none(),
            "type {kind} result {result} after {seconds} s"
        );
    }
    assert_eq!(counts(&game, POES_BEST_DECK), [0]);
    assert_eq!(
        (coins(&game), profile_xp(&game, CARD_DUELIST)),
        before,
        "nothing was paid"
    );
}

#[test]
fn a_win_without_a_launched_card_window_pays_nothing() {
    let fixture = fixture_with(&[POES_BEST_DECK]);
    let mut game = card_duelist_as(&fixture, CHARACTER);
    let before = (coins(&game), profile_xp(&game, CARD_DUELIST));
    start(&mut game, SKIRMISH, 1_793_000_000, 10_000);
    assert!(finish(&mut game, SKIRMISH, WIN, 1_793_000_000, 100_000).is_none());
    assert_eq!((coins(&game), profile_xp(&game, CARD_DUELIST)), before);
}
