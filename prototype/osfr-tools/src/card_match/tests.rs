//! A match from the first click to the end, over a toy game: each seat is dealt a secret, and a
//! move by the seat on turn passes the turn. The third move wins.
use super::*;
use crate::card_service::{Reader, put_int, put_string, sync_command};

const ANNA: i32 = 11;
const BEN: i32 = 22;
const KIM: i32 = 33;
const BAD_CARD: i32 = 666;
const MOVE: i32 = 62;
const BROKEN_MOVE: i32 = 60;
/// The server ends the game for it, and the mover loses.
const ENDLESS_MOVE: i32 = 61;

struct Toy;

struct ToyGame {
    accounts: [i32; 2],
    decks: [Vec<i32>; 2],
    id: i32,
    turn: usize,
    moves: u32,
}

impl ToyGame {
    fn waiting(&self) -> [bool; 2] {
        [self.turn == 0, self.turn == 1]
    }

    /// The first card of each deck stands for a hidden hand.
    fn hand(&self, seat: usize) -> Vec<u8> {
        let mut body = wire::game_command(68, 2, self.accounts[seat], self.id);
        put_int(&mut body, self.decks[seat][0]);
        body
    }
}

const SEED: Seed = [1; 32];

impl Rules for Toy {
    fn unplayable(&self, deck: &[i32]) -> Vec<String> {
        deck.iter().filter(|card| **card == BAD_CARD).map(|_| "Odd Card".to_owned()).collect()
    }

    fn deal(&self, decks: [Vec<i32>; 2], accounts: [i32; 2], id: i32, _: Seed) -> Box<dyn Game> {
        Box::new(ToyGame { accounts, decks, id, turn: 0, moves: 0 })
    }
}

impl Game for ToyGame {
    fn open(&mut self) -> Step {
        let to = [vec![self.hand(0)], vec![self.hand(1)]];
        Step { to, waiting: self.waiting(), ..Step::default() }
    }

    fn act(&mut self, seat: usize, body: &[u8]) -> Option<Step> {
        assert_ne!(class_id(body).unwrap(), BROKEN_MOVE, "a fault of the engine, for a test");
        if seat != self.turn {
            return None;
        }
        if class_id(body).unwrap() == ENDLESS_MOVE {
            return Some(Step { result: Some(Some(1 - seat)), cut_short: true, ..Step::default() });
        }
        self.moves += 1;
        self.turn = 1 - self.turn;
        let result = (self.moves == 3).then_some(Some(seat));
        Some(Step { waiting: self.waiting(), result, ..Step::default() })
    }

    fn resume(&mut self, seat: usize) -> Option<Vec<Vec<u8>>> {
        assert_ne!(self.moves, 2, "a fault of the engine, for a test");
        Some(vec![self.hand(seat)])
    }
}

/// Anna's cards are 501, Ben's 502, so either is easy to find in what the other is sent.
fn duelist(account: i32, name: &str, card: i32) -> Duelist {
    let deck = |id: &str, card| BuiltDeck { id: id.into(), name: id.into(), cards: vec![card; 40] };
    Duelist {
        account,
        name: name.into(),
        decks: vec![deck("Good", card), deck("Odd", BAD_CARD)],
        ..Duelist::default()
    }
}

fn lobby() -> Matches {
    let mut matches = Matches::new(Some(Arc::new(Toy)), Limits::default(), 2);
    matches.enter(0, duelist(ANNA, "Anna", 501));
    matches.enter(0, duelist(BEN, "Ben", 502));
    matches
}

/// The client's 94, as `1043dda0` fills it.
fn new_match(deck: &str, friends_only: bool) -> Vec<u8> {
    let mut body = sync_command(ADD_GROUPS, 1, [0, 1, 104, 3, 104, 3, 0, 23, 1, 3]);
    for value in [0xFB1, 22, 4, 1, 1, 1, 0xFA5, 22, 4, 6, 1] {
        put_int(&mut body, value);
    }
    let restrictions: &[i32] = if friends_only { &[1, 3] } else { &[3] };
    put_int(&mut body, restrictions.len() as i32);
    for value in restrictions {
        put_int(&mut body, *value);
    }
    for value in [0xFB0, 22, 4, 3, 1] {
        put_int(&mut body, value);
    }
    put_string(&mut body, deck);
    for value in [1, 1, 1, 1] {
        put_int(&mut body, value);
    }
    body
}

