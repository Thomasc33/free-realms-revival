//! Explicitly local native character creation/selection service. The fixed
//! legacy client key is read from a private file, never embedded in this binary.
use osfr_tools::trace;

use osfr_tools::{
    account::{AccountFlags, SlotPolicy},
    account_store::{AccountStore, AccountStoreLock, STAFF_LOCK_WAIT},
    identity::Resources,
    linked_identity::{LinkedIdentities, Login, Policy, Recorded, STATEMENT_BYTES},
    login::{self, LoginConfig, LoginService, Rc4},
    login_auth::{AUTH_LIFETIME, Enrollment, LoginAuth, LoginFailures, failure_key, login_handle_hash},
    mods::{basics, named},
    net_policy::{Admission, Bucket, IpLimiter},
    session::{clock_reflect, decode_controls},
    soe::{
        CUMULATIVE_ACK, Codec, RELIABLE_DATA, RELIABLE_FRAGMENT, ReliableReceiver, SELECTIVE_ACK,
    },
    soe_send::{ReliableSender, SendError, SenderConfig},
};
use ed25519_dalek::{Signer, SigningKey};
use osfr_tools::account_store::AccountRole;
use serde_json::json;
use std::{
    collections::{BTreeSet, HashMap},
    env, fs, io,
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

struct Options {
    bind: SocketAddr,
    identity: PathBuf,
    state: PathBuf,
    account_store: PathBuf,
    key: Vec<u8>,
    handoff_key: Vec<u8>,
    gateway: String,
    /// L075: `--advertise`, the public gateway address handed to every non-loopback player of a
    /// port-forwarded or hosted realm (`--allow-public`); loopback players get `gateway`.
    advertise: Option<String>,
    session: String,
    ticket: String,
    max_characters: u32,
    underage: bool,
    open_chat: bool,
    seconds: u64,
    trace_file: Option<PathBuf>,
    /// Accept a private-network bind and peers (Security Model L1).
    allow_lan: bool,
    authenticated: bool,
    auth_bind: SocketAddr,
    server_id: Option<[u8; 32]>,
    /// L070: a valid proof for an unclaimed handle claims an account (`--open-enrollment`, or
    /// only the handles in `--enroll-handles`), up to `--max-accounts` (default 64).
    open_enrollment: bool,
    enroll_handles: Option<BTreeSet<String>>,
    max_accounts: usize,
    /// `--new-accounts-per-address`: how many new accounts one address may make at once.
    new_accounts: u8,
    /// L077: the realm's listing key (a 32-byte Ed25519 seed); the broker then proves the realm to the
    /// server browser directory (AUTH2 type 3). Without it the broker refuses listing checks.
    listing_key_file: Option<PathBuf>,
    /// The look packs players are offered (`mods::pack_list`).
    mod_list: Option<PathBuf>,
    mods: Vec<PathBuf>,
    /// L078: the role open enrollment gives a new account (player, tester or builder).
    new_account_role: AccountRole,
    tables: Resources,
    /// The optional shared ID (`linked_identity`): `--shared-id ignore` (the default), `accept` or `require`, and the
    /// issuer's public keys.
    shared_id: Policy,
    shared_id_keys: Option<PathBuf>,
    /// Stop when standard input ends (`osfr_tools::supervised`).
    stop_with_stdin: bool,
}
impl Options {
    fn parse(
        mut args: impl Iterator<Item = String>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut bind = "127.0.0.1:20042".parse::<SocketAddr>()?;
        let (
            mut resources,
            mut identity,
            mut state,
            mut account_store,
            mut key_file,
            mut handoff_key_file,
            mut gateway,
        ) = (None, None, None, None, None, None, None);
        let mut listing_key_file = None;
        let mut mod_list = None;
        let (mut shared_id, mut shared_id_keys) = (Policy::Ignore, None);
        let mut new_account_role = AccountRole::Player;
        let (mut session, mut ticket, mut seconds, mut trace_file) = (
            "local-session".to_owned(),
            login::DEFAULT_GATEWAY_TICKET.to_owned(),
            0,
            None,
        );
        let (mut max_characters, mut underage, mut open_chat) = (6, false, true);
        let (mut allow_lan, mut allow_public, mut advertise) = (false, false, None);
        let mut stop_with_stdin = false;
        let mut auth_bind: SocketAddr = "127.0.0.1:20043".parse()?;
        let mut server_id_file = None;
        let (mut open_enrollment, mut enroll_handles, mut max_accounts) = (false, None, 64);
        let mut new_accounts = NEW_ACCOUNTS;
        let mut mods = Vec::new();
        while let Some(flag) = args.next() {
            if flag == "--allow-lan" {
                allow_lan = true;
                continue;
            }
            if flag == "--allow-public" {
                (allow_lan, allow_public) = (true, true);
                continue;
            }
            if flag == "--stop-with-stdin" {
                stop_with_stdin = true;
                continue;
            }
            if flag == "--open-enrollment" {
                open_enrollment = true;
                continue;
            }
            let value = args.next().ok_or("missing login option value")?;
            match flag.as_str() {
                "--bind" => bind = value.parse()?,
                "--resources" => resources = Some(PathBuf::from(value)),
                "--identity" => identity = Some(PathBuf::from(value)),
                "--state" => state = Some(PathBuf::from(value)),
                "--account-store" => account_store = Some(PathBuf::from(value)),
                "--auth-bind" => auth_bind = value.parse()?,
                "--server-id-file" => server_id_file = Some(PathBuf::from(value)),
                "--key-file" => key_file = Some(PathBuf::from(value)),
                "--handoff-key-file" => handoff_key_file = Some(PathBuf::from(value)),
                "--gateway" => gateway = Some(value),
                "--advertise" => advertise = Some(value),
                "--listing-key-file" => listing_key_file = Some(PathBuf::from(value)),
                "--mod-list" => mod_list = Some(PathBuf::from(value)),
                "--mod" => mods.push(PathBuf::from(value)),
                "--new-account-role" => {
                    new_account_role = match AccountRole::parse(&value) {
                        Some(role @ (AccountRole::Player | AccountRole::Tester | AccountRole::Builder)) => role,
                        _ => return Err("--new-account-role takes player, tester or builder".into()),
                    }
                }
                "--shared-id" => {
                    shared_id = Policy::parse(&value).ok_or("--shared-id takes ignore, accept or require")?
                }
                "--shared-id-keys" => shared_id_keys = Some(PathBuf::from(value)),
                "--session" => session = value,
                "--ticket" => ticket = value,
                "--max-characters" => max_characters = value.parse()?,
                "--underage" => underage = value.parse()?,
                "--open-chat" => open_chat = value.parse()?,
                "--seconds" => seconds = value.parse()?,
                "--trace" => trace_file = Some(PathBuf::from(value)),
                "--enroll-handles" => enroll_handles = Some(handle_list(&value)?),
                "--max-accounts" => max_accounts = value.parse()?,
                "--new-accounts-per-address" => {
                    new_accounts = value.parse().ok().filter(|n| (1..=50).contains(n))
                        .ok_or("--new-accounts-per-address takes a number from 1 to 50")?
                }
                _ => return Err(format!("unknown login option {flag}").into()),
            }
        }
        if !osfr_tools::net_policy::bind_allowed(bind.ip(), allow_lan, allow_public) {
            return Err("login binds loopback, a private-network IP with --allow-lan, or 0.0.0.0 with --allow-public".into());
        }
        // L075: the advertised address is where players outside reach the gateway (the router's
        // public IP or the host's); it must be a real unicast address.
        if let Some(public) = &advertise {
            let ip = public
                .parse::<SocketAddr>()
                .map_err(|_| "invalid --advertise address (IP:port)")?
                .ip();
            if !allow_public || ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
                return Err("--advertise takes a unicast IP:port and needs --allow-public".into());
            }
        }
        // L053: every client is sent the gateway address; loopback, or a private/VPN one with --allow-lan.
        if let Some(gateway) = &gateway {
            let ip = gateway
                .parse::<SocketAddr>()
                .map_err(|_| "invalid --gateway address")?
                .ip();
            if !osfr_tools::net_policy::allowed(ip, allow_lan) {
                return Err("login hands players to a loopback gateway, or a private-network one with --allow-lan".into());
            }
        }
        let authenticated = account_store.is_some();
        // Security Model decision 2 (2026-10-16): the broker may listen on the
        // VPN address under the same rule as the UDP binds; public stays closed.
        if !osfr_tools::net_policy::bind_allowed(auth_bind.ip(), allow_lan, allow_public) {
            return Err(
                "credential broker binds loopback, a private-network IP with --allow-lan, or 0.0.0.0 with --allow-public".into(),
            );
        }
        open_enrollment |= enroll_handles.is_some();
        if open_enrollment && !authenticated {
            return Err("enrollment needs --account-store".into());
        }
        if shared_id != Policy::Ignore && !authenticated {
            return Err("a shared ID needs --account-store".into());
        }
        if !authenticated && (!bind.ip().is_loopback() || server_id_file.is_some()) {
            return Err(
                "non-loopback login requires --account-store; server ID requires it too".into(),
            );
        }
        let server_id = if authenticated {
            let bytes =
                fs::read(server_id_file.ok_or("--server-id-file required with --account-store")?)?;
            Some(
                bytes
                    .try_into()
                    .map_err(|_| "server ID file must contain exactly 32 bytes")?,
            )
        } else {
            None
        };
        let key_path = key_file.ok_or("--key-file required")?;
        let key = fs::read(&key_path)?;
        Rc4::new(&key)?;
        let handoff_key = fs::read(handoff_key_file.ok_or("--handoff-key-file required")?)?;
        if handoff_key.len() < 16 {
            return Err("handoff key must contain at least 16 bytes".into());
        }
        let identity = identity.ok_or("--identity required")?;
        Ok(Self {
            bind,
            tables: Resources::load(&resources.ok_or("--resources required")?)?,
            state: state.unwrap_or_else(|| identity.with_extension("state.json")),
            account_store: account_store
                .unwrap_or_else(|| identity.with_extension("accounts.json")),
            identity,
            key,
            handoff_key,
            gateway: gateway.ok_or("--gateway required")?,
            advertise,
            session,
            ticket,
            max_characters,
            underage,
            open_chat,
            seconds,
            trace_file,
            allow_lan,
            authenticated,
            auth_bind,
            listing_key_file,
            mod_list,
            mods,
            new_account_role,
            shared_id,
            shared_id_keys,
            stop_with_stdin,
            server_id,
            open_enrollment,
            enroll_handles,
            max_accounts,
            new_accounts,
        })
    }
    fn service(&self) -> io::Result<LoginService> {
        self.service_for(&self.session, IpAddr::from([127, 0, 0, 1]))
    }
    fn service_for(&self, handle: &str, peer: IpAddr) -> io::Result<LoginService> {
        LoginService::new(
            // Loaded once at the start: this runs for strangers' handshakes too.
            self.tables.clone(),
            LoginConfig {
                identity_file: self.identity.clone(),
                legacy_save_file: self.state.clone(),
                account_store_file: self.account_store.clone(),
                gateway_address: gateway_for(&self.gateway, self.advertise.as_deref(), peer),
                local_session: handle.to_owned(),
                gateway_ticket: self.ticket.clone(),
                handoff_key: self.handoff_key.clone(),
                max_characters: self.max_characters,
                underage: self.underage,
                open_chat: self.open_chat,
            },
        )
    }
}

