//! The solo server: the desktop gateway on a thread of the app, reachable from this device only, and
//! the desktop's login service, which only the app itself can call.
use crate::client::Realm;
use ed25519_dalek::SigningKey;
use osfr_tools::{
    account::{AccountFlags, SlotPolicy},
    account_store::{AccountRole, AccountStore, AccountStoreLock, MAX_PUBLIC_KEYS},
    embedded::{bot::NativeLogin, gateway},
    identity::Resources,
    login::{CLIENT_KEY_SHA256, DEFAULT_GATEWAY_TICKET, LoginConfig, LoginService},
    login_auth::login_handle_hash,
    save_lease::{self, Unfinished},
};
use sha2::{Digest, Sha256};
use std::{
    fmt, fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
    },
    thread::JoinHandle,
    time::{Duration, SystemTime},
};

/// The launcher's account name for a local realm, so a save moved from a PC keeps its characters.
const HANDLE: &str = "local";
/// The desktop login server's default.
pub const MAX_CHARACTERS: u32 = 6;
/// The desktop servers run on a main thread; the system's default for others is far smaller.
const STACK: usize = 8 << 20;
/// (R) A save waits for one step of the world and a few small files.
const SAVE_WAIT: Duration = Duration::from_secs(10);
/// What [`Solo::save`] says of a server that hangs or is very slow. Its disk may be fine.
pub const SILENT: &str = "The server of your world does not answer.";

/// In [`SoloConfig::device`].
const LOGIN_KEY: &str = "client-login-key.bin";

/// Five folders that never overlap: only `state` is the player's progress.
#[derive(Clone, Debug)]
pub struct SoloConfig {
    /// The server release's `content` folder. Read only.
    pub content: PathBuf,
    /// The release's `terrain` folder. Read only, and read while playing. Without it nothing
    /// stands on the ground by height and nothing meets walls.
    pub terrain: Option<PathBuf>,
    /// The player's own client files: `Resources/` and `locale/en_us_data.dat`, and
    /// `FreeRealms.exe` for its login key, which a solo world can do without. Read only.
    pub client: PathBuf,
    /// The save, laid out as a PC's `server/state`. Move or replace it only while stopped. The lock
    /// that says so is a file beside it, `state.lock`, so the folder must be called `state`.
    pub state: PathBuf,
    /// This device's keys and what staff commands place in the world, for this one `state`. Never
    /// leaves the device.
    pub device: PathBuf,
}

/// Why [`Solo::start`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// An import or restore of this world was cut off. Nothing was made or changed. Call
    /// `savesync::World::open` on the folder that holds `state`, then start again.
    Unfinished,
    Failed(String),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Unfinished => Unfinished.fmt(f),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for StartError {}

impl From<String> for StartError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<StartError> for String {
    fn from(error: StartError) -> Self {
        error.to_string()
    }
}

/// How the error of [`Solo::start`] begins when the world is older than the accounts and could not be taken over.
pub const OLD_SAVE: &str = "The character of an old save";

/// A running solo server. Dropping it stops it as [`Solo::stop`] does.
pub struct Solo {
    state: PathBuf,
    realm: Realm,
    gateway: gateway::control::Handle,
    /// The gateway, until it is stopped.
    world: Option<JoinHandle<Result<(), String>>>,
    /// Kept until the gateway has written everything and the door is shut: it writes the account store.
    _leases: Leases,
    _only: Only,
}

/// All of a save's locks: `state.lock` beside the folder, then the two in it that older servers know.
type Leases = [fs::File; 3];

/// Hold a save, before anything in it or in its place is made.
fn hold(save: &Path) -> io::Result<Leases> {
    let held = save_lease::take(save, true)?;
    // It goes on without the first where it may not write beside the folder.
    held.try_into().map_err(|_| io::Error::other("no lock can be made beside the save folder"))
}

/// One solo server per process, always on the same save folder: the server keeps the folder of
/// its redeem codes for the life of the process.
struct Only;

static USED: Mutex<(Option<PathBuf>, bool)> = Mutex::new((None, false));

