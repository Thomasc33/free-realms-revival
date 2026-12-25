//! Card matches between two players: who sits where, the clocks, lost lines and giving up. The
//! server alone decides. A player's window is only told what that player may know, and nothing it
//! claims is taken: the account comes from its login, the deck from the server's own copy.
//!
//! This holds no rules. A [`Rules`] deals and judges the game, and hands back each player's
//! messages apart, so a hidden card cannot reach the other one by way of this file. Without one, no
//! match can be made.
//!
//! Read in the client's own copy of the server's code (`FreeRealmsTCG.dll`, see
//! `notes/Research/TCG Player Matches.md`): a player's total time runs only while the game waits
//! for them and at its end they lose (`100fe130`); a player who does nothing is warned two minutes
//! before they lose (`100fdcd0`); giving up loses (`10102ef0`). The client names no prize for a
//! match outside events, so none is paid.
use crate::card_game::BuiltDeck;
use crate::card_service::{ADD_GROUPS, JOIN, class_id, join_request, member_join};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

pub mod wire;

/// The first match's group id, above the lobbies' ([`crate::card_service::CASUAL_GROUP`]).
const FIRST_MATCH: i32 = 1_000;
/// "Timed" in the client's dialog: 30 minutes for each player (`1043dda0`).
const TIMED_MINUTES: i32 = 30;
/// The client's own warning says two minutes.
const WARNING_MS: u64 = 120_000;
/// (R) The most one look at the clocks may add: when the server itself stood still, nobody loses.
const LONGEST_STEP_MS: u64 = 10_000;
/// (R) Refused moves in a row before a window is closed. The client itself offers its player only
/// what the rules allow, and each refusal costs the server as much work as a move.
const MAX_REFUSED: u32 = 32;

const NO_RULES: &str = "Card duels between two players are not open on this realm yet.";
const NOT_ALLOWED: &str = "This account cannot play cards with other players.";
const BUSY: &str = "You are already in a match.";
const GONE: &str = "That match is gone.";
const NO_WATCHING: &str = "Matches cannot be watched. Click Play again to join this one.";
const TOO_MANY_REFUSED: &str = "Your card window sent too many moves the rules do not allow, so it was closed. Open your cards again to go on with the match.";
const BROKEN: &str = "This match had to be stopped because of a fault in the server. Nobody has won.";
const NO_PASSWORDS: &str = "Matches with a password are not supported. Choose friends only instead.";

/// The waits that end a match, tunable in `card_game.json` (`launch.matches`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// (R) The original's number was a setting of its servers. The warning comes two minutes before.
    pub idle_seconds: u32,
    /// (R) How long a player's line may be gone, added up over the match.
    pub lost_line_seconds: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self { idle_seconds: 300, lost_line_seconds: 180 }
    }
}

impl Limits {
    pub fn valid(&self) -> bool {
        (180..=3_600).contains(&self.idle_seconds) && (30..=3_600).contains(&self.lost_line_seconds)
    }
}

/// Why a player lost, with the client's numbers (267).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    GaveUp = 1,
    OutOfTime = 2,
}

/// What a game answers. Messages are kept apart per seat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub to: [Vec<Vec<u8>>; 2],
    /// Whose word the game waits for now.
    pub waiting: [bool; 2],
    /// The winner's seat, once the rules end the game (`Some(None)`: a draw).
    pub result: Option<Option<usize>>,
    /// The server ended the game, not the rules: the windows do not know it by themselves.
    pub cut_short: bool,
}

/// A match's secret, from the system's own source. Everything drawn in the match follows from it.
pub type Seed = [u8; 32];

/// The rules engine as a match sees it.
pub trait Rules: Send + Sync {
    /// The names of the cards in `deck` that cannot be played yet. A deck with one is refused.
    fn unplayable(&self, deck: &[i32]) -> Vec<String>;
    fn deal(
        &self,
        decks: [Vec<i32>; 2],
        accounts: [i32; 2],
        game_id: i32,
        seed: Seed,
    ) -> Box<dyn Game>;
}

