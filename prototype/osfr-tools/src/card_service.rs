//! T763: the Card Duelist (TCG) service wire, decoded from `tcg/FreeRealmsTCG.dll`
//! (lab/content/tcg/analysis/lead-login-decode-2026-10-26.md): the compact integer and string
//! codec, the per-level class header, client frames, the gateway (414) and the session login
//! (411 -> 81). T764 adds the one-time launch ticket store the login is checked against; no
//! socket lives here: the TCP listener is `bin/osfr_gateway/card_listener.rs` and the session's
//! own store rides in `Gameplay` (`gameplay/card_launch.rs`).

use std::{collections::BTreeMap, fmt, io};

/// `GatewayCommand_GetConnectionServer`: request and reply share the layout.
pub const GET_CONNECTION_SERVER: i32 = 414;
/// `LoginCommand_SendSessionID`, written by the client at version 8 (`1017b920`).
pub const SEND_SESSION_ID: i32 = 411;
/// `LoginCommand_Results`; the client's own copy is version 6, which adds a zlib blob.
pub const LOGIN_RESULTS: i32 = 81;
/// The version this server writes 81 at: every field the handler `10179530` uses, no blob.
const LOGIN_RESULTS_VERSION: i32 = 5;
/// T808: a refused 81's code, the client's message 63 "Your session is not valid." (message
/// factory `1038a440`). One code for every refusal: a spent ticket is gone, so it cannot be told
/// from an unknown one (70, "already been used", would need a spent list).
const REFUSED: i32 = 63;
/// `NetworkCommand_Ping` (creator `10190080`, id `1018fdf0`, version 1 `1018fe40`).
pub const PING: i32 = 112;
/// The header is written once per class level because `1019de90` is virtual: the command,
/// its family (Gateway/Login Command) and NetworkCommand.
const HEADER_LEVELS: usize = 3;
/// The DLL's frame sanity limit for a string (`10097b80`).
const MAX_STRING: usize = 0x140_0000;
/// (R) Largest client frame accepted; the client's own commands are far smaller.
pub const MAX_FRAME: usize = 64 * 1024;

/// Compact integer writer `10097a40` (the codec's big-endian mode byte `1080205c` is never
/// set): a value above `!value` is complemented and flagged; the first byte carries the low
/// nibble, the flag (0x10) and the count of following bytes (bits 5-7), which hold the rest
/// little-endian. The same writer as the trade flags' (F766: one implementation).
pub fn put_int(out: &mut Vec<u8>, value: i32) {
    use crate::game_rules::{IntegerEncoding, append_serial_integer};
    append_serial_integer(out, value as u32, IntegerEncoding::Compact);
}

/// String writer `10097b40`: the length, then the text and its NUL.
pub fn put_string(out: &mut Vec<u8>, value: &str) {
    put_int(out, value.len() as i32);
    out.extend(value.as_bytes());
    out.push(0);
}

/// The class header for every level of a command: `(id, version)` three times.
pub fn put_headers(out: &mut Vec<u8>, id: i32, version: i32) {
    for _ in 0..HEADER_LEVELS {
        put_int(out, id);
        put_int(out, version);
    }
}

/// A command body read field by field, as the DLL's readers do.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn byte(&mut self) -> io::Result<u8> {
        let byte = *self
            .bytes
            .get(self.at)
            .ok_or_else(|| invalid("card command is truncated"))?;
        self.at += 1;
        Ok(byte)
    }

    /// Compact integer reader `100977a0`. More than four following bytes is refused: the
    /// writer never makes them, and the client's shift would wrap.
    pub fn int(&mut self) -> io::Result<i32> {
        let first = self.byte()?;
        let extra = u32::from(first >> 5);
        if extra > 4 {
            return Err(invalid("card integer is too long"));
        }
        let mut value = u32::from(first & 0xF);
        for index in 0..extra {
            value = value.wrapping_add(u32::from(self.byte()?) << (4 + 8 * index));
        }
        if first & 0x10 != 0 {
            value = !value;
        }
        Ok(value as i32)
    }

    /// String reader `10097b80`: the length, then that many bytes plus the NUL.
    pub fn string(&mut self) -> io::Result<String> {
        let length = usize::try_from(self.int()?)
            .ok()
            .filter(|length| *length <= MAX_STRING)
            .ok_or_else(|| invalid("card string length is invalid"))?;
        let end = self
            .at
            .checked_add(length + 1)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| invalid("card string is truncated"))?;
        let text = std::str::from_utf8(&self.bytes[self.at..self.at + length])
            .map_err(|_| invalid("card string is not UTF-8"))?
            .to_owned();
        self.at = end;
        Ok(text)
    }

    /// The headers of every class level (`1019def0`); returns the first (most-derived)
    /// version, the one versioned readers branch on.
    pub fn headers(&mut self, id: i32) -> io::Result<i32> {
        let mut first = None;
        for _ in 0..HEADER_LEVELS {
            if self.int()? != id {
                return Err(invalid("card command has the wrong class id"));
            }
            let version = self.int()?;
            first.get_or_insert(version);
        }
        Ok(first.unwrap_or_default())
    }

    /// `length` raw bytes (`10013690`).
    fn raw(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| invalid("card command is truncated"))?;
        let bytes = &self.bytes[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    pub fn finished(&self) -> bool {
        self.at == self.bytes.len()
    }
}

/// The class id of a command body, without consuming it (`10097860`).
pub fn class_id(body: &[u8]) -> io::Result<i32> {
    Reader::new(body).int()
}

/// One client frame (`101921e0`): `htonl(length)`, then three routing words and the body; the
/// gateway request (414) is sent without routing words (`101935d0`).
#[derive(Debug, PartialEq, Eq)]
pub struct ClientFrame<'a> {
    pub routing: Option<[u32; 3]>,
    pub body: &'a [u8],
}

/// Split the next client frame off `buffer`: `Ok(None)` until the whole frame has arrived,
/// else the bytes consumed and the frame.
pub fn client_frame(buffer: &[u8]) -> io::Result<Option<(usize, ClientFrame<'_>)>> {
    let Some(length) = crate::le::bytes(buffer, 0).map(u32::from_be_bytes) else {
        return Ok(None);
    };
    let length = length as usize;
    if length > MAX_FRAME {
        return Err(invalid("card frame is too large"));
    }
    let Some(payload) = buffer.get(4..4 + length) else {
        return Ok(None);
    };
    // A routed frame starts with the big-endian routing word 1000000000, whose first byte never
    // reads as the compact 414 a gateway body starts with.
    let frame = if class_id(payload).ok() == Some(GET_CONNECTION_SERVER) {
        ClientFrame {
            routing: None,
            body: payload,
        }
    } else {
        let no_routing = || invalid("card frame has no routing words");
        let (words, body) = payload.split_at_checked(12).ok_or_else(no_routing)?;
        let word = |at| {
            crate::le::bytes(words, at)
                .map(u32::from_be_bytes)
                .ok_or_else(no_routing)
        };
        ClientFrame {
            routing: Some([word(0)?, word(4)?, word(8)?]),
            body,
        }
    };
    Ok(Some((4 + length, frame)))
}

/// A server frame as the client's receiver (`10192500`) reads it: `htonl(length)` and the body.
pub fn server_frame(body: &[u8]) -> Vec<u8> {
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend(body);
    frame
}