impl Only {
    fn claim(state: &Path) -> Result<Self, String> {
        let mut used = USED.lock().unwrap_or_else(PoisonError::into_inner);
        if used.1 {
            return Err("the solo server is already running".into());
        }
        if used.0.as_deref().is_some_and(|before| before != state) {
            return Err("this app already used another save folder; restart it to change".into());
        }
        *used = (Some(state.to_owned()), true);
        Ok(Self)
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        USED.lock().unwrap_or_else(PoisonError::into_inner).1 = false;
    }
}

/// The way into the running solo server: the login service itself, without a socket. Whoever else
/// is on this device finds no login to use up. Held for one login at a time.
pub(crate) struct Door {
    server_id: [u8; 32],
    accounts: PathBuf,
    identity: PathBuf,
    save: PathBuf,
    gateway: String,
    /// The gateway, for what the app asks of it without a socket.
    world: gateway::control::Handle,
    handoff: [u8; 32],
    tables: Resources,
}

/// A line to the card service of the solo server that runs here; no port leads to it.
pub(crate) fn card_line() -> Result<gateway::card_line::CardLine, String> {
    let door = DOOR.lock().unwrap_or_else(PoisonError::into_inner);
    door.as_ref().ok_or("Card duels are only in your own world so far.")?.world.card_line()
}

static DOOR: Mutex<Option<Door>> = Mutex::new(None);

impl Door {
    /// The world of `realm`, if it is the solo server running here.
    pub(crate) fn world(realm: &Realm) -> Option<gateway::control::Handle> {
        let open = DOOR.lock().unwrap_or_else(PoisonError::into_inner);
        open.as_ref().filter(|door| door.server_id == realm.server_id).map(|door| door.world.clone())
    }

    /// Log in to `realm` if it is the solo server running here.
    pub(crate) fn enter(realm: &Realm) -> Option<Result<NativeLogin, String>> {
        let open = DOOR.lock().unwrap_or_else(PoisonError::into_inner);
        let door = open.as_ref().filter(|door| door.server_id == realm.server_id)?;
        let mut service = match door.service(realm) {
            Ok(service) => service,
            Err(error) => return Some(Err(format!("solo login: {error}"))),
        };
        Some(NativeLogin::over(realm.handle.as_bytes(), move |request| {
            let _held = &open; // `Solo::end` waits for this login.
            let outcome = service.handle(request).map_err(|error| format!("solo login: {error}"))?;
            outcome.replies.into_iter().next().ok_or_else(|| "solo login: no answer".into())
        }))
    }

    /// The broker's rule: only a key of the account opens it.
    fn service(&self, realm: &Realm) -> io::Result<LoginService> {
        let store = AccountStore::load(&self.accounts)?;
        let handle = login_handle_hash(&realm.handle).map_err(io::Error::other)?;
        let keys = store.account_id_by_login_hash(&handle).and_then(|id| store.public_keys(id));
        if !keys.is_some_and(|keys| keys.contains(&realm.public_key())) {
            return Err(io::Error::other("this key does not open the account"));
        }
        self.login(realm.handle.clone())
    }

    /// Saves older than the accounts have one character: the login service makes its account, as a
    /// PC's does. Only for the holder of the save's locks.
    fn adopt(&self) -> Result<(), String> {
        let mut service = self.login(HANDLE.into()).map_err(|error| error.to_string())?;
        let ask = move |request: &[u8]| {
            let outcome = service.handle(request).map_err(|error| error.to_string())?;
            outcome.replies.into_iter().next().ok_or_else(|| "no answer".into())
        };
        NativeLogin::over(HANDLE.as_bytes(), ask).map(drop)
    }

    fn login(&self, session: String) -> io::Result<LoginService> {
        LoginService::new(
            self.tables.clone(),
            LoginConfig {
                identity_file: self.identity.clone(),
                legacy_save_file: self.save.clone(),
                account_store_file: self.accounts.clone(),
                gateway_address: self.gateway.clone(),
                local_session: session,
                gateway_ticket: DEFAULT_GATEWAY_TICKET.into(),
                handoff_key: self.handoff.to_vec(),
                max_characters: MAX_CHARACTERS,
                underage: false,
                open_chat: true,
            },
        )
    }
}

