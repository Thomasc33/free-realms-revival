//! (R) Per-server key-pair login, per notes/Research/Key-pair Login Contract.md.
//! This is reconstructed authentication, not the historical account service.
//! Brokers are IP literals: loopback, LAN, VPN or, since L075, a public (port-forwarded or hosted) realm.

use crate::SessionToken;
use crate::account_link::{self, Session, Wanted};
use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    fs::{self, File},
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

// (R) Bound local UI/network work. Each exchange has an absolute deadline,
// including partial reads/writes; there is never an automatic proof retry.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    ServerUnreachable,
    WrongServerIdentity,
    Refused,
    TryLater,
    Timeout,
    InvalidReply,
    InvalidProfile,
    KeyStorage,
    RandomUnavailable,
    SharedIdNeeded,
    SharedIdEnded,
    /// Until when, in Unix seconds.
    Banned(u64),
    CannotSave,
    /// Too many new accounts from this address: the minutes to wait.
    TooManyNew(u32),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Banned(until) = self {
            return write!(f, "This server has banned you {}. Only the person who runs it can change that.", ban_time(*until));
        }
        if let Self::TooManyNew(minutes) = self {
            let s = if *minutes == 1 { "" } else { "s" };
            return write!(f, "This server lets in only a few new players at a time from one internet connection. Keep your name and press PLAY NOW! again in about {minutes} minute{s}, or ask the person who runs the server.");
        }
        f.write_str(match self {
            Self::TooManyNew(_) => "This server lets in only a few new players at a time from one internet connection.",
            Self::Banned(_) => "This server has banned you.",
            Self::CannotSave => "This server cannot save anything right now, so the game was not started: nothing you do would be kept. The disk of its computer is probably full. If it is your own world, free some space on this computer, then press PLAY again. Else tell the person who runs the server.",
            Self::ServerUnreachable => "This server does not answer. It may be offline. Try again later, or ask the person who runs it.",
            Self::WrongServerIdentity => "This is not the server you joined before. Ask the person who runs it, outside the game.",
            // AUTH2 deliberately gives no separate unknown/disabled/locked status.
            Self::Refused => "The server refused the login. Try again later, or ask the person who runs it.",
            Self::TryLater => "Server closed the login request. Try again later.",
            Self::Timeout => "The server took too long to answer. Try again in a moment.",
            Self::InvalidReply => "The server sent an answer that the launcher does not understand. One of the two may need an update.",
            Self::InvalidProfile => "The saved details of this server cannot be read. Join it again with the details from its host.",
            Self::KeyStorage => "Cannot access the private profile files. Check their permissions.",
            Self::RandomUnavailable => "This computer could not make a secure key. Restart it, then try again.",
            Self::SharedIdNeeded => "This server only takes players with a shared ID, or already knows yours under another name. See Advanced settings.",
            Self::SharedIdEnded => "This server only takes players with a shared ID, and your sign-in for it has ended. Under Advanced settings press Sign out, sign in again, then join again.",
        })
    }
}
impl std::error::Error for AuthError {}

fn ban_time(until: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let minutes = until.saturating_sub(now).div_ceil(60).max(1);
    let (count, unit) = match minutes {
        0..120 => (minutes, "minute"),
        120..2880 => (minutes.div_ceil(60), "hour"),
        2880..5_256_000 => (minutes.div_ceil(1440), "day"),
        _ => return "for good".into(), // (R) ten years
    };
    format!("for another {count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// Why the game would not get in, although the login itself went well (`login` is its token) or was refused (`login` is
/// the nonce of that try, so that nobody else is told). An older server has no answer to that, or none for the nonce.
fn trouble(address: SocketAddr, login: &[u8]) -> Option<AuthError> {
    let reply = exchange(address, &[b"AUTH2\x0b", login].concat()).ok()?;
    match reply[1] {
        1 => Some(AuthError::Banned(u64::from_le_bytes(reply[2..10].try_into().ok()?))),
        2 => Some(AuthError::CannotSave),
        3 => Some(AuthError::TooManyNew(u32::from_le_bytes(reply[2..6].try_into().ok()?).clamp(1, 1440))),
        _ => None,
    }
}

/// (R) Trusted local configuration. No pin is learned from a network response.
/// Profile IDs select fixed filenames, never paths supplied by a broker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub display_name: String,
    pub broker_endpoint: String,
    pub server_identity: [u8; 32],
    pub account_handle: String,
}

impl Profile {
    pub fn new(
        id: &str,
        display_name: &str,
        broker_endpoint: &str,
        server_identity: [u8; 32],
        account_handle: &str,
    ) -> Result<Self, AuthError> {
        let profile = Self {
            id: id.into(),
            display_name: display_name.into(),
            broker_endpoint: broker_endpoint.into(),
            server_identity,
            account_handle: account_handle.into(),
        };
        profile.validate()?;
        Ok(profile)
    }

    fn validate(&self) -> Result<SocketAddr, AuthError> {
        valid_id(&self.id)?;
        if self.display_name.trim().is_empty()
            || self.display_name.len() > 80
            || self.display_name.chars().any(char::is_control)
            || !(3..=32).contains(&self.account_handle.len())
            || !self
                .account_handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(AuthError::InvalidProfile);
        }
        crate::validate_endpoint(&self.broker_endpoint).map_err(|_| AuthError::InvalidProfile)?;
        // Literal addresses avoid an unbounded system DNS resolver and rebinding.
        let address: SocketAddr = self
            .broker_endpoint
            .parse()
            .map_err(|_| AuthError::InvalidProfile)?;
        if !broker_ip_allowed(address.ip()) {
            return Err(AuthError::InvalidProfile);
        }
        Ok(address)
    }
}

