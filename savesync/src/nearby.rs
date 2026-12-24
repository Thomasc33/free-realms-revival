//! Device to device on the home network. The PC shows a QR code ([`Offer`]); the phone reads it
//! ([`join`]) and then asks and decides; the PC answers.
//!
//! The protocol is Noise `NKpsk0` (25519, ChaCha20-Poly1305, SHA-256) from the `snow` crate. The
//! code carries the PC's public key, made for this one offer, and a 256-bit secret: the phone
//! knows it talks to that PC, the PC knows it talks to someone who saw the code, and nobody on
//! the network can read or change anything. The code dies with its first use, or when it expires.
//! A session ends when the PC says so or its time is up, and brings the PC at most one world, which
//! its player accepts first.
use crate::{
    Access, Error, Header, Id, Replace, Result, Sheet, Snapshot, Times, Transport, World, hex, random, shown,
    snapshot::{MAX_BYTES, MAX_HEADER}, unhex,
};
use snow::{Builder, HandshakeState, TransportState};
use std::{
    fmt,
    io::{self, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const NOISE: &str = "Noise_NKpsk0_25519_ChaChaPoly_SHA256";
/// Both sides mix this in, so another program's use of the same keys could not be confused with ours.
const PROLOGUE: &[u8] = b"free-realms-world-transfer-1";
/// Capital letters, digits and `/.:-` only: QR codes store these most tightly.
const CODE: &str = "FRW1";
const HANDSHAKE: Duration = Duration::from_secs(3);
const CONNECT: Duration = Duration::from_secs(3);
/// Once a message begins, all of it must come within this.
const MESSAGE: Duration = Duration::from_secs(60);
/// The player may be reading the choice screen.
const THINKING: Duration = Duration::from_secs(5 * 60);
/// (R) The whole session on the PC's side, both players' thinking included.
const SESSION: Duration = Duration::from_secs(15 * 60);
/// (R) How long the phone tries to get through.
const KNOCKING: Duration = Duration::from_secs(20);
/// (R) The longest sleep of a waiting read or write, which then looks at the time and the window.
const NAP: Duration = Duration::from_millis(20);
const GREETED: usize = 32;
/// Noise allows 65535 bytes in a frame, 16 of them its seal.
const CHUNK: usize = 65_000;
const MAX_MESSAGE: usize = 2 * MAX_BYTES;

const HELLO: u8 = 1;
const HEADS: u8 = 2;
const FETCH: u8 = 3;
const STORE: u8 = 4;
const BYE: u8 = 5;
const FAILED: u8 = 6;

/// Home networks, VPNs such as Tailscale, and this machine: a code never leads out to the internet.
pub fn is_nearby(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private() || ip.is_loopback() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}

/// The PC's side: one code, for one phone, for a short time.
pub struct Offer {
    listeners: Vec<TcpListener>,
    key: Zeroizing<Vec<u8>>,
    secret: Zeroizing<[u8; 32]>,
    code: Zeroizing<String>,
    expires: Instant,
}

impl fmt::Debug for Offer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Offer")
    }
}

/// What the PC's screen can say while it waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Someone without the right code tried.
    Refused,
    Connected { device: String },
    Sent,
    Received,
}

/// A world the phone wants to put in place of the PC's. All but the name and `times` is worked out
/// here, from the files that would be used.
#[derive(Debug)]
pub struct Incoming<'a> {
    /// The phone's own word for itself.
    pub device: &'a str,
    /// The player's characters in that world.
    pub characters: Vec<Sheet>,
    /// Their characters in the world that is here now, if there is one. None of them if it cannot be read.
    pub present: Option<Vec<Sheet>>,
    /// Why the world that is here now cannot be read. Show it before the player gives that world up:
    /// one start of the game may repair it.
    pub unreadable: Option<String>,
    /// Characters who have a save here but none in the phone's world: they would start anew. Empty when all
    /// is well. Name them: the save may be lost there, or they never entered the world on the phone.
    pub without: Vec<String>,
    /// When the phone's world was played and saved. Only the phone says so and no file can confirm it:
    /// show it as the phone's word, never as the reason to choose.
    pub times: Times,
    /// The same for the world that is here now, from this device.
    pub present_times: Times,
    /// Everyone who could do more or less in that world, the player included. Show it: whoever saw
    /// the code may have added themselves.
    pub access: Vec<Access>,
    /// The files are the ones that are here; only the history differs, as after a choice made on
    /// the phone.
    pub only_history: bool,
}