/// Whether new solo servers know the staff commands (`realm goto`, `realm give` and so on).
static STAFF: AtomicBool = AtomicBool::new(false);

/// Every solo server that starts from now on takes staff commands from its player, for tests that
/// must get to a place or a state quickly. The commands go by the account's role alone, without
/// `--dev-tools`, which would open a port. The save it runs is marked as an administrator's, so
/// only ever use a temporary copy. Not in a phone's app; see `staff` in `Cargo.toml`.
#[cfg(any(feature = "staff", not(any(target_os = "ios", target_os = "android"))))]
pub fn staff_for_tests() {
    STAFF.store(true, Ordering::Relaxed);
}

impl Solo {
    /// Start the server and return once it takes players. Blocks for some seconds: call it off the
    /// interface's thread.
    pub fn start(config: &SoloConfig) -> Result<Self, StartError> {
        let failed = |what: &Path, error: io::Error| format!("{}: {error}", what.display());
        let (save, identity) = (config.state.join("character.json"), config.state.join("identity.json"));
        // Not the folder itself: while a transfer replaces it there is none, and none may be made.
        let (Some(root), Some(name)) = (config.state.parent(), config.state.file_name().filter(|name| *name == "state"))
        else {
            // A transfer knows no other name, so it would use other locks.
            return Err(format!("{}: the save folder must be called \"state\"", config.state.display()).into());
        };
        fs::create_dir_all(root).map_err(|error| failed(root, error))?;
        let only = Only::claim(&root.canonicalize().map_err(|error| failed(root, error))?.join(name))?;

        // Another process may be running this save, starting it or replacing it. The gateway takes
        // the same locks over, so there is no moment without them.
        let leases = hold(&save).map_err(|error| match Unfinished::is(&error) {
            true => StartError::Unfinished,
            false => StartError::Failed(format!("another program is using this save ({error})")),
        })?;
        fs::create_dir_all(&config.device).map_err(|error| failed(&config.device, error))?;
        let device = |name: &str| config.device.join(name);
        let login_key = login_key(&config.device, &config.client)?;
        let key = player_key(&config.device)?;
        let (server_id, handoff) = (random()?, random()?);
        write_private(&device("handoff.key"), &handoff)?;
        let accounts = config.state.join("identity.accounts.json");
        let resources = config.client.join("Resources");
        let tables = Resources::load(&resources).map_err(|error| failed(&resources, error))?;
        let (handle, control) = gateway::control::control();
        let mut door = Door {
            server_id,
            accounts: accounts.clone(),
            identity: identity.clone(),
            save: save.clone(),
            gateway: "127.0.0.1:0".into(),
            world: handle.clone(),
            handoff,
            tables,
        };
        // An app that was killed while it changed one of these left its lock: every limited shop item or code would stay busy.
        for name in ["shop-stock.json", "marketplace-sales.json", "redeem-codes.json"] {
            let store = config.state.join(name);
            if config.state.join(format!("{name}.lock")).exists()
                && let Err(error) = account_lock(&leases, &store)
            {
                log::warn!("the lock beside {name} stays: {error}");
            }
        }
        if !accounts.exists() && identity.exists() {
            // An app killed while it did this left its lock, and the login service does not take one over.
            drop(account_lock(&leases, &accounts).map_err(|error| failed(&accounts, error))?);
            door.adopt().map_err(|error| format!("{OLD_SAVE}: {error}"))?;
        }
        enroll(&leases, &accounts, &SigningKey::from_bytes(&key).verifying_key().to_bytes())
            .map_err(|error| failed(&accounts, error))?;

        let path = |path: &Path| path.display().to_string();
        // Before the gateway, which would install the locale without our own rows.
        crate::load_names(&config.client)?;
        let mut args = vec!["127.0.0.1:0".to_owned()];
        for (name, value) in [
            ("--state", &save),
            ("--identity", &identity),
            ("--account-store", &accounts),
            ("--handoff-key-file", &device("handoff.key")),
            ("--resources", &resources),
            ("--content", &config.content),
            ("--client-locale", &config.client.join("locale")),
            ("--world", &device("world")),
        ] {
            args.extend([name.into(), path(value)]);
        }
        if let Some(terrain) = &config.terrain {
            args.extend(["--terrain".into(), path(terrain), "--paged-terrain".into()]);
        }
        let shared = leases.iter().map(fs::File::try_clone).collect::<io::Result<_>>();
        // The app has a line of its own to the card game (`card_line`).
        let control = control.holding(shared.map_err(|error| failed(&save, error))?).without_card_port();
        let (world, address) = spawn("solo-gateway", move |ready| {
            gateway::run(&args, Some(control), ready).map_err(|error| error.to_string())
        })?;
        door.gateway = address.to_string();
        *DOOR.lock().unwrap_or_else(PoisonError::into_inner) = Some(door);
        Ok(Self {
            state: config.state.clone(),
            realm: Realm {
                login: address,
                broker: address,
                server_id,
                handle: HANDLE.into(),
                key,
                login_key,
            },
            gateway: handle,
            world: Some(world),
            _leases: leases,
            _only: only,
        })
    }

