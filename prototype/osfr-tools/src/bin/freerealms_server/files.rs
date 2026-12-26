//! The data folder. Its layout is the launcher's `server/` folder plus the parts that the
//! launcher keeps elsewhere, and the one `packaging/linux/server/prepare.py` fills:
//!
//! ```text
//! server.conf                     the settings
//! content/ terrain/               the world
//! client/Resources client/locale  copied from the player's own game (`game.rs`)
//! state/                          accounts, characters, whitelist.txt, admin-audit/,
//!                                 cheats-used.json (once cheats were on; never removed)
//! keys/                           server.id (the identity), listing.key, console.json,
//!                                 client-login-key.bin (from FreeRealms.exe), handoff.key
//! reports/                        what players reported; in no backup and no copy of the world
//! logs/ backups/ run/             what the servers said, copies, and the running server's notes
//! ```
use super::api::{hex, unhex32};
use super::config::Config;
use super::system::{private_dir, write_private};
use osfr_tools::account::{AccountFlags, SlotPolicy};
use osfr_tools::account_store::{AccountRole, AccountStore, AccountStoreLock};
use osfr_tools::login_auth::login_handle_hash;
use osfr_tools::save_lease::{self, Unfinished};
use osfr_tools::save_moves::{PREVIOUS, READY, REPLACED, change_locks, drop_left_locks};
use osfr_tools::server_rules;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// SHA-256 of the login key every client holds (`launcher/src/local.rs` `LOGIN_KEY_SHA256`).
pub const LOGIN_KEY_SHA256: &str = "61af8e29bc4e31ee0d642b55aca16c14fe0e25c8996cbab7ee6e558c64fa28f1";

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
pub const LOOK_TABLES: [&str; 3] = [
    "CharacterCreate/CharacterCreateItemMappings.txt",
    "CharacterCreateCustomizationSkinTone.txt",
    "CharacterCreateCustomizationFaceType.txt",
];
/// The gateway reads the English text for item and quest names.
pub const LOCALE: &str = "en_us_data.dat";

/// The folder inside a restored or imported world with its keys and settings, until they are in their places.
const ARRIVING: &str = ".arriving";
/// In it: the name of the backup for the world that was here.
const BACKUP: &str = "backup";

