//! The player's own world before anything uses it: this computer's login for it, a move that was cut off,
//! the account. The order matters. `savesync` comes first, or the server's tools make a new, empty world
//! where one is still on its way in.
use super::{LOCAL_PROFILE, auth_error_message, create_join_profile_with};
use osfr_launcher::{
    auth, bring,
    local::{self, LOCAL_HANDLE, LocalSettings},
    platform,
};
use savesync::{Device, Error, Version, World};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

/// PLAY: everything before the servers start. No other launcher window may put a world here meanwhile.
/// `new`: see [`bring::starting`].
pub(crate) fn start(root: &Path, new: bool) -> Result<(), String> {
    let _making = bring::starting(root, new)?;
    Own::of(root)?.prepare()
}

/// A server that was killed while it saved leaves a lock, which goes once it is a minute old
/// (`save_moves::drop_left_locks`). A server that starts before would load for that minute and then refuse, so
/// the start waits here and goes on by itself. `shown`: the seconds that are left, for the window.
pub(crate) fn wait_for_left_locks(root: &Path, watch: &local::StartWatch, shown: &AtomicU64) -> Result<(), String> {
    // (R) Every lock that is there now is old enough by then, but for one from the future.
    wait_at_most(root, watch, shown, Duration::from_secs(62))
}

fn wait_at_most(root: &Path, watch: &local::StartWatch, shown: &AtomicU64, limit: Duration) -> Result<(), String> {
    let state = root.join("server").join("state");
    let since = std::time::Instant::now();
    // A running server has such a lock for milliseconds only: look twice.
    let mut seen = false;
    while let Some(rest) = savesync::left_locks_go(&state) {
        watch.cancelled().map_err(|error| error.to_string())?;
        let left = limit.saturating_sub(since.elapsed());
        if left.is_zero() {
            shown.store(0, Ordering::Relaxed);
            // Any other is a new one: somebody uses this world, and the start says so.
            return savesync::lock_from_the_future(&state).map_or(Ok(()), |lock| {
                Err(format!("A file that the last game left has a date in the future, so your world cannot start. Check the clock of this computer. If it is right, delete this file, then press PLAY again: {}", lock.display()))
            });
        }
        if seen {
            shown.store(rest.min(left).as_secs() + 1, Ordering::Relaxed);
        }
        seen = true;
        std::thread::sleep(rest.min(Duration::from_millis(200)));
    }
    shown.store(0, Ordering::Relaxed);
    Ok(())
}

/// In `state-backups`, to try whether it can be written to. It was a folder once, and one that is left is no world.
pub(crate) const TRY: &str = ".try";

/// In `realm`, see [`Own::choose_admin`].
const CHOICE: &str = "admin-chosen";

fn drop_empty(file: &Path) {
    if fs::symlink_metadata(file).is_ok_and(|found| found.is_file() && found.len() == 0) {
        let _ = fs::remove_file(file);
    }
}

pub(crate) struct Own {
    root: PathBuf,
    pub local: LocalSettings,
    /// The folder that holds `state/`.
    server: PathBuf,
    /// The installed server; `None` if it does not say.
    pub version: Option<Version>,
    /// The markers: `enrolled` holds the account's number, `admin` says that it was made admin once.
    realm: PathBuf,
    key: [u8; 32],
}