    /// Where and as whom `Client::connect` plays on this server.
    pub fn realm(&self) -> &Realm {
        &self.realm
    }

    /// Whether the save has characters, whoever they belong to.
    pub fn has_characters(&self) -> Result<bool, String> {
        let store = AccountStore::load(&self.state.join("identity.accounts.json"));
        store.map(|store| store.characters().next().is_some()).map_err(|error| format!("the accounts of this world: {error}"))
    }

    /// Whether the server still serves. A phone may take the sockets of a suspended app; then
    /// this turns false, the player is saved, and a new [`Solo::start`] is needed.
    pub fn running(&self) -> bool {
        self.world.as_ref().is_some_and(|world| !world.is_finished())
    }

    /// Write everything that is not on disk yet; the server keeps running. Call it when the app is
    /// about to be suspended. Every file is replaced whole, so being killed later loses nothing
    /// up to here. An error means something may be unsaved.
    pub fn save(&self) -> Result<(), String> {
        self.gateway.save_then(SAVE_WAIT, |saved| saved).map_err(|_| SILENT.to_owned())?
    }

    /// [`Solo::save`], and a copy of the whole save folder in `copy` (which must not exist yet),
    /// taken while nothing changes, for sending to another device.
    pub fn save_copy(&self, copy: &Path) -> Result<(), String> {
        let (state, copy) = (self.state.clone(), copy.to_owned());
        self.gateway.save_then(SAVE_WAIT, move |saved| {
            saved?;
            let failed = |error: io::Error| format!("copying the save: {error}");
            if copy.exists() {
                return Err(format!("{} exists already", copy.display()));
            }
            // A login on another thread may be writing the account store.
            let _accounts = AccountStoreLock::acquire(&state.join("identity.accounts.json"))
                .map_err(failed)?;
            let mut name = copy.clone().into_os_string();
            name.push(".partial");
            let partial = PathBuf::from(name);
            if partial.exists() {
                fs::remove_dir_all(&partial).map_err(failed)?;
            }
            copy_tree(&state, &partial)
                .and_then(|()| fs::rename(&partial, &copy))
                .map_err(failed)
        })?
    }

    /// End every session, save and stop. `Ok` means everything is on disk and the save folder is
    /// free to be moved, also after the system had already broken the server's socket.
    pub fn stop(mut self) -> Result<(), String> {
        self.end()
    }

    fn end(&mut self) -> Result<(), String> {
        *DOOR.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.gateway.stop();
        let mut fault = String::new();
        if let Some(Err(error)) = self.world.take().map(finished) {
            log::error!("solo server: {error}");
            fault = error;
        }
        if self.gateway.saved() { Ok(()) } else { Err(format!("the save may be incomplete: {fault}")) }
    }
}