/// Type 2: nonce, public key and signature. Type 5 is type 2 with the issuer's statement behind it.
const PROOF_BYTES: usize = 134;
/// (R) New accounts one address may make at once, unless the host says otherwise. Then one more
/// every `NEW_ACCOUNT_EVERY`.
const NEW_ACCOUNTS: u8 = 3;
const NEW_ACCOUNT_EVERY: Duration = Duration::from_secs(20 * 60);
/// (R) Names that are not on the host's list, tried from one address, before it has to wait.
const WRONG_NAMES: f64 = 10.0;
/// Refused tries whose reason is kept, each for as long as a challenge lives.
const MAX_HELD: usize = 256;
const MAX_BODY: usize = PROOF_BYTES + STATEMENT_BYTES;

// (R) Launcher-only AUTH2 broker. Fixed 69-byte replies never echo credentials; only the list of
// look packs (type 4), the same for everyone, is longer.
// One request/connection, at most MAX_BODY bytes and 16 sockets, 3 s total.
struct BrokerPeer {
    stream: TcpStream,
    ip: IpAddr,
    started: Instant,
    input: Vec<u8>,
    reply: Option<Vec<u8>>,
    written: usize,
}

struct Broker {
    listener: TcpListener,
    peers: Vec<BrokerPeer>,
    auth: LoginAuth,
    server_id: [u8; 32],
    limits: LoginFailures,
    ips: IpLimiter,
    native_ips: IpLimiter,
    global: Bucket,
    /// The same two for what a launcher asks about mods at each start (types 9 and 10), so that it
    /// takes nothing from the player's logins.
    mod_ips: IpLimiter,
    mod_global: Bucket,
    allow_lan: bool,
    /// L075: a wildcard broker bind (`--allow-public`) admits every peer.
    bind: IpAddr,
    enrollment: Option<Enrollment>,
    /// New accounts per address, so that one peer cannot fill the account cap. Only on a server
    /// without a list of names: with one, the list keeps the accounts few.
    claims: IpLimiter,
    /// Tries with a new name that did not get in, per address, on a server with a list. A name on the
    /// list is all it takes to get in, so somebody may guess them. Every try is charged before the name
    /// or the signature is looked at, and given back only when it got in: so the count does not tell
    /// which names are listed. Over the limit every new name waits, a right one too, with the same
    /// answer; a name that has an account already still answers differently.
    /// Friends can mistype several times, and guessing on is as slow as it was: one in 20 minutes.
    wrong_names: IpLimiter,
    /// The tries that had to wait: their nonce, when they came and when the next one may pass. Only who
    /// made the try knows its nonce, so others at that address are not told.
    held: Vec<([u8; 32], Instant, Instant)>,
    /// The host reads of it once per address and `NEW_ACCOUNT_EVERY`.
    held_told: IpLimiter,
    /// L077: signs listing checks for the server browser directory.
    listing: Option<SigningKey>,
    /// `--mod-list`: the look packs this server uses, as checked JSON (`mods::pack_list`).
    mods: Vec<u8>,
    /// `--mod`, as for the gateway: the new things of those mods (`mods::sent_things`), and which of
    /// them have files for the client (`mods::packs`).
    things: Vec<u8>,
    packs: Vec<(u32, String)>,
    shared_ids: LinkedIdentities,
    /// The last new account could not be saved.
    unsaved: bool,
}

