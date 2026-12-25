//! The card window's messages for a match between two players, both ways. Layouts and addresses:
//! `notes/Research/TCG Player Matches.md`. Nothing a client writes here is believed beyond which
//! match, deck or button it names.
use crate::card_service::{Reader, put_headers, put_int, put_string, sync_command};
use std::io;

pub const LEAVE: i32 = 93;
pub const REMOVE_GROUPS: i32 = 95;
pub const SET_READY: i32 = 99;
pub const SELECT_DECK: i32 = 101;
pub const SELECT_START_POSITION: i32 = 102;
pub const CONCEDE_MATCH: i32 = 298;
pub const CONCEDE_GAME: i32 = 160;
pub const READY_FOR_START: i32 = 117;
pub const PLAY_CARD: i32 = 59;
pub const SYNCH_POINT: i32 = 73;
pub const REVEAL_CARDS: i32 = 128;
pub const CARD_PICKED: i32 = 60;
/// A button of the game's own speech bubble.
pub const BUTTON_PRESSED: i32 = 62;
const INTRODUCE_CARD: i32 = 56;
const DECK_FOR_PLAYER: i32 = 58;
const STATE_MESSAGE: i32 = 63;
const ERROR_MSG: i32 = 107;
const SET_MATCH_STATE: i32 = 124;
const ACCEPT_DRAW: i32 = 161;
const REMOVE_PLAYER: i32 = 267;
const INFO_ENUM: i32 = 296;
const SET_FLAG: i32 = 364;
const SETUP_GAME: i32 = 90007;
const LAUNCH_GAME: i32 = 90008;

/// The seat role of a player (`104a63e0` joins with it).
pub const PLAYER_ROLE: i32 = 2;
/// 124: from here on the match counts as started (`10180010`).
pub const RUNNING: i32 = 4;
/// The rules version the client compares with its own (`1046fec0`).
const GAME_VERSION: i32 = 1314;

/// 107's code for a deck that breaks the format or holds cards the player does not own.
pub const BAD_DECK: i32 = 0x20;
pub const MATCH_FULL: i32 = 0x18;

/// 296's message numbers (`1038a4d0`'s table) and what they say.
pub const LINE_LOST: i32 = 5;
pub const REJOINED: i32 = 0x1C;
pub const YOU_ARE_IDLE: i32 = 0x20;
pub const THEY_ARE_IDLE: i32 = 0x21;

/// Property keys of a match (`1043dda0` writes them, `10150390` and `104a63e0` read them).
const MINUTES: i32 = 0x273;
const RESTRICTIONS: i32 = 0xFA5;
const NAME: i32 = 0xFA6;
const FORMAT: i32 = 0xFA7;
const SEATS: i32 = 0xFA8;
const PASSWORD: i32 = 0xFAD;
const DECK: i32 = 0xFB0;
const TIMED: i32 = 0xFB1;
/// The accounts named in a group and their names (`101578b0`).
const MEMBER_IDS: i32 = 0xFBD;
const MEMBER_NAMES: i32 = 0xFC1;
/// [`RESTRICTIONS`] entries: friends only, and the one every new match carries.
const FRIENDS_ONLY: i32 = 1;
const ALWAYS: i32 = 3;

/// `ValueData`, `PropertySet` and `Match` with the versions this client writes.
const VALUE_DATA: [i32; 2] = [22, 4];
const PROPERTY_SET: [i32; 2] = [23, 1];
const MATCH: [i32; 2] = [104, 3];
const PROPERTY_SETS: usize = 5;
/// (R) More entries than a match has; a longer list is damaged.
const MAX_ENTRIES: usize = 64;