/// 414 `GatewayCommand_GetConnectionServer` (writer `10121d20`, reader `10121c60`). The client
/// fills the session id and user name (`101935d0`); the reply's `ok` sends it to `host:port`
/// (`10121980`, event 150), otherwise `error` is shown (event 149).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionServer {
    pub session_id: String,
    pub username: String,
    pub host: String,
    pub port: i32,
    pub ok: bool,
    pub error: i32,
}

impl ConnectionServer {
    pub fn decode(body: &[u8]) -> io::Result<Self> {
        let mut reader = Reader::new(body);
        reader.headers(GET_CONNECTION_SERVER)?;
        let command = Self {
            session_id: reader.string()?,
            username: reader.string()?,
            host: reader.string()?,
            port: reader.int()?,
            ok: reader.int()? != 0,
            error: reader.int()?,
        };
        if !reader.finished() {
            return Err(invalid("card gateway command has trailing bytes"));
        }
        Ok(command)
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut body = Vec::new();
        put_headers(&mut body, GET_CONNECTION_SERVER, 1);
        put_string(&mut body, &self.session_id);
        put_string(&mut body, &self.username);
        put_string(&mut body, &self.host);
        put_int(&mut body, self.port);
        put_int(&mut body, i32::from(self.ok));
        put_int(&mut body, self.error);
        body
    }
}

/// 411 `LoginCommand_SendSessionID` (writer `1017b700`, reader `1017b950`); field names from its
/// describe method `1017b4b0`. `session_id` is the game's own session ticket (`--sessionID`,
/// exe `00ad47f0`); `ticket` is the 64-bit launch ticket the server sent in 39/0x28
/// (`--ticket=%llu`), and `character_id` the character guid, both as decimal text. The retail
/// exe passes no `--characterID` (native 2026-10-27: its command line carries `--character=<name>`
/// and `--ticket` only), so `character_id` arrives empty. T805: the session dialog `103c9140`
/// builds the command with ctor `1017bac0`, which copies the DLL's launch arguments (stored by
/// `1037bba0` before it opens the dialog) into CharacterName, CharacterID and Ticket.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionLogin {
    /// The most-derived header version, the one the reader's gates use.
    pub version: i32,
    pub session_id: String,
    /// The client's local data versions ({1: 1314, 2: archetypes, 4: rules}).
    pub data_versions: Vec<(i32, i32)>,
    pub platform: String,
    pub match_challenge_key: String,
    pub is_parent_session: bool,
    pub login_client: String,
    pub locale: String,
    pub character_name: String,
    pub character_id: String,
    pub ticket: String,
    pub namespace: String,
}

impl SessionLogin {
    /// The reader's version gates (`1017b950`).
    pub fn decode(body: &[u8]) -> io::Result<Self> {
        let mut reader = Reader::new(body);
        let version = reader.headers(SEND_SESSION_ID)?;
        let mut login = Self {
            version,
            session_id: reader.string()?,
            ..Self::default()
        };
        if version > 1 {
            let count = usize::try_from(reader.int()?)
                .ok()
                .filter(|count| *count <= 64)
                .ok_or_else(|| invalid("card login version map is invalid"))?;
            for _ in 0..count {
                login.data_versions.push((reader.int()?, reader.int()?));
            }
            login.platform = reader.string()?;
        }
        if version > 2 {
            login.match_challenge_key = reader.string()?;
        }
        if version > 3 {
            login.is_parent_session = reader.int()? != 0;
        }
        if version > 4 {
            login.login_client = reader.string()?;
            login.locale = reader.string()?;
        }
        if version > 5 {
            login.character_name = reader.string()?;
            if version == 6 {
                reader.int()?;
            }
        }
        if version > 6 {
            login.character_id = reader.string()?;
            login.ticket = reader.string()?;
        }
        if version > 7 {
            login.namespace = reader.string()?;
        }
        if !reader.finished() {
            return Err(invalid("card login command has trailing bytes"));
        }
        Ok(login)
    }
}

/// 81 `LoginCommand_Results` at version 5 (reader `10179c70`): success, code, the account id
/// the client adopts as its player id (`10068ac0`), a flag and a word the handler passes on
/// (both 0, R), and the session id it keeps. A success raises client events 14 and 136.
pub fn login_results(success: bool, code: i32, account_id: i32, session_id: &str) -> Vec<u8> {
    let mut body = Vec::new();
    put_headers(&mut body, LOGIN_RESULTS, LOGIN_RESULTS_VERSION);
    put_int(&mut body, i32::from(success));
    put_int(&mut body, code);
    put_int(&mut body, account_id);
    put_int(&mut body, 0);
    put_int(&mut body, 0);
    put_string(&mut body, session_id);
    body
}

/// T808: the account id an accepted login's 81 carries for `character`. Never 0: the success
/// handler (`10179530` -> `10068ac0`) stores no player for 0 and `10007ed0` then writes through a
/// null player. Deterministic per character and positive; the account store's sequential guids
/// (from 1) map to themselves up to `i32::MAX`. (R) The formula is server policy, not a recovered
/// client fact: the client needs only a non-zero player id, so another positive mapping would do.
pub fn account_id(character: u64) -> i32 {
    (character.wrapping_sub(1) % i32::MAX as u64 + 1) as i32
}

/// 112 `NetworkCommand_Ping`: the client sends one at login and every 10 s after (`1037c490`), and
/// a server copy resets its "no response" counter (execute `1018fe80` -> `10068dd0`), so the
/// service echoes it. One header, since the class has no family level (writer `10190020` calls
/// the header writer `1019de90` once; reader `1018ffe0`), then the spoof value. The check is the
/// class id and the exact frame length: the version is read and discarded (the client fixes it at
/// 1, `1018fe40`), and the echo writes 1, so a future version would be echoed, not refused.
fn ping_echo(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut reader = Reader::new(body);
    if reader.int()? != PING {
        return Err(invalid("card ping has the wrong class id"));
    }
    reader.int()?;
    let spoof = reader.int()?;
    if !reader.finished() {
        return Err(invalid("card ping has trailing bytes"));
    }
    let mut echo = Vec::new();
    for value in [PING, 1, spoof] {
        put_int(&mut echo, value);
    }
    Ok(echo)
}

/// T813: `LobbyCommand_AddGroups`, `LobbyCommand_Join` and `LobbyCommand_ChangeLobbyDisplay`.
pub const ADD_GROUPS: i32 = 94;
pub const JOIN: i32 = 92;
pub const CHANGE_LOBBY_DISPLAY: i32 = 291;
/// T825: `LobbyCommand_ChangeStatus` and the `SynchronizationCommand` family the collection sync
/// uses: Start, StartInstances, SendInstances, Complete, Update.
pub const CHANGE_STATUS: i32 = 137;
pub const SYNC_START: i32 = 83;
pub const SYNC_START_INSTANCES: i32 = 84;
pub const SYNC_SEND_INSTANCES: i32 = 85;
pub const SYNC_COMPLETE: i32 = 86;
pub const SYNC_UPDATE: i32 = 87;
/// T825: `AccountCommand_UploadAvatarImage` (creator `10016720`, reader `10016810`: the account
/// level, a byte count, the image bytes). The client sends its avatar picture when it learns the
/// root group (`102a9710`, from `10371960`). The game program hands that picture over when it
/// starts the card window (`00ad4940` -> `010d23b0`), but the window never shows it by itself: it
/// asks the server for it (`AccountCommand_RequestAvatarImages` -> `SendAvatarImage`).
pub const UPLOAD_AVATAR_IMAGE: i32 = 503;
/// L935: `AccountCommand_RecordSinglePlayerGame` (initializer `100103d0`, reader `10010230`,
/// writer `10010300`). The card window sends one when a Tutorial, Scenario or Skirmish starts
/// (`104ab920`) and one when it ends (`104ae280`); the DLL plays those games itself, so this is the
/// only wire they leave. Spec: lab/autopilot/opus/minigame-notes/L935-tcg-protocol.md.
pub const RECORD_SINGLE_PLAYER_GAME: i32 = 487;
/// (R) The reader's pairs: it reads its own header, then the `AccountCommand` base (`10009530`)
/// reads one more and the account id. No native sample exists, so a third pair (the Lobby family
/// has three) is accepted too, whichever consumes the frame exactly.
const RECORD_HEADER_PAIRS: [usize; 2] = [2, 3];
/// (R) Longest script or opponent name accepted.
const RECORD_MAX_NAME: usize = 256;
/// (R) The one delivery a starter sync makes; nothing compares it (`101db550`).
const DELIVERY: i32 = 1;

