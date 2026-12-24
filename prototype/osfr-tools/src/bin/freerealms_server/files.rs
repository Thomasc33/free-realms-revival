//! The data folder. Its layout is the launcher's `server/` folder plus the parts that the
//! launcher keeps elsewhere, and the one `packaging/linux/server/prepare.py` fills:
//!
//! ```text
//! server.conf                     the settings
//! content/ terrain/               the world
//! client/Resources client/locale  copied from the player's own game
//! state/                          accounts, characters, whitelist.txt, admin-audit/,
//!                                 cheats-used.json (once cheats were on; never removed)
//! keys/                           server.id (the identity), listing.key, console.json,
//!                                 client-login-key.bin (from FreeRealms.exe), handoff.key
//! logs/ backups/ run/             what the servers said, copies, and the running server's notes
//! ```
use super::api::{hex, unhex32};
use super::config::Config;
use super::system::{private_dir, write_private};
use osfr_tools::account::{AccountFlags, SlotPolicy};
use osfr_tools::account_store::{AccountRole, AccountStore, AccountStoreLock};
use osfr_tools::login_auth::login_handle_hash;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// SHA-256 of the login key every client holds (`launcher/src/local.rs` `LOGIN_KEY_SHA256`).
const LOGIN_KEY_SHA256: &str = "61af8e29bc4e31ee0d642b55aca16c14fe0e25c8996cbab7ee6e558c64fa28f1";

/// What osfr-login (`identity::Resources::load`) and the gateway (`style_cards::ClientTables`)
/// read from the game's `Resources` folder.
pub const TABLES: [&str; 7] = [
    "Models.txt",
    "CharacterCreate/HeadMappings.txt",
    "CharacterCreate/HairMappings.txt",
    "CharacterCreate/ModelCustomizationMappings.txt",
    "CharacterCreate/FacePaintMappings.txt",
    "CharacterCreate/SkinToneMappings.txt",
    "CharacterCreate/ItemDefinitions.txt",
];
/// The tables that limit character looks. osfr-login takes all three with the launcher's versions
/// of the last two, or none of them.
const LOOK_TABLES: [&str; 3] = [
    "CharacterCreate/CharacterCreateItemMappings.txt",
    "CharacterCreateCustomizationSkinTone.txt",
    "CharacterCreateCustomizationFaceType.txt",
];
/// The gateway reads the English text for item and quest names.
pub const LOCALE: &str = "en_us_data.dat";

#[derive(Clone, Debug)]
pub struct World {
    pub data: PathBuf,
}

/// The admin account this program signs in with. Its key is new at every start, and its handle is
/// random, so no player can claim or guess it.
#[derive(Clone, Serialize, Deserialize)]
struct ConsoleFile {
    account: u64,
    handle: String,
    seed: String,
}

pub struct Console {
    pub account: u64,
    pub handle: String,
    pub seed: [u8; 32],
}

/// What a running server tells the other commands.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Running {
    pub pid: u32,
    /// The game server's and the login server's process numbers.
    pub servers: [u32; 2],
    pub admin: Option<std::net::SocketAddr>,
    pub started: u64,
    pub restarts: usize,
}