fn invalid(text: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

fn count(reader: &mut Reader<'_>) -> io::Result<usize> {
    usize::try_from(reader.int()?)
        .ok()
        .filter(|count| *count <= MAX_ENTRIES)
        .ok_or_else(|| invalid("card match list is too long"))
}

fn class(reader: &mut Reader<'_>, [id, _]: [i32; 2]) -> io::Result<()> {
    if reader.int()? != id {
        return Err(invalid("card match object has the wrong class id"));
    }
    reader.int().map(|_| ())
}

/// What a player asks for when making a match (94).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewMatch {
    pub deck: String,
    pub timed: bool,
    pub friends_only: bool,
    pub password: bool,
}

/// 94 from the client (`1043b820`): one `Match`, whose settings are all the server takes. What
/// follows them (seats, ids, a deck) is the server's to decide, so it is not read.
pub fn new_match(body: &[u8]) -> io::Result<NewMatch> {
    let mut reader = Reader::new(body);
    reader.headers(crate::card_service::ADD_GROUPS)?;
    reader.int()?;
    if reader.int()? != 1 {
        return Err(invalid("a player makes one match at a time"));
    }
    class(&mut reader, MATCH)?;
    class(&mut reader, MATCH)?;
    let mut wanted = NewMatch::default();
    for _ in 0..PROPERTY_SETS {
        if reader.int()? != 0 {
            continue;
        }
        class(&mut reader, PROPERTY_SET)?;
        for _ in 0..count(&mut reader)? {
            property(&mut reader, &mut wanted)?;
        }
    }
    Ok(wanted)
}

/// One setting: its key, then a `ValueData` (reader `10207250`): type, an owner flag, the value.
fn property(reader: &mut Reader<'_>, wanted: &mut NewMatch) -> io::Result<()> {
    let key = reader.int()?;
    class(reader, VALUE_DATA)?;
    let kind = reader.int()?;
    reader.int()?;
    match kind {
        1 | 2 => {
            let value = reader.int()?;
            if key == TIMED {
                wanted.timed = value != 0;
            }
        }
        3 => {
            let value = reader.string()?;
            match key {
                DECK => wanted.deck = value,
                PASSWORD => wanted.password = !value.is_empty(),
                _ => {}
            }
        }
        6 => {
            for _ in 0..count(reader)? {
                let value = reader.int()?;
                wanted.friends_only |= key == RESTRICTIONS && value == FRIENDS_ONLY;
            }
        }
        _ => return Err(invalid("card match setting has an unknown type")),
    }
    Ok(())
}

/// The match a lobby command names (93, 298: the lobby level, then the group).
pub fn group_of(id: i32, body: &[u8]) -> io::Result<i32> {
    let mut reader = Reader::new(body);
    reader.headers(id)?;
    reader.int()?;
    reader.int()
}

/// A match command's level (`1017d9d0`): one header more than a lobby command, the account and
/// the match. Leaves `reader` at the command's own fields.
fn match_level(reader: &mut Reader<'_>, id: i32) -> io::Result<i32> {
    reader.headers(id)?;
    class(reader, [id, 0])?;
    reader.int()?;
    reader.int()
}

/// 99: the match and the button's state.
pub fn ready(body: &[u8]) -> io::Result<(i32, bool)> {
    let mut reader = Reader::new(body);
    Ok((match_level(&mut reader, SET_READY)?, reader.int()? != 0))
}

/// 101: the match and the deck's id. The cards the client may add are not read: the server knows
/// the player's decks.
pub fn select_deck(body: &[u8]) -> io::Result<(i32, String)> {
    let mut reader = Reader::new(body);
    Ok((match_level(&mut reader, SELECT_DECK)?, reader.string()?))
}

/// The game a game command is about (level `10109300`: headers, player, game).
pub fn game_of(id: i32, body: &[u8]) -> io::Result<i32> {
    group_of(id, body)
}

/// The classes a player's window sends while a game runs, besides [`CONCEDE_GAME`].
pub fn is_game_command(id: i32) -> bool {
    matches!(
        id,
        57 | 59..=62 | 64 | 70 | 71 | 117 | 130 | 158 | 161 | 162 | 165 | 263 | 264 | 314 | 322
            | 325 | 326 | 383 | CONCEDE_GAME
    )
}