/// Security Model decision 2 (2026-10-16) kept public brokers closed; the owner opened them on
/// 2026-10-30 (L075) for port-forwarded and hosted realms. AUTH2 pins the server identity either
/// way; wildcard, multicast, broadcast and link-local addresses stay refused.
pub fn broker_ip_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast() || v4.is_link_local())
        }
        IpAddr::V6(v6) => {
            !(v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

fn valid_id(id: &str) -> Result<(), AuthError> {
    // (R) Reject Windows device names as well as path syntax.
    let upper = id.to_ascii_uppercase();
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        || matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit())
    {
        return Err(AuthError::InvalidProfile);
    }
    Ok(())
}

/// The location is derived only from the OS profile, never the executable/game.
/// This performs no writes and rejects a relative/missing profile folder (no cwd fallback).
pub fn profile_directory(id: &str) -> Result<PathBuf, AuthError> {
    valid_id(id)?;
    Ok(app_root()?.join("profiles").join(id))
}

fn app_root() -> Result<PathBuf, AuthError> {
    let home = crate::platform::config_home().ok_or(AuthError::KeyStorage)?;
    Ok(home.join("FreeRealmsExpanded"))
}

/// The launcher's own folder (launcher.json and the profiles), created private and checked.
/// v0.3.4: launchers v0.3.2-v0.3.3 made it with ordinary permissions when they saved launcher.json
/// before any profile existed; a folder holding only that file is remade private.
pub fn ensure_app_directory() -> Result<PathBuf, AuthError> {
    let app = app_root()?;
    // A new account may have no ~/.config yet; Windows always makes APPDATA.
    #[cfg(unix)]
    fs::create_dir_all(app.parent().ok_or(AuthError::KeyStorage)?).map_err(|_| AuthError::KeyStorage)?;
    // Reject junctions/symlinks in every existing ancestor before creating files.
    for ancestor in app.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                if !crate::no_link(ancestor)
                    .map_err(|_| AuthError::KeyStorage)?
                    .is_dir()
                {
                    return Err(AuthError::KeyStorage);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => return Err(AuthError::KeyStorage),
        }
    }
    if private_directory(&app).is_err() {
        remake_prefs_only_folder(&app)?;
        private_directory(&app)?;
    }
    Ok(app)
}

fn private_directory(path: &Path) -> Result<(), AuthError> {
    match create_directory(path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(AuthError::KeyStorage),
    }
    if !crate::no_link(path)
        .map_err(|_| AuthError::KeyStorage)?
        .is_dir()
    {
        return Err(AuthError::KeyStorage);
    }
    private_permissions(path, true)
}

/// Only launcher.json (and its .tmp) may be inside: anything else, or a link, refuses as before.
fn remake_prefs_only_folder(app: &Path) -> Result<(), AuthError> {
    let mut prefs = None;
    for entry in fs::read_dir(app).map_err(|_| AuthError::KeyStorage)? {
        let entry = entry.map_err(|_| AuthError::KeyStorage)?;
        let file = entry
            .file_type()
            .map_err(|_| AuthError::KeyStorage)?
            .is_file();
        match entry.file_name().to_str() {
            Some("launcher.json") if file => {
                prefs = Some(
                    crate::bounded_read(&entry.path(), 64 * 1024)
                        .map_err(|_| AuthError::KeyStorage)?,
                )
            }
            Some("launcher.json.tmp") if file => (),
            _ => return Err(AuthError::KeyStorage),
        }
    }
    for name in ["launcher.json", "launcher.json.tmp"] {
        match fs::remove_file(app.join(name)) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => return Err(AuthError::KeyStorage),
        }
    }
    fs::remove_dir(app).map_err(|_| AuthError::KeyStorage)?;
    create_directory(app).map_err(|_| AuthError::KeyStorage)?;
    if let Some(bytes) = prefs {
        let _ = fs::write(app.join("launcher.json"), bytes);
    }
    Ok(())
}