pub trait Game: Send {
    /// The first messages, after both windows have made their empty game.
    fn open(&mut self) -> Step;
    /// Whether the window in `seat`, back from a lost line, only tells again what it chose before.
    /// Ask this first: such a command is not for [`Game::act`].
    fn said_again(&mut self, _seat: usize, _body: &[u8]) -> bool {
        false
    }
    /// One command from the window in `seat`. `None`: not theirs to send now, nothing changed.
    fn act(&mut self, seat: usize, body: &[u8]) -> Option<Step>;
    /// What `seat` needs to take the game up again after a lost line. `None`: this engine cannot.
    fn resume(&mut self, seat: usize) -> Option<Vec<Vec<u8>>>;
}

/// A player with an open card window, as the server knows them.
#[derive(Clone, Debug, Default)]
pub struct Duelist {
    pub account: i32,
    pub name: String,
    /// The account's own flag; such a player never sees or meets another one here.
    pub underage: bool,
    pub friends: Vec<i32>,
    /// Players this one ignores.
    pub ignores: Vec<i32>,
    /// Decks checked against the collection, the starter deck among them.
    pub decks: Vec<BuiltDeck>,
}

/// A message for one player's window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub to: i32,
    pub body: Vec<u8>,
}

/// A match that is over. `winner` is `None` for a draw, when both ran out of time or for a fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finished {
    pub match_id: i32,
    pub players: [i32; 2],
    pub winner: Option<i32>,
    pub loss: Option<Loss>,
    /// The engine failed; the panic itself is in the log.
    pub broken: bool,
}

struct Seat {
    account: i32,
    name: String,
    /// The chosen deck's id; empty until one is accepted.
    deck: String,
    ready: bool,
    /// The card window is closed.
    gone: bool,
    /// Time the game waited for this player, time without a move, and time away.
    used_ms: u64,
    idle_ms: u64,
    away_ms: u64,
    warned: bool,
    /// Refused moves since the last one that was taken.
    refused: u32,
}

impl Seat {
    fn new(player: &Duelist) -> Self {
        Self {
            account: player.account,
            name: player.name.clone(),
            deck: String::new(),
            ready: false,
            gone: false,
            used_ms: 0,
            idle_ms: 0,
            away_ms: 0,
            warned: false,
            refused: 0,
        }
    }
}

struct Running {
    game: Box<dyn Game>,
    waiting: [bool; 2],
    seen_ms: u64,
}

struct Table {
    /// Each player's total time; 0 for none.
    minutes: i32,
    friends_only: bool,
    /// Made for one player, who alone sees it.
    invited: Option<i32>,
    /// The maker first. Once the game runs: in playing order.
    seats: Vec<Seat>,
    game: Option<Running>,
    /// The game is over; the table stays until its players leave it.
    over: bool,
    /// The windows that have this match in their list.
    shown: BTreeSet<i32>,
}

impl Table {
    fn seat(&self, account: i32) -> Option<usize> {
        self.seats.iter().position(|seat| seat.account == account)
    }

    fn started(&self) -> bool {
        self.over || self.game.is_some()
    }

    fn accounts(&self) -> Vec<i32> {
        self.seats.iter().map(|seat| seat.account).collect()
    }

    fn other(&self, account: i32) -> Option<i32> {
        self.accounts().into_iter().find(|other| *other != account)
    }
}

/// Every match of the server, and the card windows that are open.
#[derive(Default)]
pub struct Matches {
    rules: Option<Arc<dyn Rules>>,
    limits: Limits,
    container: i32,
    here: BTreeMap<i32, Duelist>,
    tables: BTreeMap<i32, Table>,
    last_id: i32,
    said: Vec<Said>,
    finished: Vec<Finished>,
    /// Windows to close, once they have been sent what is in `said`.
    closing: Vec<i32>,
}

/// Runs a match's engine. `None`: it panicked, and nothing it holds may be used again. That ends
/// this one match; the others and the server go on.
fn unharmed<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok()
}

impl Matches {
    /// `container` is the lobby group the matches are listed in.
    pub fn new(rules: Option<Arc<dyn Rules>>, limits: Limits, container: i32) -> Self {
        Self { rules, limits, container, last_id: FIRST_MATCH - 1, ..Self::default() }
    }

