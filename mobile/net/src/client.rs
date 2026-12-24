//! One player's connection: the key-pair login (AUTH2), the character list and the world session.
//! The protocol is `osfr-bot`'s, the client the server's own tests play with.
use crate::{
    packets::{Event, Reader, decode},
    solo::Door,
};
use ed25519_dalek::SigningKey;
use osfr_tools::{
    chat,
    embedded::bot::{self, Bot, BotConfig, NativeLogin},
    identity::NativeCreation,
    npc_interaction::NpcInteractRequest,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, channel, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The client build the server expects (`osfr-bot`'s default).
const VERSION: &str = "1.910.1.530630";
/// (R) Time between two position reports; the server takes 200 messages a second.
const WALK_EVERY: Duration = Duration::from_millis(100);
/// (R) Unread events before the client gives up on an app that stopped reading them.
const MAX_EVENTS: usize = 32_768;
/// (R) And their bytes: a realm may send large messages, and a phone has little memory.
const MAX_EVENT_BYTES: usize = 64 << 20;
const TICK: Duration = Duration::from_millis(10);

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

/// The account's playable characters.
pub fn characters(realm: &Realm) -> Result<Vec<CharacterRow>, String> {
    let rows = realm.open()?.characters()?;
    let row = |row: &bot::ListedCharacter| {
        let mut look = Reader(&row.look);
        look.text()?;
        look.u64()?;
        Some(CharacterRow { guid: row.guid, name: look.text()?, model: look.i32()? })
    };
    Ok(rows.iter().filter(|listed| listed.status == 1).filter_map(row).collect())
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
    ended: Arc<Mutex<Option<String>>>,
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
            return Err(format!("world server: {error}"));
        }
        let (commands, inbox) = channel();
        let (outbox, events) = sync_channel(MAX_EVENTS);
        let ended = Arc::new(Mutex::new(None));
        let reason = ended.clone();
        let unread = Arc::<AtomicUsize>::default();
        let waiting = unread.clone();
        let thread = std::thread::Builder::new()
            .name("realm-client".into())
            .spawn(move || {
                let end = play(&mut bot, guid, &inbox, &outbox, &waiting).err();
                bot.disconnect();
                *reason.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(end.unwrap_or("left the world".into()));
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
            Err(true) => {
                let reason = self.ended.lock().unwrap_or_else(PoisonError::into_inner).take();
                reason.map(Event::Disconnected)
            }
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

    /// Click on an actor. What follows (a dialogue, a shop, a menu) arrives as `Event::Packet`.
    pub fn interact(&self, guid: u64) {
        self.send(&NpcInteractRequest { target: guid, trailing_flag: false }.encode());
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

fn play(
    bot: &mut Bot,
    guid: u64,
    commands: &Receiver<Command>,
    events: &SyncSender<Event>,
    unread: &AtomicUsize,
) -> Result<(), String> {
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
                    return walk(bot, guid, &mut place);
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if place.is_some() && sent.is_none_or(|at| at.elapsed() >= WALK_EVERY) {
            walk(bot, guid, &mut place)?;
            sent = Some(Instant::now());
        }
        bot.pump(TICK)?;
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
}