pub(crate) fn regular_private(path: &Path) -> Result<(), AuthError> {
    if !crate::no_link(path)
        .map_err(|_| AuthError::KeyStorage)?
        .is_file()
        || crate::hard_link(path).map_err(|_| AuthError::KeyStorage)?
    {
        return Err(AuthError::KeyStorage);
    }
    private_permissions(path, false)
}

/// The profile folder, created private (and checked) before anything is written into it. Local
/// play calls this first: a folder another writer created would fail the private check.
pub fn ensure_profile_directory(id: &str) -> Result<PathBuf, AuthError> {
    directory(id)
}

fn directory(id: &str) -> Result<PathBuf, AuthError> {
    let directory = profile_directory(id)?;
    // APPDATA itself must exist; create only this application's directories. Each is checked for
    // links and private permissions before anything is written into it.
    ensure_app_directory()?;
    let profiles = directory.parent().ok_or(AuthError::KeyStorage)?;
    for path in [profiles, directory.as_path()] {
        private_directory(path)?;
    }
    Ok(directory)
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), AuthError> {
    // Written beside it and renamed, so that a launcher that ends here leaves the whole file or none.
    // An enrolled key is never rotated/overwritten: a file that is there by then stays, and this fails.
    let new = crate::platform::beside_new(path).map_err(|_| AuthError::KeyStorage)?;
    // The parent already has an owner-only inheritable ACL before an empty file is created.
    let mut file = create_file(&new)?;
    let result = private_permissions(&new, false).and_then(|()| {
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| AuthError::KeyStorage)
    });
    drop(file); // Windows renames no open file
    let result = result.and_then(|()| crate::platform::rename_new(&new, path).map_err(|_| AuthError::KeyStorage));
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    result
}

/// Generate once, from the OS CSPRNG. Export only the 64-character public key.
pub fn new_key(id: &str) -> Result<String, AuthError> {
    let path = directory(id)?.join("key.ed25519");
    let mut seed = Zeroizing::new([0; 32]);
    getrandom::getrandom(seed.as_mut()).map_err(|_| AuthError::RandomUnavailable)?;
    let public = hex(&SigningKey::from_bytes(&seed).verifying_key().to_bytes());
    write_private(&path, seed.as_ref())?;
    Ok(public)
}

fn read_key(id: &str) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let path = directory(id)?.join("key.ed25519");
    regular_private(&path)?;
    // Even malformed/oversized key-file bytes stay in a zeroizing buffer.
    let mut seed = Zeroizing::new(Vec::with_capacity(33));
    File::open(path)
        .map_err(|_| AuthError::KeyStorage)?
        .take(33)
        .read_to_end(&mut seed)
        .map_err(|_| AuthError::KeyStorage)?;
    if seed.len() != 32 {
        return Err(AuthError::KeyStorage);
    }
    Ok(seed)
}