/// The keys that make this server itself. `handoff.key` lives for one run only.
pub const KEYS: [&str; 3] = ["server.id", "listing.key", "console.json"];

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
    /// What players reported, by the server itself. Not in `state`, so no backup or import copies it.
    pub fn reports(&self) -> PathBuf {
        self.data.join("reports").join("player-reports.jsonl")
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
        let old = self.data.exists();
        private_dir(&self.data).map_err(|error| match old && cfg!(windows) {
            // The one folder that the host chooses.
            true => format!("{error} Choose a folder that does not exist yet, inside your user folder."),
            false => error,
        })?;
        if !self.state().exists() {
            // Perhaps a transfer was cut off just here. A folder made now would take its world's place.
            drop(hold_saves(&self.data)?);
        }
        for name in ["state", "keys", "logs", "backups", "run", "reports"] {
            private_dir(&self.data.join(name))?;
        }
        Ok(())
    }

    pub fn previous(&self) -> PathBuf {
        self.data.join(format!("state.{PREVIOUS}"))
    }

    /// The settings and the keys that make this server itself, as far as they are there.
    pub fn copy_settings(&self, to: &Path) -> Result<(), String> {
        private_dir(to)?;
        private_dir(&to.join("keys"))?;
        let files = KEYS.iter().map(|name| (self.key(name), to.join("keys").join(name)));
        for (from, to) in files.chain([(self.config(), to.join("server.conf"))]) {
            match fs::read(&from) {
                Ok(bytes) => write_private(&to, &bytes)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("Cannot read {}: {error}", from.display())),
            }
        }
        Ok(())
    }

    /// A folder in `backups/` that is not there yet.
    pub fn new_backup(&self, kind: &str) -> PathBuf {
        let time: String = super::run::stamp(super::admin::now()).replace(' ', "-").replace(':', "");
        let named = |n| if n == 1 { format!("freerealms-{kind}-{time}") } else { format!("freerealms-{kind}-{time}-{n}") };
        (1..).map(|n| self.backups().join(named(n))).find(|to| !to.exists()).unwrap_or_default()
    }

    /// The copy that is to become `state/`.
    pub fn fresh(&self) -> PathBuf {
        self.data.join("state.new")
    }

    /// In a world that has just come in: its keys and settings, until they are in their places.
    fn arriving(&self) -> PathBuf {
        self.state().join(ARRIVING)
    }

    /// Put `fresh()` in place of `state/`, for the holder of `hold_saves`, with its keys and settings. What
    /// was here, if anything, moves into `backups/` with its own; the answer is where. The keys and
    /// settings travel inside the new folder, so its one move decides: before it nothing is changed, and
    /// after it `finish_restore` of the next command can do the rest. `copy_world` made sure that nothing is
    /// in the way.
    pub fn replace_state(&self, kind: &str, keys: &[(&str, Vec<u8>)], settings: Option<&[u8]>) -> Result<Option<PathBuf>, String> {
        let (state, previous, fresh) = (self.state(), self.previous(), self.fresh());
        let arriving = fresh.join(ARRIVING);
        private_dir(&arriving)?;
        for (name, bytes) in keys {
            write_private(&arriving.join(name), bytes)?;
        }
        if let Some(settings) = settings {
            write_private(&arriving.join("server.conf"), settings)?;
        }
        let kept = self.new_backup(kind);
        let name = kept.file_name().unwrap_or_default().to_string_lossy().into_owned();
        write_private(&arriving.join(BACKUP), name.as_bytes())?;

        let failed = |error: io::Error| format!("Cannot replace {}: {error}", state.display());
        if state.exists() {
            fs::rename(&state, &previous).map_err(failed)?;
        }
        fs::rename(&fresh, &state).map_err(|error| match previous.exists().then(|| fs::rename(&previous, &state)) {
            Some(Err(undo)) => format!(
                "{}. The world that was here could not be put back either ({undo}). It is in {}. If another program made \
                 a new {} meanwhile, stop that program. Then type: freerealms-server setup --yes   That puts the world back, \
                 or says how, if somebody has played in the new one.",
                failed(error),
                previous.display(),
                state.display()
            ),
            _ => failed(error),
        })?;
        self.complete().map_err(|error| {
            format!("The new world is in its place, but its keys and settings are not yet: {error}. When that is repaired, \
                     this does the rest: freerealms-server setup --yes")
        })
    }

    /// The rest of a replacement, once the new world is in its place. It can stop anywhere and be repeated:
    /// the earlier world's keys and settings are copied to its backup before any of them is replaced.
    fn complete(&self) -> Result<Option<PathBuf>, String> {
        let (previous, arriving) = (self.previous(), self.arriving());
        let failed = |path: &Path, error: io::Error| format!("Cannot move {}: {error}", path.display());
        let note = arriving.join(BACKUP);
        let named = fs::read_to_string(&note).ok().filter(|name| name.starts_with("freerealms-before-") && !name.contains(['/', '\\']));
        let kept = named.as_ref().map_or_else(|| self.new_backup("before-restore"), |name| self.backups().join(name));
        if holds_files(&previous).map_err(|error| failed(&previous, error))? {
            private_dir(&self.backups())?;
            private_dir(&kept)?;
            fs::rename(&previous, kept.join("state")).map_err(|error| failed(&previous, error))?;
        } else if previous.exists() {
            fs::remove_dir_all(&previous).map_err(|error| failed(&previous, error))?;
        }
        if named.is_some() {
            // Also if no world was here: there is no other copy of them.
            if kept.exists() || KEYS.map(|name| self.key(name)).into_iter().chain([self.config()]).any(|path| path.is_file()) {
                private_dir(&self.backups())?;
                self.copy_settings(&kept)?;
            }
            fs::remove_file(&note).map_err(|error| failed(&note, error))?;
        }
        if arriving.exists() {
            private_dir(&self.data.join("keys"))?;
            let places = KEYS.iter().map(|name| (*name, self.key(name))).chain([("server.conf", self.config())]);
            for (name, place) in places {
                match fs::read(arriving.join(name)) {
                    Ok(bytes) => write_private(&place, &bytes)?,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(failed(&arriving.join(name), error)),
                }
            }
            fs::remove_dir_all(&arriving).map_err(|error| failed(&arriving, error))?;
        }
        Ok(kept.exists().then_some(kept))
    }

    /// Whether the keys and settings of a restored or imported world are still to come.
    pub fn half_restored(&self) -> bool {
        self.arriving().exists()
    }

    /// What is unfinished here, and what to do about it; for a command that only tells something. Looks,
    /// and changes nothing.
    pub fn unfinished(&self) -> Option<String> {
        if let Some(message) = waiting(&self.data) {
            return Some(message);
        }
        let next = format!(
            "Stop the server if one plays on it, then type: freerealms-server setup --yes --data \"{}\"   Nothing was changed.",
            self.data.display()
        );
        if self.half_restored() {
            return Some(format!(
                "A restore or import is unfinished: its world is here, but its keys and settings are not in their places. {next}"
            ));
        }
        if !self.previous().exists() {
            return None;
        }
        match holds_files(&self.state()) {
            Ok(false) => Some(format!("A restore or import was cut off, and the world that was here is in state.{PREVIOUS}. {next}")),
            Ok(true) if self.fresh().exists() => Some(self.two_worlds()),
            Ok(true) => None,
            Err(error) => Some(format!("Cannot look into {}: {error}", self.state().display())),
        }
    }

    /// Either `state/` was made in the gap of a restore, or that is long past and it has been played since.
    fn two_worlds(&self) -> String {
        choices(
            &self.data,
            &format!(
                "Two worlds are in {}, and this program does not choose one by itself. (state.new is a copy that a restore or \
                 import left. Leave it there until you have chosen.)",
                self.data.display()
            ),
            &[
                ("state", "the world in use now", "newer-world"),
                (&format!("state.{PREVIOUS}"), "a world that a restore or import put aside", "earlier-world"),
            ],
        )
    }

    /// Finish a restore or import that was cut off, before a command that starts or changes something. If its
    /// world is in its place, the rest follows. If there is no world, the one that was here goes back. A
    /// `state/` with any save in it is never moved: no mark could tell whether it has been played since.
    pub fn finish_restore(&self) -> Result<(), String> {
        let (state, previous) = (self.state(), self.previous());
        if !previous.exists() && !self.half_restored() {
            return Ok(());
        }
        let saves = match save_lease::hold_to_repair(&state) {
            Ok(held) => held,
            // A server plays on the world that is here. An earlier one beside it can wait.
            Err(error) if error.kind() == io::ErrorKind::WouldBlock && state.exists() => {
                return self.unfinished().map_or(Ok(()), |message| Err(format!("{}\n{message}", hold_failed(&self.data, &error))));
            }
            Err(error) => return Err(hold_failed(&self.data, &error)),
        };
        let failed = |error: io::Error| format!("Cannot move {}: {error}. Nothing was changed.", previous.display());
        let transfer = [READY, REPLACED].iter().any(|ending| self.data.join(format!("state.{ending}")).exists());
        // Another command may have done it meanwhile.
        if !self.half_restored() && (!previous.exists() || transfer) {
            return Ok(());
        }
        let played = holds_files(&state).map_err(failed)?;
        let half = self.half_restored();
        if half || (played && !self.fresh().exists()) {
            let kept = self.complete().map_err(|error| {
                format!("A restore or import into {} is unfinished: its world is there, but not all of its keys and settings. {error}. \
                         Repair that, then run this command again.", self.data.display())
            })?;
            if half {
                println!("A restore or import was cut off after its world had moved in. It is finished now.");
            }
            if let Some(kept) = kept {
                let what = if half { "What was here before it".to_owned() } else { format!("The earlier world in state.{PREVIOUS}") };
                println!("{what} is kept in {}", kept.display());
            }
            return Ok(());
        }
        if played {
            // `choices` looks whether anybody else holds them.
            drop(saves);
            return Err(self.two_worlds());
        }
        if state.exists() {
            fs::remove_dir_all(&state).map_err(failed)?;
        }
        fs::rename(&previous, &state).map_err(failed)?;
        println!("A restore or import was cut off. The world that was here before it is back in its place.");
        // Only a copy.
        let _ = fs::remove_dir_all(self.fresh());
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
            if Unfinished::is(&error) {
                waiting(&self.data).unwrap_or_else(|| error.to_string())
            } else if matches!(error.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::WouldBlock) {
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

    /// The locks that a killed server of ours, or a power cut, left. Only `run` calls this, while it holds the
    /// run lock and before it starts a server.
    pub fn clear_old_locks(&self) {
        drop_left_locks(&self.state());
    }

    /// Such a lock names its writer: remove those left by a server of ours that has just ended.
    pub fn clear_locks_of(&self, pid: u32) {
        for lock in change_locks(&self.state()) {
            if fs::read_to_string(&lock).is_ok_and(|text| text.trim() == format!("pid={pid}")) {
                let _ = fs::remove_file(lock);
            }
        }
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

/// Hold the saves in `data` while they are copied or replaced, so that no server plays on them and no
/// phone transfer replaces them meanwhile. The run lock alone is not enough: the launcher and a gateway
/// started by hand do not take it.
pub fn hold_saves(data: &Path) -> Result<Vec<File>, String> {
    save_lease::hold(&data.join("state")).map_err(|error| hold_failed(data, &error))
}

fn hold_failed(data: &Path, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::WouldBlock => format!(
            "The world in {} is in use: a server or the game is running on it, or it is being copied. Close that first, then try again.",
            data.display()
        ),
        _ if Unfinished::is(error) => waiting(data).unwrap_or_else(|| error.to_string()),
        _ => format!("Cannot lock the world in {}: {error}", data.display()),
    }
}

/// What to do about a world that waits beside `state/` in this folder, or `None` if none does.
/// A hosted server never chooses between two worlds by itself, and `savesync` never opens its folder.
pub fn waiting(data: &Path) -> Option<String> {
    if !Unfinished::waits_beside(&data.join("state")) {
        return None;
    }
    let there = |name: &str| data.join(name).exists();
    let [ready, replaced] = [READY, REPLACED].map(|ending| format!("state.{ending}"));
    let shown = data.display();
    if !there(&ready) && !there(&replaced) {
        return Some(format!(
            "A restore or import in {shown} was cut off. The world that was there is in state.{PREVIOUS}. Put it back with: \
             freerealms-server setup --yes --data \"{shown}\"   Nothing was changed."
        ));
    }
    if !there("server.conf") {
        return Some(format!(
            "A world is still being moved into {shown}: that was cut off before the end. Open the launcher or the phone app \
             that was moving it once, and it finishes that by itself. Then try again. Nothing was changed."
        ));
    }
    // `savesync` names the arriving world `state.ready`, moves `state` to `state.replaced`, then `state.ready` to `state`.
    let state = match (there(&ready), there(&replaced)) {
        (true, true) => ("the world made here after the move was cut off", "newer-world"),
        (true, false) => ("the earlier world, which was here before", "earlier-world"),
        _ => ("the arriving world, already in its place", "arriving-world"),
    };
    let all = [
        (ready.as_str(), "the arriving world", "arriving-world"),
        (replaced.as_str(), "the earlier world, which was here before", "earlier-world"),
        ("state", state.0, state.1),
    ];
    let worlds: Vec<_> = all.into_iter().filter(|(name, ..)| there(name)).collect();
    Some(choices(data, &format!("Moving a world into {shown} was cut off, and this server does not choose a world by itself."), &worlds))
}

/// The worlds in `data`, each with its folder, what it is and its name when put aside, and the steps to
/// play any one of them. No steps while the saves are in use: a server would go on in the world that they
/// put in place. The caller must not hold the saves.
fn choices(data: &Path, why: &str, worlds: &[(&str, &str, &str)]) -> String {
    let there = |name: &str| data.join(name).exists();
    let mut text = format!("{why} Nothing was changed. These are there:");
    for (name, what, _) in worlds {
        text += &format!("\n  - {name}: {what}");
    }
    if save_lease::hold_to_repair(&data.join("state")).is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock) {
        return text + "\nThe world is in use. Stop the server and the game first. Then run this command again for the steps to play either world.";
    }
    text += "\nStop the server and the game first.";
    let mv = |from: &str, to: &str| format!("\n  - mv \"{}\" \"{}\"", data.join(from).display(), data.join(to).display());
    for (keep, what, _) in worlds {
        text += &format!("\nTo play {keep} ({what}), type this:");
        for (name, _, aside) in worlds.iter().filter(|(name, ..)| name != keep) {
            let free = (1..).map(|n| if n == 1 { (*aside).to_owned() } else { format!("{aside}-{n}") }).find(|name| !there(name));
            text += &mv(name, &free.unwrap_or_default());
        }
        if *keep != "state" {
            text += &mv(keep, "state");
        }
    }
    text + "\nEvery other world stays in this folder under its new name. After that: freerealms-server setup --yes"
}

/// Copy the world in `from` to `fresh()`, for the holder of its saves and of this world's.
pub fn copy_world(from: &Path, world: &World) -> Result<PathBuf, String> {
    if from.join("state").join(ARRIVING).exists() {
        return Err(format!(
            "The world in {0} is itself half restored: its keys and settings are not in their places. Finish that first with: \
             freerealms-server setup --yes --data \"{0}\"   Nothing was changed.",
            from.display()
        ));
    }
    // Looked at before the copy is made: a server may have ended since `finish_restore` left them.
    if world.previous().exists() || world.half_restored() {
        return Err("An earlier restore or import is unfinished here. Run this command again. Nothing was changed.".into());
    }
    let fresh = world.fresh();
    if fresh.exists() {
        fs::remove_dir_all(&fresh).map_err(|error| format!("Cannot remove {}: {error}", fresh.display()))?;
    }
    private_dir(&fresh)?;
    copy_tree(&from.join("state"), &fresh).inspect_err(|_| {
        let _ = fs::remove_dir_all(&fresh);
    })?;
    // This world's own cheats mark stays: neither an older backup nor another world takes it away.
    if server_rules::cheats_used(&world.state()) {
        server_rules::remember_cheats(&fresh).map_err(|error| format!("Cannot keep the cheats mark: {error}"))?;
    }
    for lock in change_locks(&fresh) {
        let _ = fs::remove_file(lock);
    }
    Ok(fresh)
}

/// Whether there is anything to lose in a folder of saves: more than empty folders and locks.
fn holds_files(dir: &Path) -> io::Result<bool> {
    let entries = match fs::read_dir(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        entries => entries?,
    };
    for entry in entries {
        let entry = entry?;
        let lock = entry.path().extension().is_some_and(|ending| ending == "lock");
        if if entry.file_type()?.is_dir() { holds_files(&entry.path())? } else { !lock } {
            return Ok(true);
        }
    }
    Ok(false)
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

/// Put a finished copy in place of the old folder, which is kept as `<name>.previous` if asked. Never for
/// the players' world: that is `World::replace_state`.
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
pub fn find_login_key(exe: &[u8], sha256: &str) -> Option<[u8; 16]> {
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
        // What a killed server left goes at the next start when it is old, and at once when its writer is known.
        for name in ["identity.accounts.json", "shop-stock.json", "marketplace-sales.json", "redeem-codes.json"] {
            let lock = world.state().join(format!("{name}.lock"));
            fs::write(&lock, "pid=7\n").unwrap();
            world.clear_old_locks();
            world.clear_locks_of(8);
            assert!(lock.exists(), "{name}: perhaps in use");
            world.clear_locks_of(7);
            assert!(!lock.exists(), "{name}");
            let old = File::create(&lock).unwrap();
            old.set_modified(std::time::SystemTime::now() - Duration::from_secs(120)).unwrap();
            drop(old);
            world.clear_old_locks();
            assert!(!lock.exists(), "{name}");
        }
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