    /// The messages and results since the last call.
    pub fn drain(&mut self) -> (Vec<Said>, Vec<Finished>) {
        (std::mem::take(&mut self.said), std::mem::take(&mut self.finished))
    }

    /// The windows to close since the last call, after the messages of [`Self::drain`].
    pub fn unwelcome(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.closing)
    }

    fn say(&mut self, to: i32, body: Vec<u8>) {
        if self.here.contains_key(&to) {
            self.said.push(Said { to, body });
        }
    }

    fn refuse(&mut self, to: i32, text: &str) {
        self.say(to, wire::error(0, text));
    }

    /// The match an account sits in, over or not.
    fn table_of(&self, account: i32) -> Option<i32> {
        self.tables.iter().find(|(_, table)| table.seat(account).is_some()).map(|(id, _)| *id)
    }

    /// A card window logged in or came back, or its player's decks, friends or ignores changed.
    pub fn enter(&mut self, now_ms: u64, player: Duelist) {
        let account = player.account;
        let arrived = self.here.insert(account, player).is_none();
        // The list first: what follows is about a match in it.
        self.publish();
        if arrived && let Some(id) = self.table_of(account) {
            self.come_back(now_ms, id, account);
        }
        self.publish();
    }

    /// A card window closed. A match that has not started loses the player; a running one waits.
    pub fn leave(&mut self, now_ms: u64, account: i32) {
        if self.here.remove(&account).is_none() {
            return;
        }
        for table in self.tables.values_mut() {
            table.shown.remove(&account);
        }
        if let Some(id) = self.table_of(account) {
            self.run_clocks(now_ms, id);
            self.lose_line(id, account);
        }
        self.publish();
    }

    fn lose_line(&mut self, id: i32, account: i32) {
        let limit_ms = u64::from(self.limits.lost_line_seconds) * 1_000;
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        if table.game.is_none() {
            return self.stand_up(id, account);
        }
        let other = table.other(account);
        let Some(seat) = table.seats.iter_mut().find(|seat| seat.account == account) else {
            return;
        };
        seat.gone = true;
        let left = limit_ms.saturating_sub(seat.away_ms).div_ceil(60_000);
        let minutes = i32::try_from(left).unwrap_or(i32::MAX);
        if let Some(other) = other {
            self.say(other, wire::info(other, wire::LINE_LOST, [Some(account), Some(minutes)]));
        }
    }

    fn come_back(&mut self, now_ms: u64, id: i32, account: i32) {
        self.run_clocks(now_ms, id);
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        let Some(seat) = table.seat(account) else {
            return;
        };
        let Some(running) = table.game.as_mut() else {
            return self.stand_up(id, account);
        };
        // An engine that cannot bring the window up to date leaves the seat empty: the wait goes on.
        let bodies = match unharmed(|| running.game.resume(seat)) {
            Some(Some(bodies)) => bodies,
            Some(None) => {
                return self.refuse(account, "Your running match cannot be taken up again.");
            }
            None => {
                self.break_off(id);
                // The new window does not know the table, so it could not leave it.
                return self.stand_up(id, account);
            }
        };
        (table.seats[seat].gone, table.seats[seat].refused) = (false, 0);
        let other = table.other(account);
        self.say(account, wire::catching_up(account, true));
        for body in self.start_messages(id, seat).into_iter().chain(bodies) {
            self.say(account, body);
        }
        self.say(account, wire::catching_up(account, false));
        if let Some(other) = other {
            self.say(other, wire::info(other, wire::REJOINED, [Some(account), None]));
        }
    }

    /// One command from a logged-in window ([`is_about_a_match`]). `seed` is fresh randomness from
    /// the system. An unreadable or untimely command changes nothing; the clocks deal with a window
    /// that sends nothing else.
    pub fn command(&mut self, now_ms: u64, account: i32, body: &[u8], seed: Seed) {
        let Ok(id) = class_id(body) else {
            return;
        };
        let read: io::Result<()> = match id {
            JOIN => join_request(body).map(|(group, role)| match role {
                _ if group == self.container => self.list_again(account),
                wire::PLAYER_ROLE => self.join(account, group),
                // The list's hidden button for watching, which a click on "Play" can hit while the
                // entry is still being drawn.
                _ => self.refuse(account, NO_WATCHING),
            }),
            wire::LEAVE => {
                wire::group_of(id, body).map(|group| self.walk_out(now_ms, group, account))
            }
            ADD_GROUPS => wire::new_match(body).map(|wanted| self.make(account, &wanted)),
            wire::CONCEDE_MATCH => {
                wire::group_of(id, body).map(|group| self.give_up(now_ms, group, account))
            }
            wire::SELECT_DECK => {
                wire::select_deck(body).map(|(group, deck)| self.choose(group, account, &deck))
            }
            wire::SET_READY => wire::ready(body)
                .map(|(group, ready)| self.ready(now_ms, group, account, ready, seed)),
            // The start position is the server's to draw.
            wire::SELECT_START_POSITION => Ok(()),
            _ if wire::is_game_command(id) => {
                wire::game_of(id, body).map(|game| self.play(now_ms, game, account, id, body))
            }
            _ => return,
        };
        if read.is_ok() {
            self.publish();
        }
    }

    /// Whether `account` may start or join a match now; tells them why not.
    fn may_sit(&mut self, account: i32) -> bool {
        let Some(player) = self.here.get(&account) else {
            return false;
        };
        let refusal = if player.underage {
            NOT_ALLOWED
        } else if self.rules.is_none() {
            NO_RULES
        } else if self.table_of(account).is_some() {
            BUSY
        } else {
            return true;
        };
        self.refuse(account, refusal);
        false
    }

    fn make(&mut self, account: i32, wanted: &wire::NewMatch) {
        if !self.may_sit(account) {
            return;
        }
        if wanted.password {
            return self.refuse(account, NO_PASSWORDS);
        }
        self.open(account, wanted, None);
    }

    fn open(&mut self, account: i32, wanted: &wire::NewMatch, invited: Option<i32>) {
        let Some(player) = self.here.get(&account) else {
            return;
        };
        let table = Table {
            minutes: if wanted.timed { TIMED_MINUTES } else { 0 },
            friends_only: wanted.friends_only,
            invited,
            seats: vec![Seat::new(player)],
            game: None,
            over: false,
            shown: BTreeSet::new(),
        };
        self.last_id = self.last_id.checked_add(1).unwrap_or(FIRST_MATCH);
        let id = self.last_id;
        self.tables.insert(id, table);
        // A window can only join a match it has in its list.
        self.publish();
        self.welcome(id, account);
        if !wanted.deck.is_empty() {
            self.choose(id, account, &wanted.deck);
        }
    }

    /// Asks one player to a match only they can see. They accept by joining it.
    pub fn invite(&mut self, from: i32, to: i32) -> Result<i32, &'static str> {
        let Some(host) = self.here.get(&from) else {
            return Err("Open your cards first.");
        };
        if host.underage {
            return Err(NOT_ALLOWED);
        }
        // One answer for all that is the other player's own business.
        let willing = self.here.get(&to).is_some_and(|guest| {
            from != to && !guest.underage && get_along(host, guest) && self.table_of(to).is_none()
        });
        if !willing {
            return Err("They cannot play cards with you now.");
        }
        if self.rules.is_none() {
            return Err(NO_RULES);
        }
        if self.table_of(from).is_some() {
            return Err(BUSY);
        }
        self.open(from, &wire::NewMatch { timed: true, ..Default::default() }, Some(to));
        Ok(self.last_id)
    }

    /// The invited player says no: the match goes.
    pub fn decline(&mut self, account: i32, id: i32) {
        let Some(table) = self.tables.get(&id) else {
            return;
        };
        let [host] = table.seats.as_slice() else {
            return;
        };
        if table.invited != Some(account) || table.started() {
            return;
        }
        let host = host.account;
        self.refuse(host, "Your invitation was declined.");
        self.stand_up(id, host);
    }

    fn join(&mut self, account: i32, id: i32) {
        if self.table_of(account) == Some(id) || !self.may_sit(account) {
            return;
        }
        let visible = self.may_see(id, account);
        let (Some(player), Some(table)) = (self.here.get(&account), self.tables.get_mut(&id)) else {
            return self.refuse(account, GONE);
        };
        if !visible {
            // Full is no secret to a window that has the match in its list.
            let full = table.shown.contains(&account);
            let refusal = if full { wire::error(wire::MATCH_FULL, "") } else { wire::error(0, GONE) };
            return self.say(account, refusal);
        }
        table.seats.push(Seat::new(player));
        self.welcome(id, account);
    }

    /// Tells everybody at the table that `account` sat down, and them who is ready.
    fn welcome(&mut self, id: i32, account: i32) {
        let Some(table) = self.tables.get(&id) else {
            return;
        };
        let Some(new) = table.seat(account).map(|seat| table.seats[seat].name.as_str()) else {
            return;
        };
        let mut said = Vec::new();
        for seat in &table.seats {
            said.push((seat.account, member_join(account, id, wire::PLAYER_ROLE, new)));
            if seat.account != account {
                said.push((account, wire::set_ready(seat.account, id, seat.ready)));
            }
        }
        for (to, body) in said {
            self.say(to, body);
        }
    }

    /// The cards of a player's deck, or a refusal they are told.
    fn deck(&mut self, account: i32, name: &str) -> Option<Vec<i32>> {
        let decks = self.here.get(&account).map(|player| player.decks.as_slice());
        let cards = decks
            .unwrap_or_default()
            .iter()
            .find(|deck| !name.is_empty() && (deck.id == name || deck.name == name))
            .filter(|deck| deck.playable())
            .map(|deck| deck.cards.clone());
        let Some(cards) = cards else {
            self.say(account, wire::error(wire::BAD_DECK, ""));
            return None;
        };
        let unplayable = self.rules.as_ref()?.unplayable(&cards);
        if unplayable.is_empty() {
            return Some(cards);
        }
        let shown: Vec<&str> = unplayable.iter().take(5).map(String::as_str).collect();
        let more = match unplayable.len() - shown.len() {
            0 => String::new(),
            count => format!(" and {count} more"),
        };
        let text = format!(
            "This deck cannot be used against a player yet. These cards do not work there: {}{more}.",
            shown.join(", ")
        );
        self.refuse(account, &text);
        None
    }

    fn choose(&mut self, id: i32, account: i32, name: &str) {
        let waiting = |table: &Table| !table.started() && table.seat(account).is_some();
        if !self.tables.get(&id).is_some_and(waiting) {
            return;
        }
        let good = self.deck(account, name).is_some();
        self.set_ready(id, account, false);
        if let Some(table) = self.tables.get_mut(&id)
            && let Some(seat) = table.seat(account)
        {
            table.seats[seat].deck = if good { name.to_owned() } else { String::new() };
        }
    }

    fn set_ready(&mut self, id: i32, account: i32, ready: bool) {
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        if let Some(seat) = table.seat(account) {
            table.seats[seat].ready = ready;
        }
        for to in table.accounts() {
            self.say(to, wire::set_ready(account, id, ready));
        }
    }

    fn ready(&mut self, now_ms: u64, id: i32, account: i32, ready: bool, seed: Seed) {
        let Some(table) = self.tables.get(&id).filter(|table| !table.started()) else {
            return;
        };
        let Some(seat) = table.seat(account) else {
            return;
        };
        let deck = table.seats[seat].deck.clone();
        let ready = ready && self.deck(account, &deck).is_some();
        self.set_ready(id, account, ready);
        let all = |table: &Table| table.seats.len() == 2 && table.seats.iter().all(|seat| seat.ready);
        if self.tables.get(&id).is_some_and(all) {
            self.start(now_ms, id, seed);
        }
    }

    fn start(&mut self, now_ms: u64, id: i32, seed: Seed) {
        let chosen: Vec<(i32, String)> = self
            .tables
            .get(&id)
            .map(|table| table.seats.iter().map(|seat| (seat.account, seat.deck.clone())).collect())
            .unwrap_or_default();
        let mut decks = Vec::with_capacity(2);
        for (account, deck) in chosen {
            // Looked at again: a player may have changed the deck since they were ready.
            let Some(cards) = self.deck(account, &deck) else {
                return self.set_ready(id, account, false);
            };
            decks.push((account, cards));
        }
        // Who goes first is the server's draw.
        let swap = seed[0] & 1 == 1;
        if swap {
            decks.reverse();
        }
        let Ok([(first, one), (second, two)]) = <[(i32, Vec<i32>); 2]>::try_from(decks) else {
            return;
        };
        let (Some(rules), Some(table)) = (self.rules.as_ref(), self.tables.get_mut(&id)) else {
            return;
        };
        let dealt = unharmed(|| {
            let mut game = rules.deal([one, two], [first, second], id, seed);
            let step = game.open();
            (game, step)
        });
        let Some((game, step)) = dealt else {
            for account in [first, second] {
                self.refuse(account, BROKEN);
                self.set_ready(id, account, false);
            }
            return;
        };
        if swap {
            table.seats.reverse();
        }
        table.game = Some(Running { game, waiting: [false; 2], seen_ms: now_ms });
        for (seat, account) in [first, second].into_iter().enumerate() {
            for body in self.start_messages(id, seat) {
                self.say(account, body);
            }
        }
        self.apply(id, step);
    }

    /// What takes the window in `seat` from the table into the game, before the game's messages.
    fn start_messages(&self, id: i32, seat: usize) -> Vec<Vec<u8>> {
        let Some(table) = self.tables.get(&id) else {
            return Vec::new();
        };
        let Ok(accounts) = <[i32; 2]>::try_from(table.accounts()) else {
            return Vec::new();
        };
        let account = accounts[seat % 2];
        vec![
            wire::match_state(account, id, wire::RUNNING),
            wire::launch(account, id),
            wire::setup(seat % 2, accounts, id, table.minutes * 60),
        ]
    }

    fn play(&mut self, now_ms: u64, id: i32, account: i32, class: i32, body: &[u8]) {
        if class == wire::CONCEDE_GAME {
            return self.give_up(now_ms, id, account);
        }
        self.run_clocks(now_ms, id);
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        let (Some(seat), Some(running)) = (table.seat(account), table.game.as_mut()) else {
            return;
        };
        let game = &mut running.game;
        let answer = unharmed(|| (!game.said_again(seat, body)).then(|| game.act(seat, body)));
        let sender = &mut table.seats[seat];
        match answer {
            None => self.break_off(id),
            Some(None) => {}
            Some(Some(Some(step))) => {
                // Only a move the game took counts as doing something.
                (sender.idle_ms, sender.warned, sender.refused) = (0, false, 0);
                self.apply(id, step);
            }
            Some(Some(None)) => {
                sender.refused += 1;
                if sender.refused == MAX_REFUSED {
                    self.refuse(account, TOO_MANY_REFUSED);
                    self.closing.push(account);
                }
            }
        }
    }

    /// The engine failed in this match.
    fn break_off(&mut self, id: i32) {
        for account in self.tables.get(&id).map(Table::accounts).unwrap_or_default() {
            self.refuse(account, BROKEN);
        }
        self.finish(id, None, None);
        if let Some(over) = self.finished.last_mut().filter(|over| over.match_id == id) {
            over.broken = true;
        }
    }

    fn apply(&mut self, id: i32, step: Step) {
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        let accounts = table.accounts();
        if let Some(running) = table.game.as_mut() {
            running.waiting = step.waiting;
        }
        for (seat, waiting) in table.seats.iter_mut().zip(step.waiting) {
            if !waiting {
                (seat.idle_ms, seat.warned) = (0, false);
            }
        }
        for (account, bodies) in accounts.into_iter().zip(step.to) {
            for body in bodies {
                self.say(account, body);
            }
        }
        match step.result {
            // (R) The client has no number for a turn without end; this one is the nearest.
            Some(Some(winner)) if step.cut_short => self.lose(id, 1 - winner.min(1), Loss::OutOfTime),
            Some(winner) => self.finish(id, winner, None),
            None => {}
        }
    }

    fn finish(&mut self, id: i32, winner: Option<usize>, loss: Option<Loss>) {
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        let Ok(players) = <[i32; 2]>::try_from(table.accounts()) else {
            return;
        };
        table.game = None;
        table.over = true;
        if winner.is_none() {
            for to in players {
                self.say(to, wire::draw(to, id));
            }
        }
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        // A player who is not here any more has nothing to look at.
        table.seats.retain(|seat| self.here.contains_key(&seat.account));
        let empty = table.seats.is_empty();
        let winner = winner.and_then(|seat| players.get(seat).copied());
        self.finished.push(Finished { match_id: id, players, winner, loss, broken: false });
        if empty {
            self.drop_table(id);
        }
    }

    /// `seat` loses the running game.
    fn lose(&mut self, id: i32, seat: usize, loss: Loss) {
        let Some(table) = self.tables.get(&id).filter(|table| table.game.is_some()) else {
            return;
        };
        let players = table.accounts();
        let Some(loser) = players.get(seat).copied() else {
            return;
        };
        for to in players {
            self.say(to, wire::remove_player(loser, id, loss as i32));
        }
        self.finish(id, Some(1 - seat.min(1)), Some(loss));
    }

    fn give_up(&mut self, now_ms: u64, id: i32, account: i32) {
        self.run_clocks(now_ms, id);
        if let Some(seat) = self.tables.get(&id).and_then(|table| table.seat(account)) {
            self.lose(id, seat, Loss::GaveUp);
        }
    }

    /// The player leaves the table; out of a running game that is giving up.
    fn walk_out(&mut self, now_ms: u64, id: i32, account: i32) {
        self.give_up(now_ms, id, account);
        self.stand_up(id, account);
    }

    /// Takes a player off a table where no game runs. The maker takes the match along, unless the
    /// other player is still looking at a finished game.
    fn stand_up(&mut self, id: i32, account: i32) {
        let Some(table) = self.tables.get_mut(&id).filter(|table| table.game.is_none()) else {
            return;
        };
        let Some(seat) = table.seat(account) else {
            return;
        };
        table.seats.remove(seat);
        let rest = table.accounts();
        let ends = rest.is_empty() || (seat == 0 && !table.over);
        for to in rest.into_iter().chain([account]) {
            self.say(to, wire::left(account, id));
        }
        if ends {
            self.drop_table(id);
        }
    }

    fn drop_table(&mut self, id: i32) {
        let Some(table) = self.tables.remove(&id) else {
            return;
        };
        for to in table.shown {
            self.say(to, wire::unlist(to, id));
        }
    }

    /// Call often. Runs every clock and ends the matches whose time is up.
    pub fn tick(&mut self, now_ms: u64) {
        let running = self.tables.iter().filter(|(_, table)| table.game.is_some());
        let ids: Vec<i32> = running.map(|(id, _)| *id).collect();
        for id in ids {
            self.run_clocks(now_ms, id);
        }
        self.publish();
    }

    fn run_clocks(&mut self, now_ms: u64, id: i32) {
        let idle_limit = u64::from(self.limits.idle_seconds) * 1_000;
        let away_limit = u64::from(self.limits.lost_line_seconds) * 1_000;
        let Some(table) = self.tables.get_mut(&id) else {
            return;
        };
        let Some(running) = table.game.as_mut() else {
            return;
        };
        let total = u64::try_from(table.minutes).unwrap_or(0) * 60_000;
        let passed = now_ms.saturating_sub(running.seen_ms).min(LONGEST_STEP_MS);
        running.seen_ms = now_ms;
        let mut out = [false; 2];
        let mut warned = [false; 2];
        for (place, seat) in table.seats.iter_mut().enumerate().take(2) {
            if running.waiting[place] {
                seat.used_ms = seat.used_ms.saturating_add(passed);
            }
            // A lost line has its own, shorter wait.
            if seat.gone {
                seat.away_ms = seat.away_ms.saturating_add(passed);
            } else if running.waiting[place] {
                seat.idle_ms = seat.idle_ms.saturating_add(passed);
            }
            out[place] = (total > 0 && seat.used_ms >= total)
                || seat.idle_ms >= idle_limit
                || seat.away_ms >= away_limit;
            if !seat.warned && seat.idle_ms + WARNING_MS >= idle_limit {
                (seat.warned, warned[place]) = (true, true);
            }
        }
        let accounts = table.accounts();
        match out {
            [true, true] => return self.finish(id, None, Some(Loss::OutOfTime)),
            [true, false] => return self.lose(id, 0, Loss::OutOfTime),
            [false, true] => return self.lose(id, 1, Loss::OutOfTime),
            [false, false] => {}
        }
        let idle = i32::try_from(idle_limit.saturating_sub(WARNING_MS) / 60_000).unwrap_or(0);
        for (place, account) in accounts.iter().enumerate().filter(|(place, _)| warned[*place]) {
            self.say(*account, wire::info(*account, wire::YOU_ARE_IDLE, [Some(idle), None]));
            if let Some(other) = accounts.get(1 - place) {
                let values = [Some(*account), Some(idle)];
                self.say(*other, wire::info(*other, wire::THEY_ARE_IDLE, values));
            }
        }
    }

    /// Whether `account` has the match `id` in its list: its players, and those who may join it.
    fn may_see(&self, id: i32, account: i32) -> bool {
        let (Some(table), Some(viewer)) = (self.tables.get(&id), self.here.get(&account)) else {
            return false;
        };
        if table.seat(account).is_some() {
            return true;
        }
        let [host] = table.seats.as_slice() else {
            return false;
        };
        let Some(host) = self.here.get(&host.account).filter(|_| !table.started()) else {
            return false;
        };
        !viewer.underage
            && get_along(host, viewer)
            && match table.invited {
                Some(guest) => guest == account,
                None => !table.friends_only || host.friends.contains(&account),
            }
    }

    /// A window that opens the lobby anew gets its whole list anew.
    fn list_again(&mut self, account: i32) {
        for table in self.tables.values_mut() {
            table.shown.remove(&account);
        }
    }

    /// Brings every window's list of matches up to date.
    fn publish(&mut self) {
        let mut changed = Vec::new();
        for (id, table) in &self.tables {
            for account in self.here.keys() {
                let see = self.may_see(*id, *account);
                if see == table.shown.contains(account) {
                    continue;
                }
                let body = if see {
                    let players: Vec<(i32, String)> =
                        table.seats.iter().map(|seat| (seat.account, seat.name.clone())).collect();
                    let listing = wire::Listing {
                        match_id: *id,
                        container: self.container,
                        players: &players,
                        minutes: table.minutes,
                    };
                    wire::listing(*account, &listing)
                } else {
                    wire::unlist(*account, *id)
                };
                changed.push((*id, *account, see, body));
            }
        }
        for (id, account, see, body) in changed {
            if let Some(table) = self.tables.get_mut(&id) {
                if see {
                    table.shown.insert(account);
                } else {
                    table.shown.remove(&account);
                }
            }
            self.say(account, body);
        }
    }
}

/// Whether a window's command is for [`Matches::command`]. Joining or leaving a lobby is not.
pub fn is_about_a_match(body: &[u8]) -> bool {
    match class_id(body) {
        Ok(id @ (JOIN | wire::LEAVE)) => {
            wire::group_of(id, body).is_ok_and(|group| group >= FIRST_MATCH)
        }
        Ok(
            ADD_GROUPS | wire::CONCEDE_MATCH | wire::SELECT_DECK | wire::SET_READY
            | wire::SELECT_START_POSITION,
        ) => true,
        Ok(id) => wire::is_game_command(id),
        Err(_) => false,
    }
}

/// Neither ignores the other.
fn get_along(one: &Duelist, two: &Duelist) -> bool {
    !one.ignores.contains(&two.account) && !two.ignores.contains(&one.account)
}

#[cfg(test)]
#[path = "card_match/tests.rs"]
mod tests;