impl Drop for Solo {
    fn drop(&mut self) {
        if self.world.is_some() {
            let _ = self.end();
        }
    }
}

fn finished(thread: JoinHandle<Result<(), String>>) -> Result<(), String> {
    thread.join().unwrap_or_else(|_| Err("a server thread panicked".into()))
}

type Ready<T> = Box<dyn FnOnce(T) + Send>;

/// Run a server on a thread and wait until it reports its address, or ends with an error.
fn spawn<T: Send + 'static>(
    name: &str,
    serve: impl FnOnce(Ready<T>) -> Result<(), String> + Send + 'static,
) -> Result<(JoinHandle<Result<(), String>>, T), String> {
    let (sender, receiver) = sync_channel(1);
    let ready: Ready<T> = Box::new(move |address| {
        let _ = sender.send(address);
    });
    let thread = std::thread::Builder::new()
        .name(name.into())
        .stack_size(STACK)
        .spawn(move || serve(ready))
        .map_err(|error| format!("{name}: {error}"))?;
    match receiver.recv() {
        Ok(address) => Ok((thread, address)),
        Err(_) => {
            let error = finished(thread).err().unwrap_or("it stopped at once".into());
            Err(format!("{name}: {error}"))
        }
    }
}

/// The login key, if this device has it. A damaged file counts as none, so that the key is taken anew.
pub fn kept_login_key(device: &Path) -> Option<[u8; 16]> {
    let key: [u8; 16] = fs::read(device.join(LOGIN_KEY)).ok()?.try_into().ok()?;
    (format!("{:x}", Sha256::digest(key)) == CLIENT_KEY_SHA256).then_some(key)
}

/// The key taken from the client earlier, or from its `FreeRealms.exe` now. A phone's own download
/// has no such program (`fr_fetch::program` brings the key before a visit to another world). A solo world's
/// login never leaves the app, so there any key will do.
fn login_key(device: &Path, client: &Path) -> Result<[u8; 16], String> {
    if let Some(key) = kept_login_key(device) {
        return Ok(key);
    }
    let exe = client.join("FreeRealms.exe");
    if !exe.exists() {
        return Ok(*random()?.first_chunk().expect("32 bytes have 16"));
    }
    let bytes = fs::read(&exe).map_err(|error| format!("{}: {error}", exe.display()))?;
    keep_login_key(device, &bytes)
}

/// Take the login key out of the player's `FreeRealms.exe`, or out of the part that has it, and keep it with
/// the device's own keys. `device` is [`SoloConfig::device`].
pub fn keep_login_key(device: &Path, program: &[u8]) -> Result<[u8; 16], String> {
    let key = crate::login_key(program).ok_or("this FreeRealms.exe does not hold the login key")?;
    write_private(&device.join(LOGIN_KEY), &key)?;
    Ok(key)
}

fn random() -> Result<[u8; 32], String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "no secure random numbers")?;
    Ok(bytes)
}

/// The public half of this device's own key, for `savesync::Device::login_key`. The key is made on
/// first use; no server needs to run. `device` is [`SoloConfig::device`].
pub fn device_key(device: &Path) -> Result<[u8; 32], String> {
    Ok(SigningKey::from_bytes(&player_key(device)?).verifying_key().to_bytes())
}

/// The secret half. Whoever comes first makes it, under a lock on the file itself, so that everybody
/// gets the same one, in other processes too.
fn player_key(device: &Path) -> Result<[u8; 32], String> {
    let path = device.join("player.key");
    let failed = |error: io::Error| format!("{}: {error}", path.display());
    fs::create_dir_all(device).map_err(failed)?;
    let mut options = fs::File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path).map_err(failed)?;
    file.lock().map_err(failed)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(failed)?;
    if let Ok(key) = bytes.try_into() {
        return Ok(key);
    }
    // New, or cut off while it was written, and then nobody has it.
    let key = random()?;
    let written = file.set_len(0).and_then(|()| file.rewind()).and_then(|()| file.write_all(&key));
    written.and_then(|()| file.sync_all()).map_err(failed)?;
    Ok(key)
}