/// L935: one single-player record, fields in the writer's order (`10010300`). Every value is the
/// client's word (the DLL plays the game); only the scenario number survives from `name`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinglePlayerRecord {
    pub account: i32,
    /// 1 the game started, 2 it ended (setter `1000fef0`).
    pub phase: i32,
    /// 3 Skirmish, 1 Tutorial, 2 a campaign Scenario (setter `1000ff10`).
    pub game_type: i32,
    /// At the end 1 when the local player won, else 2 (`1000ff30`); 0 at the start.
    pub result: i32,
    /// The client's game start time (`1000ff70`), the same value in both records of one game.
    pub started: i32,
    /// A named MMO challenge. Other games have no `MMOScenario_N` script.
    pub scenario: Option<i32>,
}

impl SinglePlayerRecord {
    pub const STARTED: i32 = 1;
    pub const ENDED: i32 = 2;
    pub const WON: i32 = 1;
    /// Game types in the card window's single-player records (`104ab920`).
    pub const TUTORIAL: i32 = 1;
    pub const SCENARIO: i32 = 2;
    pub const SKIRMISH: i32 = 3;

    pub fn decode(body: &[u8]) -> io::Result<Self> {
        RECORD_HEADER_PAIRS
            .iter()
            .find_map(|pairs| Self::decode_with(body, *pairs).ok())
            .ok_or_else(|| invalid("card single-player record is malformed"))
    }

    fn decode_with(body: &[u8], pairs: usize) -> io::Result<Self> {
        let mut reader = Reader::new(body);
        for _ in 0..pairs {
            if reader.int()? != RECORD_SINGLE_PLAYER_GAME {
                return Err(invalid("card record has the wrong class id"));
            }
            reader.int()?;
        }
        let account = reader.int()?;
        let (phase, game_type, result) = (reader.int()?, reader.int()?, reader.int()?);
        reader.int()?; // the game screen's counter (unresolved)
        let started = reader.int()?;
        let name = reader.string()?;
        if name.len() > RECORD_MAX_NAME || !reader.finished() {
            return Err(invalid("card record name or tail is invalid"));
        }
        // tcg/data/tutorial/index keys use MMOScenario_N__<component>. A malformed
        // challenge must not fall back to an unqualified game.
        let scenario = if let Some(script) = name.strip_prefix("MMOScenario_") {
            let digits = script.split_once("__").map_or(script, |(id, _)| id);
            let id = decimal(digits)
                .and_then(|value| i32::try_from(value).ok())
                .filter(|&value| value > 0)
                .ok_or_else(|| invalid("card scenario number is invalid"))?;
            Some(id)
        } else {
            None
        };
        Ok(Self {
            account,
            phase,
            game_type,
            result,
            started,
            scenario,
        })
    }
}

/// T813: the bodies that take a logged-in card window from "Entering main lobby..." to the
/// lobby screen, in order. The screen dereferences its group without a null check
/// (`102b9930`, called from setup `102b9500`), so the group is defined (94) before the screen
/// opens (291). Every lobby command starts with the LobbyCommand level (reader `10156340`,
/// writer `10156390`): the three class headers, then the account id it is about, here the
/// player's own (the 81's), so Join takes the client's own-account path.
/// - 94 v1 (`101583f0`, execute `101578b0`): a list (`10158350`) of one polymorphic `Lobby`, class
///   103 v3 with one header (reader `10155710`): five optional property sets (1 = absent; the
///   lobby's property reads `1014ba30`/`1014fcb0` treat an absent set as empty), five role lists
///   (count 0), containing group 0, the group id, the lobby type, no deck (1), tournament round
///   0 and sub-state 0. Its execute files the group (`10171b60`).
/// - 92 v4 (`10163b20`, execute `10163220`): group, role, a string (R, empty), an int list (empty),
///   the player's name, its property set (0 = present: an empty `PropertySet`, class 23 v1, map
///   count 0, reader `101ba700`; required once the name is set), and an int (R, 0). For the
///   client's own account it makes the group current (`10068cd0`) and adds the member
///   (`10155590`, role must not be 0).
/// - 291 v1 (`1015e5f0`, execute `1015e400`): the group id; event 70 opens the lobby screen for it
///   (`10372d70` -> `1037e5a0`). Not sent for the root group, whose Join opens the Welcome screen.
pub fn lobby_entry(account: i32, lobby: &crate::card_game::Lobby, name: &str) -> [Vec<u8>; 2] {
    let place = [0, lobby.group_id, lobby.lobby_type];
    let [groups, join, _] = group_entry(account, place, lobby.role, name);
    [groups, join]
}

/// The group "Play a Game" joins (`WALobbyChooser`; (R) the first group under the root).
pub const CASUAL_GROUP: i32 = 2;
/// Its type: the lobby screen gives only 2 and 9-19 their Practice and Two-Player buttons
/// (`104a69a0`), and 1 is the root's.
const CASUAL_TYPE: i32 = 2;

/// The answer to a Join of [`CASUAL_GROUP`]: the same three bodies, for a group in the root.
pub fn casual_lobby(account: i32, root: &crate::card_game::Lobby, name: &str) -> [Vec<u8>; 3] {
    group_entry(account, [root.group_id, CASUAL_GROUP, CASUAL_TYPE], root.role, name)
}

