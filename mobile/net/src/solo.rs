//! The solo server: the desktop gateway and login server on two threads of the app, reachable from
//! this device only.
use crate::client::Realm;
use ed25519_dalek::SigningKey;
use osfr_tools::{
    account::{AccountFlags, SlotPolicy},
    account_store::{AccountStore, AccountStoreLock, MAX_PUBLIC_KEYS},
    embedded::{gateway, login},
    login_auth::login_handle_hash,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::sync_channel,
    },
    thread::JoinHandle,
    time::Duration,
};

/// The launcher's account name for a local realm, so a save moved from a PC keeps its characters.
const HANDLE: &str = "local";
/// The desktop servers run on a main thread; the system's default for others is far smaller.
const STACK: usize = 8 << 20;
/// (R) A save waits for one step of the world and a few small files.
const SAVE_WAIT: Duration = Duration::from_secs(10);

/// Five folders that never overlap: only `state` is the player's progress.
#[derive(Clone, Debug)]
pub struct SoloConfig {
    /// The server release's `content` folder. Read only.
    pub content: PathBuf,
    /// The release's `terrain` folder. Read only, and read while playing. Without it nothing
    /// stands on the ground by height and nothing meets walls.
    pub terrain: Option<PathBuf>,
    /// The player's own client files: `Resources/`, `locale/en_us_data.dat` and, until the login
    /// key was taken from it once, `FreeRealms.exe`. Read only.
    pub client: PathBuf,
    /// The save, laid out as a PC's `server/state`. Move or replace it only while stopped.
    pub state: PathBuf,
    /// This device's keys and what staff commands place in the world. Never leaves the device.
    pub device: PathBuf,
}

/// A running solo server. Dropping it stops it as [`Solo::stop`] does.
pub struct Solo {
    state: PathBuf,
    realm: Realm,
    gateway: gateway::control::Handle,
    login_stop: Arc<AtomicBool>,
    /// The gateway and the login server.
    threads: Vec<JoinHandle<Result<(), String>>>,
    _only: Only,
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

impl Solo {
    /// Start the server and return once it takes players. Blocks for some seconds: call it off the
    /// interface's thread.
    pub fn start(config: &SoloConfig) -> Result<Self, String> {
        let failed = |what: &Path, error: io::Error| format!("{}: {error}", what.display());
        fs::create_dir_all(&config.state).map_err(|error| failed(&config.state, error))?;
        fs::create_dir_all(&config.device).map_err(|error| failed(&config.device, error))?;
        let state = config.state.canonicalize().map_err(|error| failed(&config.state, error))?;
        let only = Only::claim(&state)?;
        let device = |name: &str| config.device.join(name);

        let login_key = login_key(&device("client-login-key.bin"), &config.client)?;
        let key = kept(&device("player.key"))?;
        let (server_id, handoff) = (random()?, random()?);
        write_private(&device("server.id"), &server_id)?;
        write_private(&device("handoff.key"), &handoff)?;
        let accounts = config.state.join("identity.accounts.json");
        no_other_server(&config.state, &accounts)?;
        enroll(&accounts, &SigningKey::from_bytes(&key).verifying_key().to_bytes())
            .map_err(|error| failed(&accounts, error))?;

        let path = |path: &Path| path.display().to_string();
        let shared = [
            ("--state", path(&config.state.join("character.json"))),
            ("--identity", path(&config.state.join("identity.json"))),
            ("--account-store", path(&accounts)),
            ("--handoff-key-file", path(&device("handoff.key"))),
            ("--resources", path(&config.client.join("Resources"))),
        ];
        let options = |own: &[(&str, String)]| -> Vec<String> {
            let all = shared.iter().chain(own);
            all.flat_map(|(name, value)| [name.to_string(), value.clone()]).collect()
        };
        let mut args = vec!["127.0.0.1:0".to_owned()];
        args.extend(options(&[
            ("--content", path(&config.content)),
            ("--client-locale", path(&config.client.join("locale"))),
            ("--world", path(&device("world"))),
        ]));
        if let Some(terrain) = &config.terrain {
            args.extend(["--terrain".into(), path(terrain), "--paged-terrain".into()]);
        }
        let (handle, control) = gateway::control::control();
        let (world, address) = spawn("solo-gateway", move |ready| {
            gateway::run(&args, Some(control), ready).map_err(|error| error.to_string())
        })?;
        // From here on dropping `solo` stops what runs.
        let mut solo = Self {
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
            login_stop: Arc::default(),
            threads: vec![world],
            _only: only,
        };
        let args = options(&[
            ("--bind", "127.0.0.1:0".into()),
            ("--auth-bind", "127.0.0.1:0".into()),
            ("--gateway", address.to_string()),
            ("--key-file", path(&device("client-login-key.bin"))),
            ("--server-id-file", path(&device("server.id"))),
        ]);
        let stop = solo.login_stop.clone();
        let (door, (login, broker)) = spawn("solo-login", move |ready| {
            login::run(&args, Some(&stop), |login, broker| ready((login, broker)))
                .map_err(|error| error.to_string())
        })?;
        solo.threads.push(door);
        solo.realm.login = login;
        solo.realm.broker = broker.ok_or("the login server has no key broker")?;
        Ok(solo)
    }

    /// Where and as whom `Client::connect` plays on this server.
    pub fn realm(&self) -> &Realm {
        &self.realm
    }