impl Broker {
    fn new(options: &Options) -> io::Result<Self> {
        let server_id = options
            .server_id
            .ok_or_else(|| io::Error::other("missing server ID"))?;
        let listener = TcpListener::bind(options.auth_bind)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            peers: Vec::new(),
            auth: LoginAuth::new(server_id),
            server_id,
            limits: LoginFailures::default(),
            // (R) Stricter than failure-only: all broker connections count,
            // including success and malformed frames. Shared NAT/tunnel budget.
            ips: IpLimiter::new(20.0 / 60.0, 20.0, 1024),
            native_ips: IpLimiter::new(20.0 / 60.0, 20.0, 1024),
            mod_ips: IpLimiter::new(20.0 / 60.0, 20.0, 1024),
            mod_global: Bucket::full(20.0, Instant::now()),
            global: Bucket::full(20.0, Instant::now()),
            allow_lan: options.allow_lan,
            bind: options.auth_bind.ip(),
            enrollment: options.open_enrollment.then(|| Enrollment {
                handles: options.enroll_handles.clone(),
                max_accounts: options.max_accounts,
                role: options.new_account_role,
                // The same new-account settings as login's own account creation (login.rs).
                flags: AccountFlags {
                    underage: options.underage,
                    open_chat: options.open_chat,
                    ..AccountFlags::NEW_ACCOUNT
                },
                slots: SlotPolicy {
                    max_characters: options.max_characters,
                },
            }),
            claims: IpLimiter::new(1.0 / NEW_ACCOUNT_EVERY.as_secs_f64(), options.new_accounts.into(), 1024),
            wrong_names: IpLimiter::new(1.0 / NEW_ACCOUNT_EVERY.as_secs_f64(), WRONG_NAMES, 1024),
            held: Vec::new(),
            held_told: IpLimiter::new(1.0 / NEW_ACCOUNT_EVERY.as_secs_f64(), 1.0, 1024),
            listing: match &options.listing_key_file {
                Some(path) => Some(SigningKey::from_bytes(
                    &fs::read(path)?
                        .try_into()
                        .map_err(|_| io::Error::other("listing key must be 32 bytes"))?,
                )),
                None => None,
            },
            mods: match &options.mod_list {
                Some(path) => osfr_tools::mods::pack_list(&fs::read(path)?)?,
                None => Vec::new(),
            },
            things: osfr_tools::mods::sent_things(&options.mods)?,
            packs: osfr_tools::mods::packs(&options.mods)?,
            unsaved: false,
            shared_ids: LinkedIdentities::open(
                options.shared_id,
                options.shared_id_keys.as_deref(),
                options.account_store.with_extension("shared-ids.json"),
            )?,
        })
    }

    /// Type 4 asks for the look packs: 1, a u32 length and the JSON list. Type 9 asks for the new
    /// things, in the same way. A server without any, or an older one, gives the usual refusal, which
    /// the launcher reads as none.
    fn reply(&mut self, path: &std::path::Path, body: &[u8], peer: IpAddr, now: Instant) -> Vec<u8> {
        let asked = match body {
            b"AUTH2\x04\0\0\0\0" => &self.mods,
            b"AUTH2\x09\0\0\0\0" => &self.things,
            _ => &Vec::new(),
        };
        if !asked.is_empty() {
            return [&[1][..], &(asked.len() as u32).to_le_bytes(), asked].concat();
        }
        self.answer(path, body, peer, now).to_vec()
    }

    fn answer(
        &mut self,
        path: &std::path::Path,
        body: &[u8],
        peer: IpAddr,
        now: Instant,
    ) -> [u8; 69] {
        let mut reply = [0; 69];
        let result = (|| -> Option<()> {
            if body.get(..5)? != b"AUTH2" {
                return None;
            }
            let store = AccountStore::load(path).ok()?;
            match *body.get(5)? {
                1 => {
                    let length = u32::from_le_bytes(body.get(6..10)?.try_into().ok()?) as usize;
                    if !(3..=32).contains(&length) || body.len() != 10 + length {
                        return None;
                    }
                    let handle = std::str::from_utf8(body.get(10..)?).ok()?;
                    let hash = failure_key(&login_handle_hash(handle).ok()?, peer);
                    if !self.limits.allow(hash, now) {
                        return None;
                    }
                    let nonce = self.auth.issue_challenge(&store, handle, now).ok()?;
                    reply[1..33].copy_from_slice(&self.server_id);
                    reply[33..65].copy_from_slice(&nonce);
                    reply[65..69].copy_from_slice(&60u32.to_le_bytes());
                }
                kind @ (2 | 5) => {
                    let statement = body.get(PROOF_BYTES..).filter(|_| kind == 5);
                    if body.len() != PROOF_BYTES + statement.map_or(0, |_| STATEMENT_BYTES) {
                        return None;
                    }
                    let nonce = &body[6..38];
                    let hash = self.auth.challenge_hash(nonce)?;
                    let tries = failure_key(&hash, peer);
                    if !self.limits.allow(tries, now) {
                        self.auth.discard_challenge(nonce);
                        return None;
                    }
                    let (key, signature) = (&body[38..70], &body[70..PROOF_BYTES]);
                    let account = store.account_id_by_login_hash(&hash);
                    let admin = account.and_then(|id| store.account_role(id)) == Some(AccountRole::Admin);
                    let login = Login { server_id: &self.server_id, public_key: key, nonce };
                    let time = unix_now();
                    let shared_id = match self.shared_ids.check(statement, &login, account, admin, time) {
                        Ok(shared_id) => shared_id,
                        Err(reason) => {
                            self.auth.discard_challenge(nonce);
                            eprintln!("{}", json!({"event":"shared_id_refused","reason":format!("{reason:?}")}));
                            return None;
                        }
                    };
                    let verified = match &self.enrollment {
                        Some(enrollment) if account.is_none() => {
                            let passes = match &enrollment.handles {
                                None => self.claims.allow(peer, now),
                                Some(_) => self.wrong_names.allow(peer, now),
                            };
                            if !passes {
                                // On a full server waiting would not help.
                                if store.account_ids().count() < enrollment.max_accounts {
                                    let listed = enrollment.handles.is_some();
                                    let limit = if listed { &self.wrong_names } else { &self.claims };
                                    let wait = limit.wait(&peer, now).unwrap_or(NEW_ACCOUNT_EVERY);
                                    if self.held.len() >= MAX_HELD {
                                        self.held.remove(0);
                                    }
                                    self.held.push((nonce.try_into().ok()?, now, now + wait));
                                    if self.held_told.allow(peer, now) {
                                        eprintln!("{}", json!({"event":"new_account_held","listed":listed}));
                                    }
                                }
                                self.auth.discard_challenge(nonce);
                                return None;
                            }
                            // A claim writes the store: one load-modify-save under its lock,
                            // waiting no longer than a staff write (L042).
                            let lock = AccountStoreLock::acquire_within(path, STAFF_LOCK_WAIT);
                            // Only busy is no trouble with the disk.
                            self.unsaved = lock.as_ref().is_err_and(|error| !matches!(error.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::WouldBlock));
                            // Without the store nobody was turned away: the try does not count.
                            let limit = if enrollment.handles.is_some() { &mut self.wrong_names } else { &mut self.claims };
                            let opened = lock.ok().and_then(|lock| Some((lock, AccountStore::load(path).ok()?)));
                            let Some((_lock, mut store)) = opened else {
                                limit.give_back(&peer);
                                return None;
                            };
                            let result = self.auth.verify_or_enroll(
                                &mut store, nonce, key, signature, now, enrollment,
                            );
                            if let Ok((_, Some(id))) = &result {
                                let saved = store.save(path);
                                self.unsaved = saved.is_err();
                                if self.unsaved {
                                    limit.give_back(&peer);
                                    return None;
                                }
                                eprintln!(
                                    "{}",
                                    json!({"event":"account_enrolled","account_id":id,"peer":peer.to_string()})
                                );
                            }
                            if result.is_ok() && enrollment.handles.is_some() {
                                limit.give_back(&peer);
                            }
                            result.map(|(token, claimed)| (token, claimed.or(account)))
                        }
                        _ => self.auth.verify(&store, nonce, key, signature, now).map(|token| (token, account)),
                    };
                    match verified {
                        Ok((token, account)) => {
                            self.limits.succeeded(&tries);
                            if let (Some(shared_id), Some(account)) = (shared_id, account) {
                                match self.shared_ids.record(&shared_id, account, time) {
                                    Ok(Recorded::New) => eprintln!("{}", json!({"event":"shared_id_linked","account_id":account})),
                                    Ok(Recorded::Known) => {}
                                    Ok(Recorded::KnownUnsaved(kind)) => {
                                        eprintln!("{}", json!({"event":"shared_id_save_failed","new":false,"error":kind.to_string()}));
                                    }
                                    // Without the link, "one account for each" would not hold for this player.
                                    Err(error) => {
                                        eprintln!("{}", json!({"event":"shared_id_save_failed","new":true,"error":error.kind().to_string()}));
                                        if self.shared_ids.policy() == Policy::Require {
                                            return None;
                                        }
                                    }
                                }
                            }
                            reply[1..33].copy_from_slice(token.as_bytes());
                        }
                        Err(_) => {
                            self.limits.failed(tries, now);
                            return None;
                        }
                    }
                }
                // L077: the directory's listing check: sign its nonce with the listing key.
                3 => {
                    let nonce = body.get(6..38).filter(|_| body.len() == 38)?;
                    let key = self.listing.as_ref()?;
                    reply[1..65].copy_from_slice(&listing_proof(key, &self.server_id, nonce));
                }
                // A launcher names the packs it has put into the client that will use this token.
                10 if (38..=38 + 4 * basics::MAX_NAMED).contains(&body.len()) && body.len() % 4 == 2 => {
                    let named: Vec<u32> =
                        body[38..].chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                    let ids = self.packs.iter().filter(|(mark, _)| named.contains(mark)).map(|(_, id)| id.clone());
                    self.auth.name_packs(&body[6..38], ids.collect())?;
                }
                // A launcher asks, with the token it got or after a refusal with the nonce of that try, why the game would
                // not get in: 1 banned, then until when (Unix seconds), 2 this server cannot save, 3 too many new accounts
                // from this address, then the minutes to wait. A refusal itself gives no reason, because launchers up to
                // 0.6.1 take one for a damaged reply. Those up to 0.7.1 send zeros after a refusal and never read a 3.
                11 if body.len() == 38 => {
                    let account = self.auth.account(&body[6..38]);
                    let sanctions = account.map(|id| store.sanctions(id)).unwrap_or_default();
                    let held = self.held.iter().find(|(nonce, ..)| nonce == &body[6..38]);
                    if let Some((_, _, until)) = held {
                        let minutes = until.saturating_duration_since(now).as_secs().div_ceil(60).max(1);
                        reply[1] = 3;
                        reply[2..6].copy_from_slice(&(minutes as u32).to_le_bytes());
                    } else if let Some(until) = sanctions.banned_until.filter(|_| sanctions.banned(unix_now())) {
                        reply[1] = 1;
                        reply[2..10].copy_from_slice(&until.to_le_bytes());
                    } else if (account.is_some() || self.unsaved) && !can_save(path) {
                        reply[1] = 2;
                    }
                }
                // A launcher asks whether a shared ID is wanted: 1 it may show one, 2 it must.
                6 if body[6..] == [0; 4] => reply[1] = self.shared_ids.policy().wire()?,
                _ => return None,
            }
            Some(())
        })();
        if result.is_some() {
            reply[0] = 1;
        } else {
            eprintln!(
                "{}",
                json!({"event":"auth_refused","reason":"invalid_credentials"})
            );
        }
        reply
    }

    /// Every connection was counted as a login when it came in. One about mods is counted as such
    /// instead, and refused when there were too many of those: then it stays a login, too.
    fn admits_kind(&mut self, body: &[u8], peer: IpAddr, now: Instant) -> bool {
        if !matches!(body, [b'A', b'U', b'T', b'H', b'2', 9 | 10 | 11, ..]) {
            return true;
        }
        let admitted = self.mod_ips.allow(peer, now) && self.mod_global.take(1.0, 2.0, 20.0, now);
        if admitted {
            self.ips.give_back(&peer);
            self.global.give_back();
        }
        admitted
    }

    fn poll(&mut self, path: &std::path::Path, now: Instant) {
        self.auth.expire(now);
        self.held.retain(|(_, came, _)| now.saturating_duration_since(*came) < AUTH_LIFETIME);
        // Bounded accepts, reads and writes keep a trickling TCP peer off SOE's clock.
        for _ in 0..8 {
            match self.listener.accept() {
                Ok((stream, address)) => {
                    // Peers pass the bind rule; the per-IP and global buckets
                    // below apply to every peer, loopback included.
                    if !osfr_tools::net_policy::admits(self.bind, address.ip(), self.allow_lan)
                        || self.peers.len() >= 16
                    {
                        continue;
                    }
                    if stream.set_nonblocking(true).is_err() {
                        continue;
                    }
                    let admitted =
                        self.ips.allow(address.ip(), now) && self.global.take(1.0, 2.0, 20.0, now);
                    self.peers.push(BrokerPeer {
                        stream,
                        ip: address.ip(),
                        started: now,
                        input: Vec::new(),
                        written: 0,
                        reply: if admitted { None } else { Some(vec![0; 69]) },
                    });
                }
                // Nothing waiting, or a peer that reset before it was accepted: neither may
                // stop the login server.
                Err(_) => break,
            }
        }
        let mut index = 0;
        while index < self.peers.len() {
            let mut peer = self.peers.swap_remove(index);
            if now.saturating_duration_since(peer.started) >= Duration::from_secs(3) {
                continue;
            }
            if peer.reply.is_none() {
                let mut buffer = [0; MAX_BODY + 4];
                let remaining = buffer.len() - peer.input.len();
                match peer.stream.read(&mut buffer[..remaining]) {
                    Ok(0) => continue,
                    Ok(n) => peer.input.extend_from_slice(&buffer[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => continue,
                }
                if let Some(length) = osfr_tools::le::u32(&peer.input, 0) {
                    let length = length as usize;
                    if !(10..=MAX_BODY).contains(&length) || peer.input.len() > length + 4 {
                        peer.reply = Some(vec![0; 69]);
                    } else if peer.input.len() == length + 4 {
                        let body = &peer.input[4..];
                        peer.reply = Some(if self.admits_kind(body, peer.ip, now) {
                            self.reply(path, body, peer.ip, now)
                        } else {
                            vec![0; 69]
                        });
                    }
                }
            }
            if let Some(reply) = &peer.reply {
                match peer.stream.write(&reply[peer.written..]) {
                    Ok(0) => continue,
                    Ok(n) => peer.written += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => continue,
                }
                if peer.written == reply.len() {
                    continue;
                }
            }
            self.peers.insert(index, peer);
            index += 1;
        }
    }
}

/// Whether a small file can be written beside the accounts. A full disk ends every visit at the first save, so the
/// player hears of it before the game opens.
fn can_save(accounts: &std::path::Path) -> bool {
    let trial = accounts.with_extension("trial.tmp");
    let written = fs::File::create(&trial).and_then(|mut file| {
        file.write_all(&[1; 16 * 1024])?; // (R) more than a save needs at once
        file.sync_all()
    });
    let _ = fs::remove_file(trial);
    written.is_ok()
}

/// L070 `--enroll-handles`: one handle per line; blank lines and `#` comments are skipped, and
/// a malformed handle stops the start rather than being silently dropped.
fn handle_list(path: &str) -> Result<BTreeSet<String>, Box<dyn std::error::Error>> {
    let mut handles = BTreeSet::new();
    for line in fs::read_to_string(path)?.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        login_handle_hash(line).map_err(|_| format!("invalid handle {line:?} in {path}"))?;
        handles.insert(line.to_owned());
    }
    Ok(handles)
}