pub fn print_public_key(id: &str) -> Result<String, AuthError> {
    let seed = read_key(id)?;
    let seed: &[u8; 32] = seed
        .as_slice()
        .try_into()
        .map_err(|_| AuthError::KeyStorage)?;
    Ok(hex(&SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|b| {
            [
                DIGITS[(b >> 4) as usize] as char,
                DIGITS[(b & 15) as usize] as char,
            ]
        })
        .collect()
}

/// Persist a new trusted profile and its separate key; refuse implicit pin or
/// account changes. Editing/re-enrolment needs an explicit future UI decision.
pub fn save_profile(profile: &Profile) -> Result<(), AuthError> {
    profile.validate()?;
    let directory = directory(&profile.id)?;
    if !directory
        .join("key.ed25519")
        .try_exists()
        .map_err(|_| AuthError::KeyStorage)?
    {
        // Or another has made it since.
        new_key(&profile.id).or_else(|error| print_public_key(&profile.id).map_err(|_| error))?;
    }
    read_key(&profile.id)?;
    let bytes = serde_json::to_vec(profile).map_err(|_| AuthError::InvalidProfile)?;
    write_private(&directory.join("profile.json"), &bytes)
}

/// The server moved: its login answers at another address. Key, pinned identity and account stay.
pub fn move_broker(id: &str, broker: &str) -> Result<(), AuthError> {
    let mut profile = load_profile(id)?;
    if profile.broker_endpoint == broker {
        return Ok(());
    }
    profile.broker_endpoint = broker.to_owned();
    profile.validate()?;
    let path = directory(id)?.join("profile.json");
    let bytes = serde_json::to_vec(&profile).map_err(|_| AuthError::InvalidProfile)?;
    let new = crate::platform::beside_new(&path).map_err(|_| AuthError::KeyStorage)?;
    write_private(&new, &bytes)?;
    fs::rename(&new, &path).map_err(|_| {
        let _ = fs::remove_file(&new);
        AuthError::KeyStorage
    })
}

pub fn load_profile(id: &str) -> Result<Profile, AuthError> {
    let path = directory(id)?.join("profile.json");
    regular_private(&path)?;
    let bytes = crate::bounded_read(&path, 4096).map_err(|_| AuthError::KeyStorage)?;
    let profile: Profile = serde_json::from_slice(&bytes).map_err(|_| AuthError::InvalidProfile)?;
    profile.validate()?;
    if profile.id != id {
        return Err(AuthError::InvalidProfile);
    }
    Ok(profile)
}

/// Every login saved on this PC; one that cannot be read is left out.
pub fn profiles() -> Vec<Profile> {
    let Ok(entries) = app_root().and_then(|root| {
        std::fs::read_dir(root.join("profiles")).map_err(|_| AuthError::KeyStorage)
    }) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| load_profile(entry.file_name().to_str()?).ok())
        .collect()
}

fn network_error(error: io::Error) -> AuthError {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => AuthError::Timeout,
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::BrokenPipe => AuthError::TryLater,
        _ => AuthError::ServerUnreachable,
    }
}

fn remaining(start: Instant) -> Result<Duration, AuthError> {
    EXCHANGE_TIMEOUT
        .checked_sub(start.elapsed())
        .filter(|d| !d.is_zero())
        .ok_or(AuthError::Timeout)
}

pub(crate) fn exchange(address: SocketAddr, body: &[u8]) -> Result<Zeroizing<[u8; 69]>, AuthError> {
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|_| AuthError::ServerUnreachable)?;
    let start = Instant::now();
    let mut frame = Vec::with_capacity(body.len() + 4);
    frame.extend((body.len() as u32).to_le_bytes());
    frame.extend(body);
    let mut outgoing = frame.as_slice();
    while !outgoing.is_empty() {
        stream
            .set_write_timeout(Some(remaining(start)?))
            .map_err(network_error)?;
        match stream.write(outgoing) {
            Ok(0) => return Err(AuthError::TryLater),
            Ok(n) => outgoing = &outgoing[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(network_error(e)),
        }
    }
    let mut reply = Zeroizing::new([0; 69]);
    let mut read = 0;
    while read < reply.len() {
        stream
            .set_read_timeout(Some(remaining(start)?))
            .map_err(network_error)?;
        match stream.read(&mut reply[read..]) {
            Ok(0) => return Err(AuthError::TryLater),
            Ok(n) => read += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(network_error(e)),
        }
    }
    remaining(start)?;
    if reply.iter().all(|b| *b == 0) {
        return Err(AuthError::Refused);
    }
    if reply[0] != 1 {
        return Err(AuthError::InvalidReply);
    }
    Ok(reply)
}

/// Two AUTH2 exchanges, exact W94 transcript; token stays in memory. No retries.
pub fn login(profile: &Profile) -> Result<SessionToken, AuthError> {
    let address = profile.validate()?;
    // Bind selection to the persisted trusted endpoint, pin and account, rather
    // than allowing a peer or an accidental UI edit to select another key.
    if load_profile(&profile.id)? != *profile {
        return Err(AuthError::InvalidProfile);
    }
    login_with(profile, address, account_link::ISSUER_URL)
}

