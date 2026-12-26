//! One player's connection: the key-pair login (AUTH2), the character list and the world session.
//! The protocol is `osfr-bot`'s, the client the server's own tests play with.
use crate::{
    creator::Verdict,
    packets::{Actor, Event, decode, listed},
    solo::Door,
};
use ed25519_dalek::SigningKey;
use osfr_tools::{
    chat,
    embedded::bot::{self, Bot, BotConfig, NativeLogin},
    identity::NativeCreation,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, channel, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

/// The client build the server expects (`osfr-bot`'s default).
const VERSION: &str = "1.910.1.530630";
/// (R) Time between two position reports; the server takes 200 messages a second.
const WALK_EVERY: Duration = Duration::from_millis(100);
/// (R) Unread events before the client gives up on an app that stopped reading them.
const MAX_EVENTS: usize = 32_768;
/// (R) And their bytes: a realm may send large messages, and a phone has little memory.
const MAX_EVENT_BYTES: usize = 64 << 20;
/// The solo server ends the session of a character that it cannot load without a word to the client, and says why only
/// in its log.
pub const NOT_LET_IN: &str = "It was started, but your character did not get in. Either the save or a game file is damaged, or they do not fit together.";
/// The same without a refusal: the server is slow, or put the character nowhere. That says nothing about the save.
pub const NOT_IN_YET: &str = "It was started, but your character did not get in: it took too long. This device may be busy.";
const TICK: Duration = Duration::from_millis(10);
/// The server ends a session it has not heard from for this long (`idle_timeout`), without a word.
const SILENCE: Duration = Duration::from_secs(60);
/// (R) A server in doubt is asked this often, and has this many chances to answer.
const ASK_EVERY: Duration = Duration::from_millis(500);
const ASKS: u32 = 4;

/// Where to play and as whom. `Solo::realm` makes one for the solo server.
#[derive(Clone)]
pub struct Realm {
    /// The address players are given; UDP. The solo server has no login port: its realm logs in
    /// inside the app, and both addresses are its world's.
    pub login: SocketAddr,
    /// The key broker, TCP; `BROKER_PORT` of the same host unless the realm says otherwise.
    pub broker: SocketAddr,
    /// The realm's identity, from its listing or [`server_identity`]. Another server that answers
    /// on this address is refused.
    pub server_id: [u8; 32],
    /// The account name on that realm, 3 to 32 characters.
    pub handle: String,
    /// The secret half (Ed25519 seed) of the player's key for this realm. Keep it in the
    /// system's key store; it is never sent.
    pub key: [u8; 32],
    /// The protocol key from the player's own client: `login_key`.
    pub login_key: [u8; 16],
}

impl Realm {
    pub const BROKER_PORT: u16 = 20043;

    /// A new `key`.
    pub fn new_key() -> Result<[u8; 32], String> {
        let mut key = [0; 32];
        getrandom::getrandom(&mut key).map_err(|_| "no secure random numbers")?;
        Ok(key)
    }

    /// What the realm's owner enrolls: the public half of `key`.
    pub fn public_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.key).verifying_key().to_bytes()
    }

    fn open(&self) -> Result<NativeLogin, String> {
        if let Some(login) = Door::enter(self) {
            return login;
        }
        let login = reachable(self.login)?;
        let broker = reachable(self.broker)?;
        let challenge = bot::auth_challenge(broker, &self.handle)?;
        if challenge.server_id != self.server_id {
            return Err("server identity mismatch".into());
        }
        let signing = SigningKey::from_bytes(&self.key);
        let token = bot::auth_prove(broker, &challenge, &self.handle, &signing)?;
        NativeLogin::open(login, &self.login_key, token, connection_id()?, true)
            .map_err(|error| format!("login server: {error}"))
    }
}