    /// Whether both servers still serve. A phone may take the sockets of a suspended app; then
    /// this turns false, the player is saved, and a new [`Solo::start`] is needed.
    pub fn running(&self) -> bool {
        self.threads.iter().all(|thread| !thread.is_finished())
    }

    /// Write everything that is not on disk yet; the server keeps running. Call it when the app is
    /// about to be suspended. Every file is replaced whole, so being killed later loses nothing
    /// up to here. An error means something may be unsaved.
    pub fn save(&self) -> Result<(), String> {
        self.gateway.save_then(SAVE_WAIT, |saved| saved)?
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
            // The login server writes the account store on its own thread.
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
    /// free to be moved, also after the system had already broken the servers' sockets.
    pub fn stop(mut self) -> Result<(), String> {
        self.end()
    }

    fn end(&mut self) -> Result<(), String> {
        self.gateway.stop();
        self.login_stop.store(true, Ordering::Relaxed);
        let mut fault = String::new();
        for thread in self.threads.drain(..) {
            if let Err(error) = finished(thread) {
                eprintln!("solo server: {error}");
                fault = error;
            }
        }
        if self.gateway.saved() { Ok(()) } else { Err(format!("the save may be incomplete: {fault}")) }
    }
}

impl Drop for Solo {
    fn drop(&mut self) {
        if !self.threads.is_empty() {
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

/// The key taken from the client earlier, or from its `FreeRealms.exe` now.
fn login_key(kept: &Path, client: &Path) -> Result<[u8; 16], String> {
    if let Some(key) = fs::read(kept).ok().and_then(|bytes| bytes.try_into().ok()) {
        return Ok(key);
    }
    let exe = client.join("FreeRealms.exe");
    let bytes = fs::read(&exe).map_err(|error| format!("{}: {error}", exe.display()))?;
    let key = crate::login_key(&bytes)
        .ok_or_else(|| format!("{} does not hold the login key", exe.display()))?;
    write_private(kept, &key)?;
    Ok(key)
}

fn random() -> Result<[u8; 32], String> {
    let mut bytes = [0; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| "no secure random numbers")?;
    Ok(bytes)
}

/// The secret in `path`, made on first use.
fn kept(path: &Path) -> Result<[u8; 32], String> {
    if let Some(key) = fs::read(path).ok().and_then(|bytes| bytes.try_into().ok()) {
        return Ok(key);
    }
    let key = random()?;
    write_private(path, &key)?;
    Ok(key)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut file| io::Write::write_all(&mut file, bytes))
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// Refuse a save that a gateway still holds. With none, an account lock file is left over from an
/// app that was killed while writing, and would refuse every login.
fn no_other_server(state: &Path, accounts: &Path) -> Result<(), String> {
    let characters = state.join("characters");
    let lease = characters.join(".osfr-gateway.lock");
    fs::create_dir_all(&characters)
        .and_then(|()| {
            fs::File::options().write(true).create(true).truncate(false).open(&lease)
        })
        .map_err(|error| format!("{}: {error}", lease.display()))?
        .try_lock()
        .map_err(|_| "another server is using this save".to_owned())?;
    let mut lock = accounts.as_os_str().to_owned();
    lock.push(".lock");
    match fs::remove_file(&lock) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(format!("{}: {error}", Path::new(&lock).display()))
        }
        _ => Ok(()),
    }
}

/// Let this device's key into the local account, made if the save has none.
fn enroll(accounts: &Path, key: &[u8; 32]) -> io::Result<()> {
    let _lock = AccountStoreLock::acquire(accounts)?;
    let mut store = if accounts.is_file() { AccountStore::load(accounts)? } else { AccountStore::new() };
    let handle = login_handle_hash(HANDLE).map_err(|_| io::Error::other("account name"))?;
    let id = match store.account_id_by_login_hash(&handle) {
        Some(id) => id,
        None => store.create_account(handle, AccountFlags::NEW_ACCOUNT, SlotPolicy { max_characters: 6 })?,
    };
    let known = store.public_keys(id).unwrap_or_default().to_vec();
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
    fn a_save_from_a_pc_lets_this_device_in_and_keeps_the_pc() {
        let dir = std::env::temp_dir().join(format!("freerealms-net-enroll-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let accounts = dir.join("identity.accounts.json");
        let public = |seed: u8| SigningKey::from_bytes(&[seed; 32]).verifying_key().to_bytes();
        for seed in 1..=6 {
            enroll(&accounts, &public(seed)).unwrap();
            enroll(&accounts, &public(seed)).unwrap();
        }
        let store = AccountStore::load(&accounts).unwrap();
        assert_eq!(store.account_ids().count(), 1);
        assert_eq!(store.public_keys(1).unwrap(), [public(1), public(2), public(3), public(6)]);
        // A killed app's lock goes; a running server's save is refused.
        let lock = dir.join("identity.accounts.json.lock");
        fs::write(&lock, "pid=1").unwrap();
        no_other_server(&dir, &accounts).unwrap();
        assert!(!lock.exists());
        let lease = fs::File::options()
            .write(true)
            .open(dir.join("characters/.osfr-gateway.lock"))
            .unwrap();
        lease.try_lock().unwrap();
        assert!(no_other_server(&dir, &accounts).is_err());
        drop(lease);
        fs::remove_dir_all(&dir).unwrap();
    }
}