/// `login_at`, with the player's shared ID when they have one and the server looks at it. Without an `issuer` it is
/// exactly `login_at`. A shared ID that cannot be had right now never stops a login: only the server decides that.
pub(crate) fn login_with(profile: &Profile, address: SocketAddr, issuer: &str) -> Result<SessionToken, AuthError> {
    let wanted = if issuer.is_empty() { Wanted::No } else { account_link::wanted(address) };
    let session = if wanted == Wanted::No { None } else { account_link::saved(issuer) };
    match login_at(profile, address, session.as_ref().map(|session| (issuer, session))) {
        Err(AuthError::Refused) if wanted == Wanted::Needed => Err(AuthError::SharedIdNeeded),
        // A server that only welcomes a shared ID refused for a reason of its own.
        Err(AuthError::SharedIdEnded) if wanted != Wanted::Needed => Err(AuthError::Refused),
        result => result,
    }
}

/// L070 hosting: this PC's own realm, at the address the launcher started it on (loopback, or
/// the LAN/VPN address it hosts friends on) rather than the profile's saved broker. The saved
/// profile still supplies the key, the handle and the identity pin; the address comes from the
/// launcher's own `LocalRealm`, never from the network or a text field.
pub fn login_local(profile_id: &str, broker: SocketAddr) -> Result<SessionToken, AuthError> {
    let profile = load_profile(profile_id)?;
    if !broker_ip_allowed(broker.ip()) {
        return Err(AuthError::InvalidProfile);
    }
    login_at(&profile, broker, None)
}

/// L070 join by address: the identity a realm's broker answers with, shown (as its fingerprint)
/// for the player to compare with the host's before a profile pins it. Trust on first use, by
/// the player's choice; every later login refuses any other identity.
pub fn fetch_identity(broker: &str) -> Result<[u8; 32], AuthError> {
    let address: SocketAddr = broker
        .trim()
        .parse()
        .map_err(|_| AuthError::InvalidProfile)?;
    if !broker_ip_allowed(address.ip()) {
        return Err(AuthError::InvalidProfile);
    }
    let mut request = b"AUTH2\x01".to_vec();
    request.extend(10u32.to_le_bytes());
    request.extend(b"join-check");
    let reply = exchange(address, &request)?;
    reply[1..33].try_into().map_err(|_| AuthError::InvalidReply)
}

/// The look packs a server offers, as the JSON its operator wrote; empty from one without any or
/// from an older one, which answers with its usual refusal.
pub fn fetch_look_packs(broker: &str) -> Result<Vec<u8>, AuthError> {
    fetch(broker, 4, 16 * 1024)
}

/// The new things of a server's mods, still packed (`mods::basics::receive`); empty as above.
pub fn fetch_things(broker: &str) -> Result<Vec<u8>, AuthError> {
    fetch(broker, 9, crate::mods::basics::MAX_SENT)
}

fn fetch(broker: &str, kind: u8, most: usize) -> Result<Vec<u8>, AuthError> {
    let address: SocketAddr = broker.trim().parse().map_err(|_| AuthError::InvalidProfile)?;
    if !broker_ip_allowed(address.ip()) {
        return Err(AuthError::InvalidProfile);
    }
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|_| AuthError::ServerUnreachable)?;
    let start = Instant::now();
    stream.set_write_timeout(Some(remaining(start)?)).map_err(network_error)?;
    let ask = [&b"\x0a\0\0\0AUTH2"[..], &[kind], &[0; 4]].concat();
    stream.write_all(&ask).map_err(network_error)?;
    let mut read = |bytes: &mut [u8]| {
        let mut done = 0;
        while done < bytes.len() {
            stream.set_read_timeout(Some(remaining(start)?)).map_err(network_error)?;
            match stream.read(&mut bytes[done..]) {
                Ok(0) => return Err(AuthError::TryLater),
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(network_error(e)),
            }
        }
        Ok(())
    };
    let mut head = [0; 5];
    read(&mut head)?;
    let size = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    match head[0] {
        0 => Ok(Vec::new()),
        1 if size <= most => {
            let mut packs = vec![0; size];
            read(&mut packs)?;
            Ok(packs)
        }
        _ => Err(AuthError::InvalidReply),
    }
}