/// The launcher's rule for a realm address (`broker_ip_allowed`): one host, public or not. An IPv4
/// address written as IPv6 (`::ffff:127.0.0.1`) counts, and is used, as the IPv4 one.
fn reachable(address: SocketAddr) -> Result<SocketAddr, String> {
    let ip = address.ip().to_canonical();
    let refused = ip.is_unspecified()
        || ip.is_multicast()
        || matches!(ip, IpAddr::V4(v4) if v4.is_broadcast() || v4.is_link_local());
    if refused { Err(format!("{ip} is not the address of a realm")) } else { Ok(SocketAddr::new(ip, address.port())) }
}

fn connection_id() -> Result<u32, String> {
    let mut bytes = [0; 4];
    getrandom::getrandom(&mut bytes).map_err(|_| "no secure random numbers")?;
    Ok(u32::from_le_bytes(bytes))
}

/// The identity a realm answers with. Ask once, when the player adds the realm, and keep it (trust
/// on first use) unless a listing gave a pinned one.
pub fn server_identity(broker: SocketAddr) -> Result<[u8; 32], String> {
    let broker = reachable(broker)?;
    // The launcher's handle for this question: any name gets the same answer.
    Ok(bot::auth_challenge(broker, "join-check")?.server_id)
}

#[derive(Clone, Debug, PartialEq)]
pub struct CharacterRow {
    pub guid: u64,
    pub name: String,
    pub model: i32,
    /// How it looked when it was made: the login service knows nothing newer.
    pub look: Actor,
}

/// Who enters the world.
#[derive(Clone, Debug)]
pub enum Character {
    /// The account's first one.
    First,
    Guid(u64),
    /// The first one, created if the account has none.
    FirstOrNew(NativeCreation),
    New(NativeCreation),
}

/// The account's playable characters. One that cannot be read is an error: left out, it would seem
/// to be gone.
pub fn characters(realm: &Realm) -> Result<Vec<CharacterRow>, String> {
    let rows = realm.open()?.characters()?;
    let row = |row: &bot::ListedCharacter| {
        let look = listed(&row.look).ok_or_else(|| format!("character {} cannot be read", row.guid))?;
        Ok(CharacterRow { guid: row.guid, name: look.name.clone(), model: look.model, look })
    };
    rows.iter().filter(|listed| listed.status == 1).map(row).collect()
}

/// Whether a new character may have this name.
pub fn check_name(realm: &Realm, first: &str, last: &str) -> Result<Verdict, String> {
    Ok(Verdict::of_name(realm.open()?.check_name(first, last)?))
}

/// Before the error of [`create`] when the server was asked for a character and nobody knows whether it made one.
pub const NO_ANSWER: &str = "no answer to the new character: ";

/// Make a character. Its guid, or why the server refuses; an error when it did not answer and no such character
/// was found.
pub fn create(realm: &Realm, new: &NativeCreation) -> Result<Result<u64, Verdict>, String> {
    // Not in the `match`: that would hold the connection, and the solo server lets in one at a time.
    let answer = realm.open()?.try_create(new);
    let (code, guid) = match answer {
        Ok(answer) => answer,
        Err(error) => {
            // It may be there all the same: the disk was full, or the connection broke, only after that.
            let name = format!("{} {}", new.first_name, new.last_name);
            let rows = characters(realm).unwrap_or_default();
            let made = rows.iter().find(|row| row.name == name).ok_or_else(|| format!("{NO_ANSWER}{error}"))?;
            log::warn!("{} was made, but the answer was: {error}", made.guid);
            return Ok(Ok(made.guid));
        }
    };
    Ok(match Verdict::of_creation(code) {
        Verdict::Good if guid != 0 => Ok(guid),
        Verdict::Good => Err(Verdict::Trouble),
        // One code for every name that may not be. The check says what is wrong with this one.
        Verdict::Rude => Err(match check_name(realm, &new.first_name, &new.last_name) {
            Ok(Verdict::Good) | Err(_) => Verdict::Rude,
            Ok(why) => why,
        }),
        refused => Err(refused),
    })
}

/// Delete a character for ever. False when the account has no such character.
pub fn delete(realm: &Realm, guid: u64) -> Result<bool, String> {
    realm.open()?.delete(guid)
}

enum Command {
    Walk([f32; 3], f32),
    Send(Vec<u8>),
    Leave,
}