impl Offer {
    /// Listen on this device's own `addresses` (`launcher/src/local.rs` `host_addresses`).
    pub fn open(addresses: &[IpAddr], life: Duration) -> Result<Self> {
        let mut listeners = Vec::new();
        for ip in addresses.iter().filter(|ip| is_nearby(**ip)).take(4) {
            if let Ok(listener) = TcpListener::bind((*ip, 0)) {
                listener.set_nonblocking(true)?;
                listeners.push(listener);
            }
        }
        if listeners.is_empty() {
            return Err(Error::Io(io::Error::new(io::ErrorKind::AddrNotAvailable, "this device is not on a home network")));
        }
        let keys = Builder::new(suite()?).generate_keypair().map_err(|_| Error::NoRandomness)?;
        let secret = Zeroizing::new(random()?);
        let places = listeners.iter().map(|at| Ok(at.local_addr()?.to_string())).collect::<Result<Vec<_>>>()?;
        let code = format!("{CODE}/{}/{}/{}", places.join("-"), hex(&keys.public), hex(secret.as_ref())).to_uppercase();
        Ok(Self {
            listeners,
            key: Zeroizing::new(keys.private),
            secret,
            code: Zeroizing::new(code),
            expires: Instant::now() + life,
        })
    }

    /// The text of the QR code. It is a secret: show it, never log or save it.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Wait for the phone and serve it until it is done. `stop` ends the wait or the session early.
    /// `accept` asks the player whether this PC takes the phone's world; it may block, and should
    /// answer `false` once `stop` is set.
    pub fn serve(
        self,
        world: &World,
        stop: &AtomicBool,
        on: &mut dyn FnMut(Event),
        accept: &mut dyn FnMut(&Incoming) -> bool,
    ) -> Result<()> {
        let mut wire = self.wait(stop, on)?;
        wire.ends = Some(Instant::now() + SESSION);
        let mut stored = false;
        // The first message proves the phone holds the secret now and is not an echo of an old
        // connection. From here the code is used up: the listeners are gone.
        on(Event::Connected { device: wire.device.clone() });
        wire.send(HELLO, world.device().name.as_bytes())?;
        loop {
            let (what, body) = wire.receive(THINKING)?;
            if what == BYE {
                return Ok(());
            }
            let answer = match what {
                STORE if stored => Err(Error::OneWorld),
                STORE => take(world, &wire, &body, accept).map(|()| {
                    stored = true;
                    // Before the answer: the world is here even if the phone has gone.
                    on(Event::Received);
                    Vec::new()
                }),
                _ => answer(world, what, &body),
            };
            match answer {
                Ok(reply) => {
                    wire.send(what, &reply)?;
                    if what == FETCH {
                        on(Event::Sent);
                    }
                }
                Err(error) => {
                    wire.send(FAILED, world.for_others(&error).as_bytes())?;
                    if matches!(error, Error::Declined) {
                        return Err(error);
                    }
                }
            }
        }
    }

    fn wait<'a>(self, stop: &'a AtomicBool, on: &mut dyn FnMut(Event)) -> Result<Wire<'a>> {
        // Greeted side by side, so that a connection that says nothing does not hold up the phone.
        thread::scope(|threads| {
            let (tell, answers) = mpsc::channel();
            let mut greeting = Vec::new();
            let done = loop {
                if stop.load(Ordering::Relaxed) {
                    break Err(Error::Stopped);
                }
                if Instant::now() >= self.expires {
                    break Err(Error::OfferClosed);
                }
                // A failed one's socket closes with its handle.
                greeting.retain(|(thread, ..): &(thread::ScopedJoinHandle<()>, _, _)| !thread.is_finished());
                let mut quiet = true;
                for listener in &self.listeners {
                    // One connection that broke off early must not end the offer.
                    let Ok((stream, from)) = listener.accept() else { continue };
                    quiet = false;
                    let Ok(handle) = stream.try_clone() else { continue };
                    let (tell, offer) = (tell.clone(), &self);
                    let greet = move || drop(tell.send(offer.greet(stream, stop)));
                    let Ok(thread) = thread::Builder::new().spawn_scoped(threads, greet) else { continue };
                    if greeting.len() >= GREETED {
                        hang_up(&greeting.remove(0).1);
                    }
                    greeting.push((thread, handle, from));
                }
                match answers.try_recv() {
                    Ok(Ok(wire)) => break Ok(wire),
                    Ok(Err(_)) => on(Event::Refused),
                    Err(_) if quiet => thread::sleep(Duration::from_millis(20)),
                    Err(_) => {}
                }
            };
            let phone = done.as_ref().ok().and_then(|wire: &Wire| wire.stream.peer_addr().ok());
            greeting.iter().filter(|(.., from)| Some(*from) != phone).for_each(|(_, other, _)| hang_up(other));
            done
        })
    }

    fn greet<'a>(&self, stream: TcpStream, stop: &'a AtomicBool) -> Result<Wire<'a>> {
        let noise = Builder::new(suite()?)
            .prologue(PROLOGUE)
            .and_then(|b| b.local_private_key(&self.key))
            .and_then(|b| b.psk(0, &self.secret))
            .and_then(Builder::build_responder)
            .map_err(noise_failed)?;
        let mut wire = Wire::shake(stream, noise, false, stop)?;
        let (what, name) = wire.receive(HANDSHAKE)?;
        if what != HELLO {
            return Err(Error::OfferClosed);
        }
        wire.device = named(&name);
        Ok(wire)
    }
}