fn login_at(
    profile: &Profile,
    address: SocketAddr,
    shared_id: Option<(&str, &Session)>,
) -> Result<SessionToken, AuthError> {
    let mut request = b"AUTH2\x01".to_vec();
    request.extend((profile.account_handle.len() as u32).to_le_bytes());
    request.extend(profile.account_handle.as_bytes());
    let challenge = exchange(address, &request)?;
    if !bool::from(challenge[1..33].ct_eq(&profile.server_identity)) {
        return Err(AuthError::WrongServerIdentity);
    }
    if challenge[65..69] != 60u32.to_le_bytes() {
        return Err(AuthError::InvalidReply);
    }
    // The key is not even loaded until the peer passes the pin check.
    let (public, signature) = sign_login(profile, &profile.server_identity, &challenge[33..65])?;
    let statement = shared_id.map(|(issuer, session)| {
        account_link::statement(issuer, session, &profile.server_identity, &public, &challenge[33..65])
    });
    // Not an error yet: the server may let the player in without a statement.
    let ended = matches!(&statement, Some(Err(reason)) if reason == account_link::SESSION_ENDED);
    let statement = statement.and_then(|statement| statement.ok());
    let mut proof = if statement.is_some() { b"AUTH2\x05" } else { b"AUTH2\x02" }.to_vec();
    proof.extend(&challenge[33..65]);
    proof.extend(public);
    proof.extend(signature);
    proof.extend(statement.iter().flatten());
    let reply = exchange(address, &proof).map_err(|error| match error {
        AuthError::Refused if ended => AuthError::SharedIdEnded,
        AuthError::Refused => trouble(address, &challenge[33..65]).unwrap_or(AuthError::Refused),
        error => error,
    })?;
    if !reply[1..33]
        .iter()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        || reply[33..].iter().any(|b| *b != 0)
    {
        return Err(AuthError::InvalidReply);
    }
    let token = std::str::from_utf8(&reply[1..33]).map_err(|_| AuthError::InvalidReply)?;
    if let Some(error) = trouble(address, token.as_bytes()) {
        return Err(error);
    }
    let packs = crate::mods::in_client();
    if !packs.is_empty() {
        // A server that is older, or has none of them, refuses: then it knows of no packs.
        let _ = exchange(address, &[b"AUTH2\x0a", token.as_bytes(), &packs].concat());
    }
    SessionToken::new(token.to_owned()).map_err(|_| AuthError::InvalidReply)
}

/// The admin service uses the login transcript but a separate, fixed signing domain.
/// Never sign a game broker's challenge here, even if it came from loopback.
pub fn admin_proof(
    profile_id: &str,
    server_id: &[u8; 32],
    nonce: &[u8; 32],
) -> Result<(String, String), AuthError> {
    let panel = crate::patch::sha256(b"osfr-admin-panel-v1").map_err(|_| AuthError::KeyStorage)?;
    if hex(server_id) != panel {
        return Err(AuthError::WrongServerIdentity);
    }
    let profile = load_profile(profile_id)?;
    if profile.account_handle != crate::local::LOCAL_HANDLE {
        return Err(AuthError::InvalidProfile);
    }
    let (public, signature) = sign_login(&profile, server_id, nonce)?;
    Ok((hex(&public), hex(&signature)))
}

fn sign_login(
    profile: &Profile,
    server_id: &[u8; 32],
    nonce: &[u8],
) -> Result<([u8; 32], [u8; 64]), AuthError> {
    let seed = read_key(&profile.id)?;
    let key = SigningKey::from_bytes(
        seed.as_slice()
            .try_into()
            .map_err(|_| AuthError::KeyStorage)?,
    );
    let mut message = Vec::with_capacity(13 + 64 + profile.account_handle.len());
    message.extend(b"osfr-login-v1");
    message.extend(server_id);
    message.extend(nonce);
    message.extend(profile.account_handle.as_bytes());
    Ok((key.verifying_key().to_bytes(), key.sign(&message).to_bytes()))
}

// Reuse the existing launch token without changing the lead-owned handoff code.
// Formatting SessionId in launch_arguments borrows it, then this Drop wipes the
// original. OS/client argv copies still follow the native launch boundary.
impl Drop for SessionToken {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[cfg(unix)]
fn private_permissions(path: &Path, directory: bool) -> Result<(), AuthError> {
    use std::os::unix::fs::MetadataExt;
    let found = fs::symlink_metadata(path).map_err(|_| AuthError::KeyStorage)?;
    // SAFETY: geteuid only reads this process's user id.
    let own = found.uid() == unsafe { libc::geteuid() };
    if !own || found.mode() & 0o777 != if directory { 0o700 } else { 0o600 } {
        return Err(AuthError::KeyStorage);
    }
    clear_access_list(path)
}

/// A Mac folder can hand an access list to what is made in it, and such a list opens a file to others
/// whatever its mode says. `path` is no link: every caller has checked that.
#[cfg(target_os = "macos")]
fn clear_access_list(path: &Path) -> Result<(), AuthError> {
    use std::{ffi::{CString, c_char, c_int, c_void}, os::unix::ffi::OsStrExt};
    unsafe extern "C" {
        fn acl_init(count: c_int) -> *mut c_void;
        fn acl_set_file(path: *const c_char, kind: c_int, list: *mut c_void) -> c_int;
        fn acl_free(list: *mut c_void) -> c_int;
    }
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| AuthError::KeyStorage)?;
    // SAFETY: a new empty list, freed once, and a path that ends in NUL (sys/acl.h).
    let set = unsafe {
        let list = acl_init(1);
        if list.is_null() {
            return Err(AuthError::KeyStorage);
        }
        let set = acl_set_file(path.as_ptr(), ACL_TYPE_EXTENDED, list);
        acl_free(list);
        set
    };
    if set == 0 { Ok(()) } else { Err(AuthError::KeyStorage) }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn clear_access_list(_: &Path) -> Result<(), AuthError> {
    Ok(())
}

#[cfg(unix)]
fn create_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(unix)]
fn create_file(path: &Path) -> Result<File, AuthError> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| AuthError::KeyStorage)?;
    clear_access_list(path)?; // before anything secret is in it
    Ok(file)
}