fn choose(id: i32, deck: &str) -> Vec<u8> {
    let mut body = sync_command(wire::SELECT_DECK, 2, [wire::SELECT_DECK, 2, 0, id]);
    put_string(&mut body, deck);
    for value in [0, 1] {
        put_int(&mut body, value);
    }
    body
}

fn join(id: i32) -> Vec<u8> {
    member_join(0, id, wire::PLAYER_ROLE, "")
}

fn classes(said: &[Said], to: i32) -> Vec<i32> {
    said.iter().filter(|said| said.to == to).map(|said| class_id(&said.body).unwrap()).collect()
}

/// The text of the refusals sent to `to`.
fn refusals(said: &[Said], to: i32) -> String {
    let texts = said.iter().filter(|said| said.to == to).filter_map(|said| {
        let mut reader = Reader::new(&said.body);
        let id = reader.int().ok()?;
        for _ in 0..3 {
            reader.int().ok()?;
        }
        (id == 107).then(|| reader.string().ok()).flatten()
    });
    texts.collect::<Vec<_>>().join("|")
}

/// Both at a table and ready, everything said so far included; the seat on turn first.
fn started(matches: &mut Matches) -> (i32, [i32; 2], Vec<Said>) {
    assert!(is_about_a_match(&join(FIRST_MATCH)) && !is_about_a_match(&join(2)));
    matches.command(0, ANNA, &new_match("Good", false), SEED);
    let id = matches.last_id;
    matches.command(0, BEN, &join(id), SEED);
    matches.command(0, BEN, &choose(id, "Good"), SEED);
    matches.command(0, ANNA, &wire::set_ready(0, id, true), SEED);
    matches.command(0, BEN, &wire::set_ready(0, id, true), SEED);
    let order: [i32; 2] = matches.tables[&id].accounts().try_into().unwrap();
    (id, order, matches.drain().0)
}

/// Lets time pass as the server does, in small steps.
fn wait(matches: &mut Matches, from_ms: u64, seconds: u64) -> u64 {
    for second in 1..=seconds {
        matches.tick(from_ms + second * 1_000);
    }
    from_ms + seconds * 1_000
}

#[test]
fn two_players_meet_play_and_never_see_the_others_cards() {
    let mut matches = lobby();
    let (id, [first, second], said) = started(&mut matches);
    for account in [ANNA, BEN] {
        let classes = classes(&said, account);
        assert!(classes.ends_with(&[124, 90008, 90007, 68]), "{classes:?}");
    }
    let mut foreign = Vec::new();
    put_int(&mut foreign, 502);
    let to_anna = said.iter().filter(|said| said.to == ANNA);
    for said in to_anna {
        assert!(!said.body.windows(foreign.len()).any(|part| part == foreign), "{said:?}");
    }

    let play = |player| wire::game_command(MOVE, 3, player, id);
    // Out of turn, and in the other player's name: the seat comes from the login.
    matches.command(1, second, &play(first), SEED);
    assert!(matches.finished.is_empty());
    for player in [first, second, first] {
        matches.command(1, player, &play(player), SEED);
    }
    let (_, finished) = matches.drain();
    assert_eq!(finished.len(), 1);
    assert_eq!((finished[0].winner, finished[0].loss), (Some(first), None));
}

#[test]
fn a_silent_player_is_warned_then_loses_and_a_lost_line_waits_first() {
    let mut matches = lobby();
    let (_, [first, second], _) = started(&mut matches);
    let now = wait(&mut matches, 0, 180);
    let (said, finished) = matches.drain();
    assert!(finished.is_empty());
    assert_eq!((classes(&said, first), classes(&said, second)), (vec![296], vec![296]));
    wait(&mut matches, now, 120);
    assert_eq!(matches.drain().1[0].winner, Some(second));

    let mut matches = lobby();
    let (_, [first, second], _) = started(&mut matches);
    matches.leave(0, second);
    let now = wait(&mut matches, 0, 100);
    let name = if second == ANNA { ("Anna", 501) } else { ("Ben", 502) };
    matches.enter(now, duelist(second, name.0, name.1));
    let (said, finished) = matches.drain();
    assert!(finished.is_empty());
    assert!(classes(&said, second).ends_with(&[94, 364, 124, 90008, 90007, 68, 364]));
    // The wait is one sum over the match: leaving again does not start it anew.
    matches.leave(now, second);
    wait(&mut matches, now, 80);
    let finished = matches.drain().1;
    assert_eq!((finished[0].winner, finished[0].loss), (Some(first), Some(Loss::OutOfTime)));
}