fn match_command(id: i32, version: i32, account: i32, match_id: i32) -> Vec<u8> {
    let mut body = sync_command(id, version, []);
    for value in [id, version, account, match_id] {
        put_int(&mut body, value);
    }
    body
}

fn put_list(body: &mut Vec<u8>, values: &[i32]) {
    put_int(body, values.len() as i32);
    for value in values {
        put_int(body, *value);
    }
}

fn put_value(body: &mut Vec<u8>, key: i32, kind: i32) {
    for value in [key, VALUE_DATA[0], VALUE_DATA[1], kind, 1] {
        put_int(body, value);
    }
}

/// How a match looks in the list.
pub struct Listing<'a> {
    pub match_id: i32,
    /// The lobby it is in.
    pub container: i32,
    /// The seated players, the maker first.
    pub players: &'a [(i32, String)],
    pub minutes: i32,
}

/// 94: one `Match` (reader `1017d4f0`: the `Lobby` fields and the game's id). The deck setting is
/// left out, since it would tell the other player's deck, and so is "friends only": a match is
/// only sent to players who may join it, and this client cannot know who is a friend.
pub fn listing(account: i32, listing: &Listing<'_>) -> Vec<u8> {
    let mut body = sync_command(crate::card_service::ADD_GROUPS, 1, [account, 1]);
    for value in MATCH.into_iter().chain(MATCH).chain([0]).chain(PROPERTY_SET).chain([8]) {
        put_int(&mut body, value);
    }
    let ids: Vec<i32> = listing.players.iter().map(|(id, _)| *id).collect();
    put_value(&mut body, MINUTES, 2);
    put_int(&mut body, listing.minutes);
    put_value(&mut body, RESTRICTIONS, 6);
    put_list(&mut body, &[ALWAYS]);
    put_value(&mut body, NAME, 3);
    put_string(&mut body, listing.players.first().map_or("", |(_, name)| name));
    put_value(&mut body, FORMAT, 2);
    put_int(&mut body, 1);
    put_value(&mut body, SEATS, 2);
    put_int(&mut body, 2);
    put_value(&mut body, TIMED, 1);
    put_int(&mut body, i32::from(listing.minutes > 0));
    put_value(&mut body, MEMBER_IDS, 6);
    put_list(&mut body, &ids);
    put_value(&mut body, MEMBER_NAMES, 7);
    put_int(&mut body, listing.players.len() as i32);
    for (_, name) in listing.players {
        put_string(&mut body, name);
    }
    // The other four property sets are absent; then the roles: general, player, three more.
    for value in [1, 1, 1, 1, 0] {
        put_int(&mut body, value);
    }
    put_list(&mut body, &ids);
    // No observers, moderators or staff; container, group, type 2 (`1017d320`); no deck,
    // tournament round 0, sub-state 0, no game.
    for value in [0, 0, 0, listing.container, listing.match_id, 2, 1, 0, 0, 0] {
        put_int(&mut body, value);
    }
    body
}

/// 95: the match is gone from the list.
pub fn unlist(account: i32, match_id: i32) -> Vec<u8> {
    sync_command(REMOVE_GROUPS, 1, [account, 1, match_id])
}

/// 93 v3: `account` left; no reason, no list of more accounts.
pub fn left(account: i32, match_id: i32) -> Vec<u8> {
    sync_command(LEAVE, 3, [account, match_id, 0, 0])
}

pub fn set_ready(account: i32, match_id: i32, ready: bool) -> Vec<u8> {
    let mut body = match_command(SET_READY, 1, account, match_id);
    put_int(&mut body, i32::from(ready));
    body
}

pub fn match_state(account: i32, match_id: i32, state: i32) -> Vec<u8> {
    let mut body = match_command(SET_MATCH_STATE, 1, account, match_id);
    put_int(&mut body, state);
    body
}