#[cfg(windows)]
use windows_private::{create_directory, create_file, private_permissions};

#[cfg(windows)]
mod windows_private {
    use super::*;
    use std::{
        ffi::c_void,
        os::windows::{ffi::OsStrExt, io::FromRawHandle},
        ptr,
    };

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn GetFileSecurityW(
            path: *const u16,
            information: u32,
            descriptor: *mut c_void,
            size: u32,
            needed: *mut u32,
        ) -> i32;
        fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor: *const c_void,
            revision: u32,
            information: u32,
            text: *mut *mut u16,
            length: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn CreateDirectoryW(path: *const u16, attributes: *const SecurityAttributes) -> i32;
        fn CreateFileW(
            path: *const u16,
            access: u32,
            share: u32,
            attributes: *const SecurityAttributes,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
    }

    // (R) Protected owner-only DACL, including on creation. Administrators can
    // take ownership; a compromised user/admin is outside this boundary.
    fn sddl(directory: bool) -> &'static str {
        if directory {
            "D:P(A;OICI;FA;;;OW)"
        } else {
            "D:P(A;;FA;;;OW)"
        }
    }

    /// Wine keeps no DACL. It turns one into Unix permission bits by comparing each entry with the
    /// file's owner, does not know OW, and so would lock everyone out. There, name the owner's SID.
    fn wine_sddl(path: &Path, directory: bool) -> Result<String, AuthError> {
        let owner = security_text(path.parent().ok_or(AuthError::KeyStorage)?, 1)?;
        let owner = owner.strip_prefix("O:").ok_or(AuthError::KeyStorage)?;
        Ok(sddl(directory).replace(";;;OW)", &format!(";;;{owner})")))
    }

    fn with_descriptor<T>(
        path: &Path,
        directory: bool,
        operation: impl FnOnce(*mut c_void) -> T,
    ) -> Result<T, AuthError> {
        let text = if crate::on_wine() {
            wine_sddl(path, directory)?
        } else {
            sddl(directory).to_owned()
        };
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut descriptor = ptr::null_mut();
        // SAFETY: Win32 allocates this descriptor from the valid UTF-16 SDDL;
        // it remains live through operation and is freed exactly once afterwards.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            ) == 0
            {
                return Err(AuthError::KeyStorage);
            }
            let result = operation(descriptor);
            LocalFree(descriptor);
            Ok(result)
        }
    }

    fn wide(path: &Path) -> Result<Vec<u16>, AuthError> {
        let mut path: Vec<u16> = path.as_os_str().encode_wide().collect();
        if path.contains(&0) {
            return Err(AuthError::KeyStorage);
        }
        path.push(0);
        Ok(path)
    }

    pub(super) fn create_directory(path: &Path) -> io::Result<()> {
        let folder = path;
        let path = wide(path).map_err(io::Error::other)?;
        with_descriptor(folder, true, |descriptor| {
            let attributes = SecurityAttributes {
                length: size_of::<SecurityAttributes>() as u32,
                descriptor,
                inherit: 0,
            };
            // SAFETY: valid path, attributes and descriptor for this call.
            if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })
        .map_err(io::Error::other)?
    }

    pub(super) fn create_file(path: &Path) -> Result<File, AuthError> {
        let file = path;
        let path = wide(path)?;
        with_descriptor(file, false, |descriptor| {
            let attributes = SecurityAttributes {
                length: size_of::<SecurityAttributes>() as u32,
                descriptor,
                inherit: 0,
            };
            // SAFETY: valid pointers; GENERIC_WRITE, no sharing, CREATE_NEW.
            // The returned unique handle transfers ownership into File once.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    0x40000000,
                    0,
                    &attributes,
                    1,
                    0x80,
                    ptr::null_mut(),
                )
            };
            if handle as isize == -1 {
                return Err(AuthError::KeyStorage);
            }
            Ok(unsafe { File::from_raw_handle(handle) })
        })?
    }

    pub(super) fn private_permissions(path: &Path, directory: bool) -> Result<(), AuthError> {
        let value = security_text(path, 4)?;
        let private = if crate::on_wine() {
            // What Wine reads back from the permission bits: always SY, the owner, and WD if other
            // users may get in. It never shows the group's bits; the packages start Wine with
            // umask 077, which clears them.
            let owner = security_text(path, 1)?;
            let owner = owner.strip_prefix("O:").ok_or(AuthError::KeyStorage)?;
            let entries = value.split_once('(').map_or("", |(_, entries)| entries);
            !entries.is_empty()
                && entries.trim_end_matches(')').split(")(").all(|entry| {
                    let who = entry.rsplit(';').next().unwrap_or_default();
                    who == owner || who == "SY"
                })
        } else {
            value == sddl(directory)
        };
        if private { Ok(()) } else { Err(AuthError::KeyStorage) }
    }

    /// One part of a file's security descriptor as SDDL text: 1 its owner, 4 its DACL.
    fn security_text(path: &Path, part: u32) -> Result<String, AuthError> {
        let path = wide(path)?;
        let mut needed = 0;
        // SAFETY: size probe writes only needed; no descriptor buffer supplied.
        unsafe {
            GetFileSecurityW(path.as_ptr(), part, ptr::null_mut(), 0, &mut needed);
        }
        if needed == 0 || needed > 65536 {
            return Err(AuthError::KeyStorage);
        }
        // DWORD-aligned storage for the self-relative security descriptor.
        let mut descriptor = vec![0u32; (needed as usize).div_ceil(4)];
        let mut text = ptr::null_mut();
        let mut length = 0;
        // SAFETY: adequate aligned buffer, bounded by the successful size probe.
        // The string allocation is read using its returned length and freed once.
        unsafe {
            if GetFileSecurityW(
                path.as_ptr(),
                part,
                descriptor.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
                || ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    descriptor.as_ptr().cast(),
                    1,
                    part,
                    &mut text,
                    &mut length,
                ) == 0
            {
                return Err(AuthError::KeyStorage);
            }
            let value = String::from_utf16_lossy(std::slice::from_raw_parts(text, length as usize));
            LocalFree(text.cast());
            Ok(value.trim_end_matches('\0').to_owned())
        }
    }
}