/// Defines a group, joins it and shows it; `place` is its containing group, id and type.
fn group_entry(account: i32, place: [i32; 3], role: i32, name: &str) -> [Vec<u8>; 3] {
    let [container, group_id, lobby_type] = place;
    let level = |id, version| sync_command(id, version, [account]);
    let mut groups = level(ADD_GROUPS, 1);
    // One group: class 103 v3, five absent property sets, five empty role lists.
    let lobby_object = [1, 103, 3, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
    // Containing group, group, type, no deck, tournament round, sub-state.
    let ids = [container, group_id, lobby_type, 1, 0, 0];
    for value in lobby_object.into_iter().chain(ids) {
        put_int(&mut groups, value);
    }
    let join = member_join(account, group_id, role, name);
    let mut display = level(CHANGE_LOBBY_DISPLAY, 1);
    put_int(&mut display, group_id);
    [groups, join, display]
}

/// 92: `account` is now in the group, under `role` and `name` (see [`lobby_entry`]).
pub fn member_join(account: i32, group_id: i32, role: i32, name: &str) -> Vec<u8> {
    let mut join = sync_command(JOIN, 4, [account, group_id, role]);
    put_string(&mut join, "");
    put_int(&mut join, 0);
    put_string(&mut join, name);
    // The property set is present (0): `PropertySet` 23 v1, no entries; then the trailing int.
    for value in [0, 23, 1, 0, 0] {
        put_int(&mut join, value);
    }
    join
}

/// `MatchCommand_InitiateChallenge`: the client plays one of its own `MMOScenario_N` scripts.
pub const INITIATE_CHALLENGE: i32 = 486;

/// 486 v2 (reader `1017e170`, writer `1017e1e0`): the three class headers plus the MatchCommand
/// level's (`1017d9d0`), the account, the match id (none here), then `scenario` and two ints the
/// client only stores (`1017df80`). Execute raises event 193 and the main window keeps the pair
/// (`1037d6b0`); the map screen opens the deck dialog for it when it is created (`104b0690` ->
/// `103e7530` -> `104b9160`). The client's own Join of the root group is what creates that screen
/// (`10371cd0`), so this has to arrive before the 92, and a 291 would swap it for the lobby.
pub fn initiate_challenge(account: i32, scenario: i32) -> Vec<u8> {
    let mut body = sync_command(INITIATE_CHALLENGE, 2, []);
    for value in [INITIATE_CHALLENGE, 2, account, 0, scenario, 0, 0] {
        put_int(&mut body, value);
    }
    body
}

/// `DeckCommand_PopulateOnlineDeckData`: the player's saved decks.
pub const POPULATE_ONLINE_DECKS: i32 = 363;
/// `DeckCommand_AddOnlineDeck` and `_DeleteOnlineDeck`: the client saved or removed a deck.
pub const ADD_ONLINE_DECK: i32 = 361;
pub const REQUEST_AVATAR_IMAGES: i32 = 501;
pub const SEND_AVATAR_IMAGE: i32 = 502;
/// (R) More ids than a table of players holds; a longer list is damaged.
const MAX_AVATAR_REQUEST: usize = 64;
pub const DELETE_ONLINE_DECK: i32 = 362;

/// The only deck class the client's factory makes (`ZPDeck`, reader `10442580`). Version 6 is the
/// newest without its embedded hero archetype (7+) and its extra list (13).
const ZP_DECK: [i32; 2] = [90002, 6];
pub(crate) const STARTER_DECK: &str = "Starter Deck";

/// 363 v1 (reader `100a6d80`, execute `100a61a0`): the three class headers, a count, then each
/// deck: present (0) and a [`ZP_DECK`], whose header comes twice (its own level and the `Deck`
/// level, `10099a10`): the deck's id, a string, its name, a string, a flag, the cards as
/// `(archetype, series)` pairs, one per copy; then the starter flag (`100985c0`: no Delete), two
/// flags, the ZPDeck level's two ints and an empty old list. The challenge dialog waits for a
/// saved deck (`103e74d0`).
pub fn online_decks(
    cards: &[crate::card_game::StarterCard],
    built: &[crate::card_game::BuiltDeck],
) -> Vec<u8> {
    let built: Vec<_> = built
        .iter()
        .filter(|deck| deck.playable() && deck.name != STARTER_DECK)
        .collect();
    let mut body = sync_command(POPULATE_ONLINE_DECKS, 1, [built.len() as i32 + 1]);
    put_deck(&mut body, STARTER_DECK, &starter_deck(cards).cards);
    for deck in built {
        put_deck(&mut body, &deck.name, &deck.cards);
    }
    body
}

/// The deck every player has: the whole starter collection.
pub fn starter_deck(cards: &[crate::card_game::StarterCard]) -> crate::card_game::BuiltDeck {
    let copies = |card: &crate::card_game::StarterCard| {
        std::iter::repeat_n(card.archetype_id, card.copies.max(0) as usize)
    };
    crate::card_game::BuiltDeck {
        id: STARTER_DECK.to_owned(),
        name: STARTER_DECK.to_owned(),
        cards: cards.iter().flat_map(copies).collect(),
    }
}

fn put_deck(body: &mut Vec<u8>, name: &str, cards: &[i32]) {
    let [class, version] = ZP_DECK;
    for value in [0, class, version, class, version] {
        put_int(body, value);
    }
    // The dialog finds the chosen row by its shown name (`10399350`), so id and name are one.
    for text in [name, "", name, ""] {
        put_string(body, text);
    }
    put_int(body, 0);
    put_int(body, cards.len() as i32);
    for card in cards {
        put_int(body, *card);
        put_int(body, 0);
    }
    for value in [1, 0, 0, 0, 0, 0] {
        put_int(body, value);
    }
}

/// 501 `AccountCommand_RequestAvatarImages` (reader `100111d0`): the class headers, the account
/// level, then the ids whose pictures the window wants. Like 487, the number of header levels is
/// taken from the bytes.
pub fn avatar_request(body: &[u8]) -> io::Result<Vec<i32>> {
    [2, 3]
        .iter()
        .find_map(|levels| avatar_request_with(body, *levels).ok())
        .ok_or_else(|| invalid("avatar request is malformed"))
}

fn avatar_request_with(body: &[u8], levels: usize) -> io::Result<Vec<i32>> {
    let mut reader = Reader::new(body);
    for _ in 0..levels {
        if reader.int()? != REQUEST_AVATAR_IMAGES {
            return Err(invalid("avatar request has the wrong class id"));
        }
        reader.int()?;
    }
    reader.int()?;
    let count = usize::try_from(reader.int()?)
        .ok()
        .filter(|count| *count <= MAX_AVATAR_REQUEST)
        .ok_or_else(|| invalid("avatar request size is invalid"))?;
    let ids = (0..count).map(|_| reader.int()).collect::<io::Result<Vec<_>>>()?;
    if !reader.finished() {
        return Err(invalid("avatar request has trailing bytes"));
    }
    Ok(ids)
}

/// 503 `AccountCommand_UploadAvatarImage` (reader `10016810`): the class headers, the account
/// level, a byte count and the image.
pub fn avatar_upload(body: &[u8]) -> io::Result<&[u8]> {
    [2, 3]
        .iter()
        .find_map(|levels| avatar_upload_with(body, *levels).ok())
        .ok_or_else(|| invalid("avatar upload is malformed"))
}

fn avatar_upload_with(body: &[u8], levels: usize) -> io::Result<&[u8]> {
    let mut reader = Reader::new(body);
    for _ in 0..levels {
        if reader.int()? != UPLOAD_AVATAR_IMAGE {
            return Err(invalid("avatar upload has the wrong class id"));
        }
        reader.int()?;
    }
    reader.int()?;
    let count = reader.int()?;
    let image = &body[reader.at..];
    if usize::try_from(count).ok() != Some(image.len()) {
        return Err(invalid("avatar upload size is invalid"));
    }
    Ok(image)
}

/// 502 `AccountCommand_SendAvatarImage` (reader `100137c0`, execute `10013490`): the class level,
/// the account level with the picture's owner, then the image file's length and bytes.
pub fn send_avatar_image(account: i32, image: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(image.len() + 16);
    for _ in 0..2 {
        put_int(&mut body, SEND_AVATAR_IMAGE);
        put_int(&mut body, 1);
    }
    put_int(&mut body, account);
    put_int(&mut body, image.len() as i32);
    body.extend_from_slice(image);
    body
}

/// 361 (reader `100a5470`, deck writer `100a53b0`): the class headers, the serialized deck's
/// length and bytes, one int. The bytes are a present flag and a `ZPDeck` at the client's own
/// version; its 4 strings, flag and cards lead every version (`10099a10`), so the tail is left
/// alone and the deck goes back out at [`ZP_DECK`]'s version.
pub fn add_online_deck(body: &[u8]) -> io::Result<crate::card_game::BuiltDeck> {
    let mut reader = Reader::new(body);
    reader.headers(ADD_ONLINE_DECK)?;
    let length = usize::try_from(reader.int()?).map_err(|_| invalid("deck length is invalid"))?;
    let mut deck = Reader::new(reader.raw(length)?);
    reader.int()?;
    if !reader.finished() {
        return Err(invalid("card deck save has trailing bytes"));
    }
    if deck.int()? != 0 {
        return Err(invalid("the saved deck is absent"));
    }
    for _ in 0..2 {
        if deck.int()? != ZP_DECK[0] {
            return Err(invalid("the saved deck is another class"));
        }
        deck.int()?;
    }
    let id = deck.string()?;
    deck.string()?;
    let name = deck.string()?;
    deck.string()?;
    deck.int()?;
    let count = usize::try_from(deck.int()?)
        .ok()
        .filter(|count| *count <= crate::card_game::MAX_DECK_CARDS)
        .ok_or_else(|| invalid("deck size is invalid"))?;
    let mut cards = Vec::with_capacity(count);
    for _ in 0..count {
        cards.push(deck.int()?);
        // The collection sync grants only series zero; never translate another series
        // into a copy of a card from that collection.
        if deck.int()? != 0 {
            return Err(invalid("card deck names an unowned series"));
        }
    }
    Ok(crate::card_game::BuiltDeck { id, name, cards })
}

/// 362 (reader `100a5820`): the class headers and the deck's id.
pub fn delete_online_deck(body: &[u8]) -> io::Result<String> {
    let mut reader = Reader::new(body);
    reader.headers(DELETE_ONLINE_DECK)?;
    let key = reader.string()?;
    if key.is_empty() || key.contains('\0') || !reader.finished() {
        return Err(invalid("card deck delete is malformed"));
    }
    Ok(key)
}

/// T825: the client's lobby status, echoed. 137 `LobbyCommand_ChangeStatus` v1 (reader
/// `1015ea00`, writer `1015ea60`): the LobbyCommand level, then the status. The client sends one
/// on every screen change (`1037c540`: 3 hub, 2 lobby, 7 collection, ...); a server copy sets the
/// player's status and raises event 25 (`1015e810`). With one player the server's broadcast is
/// this echo, always for the connection's own `account`.
pub fn change_status(account: i32, body: &[u8]) -> io::Result<Vec<u8>> {
    let mut reader = Reader::new(body);
    reader.headers(CHANGE_STATUS)?;
    reader.int()?;
    let status = reader.int()?;
    if !reader.finished() {
        return Err(invalid("card status has trailing bytes"));
    }
    let mut echo = sync_command(CHANGE_STATUS, 1, [account]);
    put_int(&mut echo, status);
    Ok(echo)
}

/// T825: the group and role a client 92 Join request asks for (the Join reader `10163b20`: the
/// LobbyCommand level, then group and role; the rest stays empty in a request). The client sends
/// one for the root group 1 as soon as it learns it (`10371960`), and others from its lobby list
/// (`1036fff0`), as an observer (`103717e0`, role 3) and back from a game (`1032dde0`).
pub fn join_request(body: &[u8]) -> io::Result<(i32, i32)> {
    let mut reader = Reader::new(body);
    reader.headers(JOIN)?;
    reader.int()?;
    Ok((reader.int()?, reader.int()?))
}

/// T825: the collection sync, server-driven (`SynchronizationService`): every command has the
/// three class headers (family level `101d7090`/`101d70d0`) and no account level. The cards are
/// owned as `InstanceID`s (class 350 v1, one header, reader `101476a0`): archetype, series 0 and
/// instance numbers 0.. per archetype, as the client's own `default.cln` numbers them, so the
/// same cards always have the same ids and only the earned counts are saved. The LobbyCommand level is the
/// same shape (reader `10156340`, writer `10156390`): its one value is the account.
pub(crate) fn sync_command(id: i32, version: i32, values: impl IntoIterator<Item = i32>) -> Vec<u8> {
    let mut body = Vec::new();
    put_headers(&mut body, id, version);
    for value in values {
        put_int(&mut body, value);
    }
    body
}

fn instances(cards: &[crate::card_game::StarterCard]) -> i32 {
    cards.iter().map(|card| card.copies).sum()
}

/// The collection's ModID: a stable hash of the synced list, positive and never 0. The client
/// caches a synced collection with it (`1006f1c0`) and skips the next sync when it matches.
pub fn collection_mod_id(cards: &[crate::card_game::StarterCard]) -> i32 {
    let hash = cards.iter().fold(0, |acc, card| {
        crate::hash::mix64(acc ^ ((card.archetype_id as u64) << 8) ^ card.copies as u64)
    });
    (hash >> 33) as i32 | 1
}

/// 83 `SynchronizationCommand_Start` v3 (reader `101da040`, execute `101d9e70` -> `101dbbb0`):
/// the instance count, the ModID, the account, 0. The client answers with Complete when its
/// cached collection has that count and ModID, else with Update.
pub fn sync_start(account: i32, cards: &[crate::card_game::StarterCard]) -> Vec<u8> {
    let values = [instances(cards), collection_mod_id(cards), account, 0];
    sync_command(SYNC_START, 3, values)
}

/// 84 `SynchronizationCommand_StartInstances` v2 (reader `101dadf0`, the vtable `1067266c` +0x24
/// slot; writer/describe `101dae80`, execute `101dbc80`): account, collection type 1 (online), the
/// archetype count (the writer's `Archetype Count` label; the execute stores it and reports it in
/// event 27), the ModID. The client clears the collection and answers with Update.
pub fn sync_start_instances(account: i32, cards: &[crate::card_game::StarterCard]) -> Vec<u8> {
    let values = [account, 1, cards.len() as i32, collection_mod_id(cards)];
    sync_command(SYNC_START_INSTANCES, 2, values)
}

/// 85 `SynchronizationCommand_SendInstances` v2 (reader `101d94c0`, writer/describe `101d8d70`,
/// execute `101dc290`): base archetype 0, the archetype count (the writer's `Archetype Count`
/// label; `101dc290` adds it to the collection counter), the instances (`10077f00`: count, then
/// each `InstanceID`), no non-tradable ones, the delivery id. The client adds them and answers
/// with Update.
pub fn sync_send_instances(cards: &[crate::card_game::StarterCard]) -> Vec<u8> {
    let count = instances(cards);
    let ids = cards.iter().flat_map(|card| {
        (0..card.copies).flat_map(move |number| [350, 1, card.archetype_id, 0, number])
    });
    let values = [0, cards.len() as i32, count]
        .into_iter()
        .chain(ids)
        .chain([0, DELIVERY]);
    sync_command(SYNC_SEND_INSTANCES, 2, values)
}

/// 86 `SynchronizationCommand_Complete` v2 (reader `101d77c0`, execute -> `101db550`): the
/// delivery id. The client stamps the ModID and caches the collection.
pub fn sync_complete() -> Vec<u8> {
    sync_command(SYNC_COMPLETE, 2, [DELIVERY])
}

/// Four commands of this project's own, only on the line of an app that runs the server itself
/// (`card_line`): the packs for sale, once after the login, buying one, and what became of a won
/// duel and of a change to the decks. The PC's card window has no such screens and never sees them.
pub const PACK_OFFERS: i32 = 900_001;
pub const BUY_PACK: i32 = 900_002;
pub const DUEL_SETTLED: i32 = 900_003;
pub const DECKS_KEPT: i32 = 900_004;

/// Item, name and coins of each pack.
pub fn pack_offers(sales: &[(i32, u32, u32)]) -> Vec<u8> {
    let rows = sales.iter().flat_map(|(item, name, coins)| [*item, *name as i32, *coins as i32]);
    sync_command(PACK_OFFERS, 1, std::iter::once(sales.len() as i32).chain(rows))
}

/// The app's request: the class headers and the item.
pub fn buy_pack(item: i32) -> Vec<u8> {
    sync_command(BUY_PACK, 1, [item])
}

pub fn buy_pack_request(body: &[u8]) -> io::Result<i32> {
    let mut reader = Reader::new(body);
    reader.headers(BUY_PACK)?;
    let item = reader.int()?;
    if reader.finished() { Ok(item) } else { Err(invalid("card pack request has trailing bytes")) }
}

/// Whether the pack was paid; its cards follow as a new collection sync.
pub fn pack_bought(bought: bool) -> Vec<u8> {
    sync_command(BUY_PACK, 1, [i32::from(bought)])
}

/// The duel that started as `started` was won: the coins it paid, or `None` if it did not count.
pub fn duel_settled(started: i32, coins: Option<u32>) -> Vec<u8> {
    let paid = coins.map_or(-1, |coins| i32::try_from(coins).unwrap_or(i32::MAX));
    sync_command(DUEL_SETTLED, 1, [started, paid])
}

/// Whether a saved or removed deck is so in the save now.
pub fn decks_kept(kept: bool) -> Vec<u8> {
    sync_command(DECKS_KEPT, 1, [i32::from(kept)])
}

/// The refusal of a ticket no live session holds: never minted, already spent, or its session
/// ended.
pub const UNKNOWN_TICKET: &str = "unknown_ticket";

/// Identity of one authenticated window. A subsequent redemption supersedes it even
/// for the same character. Never persist or log the spent ticket used for comparison.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CardWindow {
    pub character: u64,
    ticket: u64,
}