/// Replaces the file whole: whoever reads it meanwhile, or after a power cut, finds the old or the new one.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // Two at once would share the new file.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let new = path.with_extension("new");
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&new)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&new, path))
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The writer's lock of the account store, or of a file beside it that has the same kind, only for the holder of all the
/// save's locks. No server runs on
/// the save then and no transfer replaces it, so a lock file is left over from an app that was killed while writing, and would refuse
/// every login; or another tool is writing, which takes milliseconds. Only a lock that stays the same
/// for as long as a writer waits is removed.
fn account_lock(_held: &Leases, accounts: &Path) -> io::Result<AccountStoreLock> {
    let mut lock = accounts.as_os_str().to_owned();
    lock.push(".lock");
    let seen = || -> Option<(Vec<u8>, SystemTime)> {
        Some((fs::read(&lock).ok()?, fs::metadata(&lock).ok()?.modified().ok()?))
    };
    let before = seen();
    match AccountStoreLock::acquire(accounts) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if before.is_none() || seen() != before {
                return Err(error);
            }
            fs::remove_file(&lock)?;
            AccountStoreLock::acquire(accounts)
        }
        taken => taken,
    }
}

/// Let this device's key into the local account, made if the save has none.
fn enroll(held: &Leases, accounts: &Path, key: &[u8; 32]) -> io::Result<()> {
    let _lock = account_lock(held, accounts)?;
    let mut store = if accounts.is_file() { AccountStore::load(accounts)? } else { AccountStore::new() };
    let handle = login_handle_hash(HANDLE).map_err(|_| io::Error::other("account name"))?;
    let id = match store.account_id_by_login_hash(&handle) {
        Some(id) => id,
        None => store.create_account(handle, AccountFlags::NEW_ACCOUNT, SlotPolicy { max_characters: MAX_CHARACTERS })?,
    };
    let known = store.public_keys(id).unwrap_or_default().to_vec();
    if STAFF.load(Ordering::Relaxed) {
        store.set_account_role_offline(id, AccountRole::Admin)?;
        store.save(accounts)?;
    }
    if known.contains(key) {
        return Ok(());
    }
    // The newest makes room: the first is the PC the save came from, which must still get in.
    if let Some(newest) = known.last().filter(|_| known.len() >= MAX_PUBLIC_KEYS) {
        store.remove_public_key(id, newest)?;
    }
    store.add_public_key(id, key)?;
    store.save(accounts)
}

