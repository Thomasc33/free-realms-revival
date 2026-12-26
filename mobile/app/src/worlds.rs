//! Other people's worlds: which ones the player knows, the key and the name they have there, and going
//! there and back. `features/social` shows them and asks; [`crate::session`] goes.
//!
//! Everything here is only for those whom `age::gate` lets in. What is kept lies in `device/worlds.json`
//! beside the save: it holds the player's keys, never leaves the device and is not part of a world.
//! The rules are the launcher's (`launcher/src/strangers.rs`, `auth.rs`): an identity is kept from the
//! first visit on, and an address that shows another one is not entered.
use crate::session;
use freerealms_net::{NO_ANSWER, Realm, SoloConfig, keep_login_key, kept_login_key};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

const LOGIN_PORT: u16 = 20042;
const FILE: &str = "worlds.json";
const SILENT: &str = "The server did not answer. Try again later.";
/// What `Client::connect` says about another identity than the known one.
const OTHER_SERVER: &str = "server identity mismatch";

/// Somebody's world, and who goes there.
#[derive(Clone)]
pub struct Trip {
    pub realm: Realm,
    /// The character; `None`: the player makes a new one first, in `creator::Lobby`.
    pub who: Option<u64>,
    /// The character's name, to show.
    pub name: String,
}

/// Between the feature that asks and the session that goes. Both live on the app's thread.
#[derive(Default)]
struct Travel {
    config: Option<SoloConfig>,
    wanted: Option<Option<Trip>>,
    /// The address and the identity of the world the player is in, unless it is their own.
    at: Option<(SocketAddr, [u8; 32])>,
    problem: Option<String>,
}

thread_local! {
    static TRAVEL: RefCell<Travel> = RefCell::default();
}

fn travel<T>(run: impl FnOnce(&mut Travel) -> T) -> T {
    TRAVEL.with_borrow_mut(run)
}

/// A session starts, in the own world.
pub fn begin(config: &SoloConfig) {
    travel(|travel| *travel = Travel { config: Some(config.clone()), ..Travel::default() });
}

pub fn config() -> Option<SoloConfig> {
    travel(|travel| travel.config.clone())
}

/// Where the answer to the age question is.
pub fn folder() -> Option<PathBuf> {
    config().map(|config| session::folder(&config).to_owned())
}

/// Go to somebody's world, or home with `None`. A character who is there already puts the world on the list
/// now, so that a player who is refused finds it.
pub fn go(trip: Option<Trip>) {
    if let Some(trip) = &trip {
        list(trip);
    }
    travel(|travel| travel.wanted = Some(trip));
}

pub fn take_wanted() -> Option<Option<Trip>> {
    travel(|travel| travel.wanted.take())
}

pub fn arrived(trip: Option<&Trip>) {
    travel(|travel| travel.at = trip.map(|trip| (trip.realm.login, trip.realm.server_id)));
    if let Some(trip) = trip {
        list(trip);
    }
}

/// Put the world on the player's list, with their character there. False when it could not be kept.
fn list(trip: &Trip) -> bool {
    let (Some(guid), Some(config)) = (trip.who, config()) else { return false };
    let visited = Known {
        login: trip.realm.login,
        broker: trip.realm.broker,
        identity: trip.realm.server_id,
        character: guid,
        name: trip.name.clone(),
    };
    let kept = Book::open(&config.device).and_then(|mut book| book.visited(visited));
    kept.inspect_err(|error| log::error!("{error}")).is_ok()
}

/// The server made this character. The world is on the list from now on, whether the player gets in or not;
/// what to tell them if not.
pub fn made(trip: &Trip) -> String {
    let find = if list(trip) { "This world is on your list now." } else { "Add this world again to play." };
    format!("{} was made and is saved on that server. {find}", trip.name)
}

/// The player did not get in, or not to stay. `made`: what to tell them of a new character.
pub fn failed(error: &str, made: Option<String>) {
    let why = made.map_or_else(|| plain(error), |made| format!("{made} {}", plain_inside(error)));
    travel(|travel| (travel.at, travel.problem) = (None, Some(why)));
}