#[test]
fn a_window_that_only_sends_refused_moves_is_closed_with_a_sentence() {
    let mut matches = lobby();
    let (id, [first, second], _) = started(&mut matches);
    let mut play = |player: i32, times: u32| {
        for _ in 0..times {
            matches.command(1, player, &wire::game_command(MOVE, 3, player, id), SEED);
        }
        (refusals(&matches.drain().0, player), matches.unwelcome())
    };
    assert_eq!(play(second, MAX_REFUSED - 1), (String::new(), vec![]));
    // A move that is taken in between starts the count anew.
    play(first, 1);
    play(second, 1);
    assert_eq!(play(second, MAX_REFUSED - 1), (String::new(), vec![]));
    assert_eq!(play(second, 3), (TOO_MANY_REFUSED.to_owned(), vec![second]));
    assert!(matches.tables[&id].game.is_some(), "the match waits for the window to come back");
}

#[test]
fn a_fault_in_one_match_ends_that_match_only() {
    const LEO: i32 = 44;
    let mut matches = lobby();
    let (id, [first, second], _) = started(&mut matches);
    matches.enter(0, duelist(KIM, "Kim", 503));
    matches.enter(0, duelist(LEO, "Leo", 504));
    matches.command(0, KIM, &new_match("Good", false), SEED);
    let other = matches.last_id;
    matches.command(0, LEO, &join(other), SEED);
    matches.command(0, LEO, &choose(other, "Good"), SEED);
    matches.command(0, KIM, &wire::set_ready(0, other, true), SEED);
    matches.command(0, LEO, &wire::set_ready(0, other, true), SEED);
    matches.drain();

    matches.command(1, first, &wire::game_command(BROKEN_MOVE, 3, first, id), SEED);
    let (said, finished) = matches.drain();
    assert_eq!((finished.len(), finished[0].winner, finished[0].broken), (1, None, true));
    for account in [first, second] {
        assert_eq!((refusals(&said, account), classes(&said, account)), (BROKEN.to_owned(), vec![107, 161]));
    }
    assert!(classes(&said, KIM).is_empty() && classes(&said, LEO).is_empty());
    let turn = matches.tables[&other].accounts()[0];
    matches.command(2, turn, &wire::game_command(MOVE, 3, turn, other), SEED);
    assert_eq!(matches.tables[&other].game.as_ref().unwrap().waiting, [false, true]);
}

#[test]
fn a_fault_while_a_player_comes_back_leaves_nobody_at_the_table() {
    let mut matches = lobby();
    let (id, [first, second], _) = started(&mut matches);
    for player in [first, second] {
        matches.command(1, player, &wire::game_command(MOVE, 3, player, id), SEED);
    }
    matches.leave(1, second);
    let name = if second == ANNA { ("Anna", 501) } else { ("Ben", 502) };
    matches.enter(2, duelist(second, name.0, name.1));
    let (said, finished) = matches.drain();
    assert_eq!((finished.len(), finished[0].broken), (1, true));
    assert_eq!((refusals(&said, first), refusals(&said, second)), (BROKEN.to_owned(), BROKEN.to_owned()));
    assert_eq!(matches.table_of(second), None);
    matches.command(3, second, &new_match("Good", false), SEED);
    assert!(refusals(&matches.drain().0, second).is_empty(), "they can play again at once");
}

#[test]
fn a_match_the_server_cuts_short_names_its_loser_in_both_windows() {
    let mut matches = lobby();
    let (id, [first, second], _) = started(&mut matches);
    matches.command(1, first, &wire::game_command(ENDLESS_MOVE, 3, first, id), SEED);
    let (said, finished) = matches.drain();
    assert_eq!((finished.len(), finished[0].winner), (1, Some(second)));
    for to in [first, second] {
        let last = said.iter().rfind(|said| said.to == to).unwrap();
        assert_eq!(last.body, wire::remove_player(first, id, Loss::OutOfTime as i32));
    }
}