/// Parse the existing two-string native login before consuming a Session token.
fn native_session(bytes: &[u8]) -> io::Result<&[u8]> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "invalid credentials");
    if bytes.first() != Some(&1) {
        return Err(bad());
    }
    let mut offset = 1usize;
    let mut session = &[][..];
    for (index, bound) in [1024, 4096].into_iter().enumerate() {
        let raw = bytes.get(offset..offset + 4).ok_or_else(bad)?;
        let length = u32::from_le_bytes(raw.try_into().map_err(|_| bad())?) as usize;
        if length > bound {
            return Err(bad());
        }
        offset += 4;
        let end = offset.checked_add(length).ok_or_else(bad)?;
        let value = bytes.get(offset..end).ok_or_else(bad)?;
        std::str::from_utf8(value).map_err(|_| bad())?;
        if index == 0 {
            session = value;
        }
        offset = end;
    }
    if offset != bytes.len() {
        return Err(bad());
    }
    Ok(session)
}

fn handle_login_request(handle: &str) -> Vec<u8> {
    let mut out = vec![1];
    out.extend((handle.len() as u32).to_le_bytes());
    out.extend(handle.as_bytes());
    out.extend(0u32.to_le_bytes());
    out
}

#[derive(PartialEq, Eq)]
struct Request {
    id: u32,
    crc: u8,
    buffer: usize,
}
impl Request {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 25 || bytes[..2] != [0, 1] || &bytes[14..] != b"LoginUdp_6\0" {
            return None;
        }
        let crc = u32::from_be_bytes(bytes[2..6].try_into().ok()?);
        let buffer = u32::from_be_bytes(bytes[10..14].try_into().ok()?) as usize;
        if crc == 0 || crc > 4 || !(64..=65507).contains(&buffer) {
            return None;
        }
        Some(Self {
            id: u32::from_be_bytes(bytes[6..10].try_into().ok()?),
            crc: crc.min(2) as u8,
            buffer: buffer.min(512),
        })
    }
    fn response(&self, seed: u32) -> Vec<u8> {
        let mut out = vec![0, 2];
        out.extend(self.id.to_be_bytes());
        out.extend(seed.to_be_bytes());
        // Login compression disabled: both encryption-method transport flags 0.
        // Application RC4 remains enabled, as it is hardcoded in this client.
        out.extend([self.crc, 0, 0]);
        out.extend((self.buffer as u32).to_be_bytes());
        out.extend(3u32.to_be_bytes());
        out
    }
}

/// (R) Login requests per session: a second's refill, and the burst.
const REQUESTS: (f64, f64) = (5.0, 60.0);
/// (R) Login slots, and how many of them one address may hold.
const SLOTS: (usize, usize) = (32, 8);