impl World {
    pub fn config(&self) -> PathBuf {
        self.data.join("server.conf")
    }
    pub fn content(&self) -> PathBuf {
        self.data.join("content")
    }
    pub fn mods(&self) -> PathBuf {
        self.data.join("mods")
    }
    /// The zips made by `mods pack`, and where players get them.
    pub fn packs(&self) -> PathBuf {
        self.data.join("mod-packs")
    }
    pub fn terrain(&self) -> PathBuf {
        self.data.join("terrain")
    }
    pub fn resources(&self) -> PathBuf {
        self.data.join("client").join("Resources")
    }
    pub fn locale(&self) -> PathBuf {
        self.data.join("client").join("locale")
    }
    pub fn state(&self) -> PathBuf {
        self.data.join("state")
    }
    pub fn accounts(&self) -> PathBuf {
        self.state().join("identity.accounts.json")
    }
    pub fn whitelist(&self) -> PathBuf {
        self.state().join("whitelist.txt")
    }
    pub fn key(&self, name: &str) -> PathBuf {
        self.data.join("keys").join(name)
    }
    pub fn login_key(&self) -> PathBuf {
        self.key("client-login-key.bin")
    }
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }
    pub fn backups(&self) -> PathBuf {
        self.data.join("backups")
    }
    pub fn run(&self) -> PathBuf {
        self.data.join("run")
    }
    pub fn session(&self) -> PathBuf {
        self.run().join("session.json")
    }
    pub fn stop_note(&self) -> PathBuf {
        self.run().join("stop")
    }

    pub fn load_config(&self) -> Result<Config, String> {
        if !self.config().is_file() {
            return Err(format!(
                "There is no server in {} yet. Make one with: freerealms-server setup",
                self.data.display()
            ));
        }
        Config::load(&self.config())
    }

    /// The data folder and its own folders, each for its owner only.
    pub fn make_private(&self) -> Result<(), String> {
        private_dir(&self.data)?;
        for name in ["state", "keys", "logs", "backups", "run"] {
            private_dir(&self.data.join(name))?;
        }
        Ok(())
    }

    /// Held for as long as `run` lives. The system drops it with the process, however that ends.
    pub fn lock_run(&self) -> Result<File, String> {
        let file = self.open_lock().map_err(|e| format!("Cannot use {}: {e}", self.run().display()))?;
        // `status` holds the lock for a moment while it looks.
        for _ in 0..10 {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
                Err(TryLockError::Error(error)) => return Err(format!("Cannot lock {}: {error}", self.run().display())),
            }
        }
        Err("This server is already running. See: freerealms-server status".into())
    }

    fn open_lock(&self) -> io::Result<File> {
        File::options().read(true).write(true).create(true).truncate(false).open(self.run().join("lock"))
    }

    pub fn is_running(&self) -> bool {
        self.open_lock().is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
    }

    pub fn running(&self) -> Option<Running> {
        if !self.is_running() {
            return None;
        }
        let bytes = fs::read(self.run().join("server.json")).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn note_running(&self, running: &Running) -> Result<(), String> {
        write_private(&self.run().join("server.json"), json!(running).to_string().as_bytes())
    }

    /// Commands that change files as a whole need the server stopped.
    pub fn must_be_stopped(&self, what: &str) -> Result<(), String> {
        if self.is_running() {
            Err(format!("Stop the server before you {what}: freerealms-server stop"))
        } else {
            Ok(())
        }
    }

    /// The server's identity, and the listing key that proves it to the public list. Made once.
    pub fn identity(&self) -> Result<[u8; 32], String> {
        self.secret("server.id")
    }

    pub fn secret(&self, name: &str) -> Result<[u8; 32], String> {
        let path = self.key(name);
        match fs::read(&path) {
            Ok(bytes) => bytes
                .try_into()
                .map_err(|_| format!("{} is damaged. Bring it back from a backup.", path.display())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let bytes: [u8; 32] = random()?;
                write_private(&path, &bytes)?;
                Ok(bytes)
            }
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    /// The account file, empty but for nobody: osfr-login refuses to start without one.
    pub fn ensure_accounts(&self) -> Result<(), String> {
        let _lock = self.lock_accounts()?;
        if !self.accounts().exists() {
            self.save_accounts(&AccountStore::new())?;
        }
        if !self.whitelist().exists() {
            write_private(&self.whitelist(), b"# Names that may make an account when accounts = invited, one on each line.\n")?;
        }
        Ok(())
    }

    pub fn lock_accounts(&self) -> Result<AccountStoreLock, String> {
        AccountStoreLock::acquire(&self.accounts()).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                "The account file is in use. Try again in a moment.".into()
            } else {
                format!("Cannot lock the account file: {error}")
            }
        })
    }

    pub fn load_accounts(&self) -> Result<AccountStore, String> {
        AccountStore::load(&self.accounts())
            .map_err(|error| format!("Cannot read the accounts in {}: {error}", self.accounts().display()))
    }

    pub fn save_accounts(&self, store: &AccountStore) -> Result<(), String> {
        store.save(&self.accounts()).map_err(|error| format!("Cannot save the accounts: {error}"))
    }

    /// Every writer holds the account file for milliseconds. One that is minutes old was left by a
    /// writer that was killed, or by a power cut. Only `run` calls this, while it holds the run lock
    /// and before it starts a server.
    pub fn clear_old_account_lock(&self) {
        let old = fs::metadata(self.account_lock())
            .and_then(|found| found.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > Duration::from_secs(60)));
        if old {
            let _ = fs::remove_file(self.account_lock());
        }
    }

    /// The lock names its writer: remove the one left by a server of ours that has just ended.
    pub fn clear_account_lock_of(&self, pid: u32) {
        if fs::read_to_string(self.account_lock()).is_ok_and(|text| text.trim() == format!("pid={pid}")) {
            let _ = fs::remove_file(self.account_lock());
        }
    }

    fn account_lock(&self) -> PathBuf {
        self.state().join("identity.accounts.json.lock")
    }

    pub fn console(&self) -> Option<Console> {
        let file: ConsoleFile = serde_json::from_slice(&fs::read(self.key("console.json")).ok()?).ok()?;
        Some(Console { account: file.account, seed: unhex32(&file.seed)?, handle: file.handle })
    }

    /// Give the console account a new key; make the account the first time.
    pub fn renew_console(&self) -> Result<(), String> {
        let _lock = self.lock_accounts()?;
        let mut store = self.load_accounts()?;
        let failed = |error: &dyn std::fmt::Display| format!("Cannot make the console account: {error}");
        let known = self.console().filter(|console| {
            login_handle_hash(&console.handle).ok().and_then(|hash| store.account_id_by_login_hash(&hash))
                == Some(console.account)
        });
        let (account, handle) = match known {
            Some(console) => (console.account, console.handle),
            None => {
                let handle = format!("console-{}", hex(&random::<8>()?));
                let hash = login_handle_hash(&handle).map_err(|e| failed(&e))?;
                let slots = SlotPolicy { max_characters: 1 };
                (store.create_account(hash, AccountFlags::NEW_ACCOUNT, slots).map_err(|e| failed(&e))?, handle)
            }
        };
        for old in store.public_keys(account).unwrap_or_default().to_vec() {
            store.remove_public_key(account, &old).map_err(|e| failed(&e))?;
        }
        let seed: [u8; 32] = random()?;
        let public = ed25519_dalek::SigningKey::from_bytes(&seed).verifying_key();
        store.add_public_key(account, public.as_bytes()).map_err(|e| failed(&e))?;
        store.set_account_role_offline(account, AccountRole::Admin).map_err(|e| failed(&e))?;
        let file = ConsoleFile { account, handle, seed: hex(&seed) };
        write_private(&self.key("console.json"), json!(file).to_string().as_bytes())?;
        self.save_accounts(&store)
    }

    /// Copy what the server reads from the player's own game. Nothing is written to the game.
    pub fn take_game(&self, game: &Path) -> Result<Vec<String>, String> {
        let exe = fs::read(game.join("FreeRealms.exe")).map_err(|_| {
            format!("{} is not a Free Realms folder: it has no FreeRealms.exe.", game.display())
        })?;
        let key = find_login_key(&exe, LOGIN_KEY_SHA256)
            .ok_or("This FreeRealms.exe does not hold the login key. Choose the folder the launcher installed.")?;
        for table in TABLES {
            if !game.join("Resources").join(table).is_file() {
                return Err(format!("The game folder has no Resources/{table}. Repair the game in the launcher, then try again."));
            }
        }
        if !game.join("locale").join(LOCALE).is_file() {
            return Err(format!("The game folder has no locale/{LOCALE}. Repair the game in the launcher, then try again."));
        }
        let mut notes = Vec::new();
        let fresh = self.data.join("client.new");
        let _ = fs::remove_dir_all(&fresh);
        copy_tree(&game.join("Resources"), &fresh.join("Resources"))?;
        if osfr_tools::identity::Resources::load(&fresh.join("Resources")).is_err() {
            // A game the launcher has not prepared for hosting holds other versions of these.
            for table in LOOK_TABLES {
                let _ = fs::remove_file(fresh.join("Resources").join(table));
            }
            osfr_tools::identity::Resources::load(&fresh.join("Resources"))
                .map_err(|error| format!("The game's character tables cannot be used: {error}"))?;
            notes.push("This game was not prepared by the launcher, so new characters may pick a few unfinished looks.".into());
        }
        fs::create_dir_all(fresh.join("locale"))
            .and_then(|()| fs::copy(game.join("locale").join(LOCALE), fresh.join("locale").join(LOCALE)))
            .map_err(|error| format!("Cannot copy the game's text: {error}"))?;
        swap_in(&fresh, &self.data.join("client"), false)?;
        write_private(&self.login_key(), &key)?;
        Ok(notes)
    }
}