impl Own {
    /// With this computer's login key, which is made if there is none. The world is not touched.
    pub fn of(root: &Path) -> Result<Self, String> {
        let realm = auth::ensure_profile_directory(LOCAL_PROFILE).map_err(auth_error_message)?.join("realm");
        let known = auth::load_profile(LOCAL_PROFILE).is_ok();
        if !known {
            // Older launchers could end between making a file and filling it. The login's text can be written
            // again at any time, but a world that is here may need the very key and id that were lost.
            let folder = realm.parent().unwrap_or(&realm);
            drop_empty(&folder.join("profile.json"));
            if !bring::has_world(root) {
                [folder.join("key.ed25519"), realm.join("server.id")].iter().for_each(|file| drop_empty(file));
            }
        }
        let key = if known {
            auth::print_public_key(LOCAL_PROFILE).map_err(auth_error_message)?
        } else {
            // The profile keeps only the fixed local broker.
            let broker = format!("127.0.0.1:{}", local::BROKER_PORT);
            let identity = local::server_identity(&realm.join("server.id")).map_err(|e| e.to_string())?;
            let hex: String = identity.iter().map(|b| format!("{b:02x}")).collect();
            // A launcher that ended between the two left the key alone. It is as good as a new one.
            // So is one that `--new-key` makes at this moment.
            let new = |id: &str| {
                let there = |_| auth::print_public_key(id);
                there(()).or_else(|_: auth::AuthError| auth::new_key(id)).or_else(|error| there(()).map_err(|_: auth::AuthError| error))
            };
            create_join_profile_with(&broker, &broker, &hex, LOCAL_HANDLE, LOCAL_PROFILE, new, auth::save_profile)?.public_key
        };
        Ok(Self {
            root: root.into(),
            local: LocalSettings::packaged(root),
            server: root.join("server"),
            version: local::server_release(root).parse().ok(),
            realm,
            key: super::parse_server_identity(&key).ok_or("This computer's login key cannot be read.")?,
        })
    }

    /// Before another world takes the place of this one. Not while another window starts or makes it.
    pub fn turn(&self) -> Result<bring::Making, String> {
        bring::starting(&self.root, false)
    }

    /// Finishes a move that was cut off. `Error::Running` while a game has the world.
    pub fn open(&self) -> savesync::Result<World> {
        let device = Device {
            name: platform::computer_name(),
            server: self.version.unwrap_or(Version(0, 0, 0)),
            login_key: self.key,
        };
        let tool = self.local.clone();
        let check = move |state: &Path| {
            local::check_accounts(&tool, state).map_err(|error| {
                log::warn!("the server refused a world that was to come in: {error}");
                "the game server cannot read its players".to_owned()
            })
        };
        // The servers can hold these with read access alone, `savesync` cannot. A copied folder may have them so.
        for lock in ["savesync.lock", "state.lock", "state/characters/.osfr-gateway.lock", "state/character.json.gateway.lock"] {
            platform::make_writable(&self.server.join(lock));
        }
        let world = World::open(&self.server, device, Some(Box::new(check)))?;
        let _ = fs::remove_dir(self.server.join("state-backups").join(TRY)); // only an empty one
        // A damaged account file must not stop the start: the server may still repair it.
        if let Err(error) = self.mark(&world, false) {
            log::warn!("the account of the own world: {error}");
        }
        self.finish_choice(&world);
        Ok(world)
    }