/// Copy a save folder without lock files and half-written ones.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            copy_tree(&path, &target)?;
        } else if !path.extension().is_some_and(|kind| kind == "lock" || kind == "tmp") {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_login_key_is_none_and_a_new_file_replaces_it_whole() {
        let dir = std::env::temp_dir().join(format!("freerealms-net-login-key-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LOGIN_KEY);
        for damaged in [&[0; 16][..], &[], &[1; 7]] {
            fs::write(&path, damaged).unwrap();
            assert_eq!(kept_login_key(&dir), None);
        }
        // Several at once, and somebody who reads meanwhile: never half a file, and nothing left over.
        write_private(&path, &[2; 16]).unwrap();
        std::thread::scope(|scope| {
            for byte in [3, 4] {
                scope.spawn({
                    let path = &path;
                    move || (0..50).for_each(|_| write_private(path, &[byte; 16]).unwrap())
                });
            }
            (0..5000).for_each(|_| assert_eq!(fs::read(&path).unwrap().len(), 16));
        });
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_save_from_a_pc_lets_this_device_in_and_keeps_the_pc() {
        let dir = std::env::temp_dir().join(format!("freerealms-net-enroll-{}", std::process::id()));
        let accounts = dir.join("state/identity.accounts.json");
        let held = hold(&dir.join("state/character.json")).unwrap();
        let public = |seed: u8| SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes();
        for seed in 1..=6 {
            enroll(&held, &accounts, &public(seed)).unwrap();
            enroll(&held, &accounts, &public(seed)).unwrap();
        }
        let store = AccountStore::load(&accounts).unwrap();
        assert_eq!(store.account_ids().count(), 1);
        assert_eq!(store.public_keys(1).unwrap(), [public(1), public(2), public(3), public(6)]);
        // A killed app's lock goes; one that somebody works with stays.
        let lock = dir.join("state/identity.accounts.json.lock");
        fs::write(&lock, "pid=1").unwrap();
        enroll(&held, &accounts, &public(1)).unwrap();
        assert!(!lock.exists());
        fs::write(&lock, "pid=1").unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                fs::write(&lock, "pid=2").unwrap();
            });
            assert!(enroll(&held, &accounts, &public(1)).is_err());
        });
        assert_eq!(fs::read(&lock).unwrap(), b"pid=2");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn everybody_gets_the_one_key_of_the_device() {
        let dir = std::env::temp_dir().join(format!("freerealms-net-key-{}", std::process::id()));
        for round in 0..50 {
            let device = dir.join(round.to_string());
            if round % 2 == 1 {
                fs::create_dir_all(&device).unwrap();
                fs::write(device.join("player.key"), [7; 20]).unwrap(); // Cut off.
            }
            let together = std::sync::Barrier::new(8);
            let keys: Vec<_> = std::thread::scope(|scope| {
                let one = |start: bool| {
                    let (together, device) = (&together, &device);
                    scope.spawn(move || {
                        together.wait();
                        // `Solo::start` takes the secret half.
                        let secret = |key| SigningKey::from_bytes(&key).verifying_key().to_bytes();
                        if start { player_key(device).map(secret) } else { device_key(device) }.unwrap()
                    })
                };
                let all: Vec<_> = (0..8).map(|n| one(n % 2 == 0)).collect();
                all.into_iter().map(|one| one.join().unwrap()).collect()
            });
            assert!(keys.iter().all(|key| *key == keys[0]) && device_key(&device).unwrap() == keys[0]);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A second process that starts once overwrote the first one's keys, and nobody could log in.
    #[test]
    fn a_start_beside_another_server_touches_nothing_of_it() {
        let dir = std::env::temp_dir().join(format!("freerealms-net-beside-{}", std::process::id()));
        let config = SoloConfig {
            content: dir.join("content"),
            terrain: None,
            client: dir.join("client"),
            state: dir.join("state"),
            device: dir.join("device"),
        };
        let misnamed = SoloConfig { state: dir.join("save"), ..config.clone() };
        assert!(Solo::start(&misnamed).err().unwrap().to_string().contains("must be called"));
        // A first transfer has only the lock beside the folder, which is not there yet.
        fs::create_dir_all(&dir).unwrap();
        let transfer = fs::File::create(dir.join("state.lock")).unwrap();
        transfer.lock().unwrap();
        let refused = Solo::start(&config).err().unwrap().to_string();
        assert!(refused.contains("another program is using this save"), "{refused}");
        assert!(!config.state.exists() && !config.device.exists(), "nothing in its way");
        drop(transfer);
        let running = hold(&config.state.join("character.json")).unwrap();
        let lock = config.state.join("identity.accounts.json.lock");
        fs::write(&lock, "pid=1").unwrap();
        fs::create_dir_all(&config.device).unwrap();
        fs::write(config.device.join("handoff.key"), "the first one's").unwrap();
        let refused = Solo::start(&config).err().unwrap().to_string();
        assert!(refused.contains("another program is using this save"), "{refused}");
        assert_eq!(fs::read(config.device.join("handoff.key")).unwrap(), b"the first one's");
        assert_eq!(fs::read_dir(&config.device).unwrap().count(), 1, "no new key either");
        assert!(lock.exists(), "a live lock stays");
        drop(running);
        let refused = Solo::start(&config).err().unwrap().to_string();
        assert!(refused.contains("Resources"), "now it gets further: {refused}");
        fs::remove_dir_all(&dir).unwrap();
    }
}
