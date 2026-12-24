//! Device to device on the home network. The PC shows a QR code ([`Offer`]); the phone reads it
//! ([`join`]) and then asks and decides; the PC answers.
//!
//! The protocol is Noise `NKpsk0` (25519, ChaCha20-Poly1305, SHA-256) from the `snow` crate. The
//! code carries the PC's public key, made for this one offer, and a 256-bit secret: the phone
//! knows it talks to that PC, the PC knows it talks to someone who saw the code, and nobody on
//! the network can read or change anything. The code dies with its first use, or when it expires.
use crate::{
    Error, Header, Id, Replace, Result, Snapshot, Transport, World, hex, random, shown,
    snapshot::MAX_BYTES, unhex,
};
use snow::{Builder, HandshakeState, TransportState};
use std::{
    fmt,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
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

    /// Wait for the phone and serve it until it is done. `stop` ends the wait early.
    pub fn serve(self, world: &World, stop: &AtomicBool, on: &mut dyn FnMut(Event)) -> Result<()> {
        let mut wire = self.wait(stop, on)?;
        // The first message proves the phone holds the secret now and is not an echo of an old
        // connection. From here the code is used up: the listeners are gone.
        on(Event::Connected { device: wire.device.clone() });
        wire.send(HELLO, world.device().name.as_bytes())?;
        loop {
            let (what, body) = wire.receive(THINKING)?;
            if what == BYE {
                return Ok(());
            }
            match answer(world, what, &body) {
                Ok((reply, event)) => {
                    wire.send(what, &reply)?;
                    if let Some(event) = event {
                        on(event);
                    }
                }
                Err(error) => wire.send(FAILED, error.to_string().as_bytes())?,
            }
        }
    }

    fn wait(self, stop: &AtomicBool, on: &mut dyn FnMut(Event)) -> Result<Wire> {
        while Instant::now() < self.expires {
            for listener in &self.listeners {
                if stop.load(Ordering::Relaxed) {
                    return Err(Error::Stopped);
                }
                match listener.accept() {
                    Ok((stream, _)) => match self.greet(stream) {
                        Ok(wire) => return Ok(wire),
                        Err(_) => on(Event::Refused),
                    },
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    // One connection that broke off early must not end the offer.
                    Err(_) => {}
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        Err(Error::OfferClosed)
    }

    fn greet(&self, stream: TcpStream) -> Result<Wire> {
        let noise = Builder::new(suite()?)
            .prologue(PROLOGUE)
            .and_then(|b| b.local_private_key(&self.key))
            .and_then(|b| b.psk(0, &self.secret))
            .and_then(Builder::build_responder)
            .map_err(noise_failed)?;
        stream.set_nonblocking(false)?;
        let mut wire = Wire::shake(stream, noise, false)?;
        let (what, name) = wire.receive(HANDSHAKE)?;
        if what != HELLO {
            return Err(Error::OfferClosed);
        }
        wire.device = named(&name);
        Ok(wire)
    }
}

fn answer(world: &World, what: u8, body: &[u8]) -> Result<(Vec<u8>, Option<Event>)> {
    match what {
        HEADS => {
            let heads: Vec<Header> = world.snapshot()?.map(|mine| mine.header).into_iter().collect();
            Ok((serde_json::to_vec(&heads).map_err(|_| Error::Damaged("the header"))?, None))
        }
        FETCH => {
            let mine = world.snapshot()?.ok_or(Error::NoWorld)?;
            if mine.header.revision.0 != *body {
                return Err(Error::Changed);
            }
            Ok((mine.encode()?, Some(Event::Sent)))
        }
        STORE => {
            // Never `Chosen`: a choice made on the phone arrives as a revision that names this
            // PC's among its ancestors, or not at all.
            world.import(&Snapshot::decode(body)?, Replace::IfNewer)?;
            Ok((Vec::new(), Some(Event::Received)))
        }
        _ => Err(Error::Damaged("an unknown request")),
    }
}

/// The phone's side, once it has read the code. Dropping it ends the session.
pub struct Joined(Wire);

/// Connect to the device that shows `code`. `device` is this device's name, for its screen.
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
    let mut last = Error::BadCode;
    for place in places {
        match TcpStream::connect_timeout(&place, CONNECT) {
            Ok(stream) => return greet_offer(stream, &key, &secret, device).map(Joined),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => last = Error::OfferClosed,
            Err(error) => last = error.into(),
        }
    }
    Err(last)
}

fn greet_offer(stream: TcpStream, key: &[u8; 32], secret: &[u8; 32], device: &str) -> Result<Wire> {
    let noise = Builder::new(suite()?)
        .prologue(PROLOGUE)
        .and_then(|b| b.remote_public_key(key))
        .and_then(|b| b.psk(0, secret))
        .and_then(Builder::build_initiator)
        .map_err(noise_failed)?;
    // The PC hangs up without a word on a wrong secret.
    let mut wire = Wire::shake(stream, noise, true).map_err(|_| Error::OfferClosed)?;
    wire.send(HELLO, shown(device, 40).as_bytes())?;
    let (what, name) = wire.receive(MESSAGE)?;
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
        match self.0.receive(MESSAGE)? {
            (FAILED, why) => Err(Error::Remote(shown(&String::from_utf8_lossy(&why), 200))),
            (reply, body) if reply == what => Ok(body),
            _ => Err(Error::Damaged("an unknown answer")),
        }
    }
}

impl Transport for Joined {
    fn heads(&mut self) -> Result<Vec<Header>> {
        let heads: Vec<Header> = serde_json::from_slice(&self.ask(HEADS, &[])?).map_err(|_| Error::Damaged("the header"))?;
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
struct Wire {
    stream: TcpStream,
    noise: TransportState,
    device: String,
}

impl Wire {
    fn shake(mut stream: TcpStream, mut noise: HandshakeState, first: bool) -> Result<Self> {
        let by = Instant::now() + HANDSHAKE;
        stream.set_nodelay(true)?;
        let mut buffer = vec![0; usize::from(u16::MAX)];
        for writing in [first, !first] {
            if writing {
                let length = noise.write_message(&[], &mut buffer).map_err(noise_failed)?;
                write_frame(&mut stream, &buffer[..length], by)?;
            } else {
                let frame = read_frame(&mut stream, by)?;
                noise.read_message(&frame, &mut buffer).map_err(noise_failed)?;
            }
        }
        let noise = noise.into_transport_mode().map_err(noise_failed)?;
        Ok(Self { stream, noise, device: String::new() })
    }

    fn send(&mut self, what: u8, body: &[u8]) -> Result<()> {
        let by = Instant::now() + MESSAGE;
        let mut head = vec![what];
        head.extend((body.len() as u64).to_be_bytes());
        for part in [head.as_slice()].into_iter().chain(body.chunks(CHUNK)) {
            let mut frame = vec![0; part.len() + 16];
            let length = self.noise.write_message(part, &mut frame).map_err(noise_failed)?;
            write_frame(&mut self.stream, &frame[..length], by)?;
        }
        Ok(())
    }

    fn receive(&mut self, patience: Duration) -> Result<(u8, Vec<u8>)> {
        let head = self.open_frame(Instant::now() + patience)?;
        let Some((&what, length)) = head.split_first() else { return Err(Error::Damaged("a message")) };
        let length = length.try_into().map(u64::from_be_bytes).map_err(|_| Error::Damaged("a message"))?;
        if length > MAX_MESSAGE as u64 {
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
        let frame = read_frame(&mut self.stream, by)?;
        let mut plain = vec![0; frame.len()];
        let length = self.noise.read_message(&frame, &mut plain).map_err(noise_failed)?;
        plain.truncate(length);
        Ok(plain)
    }
}

fn left(by: Instant) -> Result<Duration> {
    by.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or(Error::TimedOut)
}

fn write_frame(stream: &mut TcpStream, bytes: &[u8], by: Instant) -> Result<()> {
    let length = u16::try_from(bytes.len()).map_err(|_| Error::Damaged("a message is too long"))?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend(bytes);
    stream.set_write_timeout(Some(left(by)?))?;
    Ok(stream.write_all(&frame)?)
}

fn read_frame(stream: &mut TcpStream, by: Instant) -> Result<Vec<u8>> {
    let mut length = [0; 2];
    read_by(stream, &mut length, by)?;
    let mut frame = vec![0; u16::from_be_bytes(length) as usize];
    read_by(stream, &mut frame, by)?;
    Ok(frame)
}

/// `read_exact` with one deadline for all of it, so that a byte now and then does not hold the line.
fn read_by(stream: &mut TcpStream, mut into: &mut [u8], by: Instant) -> Result<()> {
    while !into.is_empty() {
        stream.set_read_timeout(Some(left(by)?))?;
        match stream.read(into) {
            Ok(0) => return Err(Error::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(count) => into = &mut into[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