/// Why the player came back without wanting to, once.
pub fn take_problem() -> Option<String> {
    travel(|travel| travel.problem.take())
}

/// The world the player is in, unless it is their own.
pub fn visiting() -> Option<SocketAddr> {
    travel(|travel| travel.at.map(|at| at.0))
}

/// Which world that is, whatever its address.
pub fn identity() -> Option<[u8; 32]> {
    travel(|travel| travel.at.map(|at| at.1))
}

// --- join details ---

/// Where a world is, from what its owner sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    pub login: SocketAddr,
    /// The key broker, on the realm's own computer.
    pub broker: SocketAddr,
    pub identity: Option<[u8; 32]>,
}

/// Read what the launcher's "copy join details" gives, also when its lines run together, or an address
/// alone. A server on ports of its own adds "Account address:", and `freerealms-server invite` prints
/// sentences around it all (`split_join_details` in the launcher).
pub fn details(text: &str) -> Result<Details, String> {
    let lower = text.to_ascii_lowercase();
    let text = lower.rsplit_once("realm address:").map_or(&lower[..], |(_, named)| named);
    let (head, tail) = text.split_once("server identity:").map_or((text, None), |(head, tail)| (head, Some(tail)));
    // The account line goes first: its first letters would pass for digits of a cut identity.
    let (key, account) = tail.map_or((None, None), |tail| match tail.split_once("account address:") {
        Some((key, account)) => (Some(key), Some(account)),
        None => (Some(tail), None),
    });
    let identity = key.map(|key| {
        let digits: Vec<u8> = key.chars().filter_map(|c| c.to_digit(16)).map(|digit| digit as u8).take(64).collect();
        let bytes: Vec<u8> = digits.chunks_exact(2).map(|pair| pair[0] << 4 | pair[1]).collect();
        <[u8; 32]>::try_from(bytes).map_err(|_| "The end of the join details is missing. Copy all of them and paste them again.")
    });
    let identity = identity.transpose()?;
    let login = address(head, LOGIN_PORT).ok_or("This is not the address of a world. It looks like 203.0.113.7:20042, in numbers.")?;
    let broker = match account {
        Some(account) => address(account, Realm::BROKER_PORT)
            .filter(|broker| broker.ip() == login.ip())
            .ok_or("The account address must be on the same computer as the realm address. Ask the owner for the join details again.")?,
        None => broker(login),
    };
    Ok(Details { login, broker, identity })
}

/// The first word as an address. The next sentence may follow its port directly.
fn address(text: &str, port: u16) -> Option<SocketAddr> {
    let word = text.split_whitespace().next()?;
    let from = word.find("]:").map(|at| at + 2).or_else(|| word.find(':').map(|at| at + 1)).unwrap_or(word.len());
    let digits = word[from..].bytes().take_while(u8::is_ascii_digit).count();
    let ip = |word: &str| word.parse().ok().map(|ip: IpAddr| SocketAddr::new(ip, port));
    word.parse().ok().or_else(|| ip(word)).or_else(|| word[..from + digits].parse().ok())
}

pub fn broker(login: SocketAddr) -> SocketAddr {
    // Test worlds on a developer's computer stay off the ports of real ones. Not on phones.
    let own = if cfg!(any(target_os = "ios", target_os = "android")) { None } else { std::env::var("FR_BROKER_PORT").ok() };
    SocketAddr::new(login.ip(), own.and_then(|port| port.parse().ok()).unwrap_or(Realm::BROKER_PORT))
}

/// The short form of an identity that two people can compare, as the launcher shows it.
pub fn fingerprint(identity: &[u8; 32]) -> String {
    let pairs: Vec<String> = identity[..8].chunks(2).map(|pair| format!("{:02X}{:02X}", pair[0], pair[1])).collect();
    pairs.join("-")
}