impl fmt::Debug for CardWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CardWindow").field("character", &self.character).finish_non_exhaustive()
    }
}

/// T764: one-time card launch tickets (lead security). The game server mints one per launch and
/// sends it in 39/0x28; the card login (411) must present it, and a character id the 411 carries
/// must name the owner, before it expires; it works once. (R) The store is per session (one
/// card character, one live launch): each mint replaces that character's row and sweeps expired
/// ones, so it holds at most one ticket. A store shared by many sessions would need its own
/// bound, like `login_auth::MAX_TOKENS`. `now_ms` is the caller's monotonic clock, the same one
/// for mint and redeem.
#[derive(Clone)]
pub struct LaunchTickets {
    ttl_ms: u64,
    /// ticket -> (character guid, expiry ms); at most one outstanding ticket per character.
    issued: BTreeMap<u64, (u64, u64)>,
    window: Option<CardWindow>,
}

/// (R) Draws before a random source that keeps returning zero or a held ticket is called broken.
const TICKET_DRAWS: usize = 4;

impl fmt::Debug for LaunchTickets {
    /// Redacted: a ticket is a bearer credential, so it must never reach a trace.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchTickets")
            .field("ttl_ms", &self.ttl_ms)
            .field("outstanding", &self.issued.len())
            .finish_non_exhaustive()
    }
}