/// 90008: the window makes its empty game (`104b3660`). One level more than a match command.
pub fn launch(account: i32, match_id: i32) -> Vec<u8> {
    let mut body = Vec::new();
    put_headers(&mut body, LAUNCH_GAME, 1);
    for value in [LAUNCH_GAME, 1, LAUNCH_GAME, 1, account, match_id] {
        put_int(&mut body, value);
    }
    body
}

/// The level of a game command: headers, the player, the game, a time stamp in two parts and an
/// empty list of number pairs.
pub fn game_command(id: i32, version: i32, player: i32, game_id: i32) -> Vec<u8> {
    sync_command(id, version, [player, game_id, 0, 0, 0])
}

/// The level as the original's server writes it while a game runs, seen in its own practice games:
/// `player` is a number in the game, 1 or 2, and the pairs hold both players' clocks (`10109490`),
/// which stay 0 here.
pub fn play_command(id: i32, version: i32, player: i32, game_id: i32) -> Vec<u8> {
    sync_command(id, version, [player, game_id, 0, 0, 2, 1, 0, 2, 0])
}

/// The fields of a game command from a window, after its level. Who sent it is known from the
/// login, so the player number in it is not read.
pub fn played(id: i32, body: &[u8]) -> io::Result<Vec<i32>> {
    let mut reader = Reader::new(body);
    reader.headers(id)?;
    for _ in 0..4 {
        reader.int()?;
    }
    for _ in 0..count(&mut reader)? {
        reader.int()?;
        reader.int()?;
    }
    let mut fields = Vec::new();
    while !reader.finished() {
        if fields.len() == MAX_ENTRIES {
            return Err(invalid("card game command is too long"));
        }
        fields.push(reader.int()?);
    }
    Ok(fields)
}

/// 58 v2 (readers `101142e0`, `10442580`, `10099a10`): `player`'s deck, one `(archetype, series)`
/// a card. The window only counts them (`104c2020`).
pub fn deck_for(player: i32, game_id: i32, cards: &[i32]) -> Vec<u8> {
    let mut body = play_command(DECK_FOR_PLAYER, 2, player, game_id);
    put_string(&mut body, "");
    for value in [0, 90_002, 13, 90_002, 13] {
        put_int(&mut body, value);
    }
    for _ in 0..4 {
        put_string(&mut body, "");
    }
    put_int(&mut body, 0);
    put_int(&mut body, cards.len() as i32);
    for card in cards {
        put_int(&mut body, *card);
        put_int(&mut body, 0);
    }
    // Flags, then the format 90020 v7 with nothing in it.
    for value in [0, 0, 0, 0, 0, 0, 0, 1, 90_020, 7, 90_020, 7, 0, 0, 1, 1, 0, 0, 0] {
        put_int(&mut body, value);
    }
    body
}

/// What a hidden card is called in the other player's window. The original's server told both
/// windows every drawn card (`1046c2a0`), and a window stops at a card in the active player's hand
/// that it cannot look up (`10467890`, `10418e60`). This is the fixed card "Battle Flip Area",
/// which has no actions and no rules. The message that plays a card names it again (`1010a610`).
pub const UNKNOWN_CARD: i32 = 100_008_471;

/// 56 v2 (`110650`): what the card with this number is. Only for those who may know it.
pub fn introduce(player: i32, game_id: i32, number: i32, archetype: i32) -> Vec<u8> {
    let mut body = play_command(INTRODUCE_CARD, 2, player, game_id);
    for value in [number, archetype, 0] {
        put_int(&mut body, value);
    }
    body
}

/// Where the window's copy of the game must stand for a [`STATE_MESSAGE`]: the state it is in, the
/// part of the turn, and the step or event of it. It stops when they differ (`10103280`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub state: i32,
    pub part: i32,
    pub event: i32,
}