/// The account name a server takes (`login_auth::login_handle_hash`).
pub fn valid_handle(handle: &str) -> bool {
    (3..=32).contains(&handle.len()) && handle.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// The same for a player whom the server has let in before: then a refusal is about too many tries.
pub fn plain_inside(error: &str) -> String {
    if error.contains("broker refused") { "The server did not let you in. Wait a minute and try again.".into() } else { plain(error) }
}

/// What went wrong, for the player. AUTH2 gives a refusal no reason, on purpose.
pub fn plain(error: &str) -> String {
    let has = |words: &str| error.contains(words);
    let said = if has(NO_ANSWER) {
        "The server did not answer. Your character may have been made. Go back and look before you make another."
    } else if has(OTHER_SERVER) {
        "Stopped: this is not the server you knew. Ask its owner whether they set it up anew."
    } else if has("broker refused") {
        "The server did not let you in. Wait a minute and try again. If it stays like this, another player may have this account name, or the owner has to add you first."
    } else if has("broker") {
        "The server does not answer. It may be off, or the address is wrong."
    } else if has("the realm sends its players to") {
        "The server sends its players to another address, so the game did not go there. Its owner has to set the right one."
    } else if has("character creation refused") {
        "The server did not take this character. Another player may have this name."
    } else if has("login server") && (has("timed out") || has("no SessionResponse")) {
        SILENT
    } else if has("login server") {
        "The server knows you, but did not let you play. Its owner may have banned this account for a time, or this app may not match the server's version. Ask the owner."
    } else if has("world server") {
        "The server let you in, but its world did not answer. Try again later."
    } else if has("no such character") {
        "Your character is not on this server any more."
    } else if has("timed out") {
        SILENT
    } else {
        return error.into();
    };
    said.into()
}

/// The login key that every other world asks for. `Solo` takes it from the `FreeRealms.exe` among a player's own
/// files. A phone's download does not have that, so the part with the key is fetched here, once. Waits for
/// the network, until `stop`. Only for a player whom `age::gate` let through.
pub fn need_key(config: &SoloConfig, stop: &AtomicBool) -> Result<(), String> {
    if kept_login_key(&config.device).is_some() {
        return Ok(());
    }
    // <downloads>/<version>/client
    let program = config.client.ancestors().nth(2).and_then(|downloads| fr_fetch::program(downloads, stop)).ok_or(
        "Other worlds ask for a key that the app has to fetch once, and it could not be fetched. Are you on the internet? Then try again later.",
    )?;
    keep_login_key(&config.device, &program).map(drop).map_err(|error| {
        log::error!("the login key: {error}");
        "The key that other worlds ask for could not be saved on this device. Try again. If it stays like this, the device may be full.".into()
    })
}

// --- what is kept ---

/// A world the player has been to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub login: SocketAddr,
    pub broker: SocketAddr,
    pub identity: [u8; 32],
    pub character: u64,
    pub name: String,
}

/// The player on one server. Whoever loses the key loses the characters there.
#[derive(Clone, PartialEq, Eq)]
struct Account {
    handle: String,
    key: [u8; 32],
}

pub struct Book {
    path: PathBuf,
    pub worlds: Vec<Known>,
    /// By identity. These stay when a world is taken off the list.
    accounts: BTreeMap<String, Account>,
    login_key: Option<[u8; 16]>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(value: &Value) -> Option<[u8; N]> {
    let text = value.as_str().filter(|text| text.is_ascii() && text.len() == N * 2)?;
    let bytes: Option<Vec<u8>> = (0..N).map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()).collect();
    bytes?.try_into().ok()
}