impl LaunchTickets {
    /// `ttl_ms` is the card content's `launch.ticket_ttl_ms`, bounded 1 s to 10 min there
    /// (`card_game::Content::validate`).
    pub fn new(ttl_ms: u64) -> Self {
        Self {
            ttl_ms,
            issued: BTreeMap::new(),
            window: None,
        }
    }

    /// A fresh non-zero random ticket for `character`. The draw comes first, so a broken random
    /// source (zero or a repeat on every draw) refuses the mint and leaves the character's
    /// previous ticket in place; on success expired tickets and that character's old ticket are
    /// dropped, so the per-session store keeps one ticket.
    pub fn mint(&mut self, character: u64, now_ms: u64) -> io::Result<u64> {
        self.mint_with(character, now_ms, random_ticket)
    }

    /// [`Self::mint`] with the random source passed in, so a test can fail the draw.
    fn mint_with(
        &mut self,
        character: u64,
        now_ms: u64,
        next: impl FnMut() -> io::Result<u64>,
    ) -> io::Result<u64> {
        // Draw before the sweep: a failed draw must not have already dropped the old ticket.
        let ticket = draw_ticket(&self.issued, next)?;
        self.issued
            .retain(|_, (owner, expires)| *expires > now_ms && *owner != character);
        let expires = now_ms.saturating_add(self.ttl_ms);
        self.issued.insert(ticket, (character, expires));
        Ok(ticket)
    }

    /// T866: move the expiry of `character`'s outstanding ticket to `now_ms + ttl_ms`, keeping
    /// its value: the client already holds that ticket (`00ad32e0` stores the 39/0x28 halves,
    /// `00ad47f0` passes them to the card DLL unchanged), so only the server's expiry can move.
    /// The ticket may already be past the first expiry when the Start click arrives (native
    /// 2026-10-28: Start 68 s after a 60 s mint); it stays unspent because only `redeem` spends,
    /// and an expired one is swept only by the next mint. A spent or swept ticket is not
    /// revived: a character without one is left as it was.
    pub fn renew(&mut self, character: u64, now_ms: u64) {
        if let Some((_, (_, expires))) = self
            .issued
            .iter_mut()
            .find(|(_, (owner, _))| *owner == character)
        {
            *expires = now_ms.saturating_add(self.ttl_ms);
        }
    }

    /// Redeem the ticket and character id a 411 carries (decimal text, the client's `%llu`):
    /// `Some` holds the character the ticket was issued to, while it has not expired. `None`
    /// means this store does not hold the ticket at all (never minted here, already spent, or
    /// its session ended), so a listener scanning the live sessions moves on to the next store;
    /// the card listener logs that case as [`UNKNOWN_TICKET`]. The random, single-use ticket is
    /// the credential; the retail client sends no character id (empty), and a non-empty one must
    /// name the owner. A refusal changes nothing: only a matching, unexpired ticket is spent, so
    /// a wrong id leaves the ticket as it was (and an expired one stays until the next mint
    /// sweeps it). A refusal is the fixed word the card listener logs (T805):
    /// `no_ticket_field`, `ticket_not_decimal`, `expired` or `character_mismatch`.
    pub fn redeem(
        &mut self,
        ticket: &str,
        character: &str,
        now_ms: u64,
    ) -> Option<Result<u64, &'static str>> {
        if ticket.is_empty() {
            return Some(Err("no_ticket_field"));
        }
        let Some(ticket) = decimal(ticket) else {
            return Some(Err("ticket_not_decimal"));
        };
        let (owner, expires) = self.issued.get(&ticket).copied()?;
        if now_ms >= expires {
            return Some(Err("expired"));
        }
        if !character.is_empty() && decimal(character) != Some(owner) {
            return Some(Err("character_mismatch"));
        }
        self.issued.remove(&ticket);
        self.window = Some(CardWindow { character: owner, ticket });
        Some(Ok(owner))
    }

    /// The last successfully redeemed window for this launch, if any.
    pub fn window(&self) -> Option<CardWindow> {
        self.window
    }

    pub(crate) fn retire(&mut self) {
        self.issued.clear();
        self.window = None;
    }

    /// Tickets still held, expired ones included until the next [`Self::mint`] sweeps them.
    pub fn outstanding(&self) -> usize {
        self.issued.len()
    }
}