/// A player in the world, on a thread of its own. Dropping it leaves the world.
pub struct Client {
    guid: u64,
    commands: Sender<Command>,
    events: Receiver<Event>,
    /// Bytes of the events nobody read yet.
    unread: Arc<AtomicUsize>,
    ended: Arc<Mutex<Option<Event>>>,
    thread: Option<JoinHandle<()>>,
}

impl Client {
    /// Log in and enter the world. Blocks for some seconds: call it off the interface's thread.
    pub fn connect(realm: &Realm, who: Character) -> Result<Self, String> {
        let mut login = realm.open()?;
        let rows = login.characters()?;
        let find = |wanted: Option<u64>| {
            rows.iter()
                .find(|row| row.status == 1 && wanted.is_none_or(|guid| guid == row.guid))
                .map(|row| (row.guid, row.server))
        };
        let (guid, server) = match (who, find(None)) {
            (Character::First | Character::FirstOrNew(_), Some(first)) => first,
            (Character::First, None) => return Err("this account has no character".into()),
            (Character::Guid(guid), _) => {
                find(Some(guid)).ok_or("this account has no such character")?
            }
            (Character::FirstOrNew(new) | Character::New(new), _) => (login.create(&new)?, 1),
        };
        let handoff = login.select(guid, server)?;
        drop(login);
        // A realm cannot send its players to their own device, nor a solo server away from it.
        let gateway = reachable(handoff.gateway)?;
        if gateway.ip().is_loopback() != realm.login.ip().to_canonical().is_loopback() {
            return Err(format!("the realm sends its players to {}", gateway.ip()));
        }
        let mut bot = Bot::connect_silent(BotConfig {
            gateway,
            name: "client".into(),
            connection_id: connection_id()?,
            guid,
            ticket: handoff.ticket,
            version: VERSION.into(),
            expect_timeout_ms: 30_000,
            quiet: true,
        })
        .map_err(|error| format!("world server: {error}"))?;
        bot.tap = Some(Vec::new());
        if let Err(error) = bot.login() {
            bot.disconnect();
            return Err(match Door::world(realm) {
                Some(world) if world.refused(guid) => NOT_LET_IN.into(),
                Some(_) if error.contains("timed out") => NOT_IN_YET.into(),
                _ => format!("world server: {error}"),
            });
        }
        let (commands, inbox) = channel();
        let (outbox, events) = sync_channel(MAX_EVENTS);
        let ended = Arc::new(Mutex::new(None));
        let reason = ended.clone();
        let unread = Arc::<AtomicUsize>::default();
        let waiting = unread.clone();
        let world = Door::world(realm);
        let mut there = false;
        // The solo server is asked itself: it can end a session without a word.
        let mut gone = move || {
            let was = there;
            there = world.as_ref().is_some_and(|world| world.plays(guid));
            was && !there
        };
        let thread = std::thread::Builder::new()
            .name("realm-client".into())
            .spawn(move || {
                let end = play(&mut bot, guid, &inbox, &outbox, &waiting, SILENCE, &mut gone)
                    .unwrap_or_else(Event::Disconnected);
                if end == Event::Expired {
                    bot.hang_up(); // Nobody is there to take what is still unsent.
                } else {
                    bot.disconnect();
                }
                *reason.lock().unwrap_or_else(PoisonError::into_inner) = Some(end);
                drop(outbox); // Only now: a closed channel means the reason is there.
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { guid, commands, events, unread, ended, thread: Some(thread) })
    }

    /// The player's own guid.
    pub fn guid(&self) -> u64 {
        self.guid
    }

    /// The next event, waiting up to `wait` (zero: do not wait). Read every frame: an app that
    /// lets tens of thousands pile up is disconnected.
    pub fn next_event(&self, wait: Duration) -> Option<Event> {
        let next = if wait.is_zero() {
            self.events.try_recv().map_err(|error| error == TryRecvError::Disconnected)
        } else {
            self.events.recv_timeout(wait).map_err(|error| error == RecvTimeoutError::Disconnected)
        };
        match next {
            Ok(event) => {
                self.unread.fetch_sub(event.bytes(), Ordering::Relaxed);
                Some(event)
            }
            Err(false) => None,
            Err(true) => self.ended.lock().unwrap_or_else(PoisonError::into_inner).take(),
        }
    }

    pub fn connected(&self) -> bool {
        self.thread.as_ref().is_some_and(|thread| !thread.is_finished())
    }

    /// Report where the player stands and faces (radians, 0 along +z). Call it every frame; the
    /// newest goes out ten times a second. The client owns movement, as the original one does, so
    /// walking speed, walls and ground are the caller's to respect.
    pub fn walk(&self, position: [f32; 3], heading: f32) {
        if position.iter().all(|value| value.is_finite()) && heading.is_finite() {
            let _ = self.commands.send(Command::Walk(position, heading));
        }
    }

    pub fn chat(&self, text: &str) {
        self.send(&chat::local_request(text));
    }

    /// Click on an actor. What follows is an `Event::Packet` that `wire::talk` reads.
    pub fn interact(&self, guid: u64) {
        self.send(&crate::wire::talk::interact(guid));
    }

    /// Any other request, without its tunnel header.
    pub fn send(&self, message: &[u8]) {
        let _ = self.commands.send(Command::Send(message.to_vec()));
    }

    /// Leave the world; the server saves the player as on any logout. Takes up to a second.
    pub fn leave(self) {}
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Leave);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A moment by both clocks: a sleeping phone stops the one, its owner may set the other.
struct Moment(Instant, SystemTime);

impl Moment {
    fn now() -> Self {
        Self(Instant::now(), SystemTime::now())
    }