impl Place {
    fn put(self, body: &mut Vec<u8>) {
        for value in [self.state, self.part, self.event] {
            put_int(body, value);
        }
    }
}

/// 63 v3 for a draw (`100b9ba0`, `1044f200`): how many were asked for and the numbers of the cards,
/// which may be fewer.
pub fn drawn(player: i32, game_id: i32, asked: i32, cards: &[i32], place: Place) -> Vec<u8> {
    let mut body = play_command(STATE_MESSAGE, 3, player, game_id);
    for value in [0, VALUE_DATA[0], VALUE_DATA[1], 13, 1, 2, 0, asked, 1, 0] {
        put_int(&mut body, value);
    }
    for value in [0, VALUE_DATA[0], VALUE_DATA[1], 6, 1] {
        put_int(&mut body, value);
    }
    put_list(&mut body, cards);
    place.put(&mut body);
    body
}

/// 63 v3 for a choice between two buttons (`10096030`): both can be taken.
pub fn choice(player: i32, game_id: i32, place: Place) -> Vec<u8> {
    let mut body = play_command(STATE_MESSAGE, 3, player, game_id);
    for _ in 0..2 {
        for value in [0, VALUE_DATA[0], VALUE_DATA[1], 2, 1, 0] {
            put_int(&mut body, value);
        }
    }
    place.put(&mut body);
    body
}

/// 63 v3 for one player's chance to answer: that there is something to play, which
/// the original always says, and the part of the turn.
pub fn answer(player: i32, game_id: i32, part: i32, place: Place) -> Vec<u8> {
    let mut body = play_command(STATE_MESSAGE, 3, player, game_id);
    for value in [1, part] {
        for value in [0, VALUE_DATA[0], VALUE_DATA[1], 2, 1, value] {
            put_int(&mut body, value);
        }
    }
    place.put(&mut body);
    body
}

/// 63 v3 for cards turned up from a deck: a point or the flips of a battle.
pub fn turned_up(player: i32, game_id: i32, cards: &[i32], place: Place) -> Vec<u8> {
    let mut body = play_command(STATE_MESSAGE, 3, player, game_id);
    for value in [0, VALUE_DATA[0], VALUE_DATA[1], 6, 1] {
        put_int(&mut body, value);
    }
    put_list(&mut body, cards);
    put_int(&mut body, 1);
    place.put(&mut body);
    body
}

/// 73 v4 (`10116b50`) lets the windows go on: they only keep the cards of [`turned_up`] until it
/// comes. The original adds its element counters, which this client drops, so none are sent.
pub fn go_on(game_id: i32, turn: i32, place: Place) -> Vec<u8> {
    let mut body = play_command(SYNCH_POINT, 4, 0, game_id);
    for value in [place.part, place.state, 0, turn] {
        put_int(&mut body, value);
    }
    body
}

/// 128 v2 (`10113b10`): these cards are looked at now, by number.
pub fn reveal(game_id: i32, cards: &[i32]) -> Vec<u8> {
    let mut body = play_command(REVEAL_CARDS, 2, 0, game_id);
    put_list(&mut body, cards);
    body
}

/// 59 v3 (`1010a610`): `player` played a card or used an ability, passed on to the other window.
/// It names the card, and what it was played on.
pub fn play(
    player: i32,
    game_id: i32,
    card: i32,
    archetype: i32,
    target: Option<(i32, i32)>,
    action: i32,
) -> Vec<u8> {
    let mut body = play_command(PLAY_CARD, 3, player, game_id);
    let targets = i32::from(target.is_some());
    let (target, target_archetype) = target.unwrap_or_default();
    for value in [card, archetype, 0, target, target_archetype, 0, targets, 0, 0, 0, 0, action, targets, 0] {
        put_int(&mut body, value);
    }
    body
}