/// A non-zero ticket not already held, from at most [`TICKET_DRAWS`] draws. A source that keeps
/// returning zero or a held value is broken, not unlucky: refuse rather than loop.
fn draw_ticket(
    held: &BTreeMap<u64, (u64, u64)>,
    mut next: impl FnMut() -> io::Result<u64>,
) -> io::Result<u64> {
    for _ in 0..TICKET_DRAWS {
        let ticket = next()?;
        if ticket != 0 && !held.contains_key(&ticket) {
            return Ok(ticket);
        }
    }
    Err(invalid("no usable random card launch ticket"))
}

/// Eight bytes of the system's randomness.
pub fn random_ticket() -> io::Result<u64> {
    random_bytes().map(u64::from_le_bytes)
}

pub fn random_bytes<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| invalid("no OS randomness for the card game"))?;
    Ok(bytes)
}

/// A strict unsigned decimal: digits only, no sign, spaces or overflow.
fn decimal(text: &str) -> Option<u64> {
    if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The login stub: answer one client body. A 414 is sent to `host:port` (this service); a 411
/// is accepted when `character_for` maps the login (its launch ticket, and the character id it
/// names when present) to a character, whose [`account_id`] the 81 carries; a ping is echoed
/// once `logged_in`. Anything else is not handled yet (`None`). Replies are server frames.
pub fn reply(
    body: &[u8],
    host: &str,
    port: u16,
    logged_in: bool,
    character_for: impl FnOnce(&SessionLogin) -> Option<u64>,
) -> io::Result<Option<Vec<u8>>> {
    match class_id(body)? {
        GET_CONNECTION_SERVER => {
            let request = ConnectionServer::decode(body)?;
            let answer = ConnectionServer {
                host: host.to_owned(),
                port: i32::from(port),
                ok: true,
                error: 0,
                ..request
            };
            Ok(Some(server_frame(&answer.encode())))
        }
        SEND_SESSION_ID if !logged_in => {
            let login = SessionLogin::decode(body)?;
            let body = match character_for(&login) {
                // Code 0: on success, 76 would open username registration (`103c9750`).
                Some(character) => login_results(true, 0, account_id(character), &login.session_id),
                None => login_results(false, REFUSED, 0, ""),
            };
            Ok(Some(server_frame(&body)))
        }
        PING if logged_in => Ok(Some(server_frame(&ping_echo(body)?))),
        _ => Ok(None),
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client's 487 in the writer's order (`10010300`): `pairs` header pairs, the account id,
    /// then phase, type, result, counter, start time and the name.
    fn record_bytes(pairs: usize, fields: [i32; 6], name: &str) -> Vec<u8> {
        let mut body = Vec::new();
        for _ in 0..pairs {
            put_int(&mut body, RECORD_SINGLE_PLAYER_GAME);
            put_int(&mut body, 1);
        }
        for value in fields {
            put_int(&mut body, value);
        }
        put_string(&mut body, name);
        body
    }

    /// 486 v2 as its reader takes it (`1017e170`): four class headers, then five ints.
    #[test]
    fn a_challenge_is_laid_out_for_the_match_command_reader() {
        let body = initiate_challenge(4_099, 6);
        let mut reader = Reader::new(&body);
        for _ in 0..4 {
            assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (486, 2));
        }
        let values: Vec<i32> = (0..5).map(|_| reader.int().unwrap()).collect();
        assert_eq!(values, [4_099, 0, 6, 0, 0], "account, match, scenario, two stored ints");
        assert!(reader.finished());
    }

    #[test]
    fn a_face_request_is_read_at_either_header_depth_and_answered_with_the_picture() {
        for levels in [2, 3] {
            let mut body = Vec::new();
            for _ in 0..levels {
                put_int(&mut body, REQUEST_AVATAR_IMAGES);
                put_int(&mut body, 1);
            }
            for value in [4_099, 2, 4_099, -3] {
                put_int(&mut body, value);
            }
            assert_eq!(avatar_request(&body).unwrap(), [4_099, -3], "{levels} levels");
        }
        assert!(avatar_request(&[1, 2]).is_err());

        let reply = send_avatar_image(4_099, &[9, 8, 7]);
        let mut reader = Reader::new(&reply);
        for _ in 0..2 {
            assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (502, 1));
        }
        assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (4_099, 3));
        assert_eq!(reader.raw(3).unwrap(), [9, 8, 7]);
        assert!(reader.finished());
    }

    /// A saved deck as the DLL writes it, at a newer version with fields after the cards.
    fn saved_deck(name: &str, cards: &[i32]) -> Vec<u8> {
        let mut blob = Vec::new();
        for value in [0, 90_002, 10, 90_002, 10] {
            put_int(&mut blob, value);
        }
        for text in ["deck-7", "", name, ""] {
            put_string(&mut blob, text);
        }
        put_int(&mut blob, 0);
        put_int(&mut blob, cards.len() as i32);
        for card in cards {
            put_int(&mut blob, *card);
            put_int(&mut blob, 0);
        }
        for value in [1, 0, 0, 5, 9] {
            put_int(&mut blob, value);
        }
        let mut body = Vec::new();
        put_headers(&mut body, ADD_ONLINE_DECK, 1);
        put_int(&mut body, blob.len() as i32);
        body.extend(blob);
        put_int(&mut body, 0);
        body
    }

    #[test]
    fn a_saved_deck_is_read_and_goes_back_out_after_the_starter() {
        let deck = add_online_deck(&saved_deck("Ninjas", &[7; 40])).unwrap();
        assert_eq!((deck.id.as_str(), deck.name.as_str()), ("deck-7", "Ninjas"));
        assert_eq!(deck.cards, [7; 40]);
        let starter = [crate::card_game::StarterCard { archetype_id: 1, copies: 1 }];
        let body = online_decks(&starter, std::slice::from_ref(&deck));
        let mut reader = Reader::new(&body);
        reader.headers(POPULATE_ONLINE_DECKS).unwrap();
        assert_eq!(reader.int().unwrap(), 2, "the starter and the built deck");
        for (name, count) in [(STARTER_DECK, 1), ("Ninjas", 40)] {
            assert_eq!(reader.int().unwrap(), 0, "present");
            for _ in 0..2 {
                assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (90_002, 6));
            }
            for text in [name, "", name, ""] {
                assert_eq!(reader.string().unwrap(), text);
            }
            reader.int().unwrap();
            assert_eq!(reader.int().unwrap(), count);
            for _ in 0..count * 2 {
                reader.int().unwrap();
            }
            for _ in 0..6 {
                reader.int().unwrap();
            }
        }
        assert!(reader.finished());
    }

    /// The client keeps short decks, but a fight must not offer one.
    #[test]
    fn an_unfinished_deck_is_not_offered_for_a_fight() {
        let starter = [crate::card_game::StarterCard { archetype_id: 1, copies: 1 }];
        let draft = add_online_deck(&saved_deck("Draft", &[7; 16])).unwrap();
        assert_eq!(online_decks(&starter, &[draft]), online_decks(&starter, &[]));
    }

    /// A deck may not borrow the starter's name, and the largest list fits one frame.
    #[test]
    fn the_deck_list_stays_one_frame_and_keeps_one_starter() {
        use crate::card_game::{BuiltDeck, MAX_BUILT_DECKS, MAX_DECK_CARDS, StarterCard};
        let starter = [StarterCard { archetype_id: 1, copies: 45 }];
        let same = BuiltDeck { id: STARTER_DECK.into(), name: STARTER_DECK.into(), cards: vec![7; 40] };
        assert_eq!(online_decks(&starter, &[same]), online_decks(&starter, &[]));
        let largest: Vec<_> = (0..MAX_BUILT_DECKS)
            .map(|index| BuiltDeck {
                id: String::new(),
                name: format!("{index:064}"),
                cards: vec![i32::MAX; MAX_DECK_CARDS],
            })
            .collect();
        assert!(server_frame(&online_decks(&starter, &largest)).len() < MAX_FRAME);
    }

    #[test]
    fn a_damaged_deck_save_is_refused() {
        let good = saved_deck("Ninjas", &[7]);
        for cut in 0..good.len() {
            assert!(add_online_deck(&good[..cut]).is_err(), "cut at {cut}");
        }
        let mut extra = good.clone();
        extra.push(0);
        assert!(add_online_deck(&extra).is_err(), "extra data after the save");
        let mut other_series = good;
        // The last pair precedes five deck fields and the final command word.
        let series = other_series.len() - 7;
        other_series[series] = 1;
        assert!(add_online_deck(&other_series).is_err(), "not a synced copy");
        let mut body = Vec::new();
        put_headers(&mut body, ADD_ONLINE_DECK, 1);
        put_int(&mut body, -1);
        assert!(add_online_deck(&body).is_err(), "a negative length");
    }

    #[test]
    fn a_deck_delete_names_its_id() {
        let mut body = Vec::new();
        put_headers(&mut body, DELETE_ONLINE_DECK, 1);
        put_string(&mut body, "deck-7");
        assert_eq!(delete_online_deck(&body).unwrap(), "deck-7");
        body.push(0);
        assert!(delete_online_deck(&body).is_err());
        for key in ["", "deck-7\0other"] {
            let mut body = Vec::new();
            put_headers(&mut body, DELETE_ONLINE_DECK, 1);
            put_string(&mut body, key);
            assert!(delete_online_deck(&body).is_err());
        }
    }

    /// 363 as its reader takes it: one present `ZPDeck` v6 holding one row per copy.
    #[test]
    fn the_starter_deck_is_one_row_per_copy() {
        let cards = [crate::card_game::StarterCard { archetype_id: 100_009_946, copies: 3 }];
        let body = online_decks(&cards, &[]);
        let mut reader = Reader::new(&body);
        for _ in 0..3 {
            assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (363, 1));
        }
        assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (1, 0), "one deck, present");
        for _ in 0..2 {
            assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (90_002, 6));
        }
        let texts: Vec<String> = (0..4).map(|_| reader.string().unwrap()).collect();
        assert_eq!(texts[0], texts[2], "the dialog looks a deck up by its shown name");
        assert_eq!(reader.int().unwrap(), 0);
        assert_eq!(reader.int().unwrap(), 3);
        for _ in 0..3 {
            assert_eq!((reader.int().unwrap(), reader.int().unwrap()), (100_009_946, 0));
        }
        let tail: Vec<i32> = (0..6).map(|_| reader.int().unwrap()).collect();
        assert_eq!(tail, [1, 0, 0, 0, 0, 0], "starter flag, flags, two ints, an empty list");
        assert!(reader.finished());
    }

    /// L935: both header layouts the decoder accepts give the same record, and the name is dropped.
    #[test]
    fn a_single_player_record_decodes_with_two_or_three_header_pairs() {
        let fields = [4_099, SinglePlayerRecord::ENDED, 3, 1, 12, 1_793_000_000];
        let expected = SinglePlayerRecord {
            account: 4_099,
            phase: 2,
            game_type: 3,
            result: 1,
            started: 1_793_000_000,
            scenario: None,
        };
        for pairs in [2, 3] {
            let body = record_bytes(pairs, fields, "Skirmish");
            assert_eq!(class_id(&body).unwrap(), RECORD_SINGLE_PLAYER_GAME);
            assert_eq!(SinglePlayerRecord::decode(&body).unwrap(), expected);
        }
    }

    #[test]
    fn a_challenge_record_keeps_its_script_number_not_its_name() {
        let fields = [1, 2, 2, 1, 12, 1_793_000_000];
        for name in ["MMOScenario_8", "MMOScenario_8__initial_values"] {
            let record = SinglePlayerRecord::decode(&record_bytes(2, fields, name)).unwrap();
            assert_eq!(record.scenario, Some(8));
        }
        for name in ["MMOScenario_", "MMOScenario_0", "MMOScenario_+8", "MMOScenario_8x", "MMOScenario_2147483648"] {
            assert!(SinglePlayerRecord::decode(&record_bytes(2, fields, name)).is_err());
        }
    }

    #[test]
    fn a_malformed_single_player_record_is_refused() {
        let fields = [1, 1, 3, 0, 0, 1_793_000_000];
        let good = record_bytes(2, fields, "");
        assert!(SinglePlayerRecord::decode(&good).is_ok());
        // Truncated at every length, trailing bytes, one header pair, four pairs, the wrong class.
        for length in 0..good.len() {
            assert!(
                SinglePlayerRecord::decode(&good[..length]).is_err(),
                "{length}"
            );
        }
        assert!(SinglePlayerRecord::decode(&[good.clone(), vec![0]].concat()).is_err());
        assert!(SinglePlayerRecord::decode(&record_bytes(1, fields, "")).is_err());
        assert!(SinglePlayerRecord::decode(&record_bytes(4, fields, "")).is_err());
        let mut wrong = good;
        wrong[0] = 0x10 | (SEND_SESSION_ID as u8 & 0xF);
        assert!(SinglePlayerRecord::decode(&wrong).is_err());
        // A name longer than the cap is refused whole.
        let long = "x".repeat(RECORD_MAX_NAME + 1);
        assert!(SinglePlayerRecord::decode(&record_bytes(2, fields, &long)).is_err());
        let longest = "x".repeat(RECORD_MAX_NAME);
        assert!(SinglePlayerRecord::decode(&record_bytes(2, fields, &longest)).is_ok());
    }

    #[test]
    fn a_broken_random_source_is_refused_after_four_draws() {
        let held = BTreeMap::from([(7, (1, u64::MAX))]);
        let mut draws = 0;
        let error = draw_ticket(&held, || {
            draws += 1;
            Ok(if draws == 1 { 7 } else { 0 })
        })
        .unwrap_err();
        assert_eq!(draws, TICKET_DRAWS, "no unbounded retry");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);

        // Zero and a held ticket are skipped; the next fresh value is used.
        let mut draws = 0;
        let ticket = draw_ticket(&held, || {
            draws += 1;
            Ok(if draws < 3 { 0 } else { 9 })
        })
        .unwrap();
        assert_eq!((ticket, draws), (9, 3));

        // A random-source error is the caller's, not a retry.
        assert!(draw_ticket(&held, || Err(io::Error::other("unavailable"))).is_err());
    }

    #[test]
    fn a_failed_draw_keeps_the_previous_ticket_redeemable() {
        let mut tickets = LaunchTickets::new(60_000);
        let old = tickets.mint_with(7, 0, || Ok(11)).unwrap();
        // The OS source fails: the old ticket must still be there, so the card login still works.
        assert!(
            tickets
                .mint_with(7, 1, || Err(io::Error::other("unavailable")))
                .is_err()
        );
        assert_eq!(tickets.outstanding(), 1, "a failed mint changes nothing");
        // A source that only repeats the held ticket is refused the same way.
        assert!(tickets.mint_with(7, 2, || Ok(old)).is_err());
        assert_eq!(tickets.outstanding(), 1);
        assert_eq!(tickets.redeem(&old.to_string(), "", 3), Some(Ok(7)));
    }
}