impl Book {
    /// A file that is there but cannot be read is an error: writing over it would lose keys.
    pub fn open(device: &Path) -> Result<Self, String> {
        const LOST: &str = "The list of worlds on this device cannot be read, so nothing was changed.";
        let path = device.join(FILE);
        let saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| LOST)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({"worlds": [], "accounts": {}}),
            Err(_) => return Err(LOST.into()),
        };
        let world = |row: &Value| {
            let address = |name: &str| row[name].as_str()?.parse().ok();
            Some(Known {
                login: address("login")?,
                broker: address("broker")?,
                identity: unhex(&row["identity"])?,
                character: row["character"].as_u64()?,
                name: row["name"].as_str()?.into(),
            })
        };
        let account = |(id, row): (&String, &Value)| {
            Some((id.clone(), Account { handle: row["handle"].as_str()?.into(), key: unhex(&row["key"])? }))
        };
        let worlds = saved["worlds"].as_array().ok_or(LOST)?.iter().map(world).collect::<Option<_>>().ok_or(LOST)?;
        let accounts = saved["accounts"].as_object().ok_or(LOST)?.iter().map(account).collect::<Option<_>>().ok_or(LOST)?;
        let login_key = kept_login_key(device);
        Ok(Self { path, worlds, accounts, login_key })
    }

    fn save(&self) -> Result<(), String> {
        let world = |world: &Known| {
            json!({
                "login": world.login.to_string(),
                "broker": world.broker.to_string(),
                "identity": hex(&world.identity),
                "character": world.character,
                "name": world.name,
            })
        };
        let account = |(id, one): (&String, &Account)| (id.clone(), json!({"handle": one.handle, "key": hex(&one.key)}));
        let all = json!({
            "worlds": self.worlds.iter().map(world).collect::<Vec<_>>(),
            "accounts": self.accounts.iter().map(account).collect::<serde_json::Map<_, _>>(),
        });
        let new = self.path.with_extension("new");
        let mut options = std::fs::File::options();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&new)
            .and_then(|mut file| {
                file.write_all(all.to_string().as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&new, &self.path))
            .map_err(|error| format!("The list of worlds could not be saved: {error}"))
    }

    /// The identity this address had when the player was there.
    pub fn identity(&self, login: SocketAddr) -> Option<[u8; 32]> {
        self.worlds.iter().find(|world| world.login == login).map(|world| world.identity)
    }

    /// The account name the player has on a server.
    pub fn handle(&self, identity: &[u8; 32]) -> Option<&str> {
        self.accounts.get(&hex(identity)).map(|account| account.handle.as_str())
    }

    /// The player on a server, with a key for it alone. It is on disk before any server hears of it.
    pub fn realm(&mut self, login: SocketAddr, broker: SocketAddr, identity: [u8; 32], handle: &str) -> Result<Realm, String> {
        let login_key = self.login_key.ok_or(
            "This device does not have the key yet that other worlds ask for. Press Add a world and paste the join details again: the app then fetches it.",
        )?;
        let id = hex(&identity);
        let account = match self.accounts.get(&id) {
            Some(account) if account.handle == handle => account.clone(),
            known => {
                let key = match known {
                    // The key stays with another name: the server may know it.
                    Some(account) => account.key,
                    None => Realm::new_key()?,
                };
                let account = Account { handle: handle.into(), key };
                self.accounts.insert(id, account.clone());
                self.save()?;
                account
            }
        };
        Ok(Realm { login, broker, server_id: identity, handle: account.handle, key: account.key, login_key })
    }

    fn visited(&mut self, world: Known) -> Result<(), String> {
        self.worlds.retain(|one| one.login != world.login);
        self.worlds.insert(0, world);
        self.save()
    }

    /// Take a world off the list. The key for it stays, and so do the characters on the server.
    pub fn forget(&mut self, login: SocketAddr) -> Result<(), String> {
        self.worlds.retain(|world| world.login != login);
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_details_are_read_as_the_launcher_copies_them() {
        let id = "ab".repeat(32);
        for text in [
            format!("Realm address: 203.0.113.7:20042\nServer identity: {id}"),
            format!("Realm address: 203.0.113.7:20042Server identity: {}", id.to_uppercase()),
            format!(" 203.0.113.7 server identity:{id}"),
        ] {
            let read = details(&text).unwrap();
            assert_eq!((read.login.to_string().as_str(), read.identity), ("203.0.113.7:20042", Some([0xab; 32])));
            assert_eq!(read.broker, broker(read.login));
        }
        let login = "[2001:db8::1]:9".parse().unwrap();
        assert_eq!(details("[2001:db8::1]:9").unwrap(), Details { login, broker: broker(login), identity: None });
        assert_eq!(details("2001:db8::1").unwrap().login.to_string(), "[2001:db8::1]:20042");
        // A server on ports of its own, with the sentences that `freerealms-server invite` prints.
        let whole = |id: &str, host: &str| {
            format!("Send this to your friend:\n\nRealm address: 203.0.113.7:30042\nServer identity: {id}\nAccount address: {host}:30043\n\nThe launcher then shows this fingerprint.")
        };
        for text in [whole(&id, "203.0.113.7"), whole(&id, "203.0.113.7").replace('\n', "")] {
            let read = details(&text).unwrap();
            assert_eq!((read.login.to_string().as_str(), read.identity), ("203.0.113.7:30042", Some([0xab; 32])));
            assert_eq!(read.broker.to_string(), "203.0.113.7:30043");
        }
        assert!(details(&whole(&id, "203.0.113.8")).unwrap_err().contains("same computer"));
        assert!(details(&whole(&id[..62], "203.0.113.7")).unwrap_err().contains("missing"));
        for bad in ["", "play.example.com:20042", "203.0.113.7:99999", "é", "203.0.113.7 Server identity: abab"] {
            assert!(details(bad).is_err(), "{bad}");
        }
        assert_eq!(fingerprint(&[0xab; 32]), "ABAB-ABAB-ABAB-ABAB");
    }

    #[test]
    fn a_new_character_that_nobody_answered_for_may_be_there_and_too_many_tries_are_no_wrong_name() {
        assert!(plain(&format!("{NO_ANSWER}timed out after 5000 ms")).contains("may have been made"));
        for silent in ["timed out after 5000 ms", "login server: no SessionResponse from gateway", "login server: timed out after 5000 ms"] {
            assert_eq!(plain(silent), SILENT);
        }
        assert!(plain("login server: native login refused").contains("banned"));
        assert!(plain("broker refused").contains("account name") && !plain_inside("broker refused").contains("account name"));
    }

    #[test]
    fn a_key_outlives_its_world_and_a_broken_list_is_left_alone() {
        let device = std::env::temp_dir().join(format!("fr-app-worlds-{}", std::process::id()));
        std::fs::create_dir_all(&device).unwrap();
        let login: SocketAddr = "203.0.113.7:20042".parse().unwrap();
        let mut book = Book::open(&device).unwrap();
        assert!(book.realm(login, broker(login), [1; 32], "somebody").is_err(), "no login key");
        std::fs::write(device.join("client-login-key.bin"), [3; 16]).unwrap();
        let mut book = Book::open(&device).unwrap();
        assert!(book.realm(login, broker(login), [1; 32], "somebody").is_err(), "a damaged login key is none");
        // The right one is not in this repository.
        let open = || Book { login_key: Some([3; 16]), ..Book::open(&device).unwrap() };
        let mut book = open();
        let one = book.realm(login, broker(login), [1; 32], "somebody").unwrap();
        let two = book.realm(login, broker(login), [2; 32], "somebody").unwrap();
        assert_ne!(one.key, two.key, "every server gets its own key");
        let known = Known { login, broker: broker(login), identity: [1; 32], character: 7, name: "Willow Fern".into() };
        book.visited(known.clone()).unwrap();
        let mut book = Book::open(&device).unwrap();
        assert_eq!((&book.worlds[..], book.identity(login)), (&[known][..], Some([1; 32])));
        book.forget(login).unwrap();
        let mut book = open();
        assert!(book.worlds.is_empty());
        assert_eq!(book.handle(&[1; 32]), Some("somebody"));
        assert_eq!(book.realm(login, broker(login), [1; 32], "somebody").unwrap().key, one.key);
        std::fs::write(device.join(FILE), "{").unwrap();
        assert!(Book::open(&device).is_err());
        assert_eq!(std::fs::read(device.join(FILE)).unwrap(), b"{");
        std::fs::remove_dir_all(device).unwrap();
    }
}