struct Session {
    peer: SocketAddr,
    request: Request,
    response: Vec<u8>,
    codec: Codec,
    receiver: ReliableReceiver,
    sender: ReliableSender,
    service: LoginService,
    rx: Rc4,
    tx: Rc4,
    last: Instant,
    sent: u64,
    received: u64,
    trace: Option<trace::Trace>,
    principal: Option<(u64, String)>,
    born: Instant,
    packets: Bucket,
    /// Requests, each of which reads the account store and writes a log line. The real client
    /// sends one per click on the character screens.
    requests: Bucket,
}
impl Session {
    fn new(
        peer: SocketAddr,
        request: Request,
        options: &Options,
        seed: u32,
        trace: Option<trace::Trace>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let codec = Codec::new(seed, request.crc, false, login::MAX_LOGIN_MESSAGE + 1)?;
        let sender = ReliableSender::new(
            codec.clone(),
            SenderConfig {
                datagram_limit: request.buffer,
                window: 32,
                max_message: login::MAX_LOGIN_MESSAGE + 1,
                max_queued_bytes: 256 * 1024,
                retry_ms: 250,
                max_retries: 40,
            },
        )?;
        let response = request.response(seed);
        Ok(Self {
            peer,
            request,
            response,
            codec,
            receiver: ReliableReceiver::new(0, 128, login::MAX_LOGIN_MESSAGE + 1, 128 * 1024)?,
            sender,
            service: options.service_for(&options.session, peer.ip())?,
            rx: Rc4::new(&options.key)?,
            tx: Rc4::new(&options.key)?,
            last: Instant::now(),
            sent: 0,
            received: 0,
            trace,
            principal: None,
            born: Instant::now(),
            packets: Bucket::full(256.0, Instant::now()),
            requests: Bucket::full(REQUESTS.1, Instant::now()),
        })
    }
    fn send(&mut self, socket: &UdpSocket, bytes: &[u8]) -> io::Result<()> {
        socket.send_to(bytes, self.peer)?;
        self.sent += 1;
        if let Some(trace) = &self.trace {
            let opcode = bytes
                .get(..2)
                .map(|raw| u16::from_be_bytes([raw[0], raw[1]]));
            let decoded = self.codec.decode(bytes).ok();
            trace.record(json!({
                "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                "direction":"out",
                "transport":{"soe_opcode":decoded.as_ref().map_or(opcode, |packet| Some(packet.opcode)),
                    "soe_name":decoded.as_ref().map_or_else(|| opcode.map(trace::transport_name), |packet| Some(trace::transport_name(packet.opcode))),
                    "reliable_seq":decoded.as_ref().and_then(|packet| packet.payload.get(..2)).map(|raw| u16::from_be_bytes([raw[0], raw[1]]))},
                "body_len":decoded.as_ref().map_or(bytes.len(), |packet| packet.payload.len()),
                "body_head_hex":null,"outcome":"sent"
            }))?;
        }
        Ok(())
    }
    fn handle(
        &mut self,
        socket: &UdpSocket,
        wire: &[u8],
        now: u64,
        options: &Options,
        mut broker: Option<&mut Broker>,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let packets = match decode_controls(&self.codec, wire) {
            Ok(v) => v,
            Err(error) => {
                if let Some(trace) = &self.trace {
                    trace.record(json!({
                        "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                        "direction":"in","transport":{"soe_opcode":wire.get(..2).map(|raw| u16::from_be_bytes([raw[0], raw[1]]))},
                        "body_len":wire.len(),"body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                    }))?;
                }
                return Ok(false);
            }
        };
        self.received += 1;
        for packet in packets {
            match packet.opcode {
                RELIABLE_DATA | RELIABLE_FRAGMENT => {
                    let outcome = match self.receiver.receive(&packet) {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            if let Some(trace) = &self.trace {
                                trace.record(json!({
                                    "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                    "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),
                                        "reliable_seq":packet.payload.get(..2).map(|raw| u16::from_be_bytes([raw[0], raw[1]])),"mode":if packet.opcode == RELIABLE_FRAGMENT { "fragment" } else { "complete" }},
                                    "body_len":packet.payload.len().saturating_sub(2),"body_head_hex":null,
                                    "outcome":"rejected","reason":error.to_string()
                                }))?;
                            }
                            return Err(error.into());
                        }
                    };
                    if let Some(trace) = &self.trace {
                        trace.record(json!({
                            "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                            "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),
                                "reliable_seq":packet.payload.get(..2).map(|raw| u16::from_be_bytes([raw[0], raw[1]])),
                                "mode":if packet.opcode == RELIABLE_FRAGMENT { "fragment" } else if outcome.messages.len() > 1 { "combined" } else { "complete" }},
                            "body_len":packet.payload.len().saturating_sub(2),"body_head_hex":null,
                            "outcome":if outcome.rejected_buffered.is_some() { "rejected" } else { "received" },
                            "reason":outcome.rejected_buffered.as_ref().map(|(seq, error)| format!("seq={seq}: {error}"))
                        }))?;
                    }
                    if outcome.rejected_buffered.is_some() {
                        return Err("invalid buffered login packet".into());
                    }
                    if let Some(ack) = outcome.acknowledgement {
                        let p = ack.packet();
                        self.send(socket, &self.codec.encode(p.opcode, &p.payload)?)?;
                    }
                    for message in outcome.messages {
                        let ciphertexts = match login::ciphertext_messages(&message) {
                            Ok(ciphertexts) => ciphertexts,
                            Err(error) => {
                                if let Some(trace) = &self.trace {
                                    trace.record(json!({
                                        "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                        "direction":"in","handler":"login.ciphertext_messages",
                                        "body_len":message.len(),"body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                                    }))?;
                                }
                                return Err(error.into());
                            }
                        };
                        for ciphertext in ciphertexts {
                            if !self.requests.take(1.0, REQUESTS.0, REQUESTS.1, Instant::now()) {
                                return Err("too many login requests".into());
                            }
                            let mut application = ciphertext.to_vec();
                            self.rx.apply(&mut application);
                            let result = match self.application(
                                &application,
                                options,
                                broker.as_deref_mut(),
                            ) {
                                Ok(result) => result,
                                Err(error) => {
                                    if let Some(trace) = &self.trace {
                                        trace.record(json!({
                                            "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                            "direction":"in","login_opcode":application.first(),
                                            "handler":"LoginService::handle","body_len":application.len(),
                                            "body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                                        }))?;
                                    }
                                    return Err(error.into());
                                }
                            };
                            self.last = Instant::now();
                            if let Some(trace) = &self.trace {
                                trace.record(json!({
                                    "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                    "direction":"in","login_opcode":application.first(),
                                    "handler":"LoginService::handle","body_len":application.len(),
                                    "body_head_hex":null,
                                    "outcome":if result.creation_rejection.is_some() { "rejected" } else if result.created { "created" } else if result.selected { "selected" } else { "handled" },
                                    "reason":result.creation_rejection.clone()
                                }))?;
                            }
                            println!(
                                "{}",
                                json!({"event":"login_application","opcode":application[0],"bytes":application.len(),"created":result.created,"selected":result.selected,"creation_rejection":result.creation_rejection})
                            );
                            for mut reply in result.replies {
                                if let Some(trace) = &self.trace {
                                    trace.record(json!({
                                        "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                        "direction":"out","login_opcode":reply.first(),
                                        "handler":"LoginService::handle","body_len":reply.len(),
                                        "body_head_hex":null,"outcome":"queued"
                                    }))?;
                                }
                                self.tx.apply(&mut reply);
                                self.sender
                                    .queue_message(&login::frame_ciphertext(&reply)?)?;
                            }
                        }
                    }
                }
                CUMULATIVE_ACK | SELECTIVE_ACK => match self.sender.acknowledge(&packet) {
                    Ok(()) => {
                        self.last = Instant::now();
                        if let Some(trace) = &self.trace {
                            trace.record(json!({
                                    "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                    "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                                    "body_len":packet.payload.len(),"body_head_hex":null,"outcome":"handled"
                                }))?;
                        }
                    }
                    Err(SendError::InvalidAcknowledgement) => {
                        if let Some(trace) = &self.trace {
                            trace.record(json!({
                                    "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                    "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                                    "body_len":packet.payload.len(),"body_head_hex":null,"outcome":"ignored","reason":"invalid acknowledgement"
                                }))?;
                        }
                    }
                    Err(error) => {
                        if let Some(trace) = &self.trace {
                            trace.record(json!({
                                    "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                                    "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                                    "body_len":packet.payload.len(),"body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                                }))?;
                        }
                        return Err(error.into());
                    }
                },
                6 => {
                    if packet.payload.is_empty() {
                        self.last = Instant::now();
                    }
                    if let Some(trace) = &self.trace {
                        trace.record(json!({
                            "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                            "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                            "body_len":packet.payload.len(),"body_head_hex":null,"outcome":"handled"
                        }))?;
                    }
                    self.send(socket, &[0, 6])?;
                }
                7 => {
                    if let Some(trace) = &self.trace {
                        trace.record(json!({
                            "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                            "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                            "body_len":packet.payload.len(),"body_head_hex":null,"outcome":"handled"
                        }))?;
                    }
                    if let Some(p) = clock_reflect(&packet, now, self.sent, self.received) {
                        self.last = Instant::now();
                        self.send(socket, &self.codec.encode(p.opcode, &p.payload)?)?;
                    }
                }
                5 => {
                    if let Some(trace) = &self.trace {
                        trace.record(json!({
                            "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                            "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                            "body_len":packet.payload.len(),"body_head_hex":null,
                            "outcome":if packet.payload.len() == 6 && packet.payload[..4] == self.request.id.to_be_bytes() { "handled" } else { "ignored" }
                        }))?;
                    }
                    if packet.payload.len() == 6
                        && packet.payload[..4] == self.request.id.to_be_bytes()
                    {
                        return Ok(true);
                    }
                }
                _ => {
                    if let Some(trace) = &self.trace {
                        trace.record(json!({
                            "event":"packet","session":self.request.id,"peer":self.peer.to_string(),
                            "direction":"in","transport":{"soe_opcode":packet.opcode,"soe_name":trace::transport_name(packet.opcode),"mode":"control"},
                            "body_len":packet.payload.len(),"body_head_hex":null,"outcome":"ignored","reason":"unsupported SOE opcode"
                        }))?;
                    }
                }
            }
        }
        Ok(false)
    }

    fn application(
        &mut self,
        bytes: &[u8],
        options: &Options,
        broker: Option<&mut Broker>,
    ) -> io::Result<login::LoginOutcome> {
        let Some(broker) = broker else {
            return self.service.handle(bytes);
        };
        if bytes.first() == Some(&1) {
            self.principal = None;
            self.service.reset_connection();
            // Validate both strings and exact end before spending the token.
            let token = native_session(bytes)?;
            let redeemed = if broker.native_ips.allow(self.peer.ip(), Instant::now()) {
                let store = AccountStore::load(&options.account_store)?;
                let packs = broker.auth.packs(token);
                let redeemed = broker.auth.redeem_identity(&store, token, Instant::now());
                if let Ok((account, _)) = &redeemed {
                    // Without the file the player only cannot go where a pack is needed. That is no reason to end the login.
                    if let Err(error) = named::write(&options.account_store, *account, &packs) {
                        eprintln!("{}", json!({"event":"named_packs_save_failed","account_id":account,"error":error.kind().to_string()}));
                    }
                }
                redeemed
            } else {
                Err(osfr_tools::login_auth::AuthError::InvalidCredentials)
            };
            match redeemed {
                Ok(identity) => self.principal = Some(identity),
                Err(_) => {
                    return Ok(login::LoginOutcome {
                        replies: vec![login::login_reply(false)],
                        created: false,
                        selected: false,
                        selected_binding: None,
                        creation_rejection: None,
                    });
                }
            }
        }
        let (id, handle) = self
            .principal
            .as_ref()
            .ok_or_else(|| io::Error::other("login required"))?;
        let store = AccountStore::load(&options.account_store)?;
        if store.account_id_by_login_hash(&login_handle_hash(handle).map_err(io::Error::other)?)
            != Some(*id)
            || !store.public_keys(*id).is_some_and(|keys| !keys.is_empty())
        {
            self.principal = None;
            return Err(io::Error::other("invalid credentials"));
        }
        // ponytail: reuse all native character handlers unchanged. Reload their
        // cached store before each request. L042: only the handlers that save take
        // the store writer lock (login.rs), so read spam cannot stall staff writes.
        // This also reloads resource tables; replace with the lead's shared-store
        // API if measured login load warrants it. No packet can choose this
        // synthetic identity.
        self.service = options.service_for(handle, self.peer.ip())?;
        let authenticated = self.service.handle(&handle_login_request(handle))?;
        if bytes.first() == Some(&1) {
            return Ok(authenticated);
        }
        self.service.handle(bytes)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.service.reset_connection();
    }
}

/// Serve with these command-line options until the time is up, standard input ends
/// (`--stop-with-stdin`) or `stop` turns true. `ready` gets the login address and, with an account
/// store, the broker's. `main` is this call; a phone makes it on a thread.
pub fn run(
    args: &[String],
    stop: Option<&AtomicBool>,
    ready: impl FnOnce(SocketAddr, Option<SocketAddr>),
) -> Result<(), Box<dyn std::error::Error>> {
    let options = Options::parse(args.iter().cloned())?;
    // (R) Account-store mode never creates/migrates a store from network input.
    // L042: startup only validates the store and refuses a stale lock; each save locks it.
    if options.authenticated {
        let _check = AccountStoreLock::acquire(&options.account_store)?;
        AccountStore::load(&options.account_store)?;
    }
    options.service()?;
    // T575: the startup line says whether creation refuses the looks the pinned
    // creator tables hide (identity.rs); a bundle's login-resources turns it on.
    let creator_allow_list = options.tables.filters_looks();
    let trace = options
        .trace_file
        .as_deref()
        .map(trace::Trace::open)
        .transpose()?;
    let mut broker = if options.authenticated {
        Some(Broker::new(&options)?)
    } else {
        None
    };
    let socket = osfr_tools::udp_wait::bind(options.bind)?;
    println!(
        "{}",
        json!({"event":"listening","address":socket.local_addr()?.to_string(),
        "protocol":"LoginUdp_6","identity":options.identity,
        "creator_allow_list":creator_allow_list})
    );
    if let Some(broker) = &broker {
        println!(
            "{}",
            json!({"event":"auth_listening","address":broker.listener.local_addr()?.to_string(),
            "protocol":"AUTH2"})
        );
    }
    ready(
        socket.local_addr()?,
        broker.as_ref().map(|broker| broker.listener.local_addr()).transpose()?,
    );
    let input = options.stop_with_stdin.then(osfr_tools::supervised::stop_with_stdin).transpose()?;
    let start = Instant::now();
    let mut sessions: HashMap<SocketAddr, Session> = HashMap::new();
    let mut handshakes = IpLimiter::new(20.0, 32.0, 1024);
    let mut buffer = [0; 65535];
    loop {
        let instant = Instant::now();
        let now = start.elapsed().as_millis() as u64;
        if options.seconds > 0 && start.elapsed() >= Duration::from_secs(options.seconds) {
            break;
        }
        if [stop, input.as_deref()].into_iter().flatten().any(|stop| stop.load(Ordering::Relaxed)) {
            break;
        }
        if let Some(broker) = &mut broker {
            broker.poll(&options.account_store, instant);
        }
        match osfr_tools::udp_wait::receive(&socket, &mut buffer, true) {
            Ok((n, peer))
                if osfr_tools::net_policy::admits(
                    options.bind.ip(),
                    peer.ip(),
                    options.allow_lan,
                ) =>
            {
                let wire = &buffer[..n];
                if wire.starts_with(&[0, 1]) {
                    if handshakes.allow(peer.ip(), instant) {
                        if let Some(request) = Request::parse(wire) {
                            // (R) Only an exact retry may reuse an occupied peer.
                            // A new handshake never replaces another connection.
                            if let Some(session) = sessions.get_mut(&peer) {
                                if session.request == request {
                                    let reply = session.response.clone();
                                    let _ = session.send(&socket, &reply);
                                }
                            } else if make_room(&mut sessions, peer.ip(), instant) {
                                // Unpredictable: whoever forges a player's address must not know
                                // their checksum seed.
                                let mut seed = [0; 4];
                                getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
                                match Session::new(
                                    peer,
                                    request,
                                    &options,
                                    u32::from_le_bytes(seed),
                                    trace.clone(),
                                ) {
                                    Ok(mut session) => {
                                        let reply = session.response.clone();
                                        if session.send(&socket, &reply).is_ok() {
                                            sessions.insert(peer, session);
                                        }
                                    }
                                    Err(_) => {} // one malformed/unserviceable peer cannot stop login
                                }
                            }
                        }
                    }
                } else if let Some(session) = sessions.get_mut(&peer) {
                    // A panic ends this one session, as in the gateway.
                    if session.packets.take(1.0, 200.0, 256.0, instant)
                        && !matches!(
                            catch_unwind(AssertUnwindSafe(|| {
                                session.handle(&socket, wire, now, &options, broker.as_mut())
                            })),
                            Ok(Ok(false))
                        )
                    {
                        sessions.remove(&peer);
                    }
                }
            }
            Ok(_) => {}
            Err(e) if osfr_tools::net_policy::nothing_received(&e) => {}
            Err(e) => return Err(e.into()),
        }
        sessions.retain(|_, session| {
            let age = instant.saturating_duration_since(session.born);
            if expired(
                age,
                session.last.elapsed(),
                options.authenticated && session.principal.is_none(),
                session.service.logged_in(),
                options.bind.ip(),
            ) {
                return false;
            }
            match session.sender.poll(now) {
                Ok(packets) => packets
                    .into_iter()
                    .all(|bytes| session.send(&socket, &bytes).is_ok()),
                Err(_) => false,
            }
        });
    }
    Ok(())
}
/// Whether `peer` may have a login slot, ending an unauthenticated session if that frees one.
fn make_room(sessions: &mut HashMap<SocketAddr, Session>, peer: IpAddr, now: Instant) -> bool {
    let held = sessions.iter().map(|(address, session)| {
        let waiting = (!session.service.logged_in()).then_some(session.born);
        (*address, address.ip(), waiting)
    });
    match osfr_tools::net_policy::admission(held, SLOTS, peer, now) {
        Admission::Free => true,
        Admission::Evict(address) => sessions.remove(&address).is_some(),
        Admission::Full => false,
    }
}

/// Character select sends a keep-alive about every 29 s. A loopback-only server
/// must not silently drop a responsive picker. Network listeners also have an
/// absolute limit on how long a peer may occupy one of the 32 login slots.
const PRE_AUTH_DEADLINE: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const PRE_LOGIN_LIFETIME: Duration = Duration::from_secs(600);
const NETWORK_LOGIN_LIFETIME: Duration = Duration::from_secs(4 * 3600);

fn expired(age: Duration, idle: Duration, awaiting_auth: bool, logged_in: bool, bind: IpAddr) -> bool {
    if idle > IDLE_TIMEOUT || (awaiting_auth && age >= PRE_AUTH_DEADLINE) {
        return true;
    }
    if !logged_in {
        return age >= PRE_LOGIN_LIFETIME;
    }
    !bind.is_loopback() && age >= NETWORK_LOGIN_LIFETIME
}

fn main() {
    if let Err(e) = run(&env::args().skip(1).collect::<Vec<_>>(), None, |_, _| {}) {
        eprintln!("osfr-login: {e}");
        std::process::exit(1);
    }
}

/// L075: behind port forwarding the realm's own PC still reaches the gateway on loopback;
/// every other player is handed the advertised public address.
fn gateway_for(gateway: &str, advertise: Option<&str>, peer: IpAddr) -> String {
    match advertise {
        Some(public) if !peer.is_loopback() => public.to_owned(),
        _ => gateway.to_owned(),
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// L077: the server browser directory's proof that this machine runs the realm it lists. The domain tag
/// keeps the signature out of every other use of the key.
fn listing_proof(key: &SigningKey, server_id: &[u8; 32], nonce: &[u8]) -> [u8; 64] {
    let mut message = b"osfr-listing-v1".to_vec();
    message.extend(server_id);
    message.extend(nonce);
    key.sign(&message).to_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broker(enrollment: Option<Enrollment>) -> Broker {
        let each = |burst| IpLimiter::new(1.0 / NEW_ACCOUNT_EVERY.as_secs_f64(), burst, 8);
        Broker {
            listener: TcpListener::bind("127.0.0.1:0").unwrap(),
            peers: Vec::new(),
            auth: LoginAuth::new([1; 32]),
            server_id: [1; 32],
            limits: LoginFailures::default(),
            ips: IpLimiter::new(1.0, 1.0, 1),
            native_ips: IpLimiter::new(1.0, 1.0, 1),
            mod_ips: IpLimiter::new(1.0, 1.0, 1),
            mod_global: Bucket::full(1.0, Instant::now()),
            global: Bucket::full(1.0, Instant::now()),
            allow_lan: false,
            bind: IpAddr::from([127, 0, 0, 1]),
            enrollment,
            claims: each(NEW_ACCOUNTS.into()),
            wrong_names: each(WRONG_NAMES),
            held: Vec::new(),
            held_told: each(1.0),
            listing: None,
            mods: Vec::new(),
            things: Vec::new(),
            packs: Vec::new(),
            shared_ids: LinkedIdentities::default(),
            unsaved: false,
        }
    }

    /// Every parser a stranger reaches before logging in, on seeded noise and on damaged valid
    /// input: an answer or a refusal, never a panic, and never more bytes back than came in.
    #[test]
    fn hostile_bytes_before_login_are_refused_without_a_panic() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random
        };
        let mut hello = vec![0, 1, 0, 0, 0, 3, 0, 0, 0, 9, 0, 0, 2, 0];
        hello.extend(b"LoginUdp_6\0");
        let login = handle_login_request("0123456789abcdef0123456789abcdef");
        let framed = login::frame_ciphertext(&login).unwrap();
        let empty = std::env::temp_dir().join("osfr-login-fuzz-no-such-store");
        let mut broker = broker(None);
        for round in 0..20_000 {
            let mut bytes = match round % 4 {
                0 => (0..next() % 300).map(|_| next() as u8).collect(),
                1 => hello.clone(),
                2 => login.clone(),
                _ => framed.clone(),
            };
            for _ in 0..next() % 4 {
                match (next() % 3, bytes.len() as u64) {
                    (_, 0) => {}
                    (0, len) => bytes.truncate((next() % len) as usize),
                    (1, len) => bytes[(next() % len) as usize] = next() as u8,
                    (_, len) => bytes[(next() % len) as usize] = [0, 0xff][(next() % 2) as usize],
                }
            }
            if let Some(request) = Request::parse(&bytes) {
                assert!(request.response(1).len() <= bytes.len(), "no amplification");
            }
            let _ = native_session(&bytes);
            let _ = login::ciphertext_messages(&bytes);
            if round % 20 == 0 {
                let mut body = b"AUTH2".to_vec();
                body.push((next() % 8) as u8);
                body.extend(&bytes);
                let (peer, now) = (IpAddr::from([127, 0, 0, 1]), Instant::now());
                assert_eq!(broker.answer(&empty, &body, peer, now)[0], 0);
            }
        }
    }

    /// One household and one server; `now` is given, so nothing here waits.
    struct Door(Broker, PathBuf, u8);
    impl Door {
        fn new(name: &str, names: Option<&[&str]>) -> Self {
            let path = std::env::temp_dir().join(format!("osfr-door-{name}-{}.json", std::process::id()));
            AccountStore::new().save(&path).unwrap();
            let enrollment = Enrollment {
                handles: names.map(|names| names.iter().map(|name| name.to_string()).collect()),
                max_accounts: 64,
                flags: AccountFlags::NEW_ACCOUNT,
                slots: SlotPolicy { max_characters: 2 },
                role: AccountRole::Player,
            };
            Self(broker(Some(enrollment)), path, 0)
        }
        fn ask(&mut self, body: &[u8], peer: u8, now: Instant) -> [u8; 69] {
            self.0.answer(&self.1, body, IpAddr::from([203, 0, 113, peer]), now)
        }
        /// A first login with a key of its own: whether it got in, and the nonce of the try.
        fn join(&mut self, name: &str, peer: u8, now: Instant) -> (bool, [u8; 32]) {
            self.join_signing(name, name, peer, now)
        }
        /// Signed for another name than the asked one, the signature is wrong.
        fn join_signing(&mut self, name: &str, signed: &str, peer: u8, now: Instant) -> (bool, [u8; 32]) {
            let asked = self.ask(&[&b"AUTH2\x01"[..], &(name.len() as u32).to_le_bytes(), name.as_bytes()].concat(), peer, now);
            let nonce: [u8; 32] = asked[33..65].try_into().unwrap();
            self.2 += 1;
            let key = SigningKey::from_bytes(&[self.2; 32]);
            let signed = key.sign(&osfr_tools::login_auth::signing_message(&[1; 32], &nonce, signed).unwrap());
            let proof = [&b"AUTH2\x02"[..], &nonce, key.verifying_key().as_bytes(), &signed.to_bytes()].concat();
            (self.ask(&proof, peer, now)[0] == 1, nonce)
        }
        /// Type 11: the reason, and the minutes to wait.
        fn why(&mut self, login: &[u8; 32], peer: u8, now: Instant) -> (u8, u32) {
            let reply = self.ask(&[b"AUTH2\x0b", &login[..]].concat(), peer, now);
            assert_eq!(reply[0], 1);
            (reply[1], u32::from_le_bytes(reply[2..6].try_into().unwrap()))
        }
    }
    impl Drop for Door {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.1);
            let _ = fs::remove_file(self.1.with_extension("json.lock"));
        }
    }

    #[test]
    fn the_fourth_new_player_of_a_household_alone_is_told_how_long_to_wait() {
        let (mut door, start) = (Door::new("open", None), Instant::now());
        let after = |minutes: u64| start + Duration::from_secs(60 * minutes);
        for name in ["mum", "dad", "kid"] {
            assert!(door.join(name, 7, start).0, "{name}");
        }
        let (entered, nonce) = door.join("gran", 7, start);
        assert!(!entered);
        assert_eq!(door.why(&nonce, 7, start), (3, 20));
        // A launcher from before asks with zeros, and someone else has another nonce: as always.
        assert_eq!(door.why(&[0; 32], 7, start), (0, 0));
        assert_eq!(door.why(&[9; 32], 7, start), (0, 0));
        assert!(door.join("neighbour", 8, start).0, "another address has its own three");
        let (entered, nonce) = door.join("gran", 7, after(15));
        assert!(!entered);
        assert_eq!(door.why(&nonce, 7, after(15)), (3, 5));
        assert!(door.join("gran", 7, after(21)).0);
    }

    #[test]
    fn a_listed_name_passes_the_limit_but_an_address_that_guesses_waits_with_every_new_name() {
        let friends = ["ann", "ben", "cat", "dan", "eve", "fay"];
        let (mut door, now) = (Door::new("listed", Some(&friends)), Instant::now());
        for typo in 0..4 {
            let (entered, nonce) = door.join(&format!("typo{typo}"), 7, now);
            assert!(!entered);
            assert_eq!(door.why(&nonce, 7, now).0, 0, "the text about the list is right for these");
        }
        for name in &friends[..5] {
            assert!(door.join(name, 7, now).0, "{name}");
        }
        for guess in 4..10 {
            assert!(!door.join(&format!("typo{guess}"), 7, now).0);
        }
        // From here on a right name and a wrong one get the same answer.
        for name in ["fay", "wrong"] {
            let (entered, nonce) = door.join(name, 7, now);
            assert!(!entered);
            assert_eq!(door.why(&nonce, 7, now), (3, 20), "{name}");
        }
        assert!(door.join("fay", 8, now).0, "a friend elsewhere is not held");
    }

    #[test]
    fn a_bad_signature_counts_alike_for_any_new_name_and_a_full_table_holds_strangers() {
        let now = Instant::now();
        // Two tries for each name: more would lock the name itself.
        for names in [["ann", "ben", "cat", "dan", "eve"], ["one", "two", "three", "four", "five"]] {
            let mut door = Door::new(names[0], Some(&["ann", "ben", "cat", "dan", "eve", "fay"]));
            for name in names.iter().chain(&names) {
                let (entered, nonce) = door.join_signing(name, "other", 7, now);
                assert!(!entered && door.why(&nonce, 7, now).0 == 0, "{name}");
            }
            let (entered, nonce) = door.join("fay", 7, now);
            assert!(!entered && door.why(&nonce, 7, now).0 == 3, "held after ten, listed or not");
        }
        let mut door = Door::new("full", Some(&["fay"]));
        for peer in 1..=8 {
            assert!(!door.join("wrong", peer, now).0);
        }
        assert!(!door.join("fay", 9, now).0, "no room to count this address");
        assert!(door.join("fay", 1, now).0, "a known address goes on");
    }

    #[test]
    fn a_try_while_the_accounts_cannot_be_written_does_not_count() {
        let names: Vec<_> = (0..12).map(|n| format!("friend{n}")).collect();
        let listed: Vec<_> = names.iter().map(String::as_str).collect();
        for (file, list) in [("busy-listed", Some(&listed[..])), ("busy-open", None)] {
            let (mut door, now) = (Door::new(file, list), Instant::now());
            let lock = door.1.with_extension("json.lock");
            fs::write(&lock, "").unwrap();
            for name in &names {
                let (entered, nonce) = door.join(name, 7, now);
                assert!(!entered);
                assert_ne!(door.why(&nonce, 7, now).0, 3, "{file}: {name} is not one of too many");
            }
            fs::remove_file(&lock).unwrap();
            assert!(door.join("friend0", 7, now).0, "{file}");
        }
    }

    #[test]
    fn a_listing_proof_verifies_for_its_server_id_and_nonce_only() {
        use ed25519_dalek::Verifier;
        let key = SigningKey::from_bytes(&[7; 32]);
        let (server_id, nonce) = ([3; 32], [9; 32]);
        let proof = ed25519_dalek::Signature::from_bytes(&listing_proof(&key, &server_id, &nonce));
        let mut message = b"osfr-listing-v1".to_vec();
        message.extend(server_id);
        message.extend(nonce);
        assert!(key.verifying_key().verify(&message, &proof).is_ok());
        message[20] ^= 1;
        assert!(key.verifying_key().verify(&message, &proof).is_err());
    }

    #[test]
    fn a_port_forwarded_realm_hands_outsiders_the_public_gateway_and_itself_loopback() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let (local, public) = ("127.0.0.1:20041", Some("203.0.113.7:20041"));
        assert_eq!(
            gateway_for(local, public, ip("198.51.100.4")),
            "203.0.113.7:20041"
        );
        assert_eq!(
            gateway_for(local, public, ip("192.168.1.20")),
            "203.0.113.7:20041"
        );
        assert_eq!(gateway_for(local, public, ip("127.0.0.1")), local);
        assert_eq!(
            gateway_for(local, None, ip("198.51.100.4")),
            local,
            "no --advertise: unchanged"
        );
    }

    #[test]
    fn a_responsive_private_character_picker_survives_overnight_but_not_silence() {
        let bind = IpAddr::from([127, 0, 0, 2]);
        let seconds = Duration::from_secs;
        // Native: list at 22:42:21, Play at 06:17:40. The old four-hour
        // cutoff lost the session despite the client's regular opcode 6.
        for age in [600, 14_399, 14_400, 27_319, 86_400] {
            assert!(!expired(seconds(age), seconds(29), false, true, bind));
        }
        assert!(!expired(seconds(27_319), seconds(120), false, true, bind));
        assert!(expired(seconds(27_319), seconds(121), false, true, bind));
    }

    #[test]
    fn keepalives_do_not_extend_authentication_or_network_admission() {
        let seconds = Duration::from_secs;
        let alive = seconds(29);
        for bind in [IpAddr::from([127, 0, 0, 1]), IpAddr::from([0, 0, 0, 0])] {
            assert!(!expired(seconds(29), alive, true, false, bind));
            assert!(expired(seconds(30), alive, true, false, bind));
            assert!(!expired(seconds(599), alive, false, false, bind));
            assert!(expired(seconds(600), alive, false, false, bind));
        }
        for bind in [IpAddr::from([10, 0, 0, 1]), IpAddr::from([0, 0, 0, 0])] {
            assert!(!expired(seconds(14_399), alive, false, true, bind));
            assert!(expired(seconds(14_400), alive, false, true, bind));
        }
    }

    #[test]
    fn native_login_parser_rejects_all_truncations_trailing_and_oversized_lengths() {
        let packet = handle_login_request("0123456789abcdef0123456789abcdef");
        assert_eq!(
            native_session(&packet).unwrap(),
            b"0123456789abcdef0123456789abcdef"
        );
        for end in 0..packet.len() {
            assert!(native_session(&packet[..end]).is_err());
        }
        let mut extra = packet.clone();
        extra.push(0);
        assert!(native_session(&extra).is_err());
        for offset in [1, 37] {
            let mut bad = packet.clone();
            bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(native_session(&bad).is_err());
        }
        let mut invalid_utf8 = packet;
        invalid_utf8[5] = 255;
        assert!(native_session(&invalid_utf8).is_err());
    }
}