#[test]
fn a_match_nobody_wins_ends_in_both_windows() {
    let mut matches = lobby();
    let (id, _, _) = started(&mut matches);
    matches.tables.get_mut(&id).unwrap().game.as_mut().unwrap().waiting = [true; 2];
    wait(&mut matches, 0, 300);
    let (said, finished) = matches.drain();
    assert_eq!((finished[0].winner, finished[0].loss), (None, Some(Loss::OutOfTime)));
    for account in [ANNA, BEN] {
        assert_eq!(classes(&said, account).last(), Some(&161));
    }
}

#[test]
fn a_player_who_leaves_loses() {
    let mut matches = lobby();
    let (id, [first, second], _) = started(&mut matches);
    matches.command(1, first, &wire::left(first, id), SEED);
    let (said, finished) = matches.drain();
    assert_eq!((finished[0].winner, finished[0].loss), (Some(second), Some(Loss::GaveUp)));
    assert!(classes(&said, second).contains(&267));
    // The table is free again for both.
    matches.command(2, second, &wire::left(second, id), SEED);
    assert!(matches.tables.is_empty());
}

#[test]
fn who_may_not_play_is_refused() {
    let mut matches = lobby();
    matches.enter(0, Duelist { underage: true, ..duelist(KIM, "Kim", 503) });
    matches.command(0, ANNA, &new_match("Odd", true), SEED);
    let id = matches.last_id;
    let (said, _) = matches.drain();
    assert!(refusals(&said, ANNA).contains("Odd Card"));
    assert!(classes(&said, KIM).is_empty() && classes(&said, BEN).is_empty());

    // Without a good deck the ready button does nothing; Ben is no friend, Kim is a child.
    matches.command(0, ANNA, &wire::set_ready(0, id, true), SEED);
    assert!(!matches.tables[&id].seats[0].ready);
    matches.command(0, BEN, &join(id), SEED);
    matches.command(0, KIM, &join(id), SEED);
    matches.command(0, KIM, &new_match("Good", false), SEED);
    let (said, _) = matches.drain();
    assert_eq!(matches.tables[&id].accounts(), [ANNA]);
    assert_eq!(refusals(&said, BEN), GONE);
    assert_eq!(refusals(&said, KIM), format!("{NOT_ALLOWED}|{NOT_ALLOWED}"));
    assert_eq!(matches.tables.len(), 1);

    // No rules engine: no match.
    let mut matches = Matches::new(None, Limits::default(), 2);
    matches.enter(0, duelist(ANNA, "Anna", 501));
    matches.command(0, ANNA, &new_match("Good", false), SEED);
    assert_eq!(refusals(&matches.drain().0, ANNA), NO_RULES);
}

#[test]
fn an_invitation_is_for_one_player_who_may_decline() {
    let mut matches = lobby();
    matches.enter(0, duelist(KIM, "Kim", 503));
    let id = matches.invite(ANNA, BEN).unwrap();
    let (said, _) = matches.drain();
    assert_eq!((classes(&said, BEN), classes(&said, KIM)), (vec![94], vec![]));
    matches.decline(KIM, id);
    assert!(matches.tables.contains_key(&id));
    matches.decline(BEN, id);
    assert!(matches.tables.is_empty());
    assert!(classes(&matches.drain().0, BEN).contains(&wire::REMOVE_GROUPS));
}

#[test]
fn damaged_commands_change_nothing() {
    let mut matches = lobby();
    let bodies = [new_match("Good", true), choose(FIRST_MATCH, "Good"), join(FIRST_MATCH)];
    for body in &bodies {
        for length in 0..body.len() {
            matches.command(0, ANNA, &body[..length], SEED);
            let mut damaged = body.clone();
            damaged[length] ^= 0xFF;
            matches.command(0, BEN, &damaged, SEED);
        }
    }
    // Whatever a damaged byte still meant, each player holds at most one seat.
    assert!(matches.tables.len() <= 2);
}