pub fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|_| "This computer gave no secure random numbers.")?;
    Ok(bytes)
}

/// The first 16 digits, as the launcher shows them (`short_fingerprint`).
pub fn fingerprint(identity: &[u8; 32]) -> String {
    let digits = hex(&identity[..8]).to_uppercase();
    let groups: Vec<_> = (0..4).filter_map(|at| digits.get(at * 4..at * 4 + 4)).collect();
    groups.join("-")
}

/// Folders and plain files only: a link could lead anywhere.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    let failed = |error: io::Error| format!("Cannot copy {}: {error}", from.display());
    fs::create_dir_all(to).map_err(failed)?;
    for entry in fs::read_dir(from).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)
                .map_err(|error| format!("Cannot copy {}: {error}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Put a finished copy in place of the old folder, which is kept as `<name>.previous` if asked.
pub fn swap_in(fresh: &Path, place: &Path, keep: bool) -> Result<(), String> {
    let failed = |error: io::Error| format!("Cannot replace {}: {error}", place.display());
    let mut old = place.as_os_str().to_owned();
    old.push(".previous");
    let old = PathBuf::from(old);
    if place.exists() {
        if old.exists() {
            fs::remove_dir_all(&old).map_err(failed)?;
        }
        fs::rename(place, &old).map_err(failed)?;
    }
    if let Err(error) = fs::rename(fresh, place) {
        let _ = fs::rename(&old, place);
        return Err(failed(error));
    }
    if !keep && old.exists() {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

/// The client keeps its 16-byte login key as base64 between two zero bytes.
fn find_login_key(exe: &[u8], sha256: &str) -> Option<[u8; 16]> {
    exe.windows(26).find_map(|w| {
        if w[0] != 0 || w[25] != 0 || &w[23..25] != b"==" {
            return None;
        }
        let (mut bits, mut count, mut out) = (0u32, 0, Vec::with_capacity(16));
        for &c in &w[1..23] {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            bits = bits << 6 | u32::from(value);
            count += 6;
            if count >= 8 {
                count -= 8;
                out.push((bits >> count) as u8);
                bits &= (1 << count) - 1;
            }
        }
        (hex(&Sha256::digest(&out)) == sha256).then(|| out.try_into().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> World {
        let data = std::env::temp_dir().join(format!("freerealms-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        World { data }
    }

    #[test]
    fn the_login_key_is_found_by_its_hash_only() {
        let key: [u8; 16] = std::array::from_fn(|i| i as u8);
        let pin = hex(&Sha256::digest(key));
        let mut exe = b"MZ\0AAAAAAAAAAAAAAAAAAAAAA==\0junk\0".to_vec();
        assert_eq!(find_login_key(&exe, &pin), None);
        exe.extend(b"AAECAwQFBgcICQoLDA0ODw==\0");
        assert_eq!(find_login_key(&exe, &pin), Some(key));
    }

    #[test]
    fn secrets_are_made_once_and_the_console_key_is_new_each_time() {
        let world = scratch("secrets");
        world.make_private().unwrap();
        let identity = world.identity().unwrap();
        assert_eq!(world.identity().unwrap(), identity);
        assert_ne!(world.secret("listing.key").unwrap(), identity);
        fs::write(world.key("bad"), b"short").unwrap();
        assert!(world.secret("bad").is_err(), "a damaged key is never replaced");
        world.ensure_accounts().unwrap();
        world.renew_console().unwrap();
        let first = world.console().unwrap();
        world.renew_console().unwrap();
        let second = world.console().unwrap();
        assert_eq!((first.account, &first.handle), (second.account, &second.handle));
        assert_ne!(first.seed, second.seed);
        let store = world.load_accounts().unwrap();
        assert_eq!(store.public_keys(second.account).unwrap().len(), 1);
        assert_eq!(store.account_ids().count(), 1);
        // Without the file nobody knows the old account's key: a new one is made.
        fs::remove_file(world.key("console.json")).unwrap();
        world.renew_console().unwrap();
        assert_ne!(world.console().unwrap().account, first.account);
        fs::remove_dir_all(&world.data).unwrap();
    }

    #[test]
    fn one_run_at_a_time_and_a_swap_keeps_the_old_folder_when_asked() {
        let world = scratch("lock");
        world.make_private().unwrap();
        assert!(!world.is_running());
        let lock = world.lock_run().unwrap();
        assert!(world.is_running() && world.lock_run().is_err());
        assert!(world.must_be_stopped("test").is_err());
        drop(lock);
        assert!(!world.is_running());
        for (name, text) in [("content", "old"), ("fresh", "new")] {
            fs::create_dir_all(world.data.join(name)).unwrap();
            fs::write(world.data.join(name).join("a"), text).unwrap();
        }
        swap_in(&world.data.join("fresh"), &world.content(), true).unwrap();
        assert_eq!(fs::read(world.content().join("a")).unwrap(), b"new");
        assert_eq!(fs::read(world.data.join("content.previous").join("a")).unwrap(), b"old");
        fs::remove_dir_all(&world.data).unwrap();
    }

    #[test]
    fn the_fingerprint_reads_like_the_launchers() {
        assert_eq!(fingerprint(&[0xAB; 32]), "ABAB-ABAB-ABAB-ABAB");
    }
}