fn hang_up(stream: &TcpStream) {
    let _ = stream.shutdown(Shutdown::Both);
}

fn take(world: &World, wire: &Wire, body: &[u8], accept: &mut dyn FnMut(&Incoming) -> bool) -> Result<()> {
    let theirs = Snapshot::decode(body)?;
    let mut broken = false;
    if let Some(change) = world.incoming(&theirs)? {
        let (characters, present, access) = (change.characters, change.present, change.access);
        broken = change.unreadable.is_some();
        let (unreadable, only_history) = (change.unreadable, change.only_history);
        let (times, present_times) = (change.times, change.present_times);
        if !accept(&Incoming { device: &wire.device, characters, present, unreadable, without: change.without, times, present_times, access, only_history }) {
            return Err(Error::Declined);
        }
    }
    wire.left(Instant::now() + MESSAGE)?;
    if broken {
        return world.import_over_unreadable(&theirs).map(drop);
    }
    // Never `Chosen`: a choice made on the phone arrives as a revision that names this PC's among
    // its ancestors, or not at all.
    world.import(&theirs, Replace::IfNewer).map(drop)
}

fn answer(world: &World, what: u8, body: &[u8]) -> Result<Vec<u8>> {
    match what {
        HEADS => {
            let heads: Vec<Header> = match world.snapshot() {
                // Words instead of a list.
                Err(error) if error.unreadable() => return serde_json::to_vec(&world.for_others(&error)).map_err(|_| Error::Damaged("the header")),
                mine => mine?.map(|mine| mine.header).into_iter().collect(),
            };
            serde_json::to_vec(&heads).map_err(|_| Error::Damaged("the header"))
        }
        FETCH => {
            let mine = world.snapshot()?.ok_or(Error::NoWorld)?;
            if mine.header.revision.0 != *body {
                return Err(Error::Changed);
            }
            mine.encode()
        }
        _ => Err(Error::Damaged("an unknown request")),
    }
}