/// 60 v3 (`1010ca20`): `player` picked this card, whose owner is a number in the game.
pub fn picked(player: i32, game_id: i32, card: i32, archetype: i32, owner: i32) -> Vec<u8> {
    let mut body = play_command(CARD_PICKED, 3, player, game_id);
    for value in [card, archetype, 0, owner, 0] {
        put_int(&mut body, value);
    }
    body
}

/// 62 v3: `player` pressed this button, passed on to the other window.
pub fn button(player: i32, game_id: i32, fields: [i32; 3]) -> Vec<u8> {
    let mut body = play_command(BUTTON_PRESSED, 3, player, game_id);
    for value in fields {
        put_int(&mut body, value);
    }
    body
}

/// 90007 v13 (readers `10115a60` and `1046fb60`) for the player in `place` of `accounts`, who play
/// in that order. (R) Player numbers 1 and 2, game and play type 1, one server.
pub fn setup(place: usize, accounts: [i32; 2], match_id: i32, seconds: i32) -> Vec<u8> {
    let mut body = Vec::new();
    put_headers(&mut body, SETUP_GAME, 13);
    for value in [SETUP_GAME, 13, place as i32 + 1, match_id, 0, 0, 0] {
        put_int(&mut body, value);
    }
    // Game, game server, server, player count.
    for value in [match_id, 1, 1, 2] {
        put_int(&mut body, value);
    }
    put_list(&mut body, &[1, 2]);
    put_list(&mut body, &accounts);
    // Version, match, duration, game type, play type, format flag, game number; no pairs, no
    // league, match structure 0; three flags of this game's own level.
    for value in [GAME_VERSION, match_id, seconds, 1, 1, 0, 1, 0, 0, 0, 0, 0, 0] {
        put_int(&mut body, value);
    }
    // By player: the position, 1 for both as in the original's two-player games (`104ab470`), and
    // the team. A window whose players share a team stops at the end of the match, having no
    // winner to show (`1046c760`, `10486300`).
    for value in [2, 1, 1, 2, 1, 2, 1, 1, 2, 2] {
        put_int(&mut body, value);
    }
    body
}

/// 267 v4: `account` is out of the game, for a reason of [`super::Loss`].
pub fn remove_player(account: i32, game_id: i32, loss: i32) -> Vec<u8> {
    let mut body = game_command(REMOVE_PLAYER, 4, account, game_id);
    put_int(&mut body, loss);
    body
}

/// 161 v2 (reader `10109d90`): the window's player accepts a draw. A window only counts the
/// answers it has heard, so this one ends the game there, with its own sentence for a draw (`104631f0`).
pub fn draw(account: i32, game_id: i32) -> Vec<u8> {
    let mut body = game_command(ACCEPT_DRAW, 2, account, game_id);
    put_int(&mut body, 1);
    body
}

/// 296 v1 (reader `10162f00`): one of the client's own sentences, with up to two numbers.
pub fn info(account: i32, message: i32, values: [Option<i32>; 2]) -> Vec<u8> {
    let mut body = sync_command(INFO_ENUM, 1, [account, message]);
    for value in values {
        match value {
            Some(value) => {
                for part in [0, VALUE_DATA[0], VALUE_DATA[1], 2, 1, value] {
                    put_int(&mut body, part);
                }
            }
            None => put_int(&mut body, 1),
        }
    }
    body
}

/// 364 v1 (`1016b030`): the window is told what was played while it was away, or is up to date
/// again. In between it says that it reconnects and lets its rules keep up with the messages.
pub fn catching_up(account: i32, starts: bool) -> Vec<u8> {
    sync_command(SET_FLAG, 1, [account, if starts { 1 } else { 2 }])
}

/// 107 v2 (reader `1018d5d0`): the client's own sentence for `code`, or `text` when it is 0. Two
/// levels: this class sits directly under `NetworkCommand`.
pub fn error(code: i32, text: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [ERROR_MSG, 2, ERROR_MSG, 2] {
        put_int(&mut body, value);
    }
    put_string(&mut body, text);
    put_int(&mut body, code);
    body
}