#[cfg(not(any(windows, unix)))]
fn private_permissions(_: &Path, _: bool) -> Result<(), AuthError> {
    Err(AuthError::KeyStorage)
}

#[cfg(not(any(windows, unix)))]
fn create_directory(_: &Path) -> io::Result<()> {
    Err(io::Error::other(AuthError::KeyStorage))
}

#[cfg(not(any(windows, unix)))]
fn create_file(_: &Path) -> Result<File, AuthError> {
    Err(AuthError::KeyStorage)
}

#[cfg(test)]
#[path = "../tests/support/auth_wire.rs"]
mod wire_tests;

#[cfg(all(test, windows))]
mod app_folder_tests {
    use super::*;

    #[test]
    fn a_folder_holding_only_launcher_json_is_remade_private_and_keeps_the_file() {
        let app = std::env::temp_dir().join(format!("osfr-app-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&app);
        fs::create_dir(&app).unwrap();
        fs::write(app.join("launcher.json"), b"{\"host\":true}").unwrap();
        assert!(
            private_directory(&app).is_err(),
            "an ordinary folder is not private"
        );
        remake_prefs_only_folder(&app).unwrap();
        private_directory(&app).unwrap();
        assert_eq!(
            fs::read(app.join("launcher.json")).unwrap(),
            b"{\"host\":true}"
        );

        // Anything else inside refuses and leaves the folder alone.
        let other = app.with_extension("other");
        let _ = fs::remove_dir_all(&other);
        fs::create_dir(&other).unwrap();
        fs::write(other.join("launcher.json"), b"{}").unwrap();
        fs::write(other.join("key.ed25519"), b"x").unwrap();
        assert!(remake_prefs_only_folder(&other).is_err());
        assert!(other.join("key.ed25519").is_file() && other.join("launcher.json").is_file());
        fs::remove_dir_all(&app).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }
}