    fn ago(&self) -> Duration {
        self.0.elapsed().max(self.1.elapsed().unwrap_or_default())
    }
}

/// Whether the server still has the session.
struct Pulse {
    silence: Duration,
    /// The last sign that it does.
    alive: Moment,
    checked: Moment,
    heard: u64,
    asked: Option<Asked>,
}

struct Asked {
    /// The answers there were before.
    answers: u64,
    times: u32,
    last: Moment,
}

impl Pulse {
    fn new(silence: Duration) -> Self {
        Self { silence, alive: Moment::now(), checked: Moment::now(), heard: 0, asked: None }
    }

    /// True once the server has had no sign of this client for `silence` and does not answer. Call
    /// it often, after reading everything that came. After a pause (a suspended app) only an answer
    /// counts: other messages may be from before the server ended the session.
    fn over(&mut self, bot: &mut Bot) -> Result<bool, String> {
        let paused = std::mem::replace(&mut self.checked, Moment::now()).ago() >= self.silence / 6;
        let heard = std::mem::replace(&mut self.heard, bot.heard) != bot.heard;
        let answered = self.asked.as_ref().is_some_and(|asked| asked.answers != bot.answers);
        if !paused && (answered || heard && self.asked.is_none()) {
            (self.alive, self.asked) = (Moment::now(), None);
        } else if paused || self.asked.is_none() && self.alive.ago() >= self.silence / 3 {
            self.asked = Some(Asked { answers: bot.answers, times: 0, last: Moment::now() });
        }
        let Some(asked) = &mut self.asked else { return Ok(false) };
        if asked.times > 0 && asked.last.ago() < ASK_EVERY {
            return Ok(false);
        }
        if asked.times >= ASKS && self.alive.ago() >= self.silence {
            return Ok(true);
        }
        bot.keep_alive()?;
        (asked.times, asked.last) = (asked.times + 1, Moment::now());
        Ok(false)
    }
}

/// Until the player leaves or the connection ends; the last event says how.
fn play(
    bot: &mut Bot,
    guid: u64,
    commands: &Receiver<Command>,
    events: &SyncSender<Event>,
    unread: &AtomicUsize,
    silence: Duration,
    gone: &mut dyn FnMut() -> bool,
) -> Result<Event, String> {
    let mut pulse = Pulse::new(silence);
    let (mut place, mut sent) = (None, None::<Instant>);
    let (mut own, mut decoded) = (None, Vec::new());
    loop {
        for message in bot.take_messages() {
            decode(message, &mut own, &mut decoded);
        }
        for event in decoded.drain(..) {
            let bytes = event.bytes();
            if unread.fetch_add(bytes, Ordering::Relaxed) + bytes > MAX_EVENT_BYTES {
                return Err("the app stopped reading events".into());
            }
            events.try_send(event).map_err(|_| "the app stopped reading events")?;
        }
        loop {
            match commands.try_recv() {
                Ok(Command::Walk(position, heading)) => place = Some((position, heading)),
                Ok(Command::Send(message)) => {
                    // What the player does happens where they stand now.
                    walk(bot, guid, &mut place)?;
                    bot.send_message(&bot::wrap(&message), "request")?;
                }
                Ok(Command::Leave) | Err(TryRecvError::Disconnected) => {
                    walk(bot, guid, &mut place)?;
                    return Ok(Event::Disconnected("left the world".into()));
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if place.is_some() && sent.is_none_or(|at| at.elapsed() >= WALK_EVERY) {
            walk(bot, guid, &mut place)?;
            sent = Some(Instant::now());
        }
        bot.pump(TICK)?;
        if pulse.over(bot)? || gone() {
            return Ok(Event::Expired);
        }
    }
}

fn walk(bot: &mut Bot, guid: u64, place: &mut Option<([f32; 3], f32)>) -> Result<(), String> {
    let Some((position, heading)) = place.take() else {
        return Ok(());
    };
    let facing = [heading.sin(), 0.0, heading.cos()];
    bot.send_message(&bot::wrap(&bot::move_request(guid, position, facing)), "walk")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ipv4_address_written_as_ipv6_is_the_same_host() {
        let ask = |address: &str| reachable(address.parse().unwrap()).map(|to| to.to_string());
        assert_eq!(ask("[::ffff:127.0.0.1]:9").unwrap(), "127.0.0.1:9");
        assert_eq!(ask("[2001:db8::1]:9").unwrap(), "[2001:db8::1]:9");
        assert!(ask("[::ffff:0.0.0.0]:9").is_err() && ask("[::ffff:169.254.1.1]:9").is_err());
    }

    /// A gateway that answers, then ends the session without a word, as the real one does.
    #[test]
    fn a_session_the_server_dropped_for_silence_is_reported() {
        let silence = Duration::from_millis(1200);
        let gateway = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        gateway.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let address = gateway.local_addr().unwrap();
        let began = Instant::now();
        let lives = silence * 3;
        let server = std::thread::spawn(move || {
            let (mut buffer, mut asked) = ([0; 512], 0);
            while asked < ASKS {
                let Ok((length, peer)) = gateway.recv_from(&mut buffer) else { continue };
                match (&buffer[..length], began.elapsed() < lives) {
                    ([0, 1, _, _, _, _, id @ ..], _) => {
                        let accept = [&[0, 2], &id[..4], &[0; 7], &512u32.to_be_bytes()].concat();
                        gateway.send_to(&accept, peer).unwrap();
                    }
                    ([0, 6], true) => drop(gateway.send_to(&[0, 6], peer).unwrap()),
                    ([0, 6], false) => {
                        // A last message that says nothing about the session.
                        asked += 1;
                        gateway.send_to(&[0, 21, 0, 0], peer).unwrap();
                    }
                    _ => {}
                }
            }
        });
        let mut bot = Bot::connect_silent(BotConfig {
            gateway: address,
            name: "client".into(),
            connection_id: 7,
            guid: 1,
            ticket: String::new(),
            version: VERSION.into(),
            expect_timeout_ms: 1000,
            quiet: true,
        })
        .unwrap();
        let (_commands, inbox) = channel();
        let (outbox, _events) = sync_channel(8);
        let end = play(&mut bot, 1, &inbox, &outbox, &AtomicUsize::new(0), silence, &mut || false);
        assert_eq!(end, Ok(Event::Expired));
        assert!(began.elapsed() >= lives, "a quiet server that answers is not reported");
        server.join().unwrap();
    }
}