    /// `savesync` puts the new world in first and the present one away last, so that must be possible.
    pub fn room_for_earlier(&self) -> Result<(), String> {
        let folder = self.server.join("state-backups");
        let probe = folder.join(TRY);
        let _ = fs::remove_dir(&probe);
        // A file, which is no world if the launcher ends here. Another window may have removed it already.
        let done = fs::create_dir_all(&folder).and_then(|()| fs::write(&probe, b"")).and_then(|()| match fs::remove_file(&probe) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            done => done,
        });
        done.map_err(|error| {
            format!("Earlier worlds are kept in this folder, but the launcher cannot write there: {} ({error}). Allow it, then try again.", folder.display())
        })
    }

    /// A move stopped after its first step: the next start has something to finish.
    pub fn cut_off(&self) -> bool {
        ["state.ready", "state.replaced"].iter().any(|name| self.server.join(name).exists())
    }

    /// Of a move that failed: the other world is in, or the next start puts it in, and then finishes the rest.
    pub fn unfinished(&self) -> bool {
        let has = |name: &str| self.server.join(name).exists();
        if has("state.replaced") { has("state") || has("state.ready") } else { has("state.ready") && !has("state") }
    }

    /// What tells one world here from the next: every move writes at least one of these.
    pub fn trace(&self) -> [Option<Vec<u8>>; 2] {
        [self.server.join("state/savesync.json"), self.local.account_store()].map(|path| fs::read(path).ok())
    }

    /// Of a move that failed: the other world still waits beside the one here, and `savesync` puts it with
    /// the earlier worlds, if it is whole.
    pub fn keeps_waiting_one(&self, world: &World) -> bool {
        let kept = || fs::read_dir(self.server.join("state-backups")).map_or(0, |all| all.count());
        let before = kept();
        self.server.join("state.ready").exists() && world.backups().is_ok() && kept() > before
    }

    /// In the player's words, also when a cut-off move cannot be finished.
    pub fn explain(&self, error: &Error) -> String {
        let folder = matches!(error, Error::Io(_)) && self.cut_off();
        folder.then(|| self.room_for_earlier().err()).flatten().unwrap_or_else(|| error.to_string())
    }

    /// Note whose account is in the world. Without this the next start enrolls the player again, which
    /// `osfr-account` refuses. `replaced`: another world has just come in, with its own roles.
    pub fn mark(&self, world: &World, replaced: bool) -> savesync::Result<()> {
        let Some(id) = world.account()? else { return Ok(()) };
        if !replaced && !self.may_log_in(id) {
            return Ok(()); // the login was lost, and enrolling says so each time
        }
        let enrolled = self.realm.join("enrolled");
        let before = fs::read_to_string(&enrolled).ok();
        fs::create_dir_all(&self.realm)?;
        // First, or a launcher that ends here makes the player admin at the next start, whatever that world
        // says. But enrolled here and not admin yet: `enroll` still has that to do.
        if replaced || before.is_none() {
            fs::write(self.realm.join("admin"), b"")?;
        }
        if before.as_deref().map(str::trim) != Some(id.to_string().as_str()) {
            fs::write(&enrolled, id.to_string())?;
        }
        Ok(())
    }

    fn accounts(&self) -> serde_json::Value {
        let store = fs::read(self.local.account_store()).ok();
        store.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    /// How many others have an account in the world that is here.
    pub fn others(&self) -> usize {
        self.accounts()["store"]["accounts"].as_object().map_or(0, |all| all.len().saturating_sub(1))
    }

    /// Before another world comes in: whether the player chose to be admin in it. Kept until that is done, so
    /// that a launcher that ends does not forget it, and with the world that is here now, which it is not for.
    pub fn choose_admin(&self, chosen: bool) {
        let choice = self.realm.join(CHOICE);
        let done = if chosen { fs::write(&choice, self.seal()) } else { fs::remove_file(&choice) };
        if let Err(error) = done
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("the choice to be admin: {error}");
        }
    }

    fn seal(&self) -> String {
        let one = |part: &Option<Vec<u8>>| part.as_ref().map_or_else(|| Ok("none ".into()), |bytes| osfr_launcher::patch::sha256(bytes).map(|hash| hash + " "));
        self.trace().iter().map(one).collect::<Result<_, _>>().unwrap_or_default() // of no use then: nobody is made admin
    }

    /// The player chose it for the world that has come in. If it fails, the next start tries again.
    pub fn be_admin(&self, world: &World) -> Result<(), String> {
        let id = world.account().map_err(|error| error.to_string())?.ok_or("no account")?;
        local::make_admin(&self.local, id).map_err(|error| error.to_string())?;
        self.choose_admin(false);
        Ok(())
    }

    /// The choice is still there: the launcher ended, or the move was finished only now. In the world that was
    /// here before it does not count.
    fn finish_choice(&self, world: &World) {
        let Ok(before) = fs::read_to_string(self.realm.join(CHOICE)) else { return };
        // One that was cut off while it was written came before any move.
        if before.split_whitespace().count() != 2 || !before.ends_with(' ') || before == self.seal() {
            return self.choose_admin(false);
        }
        if let Err(error) = self.be_admin(world) {
            log::warn!("the role that the player chose: {error}");
        }
    }

    /// Whether that account holds this computer's key. Every world that comes in gets it (`savesync`).
    fn may_log_in(&self, id: u64) -> bool {
        let store = self.accounts();
        let keys = store["store"]["public_keys"][id.to_string()].as_array();
        keys.is_some_and(|keys| keys.contains(&serde_json::json!(self.key)))
    }

    /// All of it, before the servers start.
    pub fn prepare(&self) -> Result<(), String> {
        match self.open() {
            // No world is ever moved into a hosted server.
            Ok(_) | Err(Error::HostedServer) => self.enroll(),
            Err(Error::Running) => Err(local::PLAYED_ELSEWHERE.into()),
            Err(error) => Err(self.explain(&error)),
        }
    }

    /// Enroll this computer's key once. A marker file records it, so a failed one is retried. This is also
    /// what makes `server/state`, and so a new world: in account-store mode osfr-login refuses a missing
    /// store and never creates one from network input.
    fn enroll(&self) -> Result<(), String> {
        // v0.3.2: the markers live with the profile, the store with this server install. A new install
        // folder (or a removed server/state) has no store yet, so enroll and make admin again.
        let fresh_store = !self.local.account_store().is_file();
        let enrolled = self.realm.join("enrolled");
        if fresh_store || !enrolled.is_file() {
            let key: String = self.key.iter().map(|b| format!("{b:02x}")).collect();
            let id = local::enroll(&self.local, &key).map_err(|e| e.to_string())?;
            fs::write(&enrolled, id.to_string()).map_err(|e| e.to_string())?;
        }
        // L070: this PC's own account is the realm's admin, once. ponytail: a marker from before
        // L070 holds no id; the launcher's enrollment made the store, so its account is id 1.
        let admin = self.realm.join("admin");
        if fresh_store || !admin.is_file() {
            let id = fs::read_to_string(&enrolled).ok().and_then(|id| id.trim().parse().ok()).unwrap_or(1);
            local::make_admin(&self.local, id).map_err(|e| e.to_string())?;
            fs::write(&admin, b"").map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use savesync::Replace;
    use serde_json::json;

    /// A launcher's folder whose `osfr-account` writes down what it was asked and makes the store.
    pub(crate) fn launcher(name: &str) -> (PathBuf, Own) {
        let root = std::env::temp_dir().join(format!("osfr-own-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (server, realm) = (root.join("server"), root.join("realm"));
        fs::create_dir_all(server.join("bin")).unwrap();
        fs::create_dir_all(&realm).unwrap();
        let tool = server.join("bin/osfr-account");
        let script = format!(
            "#!/bin/sh\necho \"$1\" >> '{0}/asked'\n[ \"$1\" = create ] && echo '{{}}' > \"$3\" && echo created account 1\nexit 0\n",
            root.display()
        );
        fs::write(&tool, script).unwrap();
        platform::make_runnable(&tool).unwrap();
        let version = Some(Version(9, 0, 0));
        let own = Own { root: root.clone(), local: LocalSettings::packaged(&root), server, version, realm, key: [2; 32] };
        (root, own)
    }

    /// The same with a world in which `first` was played.
    pub(crate) fn played(name: &str, first: &str) -> (PathBuf, Own) {
        let (root, own) = launcher(name);
        let hash: [u8; 32] = sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), LOCAL_HANDLE)).into();
        let store = json!({"schema_version": 1, "store": {
            "accounts": {"7": {"login_name_hash": hash, "character_guids": [1]}},
            "characters": {"1": {"identity": {"first_name": first, "last_name": "Vale"}}}, "roles": {}, "public_keys": {"7": [own.key]}, "sanctions": {},
        }});
        fs::create_dir_all(own.server.join("state")).unwrap();
        fs::write(own.local.account_store(), store.to_string()).unwrap();
        (root, own)
    }

    pub(crate) fn asked(root: &Path) -> String {
        fs::read_to_string(root.join("asked")).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_start_waits_until_a_leftover_lock_is_old_enough_and_goes_on_by_itself() {
        let (root, own) = played("left-lock", "Rosa");
        let lock = own.server.join("state/identity.accounts.json.lock");
        fs::write(&lock, b"").unwrap();
        let made = |seconds: f32| {
            let (now, far) = (std::time::SystemTime::now(), Duration::from_secs_f32(seconds.abs()));
            let at = if seconds < 0.0 { now + far } else { now - far };
            fs::File::options().write(true).open(&lock).unwrap().set_modified(at).unwrap();
        };
        let (watch, shown) = (local::StartWatch::default(), AtomicU64::new(0));
        made(59.0);
        let since = std::time::Instant::now();
        wait_for_left_locks(&root, &watch, &shown).unwrap();
        assert!((800..5000).contains(&since.elapsed().as_millis()), "{:?}", since.elapsed());
        assert_eq!(shown.load(Ordering::Relaxed), 0);
        own.prepare().unwrap();
        assert!(!lock.exists(), "the start took it away");
        // One from the future counts as new, and is named when it stays.
        fs::write(&lock, b"").unwrap();
        made(-3600.0);
        let error = wait_at_most(&root, &watch, &shown, Duration::from_millis(500)).unwrap_err();
        assert!(error.contains("clock") && error.contains("identity.accounts.json.lock"), "{error}");
        // CANCEL ends the wait, and the window heard how long it takes.
        made(0.0);
        std::thread::scope(|scope| {
            let waits = scope.spawn(|| wait_for_left_locks(&root, &watch, &shown));
            std::thread::sleep(Duration::from_millis(600));
            assert!((55..=60).contains(&shown.load(Ordering::Relaxed)));
            watch.cancel.store(true, Ordering::Relaxed);
            assert!(waits.join().unwrap().is_err());
        });
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_first_start_makes_the_account_and_finishes_what_was_left_of_it() {
        let (root, own) = launcher("first");
        own.prepare().unwrap();
        assert_eq!(asked(&root), "create set-role");
        // The account was made, but not its role: the next start does that, and only that.
        fs::remove_file(own.realm.join("admin")).unwrap();
        own.prepare().unwrap();
        own.prepare().unwrap();
        assert_eq!(asked(&root), "create set-role set-role");
        fs::remove_dir_all(root).unwrap();
    }

    /// The world knows another key than this computer has now. Only enrolling says so, at every PLAY.
    #[test]
    fn a_lost_login_is_not_noted_as_enrolled() {
        let (root, mut own) = played("lost-login", "Ari");
        own.key = [3; 32];
        fs::write(root.join("server/bin/osfr-account"), "#!/bin/sh\nexit 1\n").unwrap();
        for _ in 0..2 {
            assert!(own.prepare().is_err());
            assert!(!own.realm.join("enrolled").exists());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn play_works_with_locks_that_may_only_be_read() {
        let (root, own) = launcher("locks");
        own.prepare().unwrap();
        drop(bring::starting(&root, false).unwrap());
        for lock in ["server/state.lock", "server/savesync.lock", "world.lock"] {
            let path = root.join(lock);
            let mut access = fs::metadata(&path).unwrap().permissions();
            access.set_readonly(true);
            fs::set_permissions(path, access).unwrap();
        }
        own.prepare().unwrap();
        assert!(bring::starting(&root, false).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    /// The launcher ended after it made the key and before it saved the login. In a process of its own, with
    /// folders of its own.
    #[test]
    fn a_key_without_its_login_is_used() {
        const HOME: &str = "OSFR_TEST_KEY_HOME";
        if let Some(home) = std::env::var_os(HOME).map(PathBuf::from) {
            assert!(auth::ensure_app_directory().unwrap().starts_with(&home));
            let key = auth::new_key(LOCAL_PROFILE).unwrap();
            assert!(auth::load_profile(LOCAL_PROFILE).is_err());
            let own = Own::of(&home).unwrap();
            assert_eq!(super::super::parse_server_identity(&key), Some(own.key));
            assert!(auth::load_profile(LOCAL_PROFILE).is_ok() && Own::of(&home).unwrap().key == own.key);
            // Two make the same login at once, as `--new-key` beside a first PLAY can: one key, and no other is told.
            for n in 0..40 {
                let id = format!("two-{n}");
                auth::ensure_profile_directory(&id).unwrap();
                let gate = std::sync::Barrier::new(2);
                let make = || {
                    gate.wait();
                    auth::new_key(&id).ok()
                };
                let made = std::thread::scope(|scope| [scope.spawn(make), scope.spawn(make)].map(|one| one.join().unwrap()));
                let there = auth::print_public_key(&id).unwrap();
                let told: Vec<String> = made.into_iter().flatten().collect();
                assert_eq!(told, [there]);
            }
            // Ended while it wrote one of the files of the very first PLAY: made again while there is no world.
            let (folder, realm) = (own.realm.parent().unwrap(), &own.realm);
            let empty = |path: &Path| fs::write(path, b"").unwrap();
            let [login, key, id] = [folder.join("profile.json"), folder.join("key.ed25519"), realm.join("server.id")];
            empty(&login);
            assert_eq!(Own::of(&home).map(|own| own.key), Ok(own.key));
            for file in [&key, &id] {
                fs::remove_file(&login).unwrap();
                empty(file);
                Own::of(&home).map(drop).unwrap();
                assert_eq!(fs::metadata(file).unwrap().len(), 32);
            }
            // A world that is here may need the lost ones: say so each time, and make no others.
            fs::create_dir_all(home.join("server/state")).unwrap();
            fs::write(home.join("server/state/identity.accounts.json"), b"{}").unwrap();
            for file in [&key, &id] {
                let before = fs::read(file).unwrap();
                fs::remove_file(&login).unwrap();
                empty(file);
                assert!(Own::of(&home).is_err() && Own::of(&home).is_err());
                assert_eq!(fs::metadata(file).unwrap().len(), 0);
                fs::write(file, before).unwrap();
                Own::of(&home).map(drop).unwrap();
            }
            // What is left beside a file of a start that was ended is no obstacle.
            fs::remove_dir_all(home.join("server/state")).unwrap();
            for file in [&login, &key] {
                fs::remove_file(file).unwrap();
                empty(&file.with_extension("0123456789abcdef.new"));
            }
            Own::of(&home).map(drop).unwrap();
            return;
        }
        let root = launcher("key").0.canonicalize().unwrap(); // links are refused on the way to a key
        fs::create_dir_all(root.join("Library/Application Support")).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", "own_world::tests::a_key_without_its_login_is_used", "--nocapture"]);
        let out = child.env(HOME, &root).env("HOME", &root).env("XDG_CONFIG_HOME", &root).output().unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        fs::remove_dir_all(root).unwrap();
    }

    /// The launcher ends between the two markers of a world in which the player is no admin.
    #[test]
    fn a_role_that_came_with_a_world_survives_a_cut_off_note() {
        let (root, own) = played("role", "Ari");
        let enrolled = own.realm.join("enrolled");
        fs::create_dir(&enrolled).unwrap(); // the write of it fails
        let world = own.open().unwrap();
        let _ = fs::remove_file(own.realm.join("admin"));
        assert!(own.mark(&world, true).is_err());
        assert!(own.realm.join("admin").is_file());
        fs::remove_dir(&enrolled).unwrap();
        own.prepare().unwrap();
        assert_eq!(asked(&root), "");
        assert_eq!(fs::read_to_string(enrolled).unwrap(), "7");
        fs::remove_dir_all(root).unwrap();
    }

    /// The launcher ended while the first world of a computer came in. PLAY must go on with that world, not
    /// make an empty one, and must leave the player's account and role in it as they are.
    #[test]
    fn play_finishes_a_cut_off_move_before_it_looks_for_an_account() {
        let (there, theirs) = played("phone", "Ari");
        let world = theirs.open().unwrap().snapshot().unwrap().unwrap();

        let (here, own) = launcher("cut-off");
        own.open().unwrap().import(&world, Replace::IfNewer).unwrap();
        fs::rename(own.server.join("state"), own.server.join("state.ready")).unwrap();
        fs::remove_file(here.join("asked")).unwrap(); // the check of the world that came in
        own.prepare().unwrap();
        assert_eq!(asked(&here), "");
        assert_eq!(fs::read_to_string(own.realm.join("enrolled")).unwrap(), "7");
        assert!(own.realm.join("admin").is_file() && own.server.join("state/savesync.json").is_file());
        [there, here].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }
}