/// The phone's side, once it has read the code. Dropping it ends the session.
pub struct Joined(Wire<'static>);

/// Connect to the device that shows `code`. `device` is this device's name, for its screen.
///
/// One failure says little: others on the network can crowd a connection out, and one address may
/// lead nowhere. So this goes on for about 20 seconds, or until every address says that nobody listens.
pub fn join(code: &str, device: &str) -> Result<Joined> {
    let code = Zeroizing::new(code.trim().to_ascii_uppercase());
    let parts: Vec<&str> = code.split('/').collect();
    let [CODE, places, key, secret] = parts.as_slice() else {
        return Err(Error::BadCode);
    };
    let key: [u8; 32] = unhex(key).ok_or(Error::BadCode)?;
    let secret: Zeroizing<[u8; 32]> = Zeroizing::new(unhex(secret).ok_or(Error::BadCode)?);
    let places: Vec<SocketAddr> =
        places.split('-').take(4).map(str::parse).collect::<std::result::Result<_, _>>().map_err(|_| Error::BadCode)?;
    if !places.iter().all(|at| is_nearby(at.ip())) {
        return Err(Error::BadCode);
    }
    let until = Instant::now() + KNOCKING;
    loop {
        let (mut last, mut closed) = (Error::OfferClosed, true);
        for place in &places {
            match TcpStream::connect_timeout(place, CONNECT) {
                Ok(stream) => match greet_offer(stream, &key, &secret, device) {
                    Ok(wire) => return Ok(Joined(wire)),
                    Err(error) => (last, closed) = (error, false),
                },
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {}
                Err(error) => (last, closed) = (error.into(), false),
            }
        }
        if closed || Instant::now() >= until {
            return Err(last);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn greet_offer(stream: TcpStream, key: &[u8; 32], secret: &[u8; 32], device: &str) -> Result<Wire<'static>> {
    static NEVER: AtomicBool = AtomicBool::new(false);
    let noise = Builder::new(suite()?)
        .prologue(PROLOGUE)
        .and_then(|b| b.remote_public_key(key))
        .and_then(|b| b.psk(0, secret))
        .and_then(Builder::build_initiator)
        .map_err(noise_failed)?;
    // The PC hangs up without a word on a wrong secret.
    let mut wire = Wire::shake(stream, noise, true, &NEVER).map_err(|_| Error::OfferClosed)?;
    wire.send(HELLO, shown(device, 40).as_bytes())?;
    // The PC may be crowded, but it has nothing to think about.
    let (what, name) = wire.receive(KNOCKING)?;
    if what != HELLO {
        return Err(Error::Damaged("an unknown answer"));
    }
    wire.device = named(&name);
    Ok(wire)
}

impl Joined {
    /// The other device's name.
    pub fn device(&self) -> &str {
        &self.0.device
    }

    fn ask(&mut self, what: u8, body: &[u8]) -> Result<Vec<u8>> {
        self.0.send(what, body)?;
        // Before it takes a world, the player there is asked.
        match self.0.receive(if what == STORE { THINKING } else { MESSAGE })? {
            (FAILED, why) => Err(Error::Remote(shown(&String::from_utf8_lossy(&why), 200))),
            (reply, body) if reply == what => Ok(body),
            _ => Err(Error::Damaged("an unknown answer")),
        }
    }
}

impl Transport for Joined {
    fn heads(&mut self) -> Result<Vec<Header>> {
        let answer = self.ask(HEADS, &[])?;
        if let Ok(why) = serde_json::from_slice::<String>(&answer) {
            return Err(Error::UnreadableThere(shown(&why, 200)));
        }
        let heads: Vec<Header> = serde_json::from_slice(&answer).map_err(|_| Error::Damaged("the header"))?;
        heads.iter().try_for_each(Header::check)?;
        Ok(heads)
    }

    fn fetch(&mut self, revision: &Id) -> Result<Snapshot> {
        Snapshot::decode(&self.ask(FETCH, &revision.0)?)
    }

    fn store(&mut self, world: &Snapshot) -> Result<()> {
        self.ask(STORE, &world.encode()?).map(drop)
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        let _ = self.0.send(BYE, &[]);
    }
}

fn suite() -> Result<snow::params::NoiseParams> {
    NOISE.parse().map_err(noise_failed)
}

fn noise_failed(_: snow::Error) -> Error {
    Error::Damaged("the connection")
}

fn named(name: &[u8]) -> String {
    shown(&String::from_utf8_lossy(name), 40)
}

/// Frames are a big-endian u16 length and one Noise message. A message is a frame holding its
/// kind and its length, then its bytes in as many frames as they need.
struct Wire<'a> {
    stream: TcpStream,
    noise: TransportState,
    device: String,
    stop: &'a AtomicBool,
    /// The end of the whole session.
    ends: Option<Instant>,
}

impl<'a> Wire<'a> {
    fn shake(stream: TcpStream, mut noise: HandshakeState, first: bool, stop: &'a AtomicBool) -> Result<Self> {
        let by = Instant::now() + HANDSHAKE;
        stream.set_nodelay(true)?;
        // Not a time limit on the socket: Windows leaves one that ran into its limit in no known state.
        stream.set_nonblocking(true)?;
        let mut buffer = vec![0; usize::from(u16::MAX)];
        for writing in [first, !first] {
            if writing {
                let length = noise.write_message(&[], &mut buffer).map_err(noise_failed)?;
                write_frame(&mut &stream, &buffer[..length], || left(by, stop))?;
            } else {
                let frame = read_frame(&mut &stream, || left(by, stop))?;
                noise.read_message(&frame, &mut buffer).map_err(noise_failed)?;
            }
        }
        let noise = noise.into_transport_mode().map_err(noise_failed)?;
        Ok(Self { stream, noise, device: String::new(), stop, ends: None })
    }

    /// The time until `by` or the end of the session, unless the window was closed.
    fn left(&self, by: Instant) -> Result<Duration> {
        left(self.ends.map_or(by, |ends| by.min(ends)), self.stop)
    }

    fn send(&mut self, what: u8, body: &[u8]) -> Result<()> {
        let by = Instant::now() + MESSAGE;
        let mut head = vec![what];
        head.extend((body.len() as u64).to_be_bytes());
        for part in [head.as_slice()].into_iter().chain(body.chunks(CHUNK)) {
            let mut frame = vec![0; part.len() + 16];
            let length = self.noise.write_message(part, &mut frame).map_err(noise_failed)?;
            write_frame(&mut &self.stream, &frame[..length], || self.left(by))?;
        }
        Ok(())
    }

    fn receive(&mut self, patience: Duration) -> Result<(u8, Vec<u8>)> {
        let head = self.open_frame(Instant::now() + patience)?;
        let Some((&what, length)) = head.split_first() else { return Err(Error::Damaged("a message")) };
        let length = length.try_into().map(u64::from_be_bytes).map_err(|_| Error::Damaged("a message"))?;
        // Only a world is large.
        let most = if matches!(what, FETCH | STORE) { MAX_MESSAGE } else { 2 * MAX_HEADER };
        if length > most as u64 {
            return Err(Error::Damaged("a message is too long"));
        }
        let by = Instant::now() + MESSAGE;
        let mut body = Vec::new();
        while (body.len() as u64) < length {
            let part = self.open_frame(by)?;
            if part.is_empty() || (body.len() + part.len()) as u64 > length {
                return Err(Error::Damaged("a message"));
            }
            body.extend(part);
        }
        Ok((what, body))
    }

    fn open_frame(&mut self, by: Instant) -> Result<Vec<u8>> {
        let frame = read_frame(&mut &self.stream, || self.left(by))?;
        let mut plain = vec![0; frame.len()];
        let length = self.noise.read_message(&frame, &mut plain).map_err(noise_failed)?;
        plain.truncate(length);
        Ok(plain)
    }
}

fn left(by: Instant, stop: &AtomicBool) -> Result<Duration> {
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    by.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or(Error::TimedOut)
}

/// Try `act` until it moves some bytes, `left` says that the time is up, or the connection fails.
fn patiently(left: impl Fn() -> Result<Duration>, mut act: impl FnMut() -> io::Result<usize>) -> Result<usize> {
    let mut nap = Duration::from_millis(1);
    loop {
        let left = left()?;
        match act() {
            Ok(count) => return Ok(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(nap.min(left));
                nap = (nap * 2).min(NAP);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn write_frame(stream: &mut &TcpStream, bytes: &[u8], left: impl Fn() -> Result<Duration>) -> Result<()> {
    let length = u16::try_from(bytes.len()).map_err(|_| Error::Damaged("a message is too long"))?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend(bytes);
    let mut rest = frame.as_slice();
    while !rest.is_empty() {
        match patiently(&left, || stream.write(rest))? {
            0 => return Err(Error::Io(io::ErrorKind::WriteZero.into())),
            count => rest = &rest[count..],
        }
    }
    Ok(())
}

fn read_frame(stream: &mut &TcpStream, left: impl Fn() -> Result<Duration>) -> Result<Vec<u8>> {
    let mut length = [0; 2];
    read_all(stream, &mut length, &left)?;
    let mut frame = vec![0; u16::from_be_bytes(length) as usize];
    read_all(stream, &mut frame, &left)?;
    Ok(frame)
}

/// `read_exact` with one deadline for all of it, so that a byte now and then does not hold the line.
fn read_all(stream: &mut &TcpStream, mut into: &mut [u8], left: impl Fn() -> Result<Duration>) -> Result<()> {
    while !into.is_empty() {
        match patiently(&left, || stream.read(into))? {
            0 => return Err(Error::Io(io::ErrorKind::UnexpectedEof.into())),
            count => into = &mut into[count..],
        }
    }
    Ok(())
}
