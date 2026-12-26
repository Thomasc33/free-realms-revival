//! `freerealms-server` from outside: it starts the real gateway and login on free ports with a new
//! data folder, a real bot client joins, the host's commands work on it, a killed server comes
//! back, and nothing is left running. The content is this repository's own; the game's tables and
//! login key are synthetic, so no game file is needed.
use osfr_tools::account::{CharacterCreateStatus, create_character};
use osfr_tools::account_store::{AccountStore, AccountStoreLock};
use osfr_tools::identity::{NativeCreation, Resources};
use osfr_tools::login_auth::login_handle_hash;
use serde_json::{Value, json};
use std::fs;
use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Host {
    data: PathBuf,
    ports: [u16; 3],
}

/// Ends the run even when an assertion fails; its servers follow by themselves.
struct Run(Child);
impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Host {
    fn new(name: &str) -> Self {
        let data = std::env::temp_dir().join(format!("freerealms-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        // Three different free ports: all held until the last is known.
        let game = UdpSocket::bind("127.0.0.1:0").unwrap();
        let login = UdpSocket::bind("127.0.0.1:0").unwrap();
        let accounts = TcpListener::bind("127.0.0.1:0").unwrap();
        let ports = [game.local_addr(), login.local_addr(), accounts.local_addr()].map(|at| at.unwrap().port());
        Self { data, ports }
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_freerealms-server"));
        command.args(arguments).arg("--data").arg(&self.data).stdin(Stdio::null());
        // A test machine in a container is often root.
        command.arg("--allow-root");
        // Never look at this computer's own launcher, game or worlds.
        command.env_remove("LOCALAPPDATA").env_remove("APPDATA").env_remove("FREEREALMS_SERVER_DATA");
        command
    }

    fn call(&self, arguments: &[&str]) -> (i32, String) {
        let Output { status, stdout, stderr } = self.command(arguments).output().unwrap();
        let text = String::from_utf8_lossy(&stdout).into_owned() + &String::from_utf8_lossy(&stderr);
        println!("$ freerealms-server {}\n{text}", arguments.join(" "));
        for secret in ["console.json", "listing.key", "handoff.key"] {
            let Ok(bytes) = fs::read(self.data.join("keys").join(secret)) else { continue };
            let shown = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|value| value["seed"].as_str().map(str::to_owned))
                .unwrap_or_else(|| hex(&bytes));
            assert!(!text.contains(&shown), "{secret} was printed");
        }
        let session: Value = serde_json::from_slice(&fs::read(self.data.join("run/session.json")).unwrap_or_default()).unwrap_or_default();
        assert!(session["token"].as_str().is_none_or(|token| !text.contains(token)), "the session was printed");
        (status.code().unwrap_or(-1), text)
    }

    fn ok(&self, arguments: &[&str]) -> String {
        let (code, text) = self.call(arguments);
        assert_eq!(code, 0, "{arguments:?}: {text}");
        text
    }

    fn refused(&self, arguments: &[&str]) -> String {
        let (code, text) = self.call(arguments);
        assert_eq!(code, 1, "{arguments:?}: {text}");
        text
    }

    fn setup(&self) {
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let [game, login, accounts] = self.ports.map(|port| port.to_string());
        // The missing game data is said, and the settings are kept.
        let text = self.refused(&[
            "setup", "--yes", "--name", "Test Realm", "--game-port", &game, "--login-port", &login,
            "--account-port", &accounts, "--content", content.to_str().unwrap(),
        ]);
        assert!(text.contains("Data from your own copy of the game is missing"), "{text}");
        assert!(self.refused(&["run"]).contains("cannot start yet"));
        self.plant_game();
        assert!(self.ok(&["doctor"]).contains("The server can start."));
    }

    fn plant_game(&self) {
        let tables = self.data.join("client/Resources");
        fs::create_dir_all(tables.join("CharacterCreate")).unwrap();
        fs::create_dir_all(self.data.join("client/locale")).unwrap();
        let mut model = vec!["0"; 17];
        (model[0], model[1], model[5], model[13]) = ("1", "person.adr", "1", "1");
        fs::write(tables.join("Models.txt"), model.join("^")).unwrap();
        for (file, row) in [
            ("Head", "1^head.adr^"),
            ("Hair", "2^hair.adr^"),
            ("ModelCustomization", "1^beard.adr^"),
            ("FacePaint", "0^none^"),
            ("SkinTone", "1^skin.adr^"),
        ] {
            fs::write(tables.join("CharacterCreate").join(format!("{file}Mappings.txt")), row).unwrap();
        }
        let items = [(201, 5), (189, 4), (199, 3)].map(|(id, slot): (i32, i32)| {
            let mut row = vec!["0".to_owned(); 42];
            (row[0], row[12], row[17]) = (id.to_string(), slot.to_string(), "1".into());
            (row[16], row[18], row[41]) = ("item.adr".into(), "cloth".into(), "tint".into());
            row.join("^") + "\n"
        });
        fs::write(tables.join("CharacterCreate/ItemDefinitions.txt"), items.concat()).unwrap();
        fs::write(self.data.join("client/locale/en_us_data.dat"), "1\tucdt\tBriarwood\n").unwrap();
        fs::write(self.data.join("keys/client-login-key.bin"), [5; 16]).unwrap();
    }

    fn start(&self) -> Run {
        let log = fs::File::create(self.data.join("run.txt")).unwrap();
        let mut command = self.command(&["run"]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x200); // CREATE_NEW_PROCESS_GROUP, for `interrupt`
        }
        let mut run = Run(command.stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap());
        self.until("the server to be ready", || {
            assert!(run.0.try_wait().unwrap().is_none(), "run ended: {}", self.said());
            self.said().contains("Ready on this computer")
        });
        run
    }

    fn said(&self) -> String {
        fs::read_to_string(self.data.join("run.txt")).unwrap()
    }

    fn until(&self, what: &str, mut done: impl FnMut() -> bool) {
        let begun = Instant::now();
        while !done() {
            assert!(begun.elapsed() < Duration::from_secs(120), "waited too long for {what}:\n{}", self.said());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The servers hold their ports for as long as they live.
    fn ports_are_free(&self) -> bool {
        let [game, login, accounts] = self.ports;
        UdpSocket::bind(("127.0.0.1", game)).is_ok()
            && UdpSocket::bind(("127.0.0.1", login)).is_ok()
            && TcpListener::bind(("127.0.0.1", accounts)).is_ok()
    }

    fn note(&self) -> Value {
        serde_json::from_slice(&fs::read(self.data.join("run/server.json")).unwrap_or_default()).unwrap_or(Value::Null)
    }

    fn bot(&self, guid: u64, steps: &[&str]) -> Command {
        let bot = self.data.join("bot");
        fs::create_dir_all(&bot).unwrap();
        fs::write(bot.join("key.ed25519"), [11; 32]).unwrap();
        let profile = json!({
            "handle": "hosty", "key_file": "key.ed25519",
            "server_id_file": self.data.join("keys/server.id"), "login_key_file": self.data.join("keys/client-login-key.bin"),
            "broker": format!("127.0.0.1:{}", self.ports[2]), "login": format!("127.0.0.1:{}", self.ports[1]),
        });
        fs::write(bot.join("profile.json"), profile.to_string()).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_osfr-bot"));
        command.arg("--broker-profile").arg(bot.join("profile.json")).args(["--guid", &guid.to_string()]);
        // A debug build answers slowly on a busy computer.
        command.args(["--expect-timeout", "45000"]);
        for step in steps {
            command.args(["--cmd", step]);
        }
        command.stdin(Stdio::null());
        command
    }

    /// The bot cannot draw a character, so make one as osfr-login does.
    fn create_character(&self) -> u64 {
        let path = self.data.join("state/identity.accounts.json");
        let _lock = AccountStoreLock::acquire(&path).unwrap();
        let mut store = AccountStore::load(&path).unwrap();
        let account = store.account_id_by_login_hash(&login_handle_hash("hosty").unwrap()).expect("the bot has an account");
        let mut choices = [0; 21];
        (choices[0], choices[1], choices[2], choices[5]) = (1, 1, 2, 1);
        (choices[7], choices[8], choices[9], choices[20]) = (201, 189, 199, 1);
        let wish = NativeCreation {
            first_name: "Robin".into(),
            last_name: "Tester".into(),
            temporary_first_name: "Tmp".into(),
            temporary_last_name: "TempName".into(),
            choices,
        };
        let made = create_character(&mut store, account, wish, &Resources::load(&self.data.join("client/Resources")).unwrap());
        assert_eq!(made.status, CharacterCreateStatus::Created);
        store.save(&path).unwrap();
        made.guid
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The servers may still be closing after a failed test.
        for _ in 0..100 {
            if fs::remove_dir_all(&self.data).is_ok() || !self.data.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// End one process by number, as a crash would.
fn kill(pid: u64) {
    let pid = pid.to_string();
    let mut command = if cfg!(windows) {
        let mut command = Command::new("taskkill");
        command.args(["/F", "/PID", &pid]);
        command
    } else {
        let mut command = Command::new("kill");
        command.args(["-9", &pid]);
        command
    };
    assert!(command.output().unwrap().status.success());
}

#[test]
fn a_host_sets_up_runs_uses_and_stops_a_server() {
    let host = Host::new("whole");
    assert!(host.refused(&["status"]).contains("There is no server in"));
    host.setup();
    assert_eq!(host.call(&["status"]).0, 3);
    assert!(host.refused(&["setup", "--yes", "--starting-coins", "1000001"]).contains("from 0 to 1000000"));
    assert!(host.ok(&["setup", "--yes", "--starting-coins", "250"]).contains("starting coins 250"));
    let mut run = host.start();

    let status = host.ok(&["status"]);
    assert!(status.contains("Test Realm is running.") && status.contains("Playing now   0 of 16"), "{status}");
    assert!(host.refused(&["run"]).contains("already running"));
    assert!(host.refused(&["backup"]).contains("Stop the server"));
    assert!(host.ok(&["players"]).contains("Nobody is playing"));
    assert!(host.ok(&["admin", "list"]).contains("Nobody is an admin"));
    let identity = hex(&fs::read(host.data.join("keys/server.id")).unwrap());
    let invite = host.ok(&["invite"]);
    assert!(invite.contains(&format!("Realm address: 127.0.0.1:{}\nServer identity: {identity}\n", host.ports[1])), "{invite}");

    // The first login makes a plain player's account; it has no character yet, so the bot ends.
    assert!(!host.bot(1, &["quit"]).output().unwrap().status.success());
    let guid = host.create_character();
    assert!(host.refused(&["admin", "add", "nobody-here"]).contains("has joined yet"));
    // Planted: a real one needs two players.
    assert!(host.ok(&["reports"]).contains("Nobody has reported anything"));
    let accounts: Value = serde_json::from_slice(&fs::read(host.data.join("state/identity.accounts.json")).unwrap()).unwrap();
    let account = accounts["store"]["characters"][guid.to_string()]["owner_account_id"].as_u64().unwrap();
    let report = json!({
        "time": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        "from": {"character": 7, "name": "Pip Test"}, "about": {"character": 8, "name": "Mean Test"}, "about_account": account,
        "kind": "bullying", "words": "They follow me", "lines": [{"time": 0, "channel": "tell", "text": "go \u{1b}[31maway"}],
    });
    fs::write(host.data.join("reports/player-reports.jsonl"), format!("{report}\n")).unwrap();
    let mut bot = Run(host.bot(guid, &["wait 600000"]).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap());
    host.until("the bot to be listed", || {
        assert!(bot.0.try_wait().unwrap().is_none(), "the bot ended");
        host.ok(&["players"]).contains("Robin Tester")
    });
    assert!(host.ok(&["say", "Hello", "all"]).contains("Sent to 1 players."));
    // Only an admin's character can cheat.
    assert!(host.refused(&["cheat", "coins 1000"]).contains("no admin is playing"));
    assert!(host.refused(&["cheat", "coins 1000", "--as", "Robin Tester"]).contains("does not belong to an admin"));
    host.ok(&["admin", "add", "hosty"]);
    assert!(host.ok(&["admin", "list"]).contains("Robin Tester"));
    let cheat = host.ok(&["cheat", "coins 1000"]);
    assert!(cheat.contains("Gave 1000 coins."), "{cheat}");
    assert!(host.refused(&["kick", "Robin Tester"]).contains("role"), "an admin cannot be kicked");
    host.ok(&["admin", "remove", "hosty"]);
    assert!(host.refused(&["kick", "Robin"]).contains("no player called"));
    host.until("the run to name the player", || host.said().contains("Robin Tester joined (1 playing)"));
    host.ok(&["kick", "robin tester"]);
    host.until("the bot to be gone", || host.ok(&["players"]).contains("Nobody is playing"));
    host.ok(&["ban", "Robin Tester", "--minutes", "5", "--reason", "test"]);
    assert!(host.ok(&["players", "--all"]).contains("banned, used cheats"));
    host.ok(&["unban", "Robin Tester"]);
    // The account behind a report, whose character 8 is gone.
    let number = account.to_string();
    assert!(host.refused(&["ban", "Mean Test"]).contains("no player called"));
    assert!(host.refused(&["ban", "--account", "999"]).contains("no account with that number"));
    assert!(host.ok(&["ban", "--account", &number]).contains(&format!("Account {number} (Robin Tester) is banned.")));
    assert!(host.ok(&["players", "--all"]).contains("banned"));
    host.ok(&["unban", "--account", &number]);
    drop(bot);

    assert!(host.ok(&["stop"]).contains("Stopped."));
    assert!(run.0.wait().unwrap().success(), "{}", host.said());
    let said = host.said();
    assert!(said.contains("Everything is saved."), "{said}");
    assert!(host.ports_are_free(), "a server is still running");
    assert!(!host.data.join("run/server.json").exists() && !host.data.join("keys/handoff.key").exists());
    assert_eq!(host.call(&["status"]).0, 3);

    // What was saved comes back, the coins too.
    let backups = host.data.join("backups");
    host.ok(&["backup"]);
    let backup = fs::read_dir(&backups).unwrap().next().unwrap().unwrap().path();
    assert!(!backup.join("keys/client-login-key.bin").exists(), "the game's key is not the host's");
    fs::remove_file(host.data.join("state/identity.accounts.json")).unwrap();
    // A backup from somebody else does not choose which programs this server starts, also when this
    // server's own settings are damaged: then it is the folder beside the program.
    let conf = |at: &Path| fs::read_to_string(at.join("server.conf")).unwrap();
    let programs = |text: &str| text.lines().find(|line| line.starts_with("programs =")).unwrap().to_owned();
    let name = |at: &Path, dir: &Path| {
        let text = conf(at).replace(&programs(&conf(at)), &format!("programs = {}", dir.display()));
        fs::write(at.join("server.conf"), text).unwrap();
    };
    name(&backup, &std::env::temp_dir());
    name(&host.data, Path::new(env!("CARGO_BIN_EXE_osfr-gateway")).parent().unwrap());
    let own = programs(&conf(&host.data));
    assert!(host.refused(&["restore", backup.to_str().unwrap()]).contains("--yes"));
    assert!(host.ok(&["restore", backup.to_str().unwrap(), "--yes"]).contains("another programs folder"));
    assert_eq!(programs(&conf(&host.data)), own);
    fs::write(host.data.join("server.conf"), "damaged").unwrap();
    host.ok(&["restore", backup.to_str().unwrap(), "--yes"]);
    assert_eq!(programs(&conf(&host.data)).trim_end(), "programs =");
    assert_eq!(hex(&fs::read(host.data.join("keys/server.id")).unwrap()), identity);
    assert_eq!(AccountStore::load(&host.data.join("state/identity.accounts.json")).unwrap().characters().count(), 1);
    host.ok(&["doctor"]);
    // The start came once, before the cheat, and an admin's cheat marks only the character.
    let save: Value = serde_json::from_slice(&fs::read(host.data.join(format!("state/characters/{guid}.json"))).unwrap()).unwrap();
    assert_eq!((&save["gameplay"]["inventory"]["coins"], &save["gameplay"]["cheats_used"]), (&json!(1250), &json!(true)));
    // Reports outlive a restart of the server, and no backup holds them.
    let told = host.ok(&["reports"]);
    assert!(told.contains(&format!("Mean Test (number 8, account {account})")) && told.contains("Reported by Pip Test (number 7") && told.contains("Reason: bullying"), "{told}");
    assert!(told.contains(&format!("That character is deleted. Account {account} has now: Robin Tester")), "{told}");
    assert!(told.contains("[tell]\n    > go [31maway") && told.contains("They follow me"), "{told}");
    assert!(!backup.join("reports").exists());
    let mark = host.data.join("state/cheats-used.json");
    assert!(!mark.exists());

    // One run with cheats on marks the world for good: also switched off, and with the old backup.
    assert!(host.ok(&["setup", "--yes", "--cheats", "on"]).contains("its world stays marked"));
    let mut run = host.start();
    assert!(mark.exists());
    host.ok(&["stop"]);
    assert!(run.0.wait().unwrap().success());
    host.ok(&["setup", "--yes", "--cheats", "off"]);
    host.ok(&["restore", backup.to_str().unwrap(), "--yes"]);
    assert!(mark.exists(), "an older backup took the mark away");
    let _run = host.start();
    let status = host.ok(&["status"]);
    assert!(status.contains("cheats off") && status.contains("have been used in this world"), "{status}");
}

/// A game or a gateway that this program did not start holds only the saves, not the run lock.
#[test]
fn a_world_in_use_is_neither_copied_nor_replaced() {
    let (host, new) = (Host::new("used"), Host::new("used-new"));
    host.setup();
    host.ok(&["backup"]);
    let backup = fs::read_dir(host.data.join("backups")).unwrap().next().unwrap().unwrap().path();
    let restore = ["restore", backup.to_str().unwrap(), "--yes"];
    let import = ["setup", "--yes", "--name", "New", "--import", host.data.to_str().unwrap()];
    let accounts = |host: &Host| fs::read(host.data.join("state/identity.accounts.json")).ok();
    let before = accounts(&host);
    let play = |host: &Host| osfr_tools::save_lease::take(&host.data.join("state/character.json"), true).unwrap();
    let stop = |held: Vec<fs::File>| held.iter().for_each(|file| file.unlock().unwrap());

    let game = play(&host);
    for command in [&["backup"][..], &restore] {
        assert!(host.refused(command).contains("is in use"));
    }
    assert!(new.refused(&import).contains("is in use"), "the world to copy is being played");
    stop(game);
    let game = play(&new);
    assert!(new.refused(&import).contains("is in use"), "the new world is being played");
    stop(game);
    assert_eq!(fs::read_dir(host.data.join("backups")).unwrap().count(), 1);
    assert!(accounts(&host) == before && accounts(&new).is_none());

    // Without the game's own data the new server is not ready, but the world is there.
    assert!(new.refused(&import).contains("Not ready to start yet"));
    assert_eq!(accounts(&new), before);
    host.ok(&restore);
}

fn only_backup(host: &Host) -> PathBuf {
    let mut all = fs::read_dir(host.data.join("backups")).unwrap();
    let one = all.next().unwrap().unwrap().path();
    assert!(all.next().is_none());
    one
}

/// Without `server.conf` or without its accounts file a world is still a world.
#[test]
fn a_world_with_missing_files_is_moved_to_the_backups_and_not_deleted() {
    let (host, home, mut bare) = (Host::new("lost"), Host::new("lost-home"), Host::new("lost-new"));
    host.setup();
    // Below a private folder: Windows refuses an older folder that others may open.
    home.setup();
    bare.data = home.data.join("lost-new");
    let own = ["keys/server.id", "server.conf"];
    host.ok(&["backup"]);
    let backup = only_backup(&host);
    let restore = ["restore", backup.to_str().unwrap(), "--yes"];
    let import = ["setup", "--yes", "--name", "Bare", "--import", host.data.to_str().unwrap()];
    for (command, accounts) in [(&restore[..], "{\"mine\":1}"), (&import, "")] {
        let _ = fs::remove_dir_all(&bare.data);
        fs::create_dir_all(bare.data.join("state/characters")).unwrap();
        fs::write(bare.data.join("state/characters/1.json"), "mine").unwrap();
        if !accounts.is_empty() {
            fs::write(bare.data.join("state/identity.accounts.json"), accounts).unwrap();
        }
        let (_, text) = bare.call(command);
        let kept = only_backup(&bare);
        assert!(text.contains(kept.to_str().unwrap()), "{text}");
        assert_eq!(fs::read(kept.join("state/characters/1.json")).unwrap(), b"mine");
        assert!(bare.data.join("state/identity.accounts.json").exists() && !bare.data.join("state/characters/1.json").exists());
    }
    // With no world at all, its keys and settings are still the only ones.
    let gone = Host::new("lost-state");
    gone.setup();
    let mine = own.map(|name| fs::read(gone.data.join(name)).unwrap());
    fs::remove_dir_all(gone.data.join("state")).unwrap();
    gone.ok(&restore);
    assert_eq!(own.map(|name| fs::read(only_backup(&gone).join(name)).unwrap()), mine);
}

/// A folder with a cut-off transfer became a hosted server: nothing chooses a world, or makes one,
/// until the host has followed the steps.
#[test]
fn a_hosted_server_with_an_unfinished_transfer_says_how_to_keep_either_world() {
    let (host, new) = (Host::new("cut"), Host::new("cut-new"));
    host.setup();
    host.ok(&["backup"]);
    let backup = only_backup(&host);
    let restore = ["restore", backup.to_str().unwrap(), "--yes"];
    let into = ["setup", "--yes", "--import", backup.to_str().unwrap()];
    let at = |name: &str| host.data.join(name);
    fs::rename(at("state"), at("state.replaced")).unwrap();
    fs::create_dir(at("state.ready")).unwrap();
    for command in [&["backup"][..], &restore, &["setup", "--yes"], &into, &["doctor"], &["run"], &["admin", "add", "Bob"]] {
        let text = host.refused(command);
        assert!(text.contains("state.ready: the arriving world") && text.contains("state.replaced: the earlier world"), "{text}");
        assert!(!text.contains("The server can start.") && !at("state").exists(), "{text}");
    }
    assert!(new.refused(&["setup", "--yes", "--name", "New", "--import", host.data.to_str().unwrap()]).contains("state.replaced"));
    assert_eq!(only_backup(&host), backup);
    // The steps for the earlier world, as they are printed.
    let text = host.refused(&["doctor"]);
    let steps = text.split("To play state.replaced").nth(1).unwrap();
    for step in steps.lines().filter(|line| line.contains("mv ")) {
        let names: Vec<&str> = step.split('"').collect();
        fs::rename(names[1], names[3]).unwrap();
    }
    assert!(at("arriving-world").exists() && at("state/identity.accounts.json").exists());
    assert!(host.ok(&["doctor"]).contains("The server can start."));
}

/// A restore that was killed between its two moves.
#[test]
fn the_next_command_puts_back_the_world_of_a_killed_restore() {
    let host = Host::new("half");
    host.setup();
    host.ok(&["backup"]);
    let backup = only_backup(&host);
    let (state, previous) = (host.data.join("state"), host.data.join("state.previous"));
    let mine = fs::read(state.join("identity.accounts.json")).unwrap();
    for command in [&["setup", "--yes"][..], &["backup", host.data.to_str().unwrap()], &["restore", backup.to_str().unwrap(), "--yes"]] {
        fs::rename(&state, &previous).unwrap();
        assert!(host.refused(&["doctor"]).contains("was cut off") && previous.exists() && !state.exists());
        assert!(host.ok(command).contains("back in its place"));
        assert!(!previous.exists() && fs::read(state.join("identity.accounts.json")).unwrap() == mine);
    }
    // And one killed after them: that world is not deleted.
    fs::create_dir(&previous).unwrap();
    fs::write(previous.join("identity.json"), "earlier").unwrap();
    host.ok(&["setup", "--yes"]);
    let mut backups = fs::read_dir(host.data.join("backups")).unwrap().flatten();
    assert!(!previous.exists() && backups.any(|kept| kept.path().join("state/identity.json").exists()));
}

/// Killed, or stopped by a full disk, after the world came in and before its keys and settings did.
#[test]
fn the_next_command_finishes_a_restore_or_import_without_its_keys() {
    let (source, home, mut new, host) = (Host::new("source"), Host::new("again-home"), Host::new("again"), Host::new("again-host"));
    source.setup();
    // The test makes this one's folder itself: see `a_world_with_missing_files_is_moved_to_the_backups_and_not_deleted`.
    home.setup();
    new.data = home.data.join("again");
    source.ok(&["backup"]);
    let backup = only_backup(&source);
    let restore = ["restore", backup.to_str().unwrap(), "--yes"];
    let import = ["setup", "--yes", "--name", "Again", "--import", source.data.to_str().unwrap()];
    let file = |host: &Host, name: &str| fs::read(host.data.join(name)).ok();
    host.setup();
    fs::write(host.data.join("state/mine.txt"), "mine").unwrap();
    let (own_key, own_settings) = (file(&host, "keys/server.id"), file(&host, "server.conf"));
    for (host, command) in [(&new, &import[..]), (&host, &restore)] {
        let key = host.data.join("keys/server.id");
        let _ = fs::remove_file(&key);
        if host.data.join("server.conf").exists() {
            // Its own key again, so that the backup has it.
            fs::write(&key, own_key.as_ref().unwrap()).unwrap();
        }
        let blocked = host.data.join("keys/listing.key");
        let _ = fs::remove_file(&blocked);
        fs::create_dir_all(blocked.join("in the way")).unwrap();
        for command in [command, &["setup", "--yes"], &["restore", backup.to_str().unwrap(), "--yes"]] {
            let text = host.refused(command);
            assert!(text.contains("not all of its keys") || text.contains("are not yet"), "{text}");
        }
        fs::remove_dir_all(&blocked).unwrap();
        let (_, text) = host.call(&["setup", "--yes"]);
        assert!(text.contains("It is finished now"), "{text}");
        assert_eq!(file(host, "keys/server.id"), file(&source, "keys/server.id"));
        assert!(!host.data.join("state/.arriving").exists());
    }
    assert_eq!(file(&host, "server.conf"), file(&source, "server.conf"));
    let kept = only_backup(&host);
    assert_eq!(fs::read(kept.join("state/mine.txt")).unwrap(), b"mine");
    assert!(fs::read(kept.join("keys/server.id")).ok() == own_key && fs::read(kept.join("server.conf")).ok() == own_settings);
}

/// Three folders are there after a gap in which another program made a `state/`, and after a later copy
/// that failed. So nobody takes a played world for a stray one, and nothing is told of a half restored one.
#[test]
fn a_played_world_is_never_exchanged_for_an_earlier_one() {
    let host = Host::new("gap");
    host.setup();
    let at = |name: &str| host.data.join(name);
    let mine = fs::read(at("state/identity.accounts.json")).unwrap();
    let folders = || ["state", "state.previous", "state.new"].map(|name| at(name).exists());
    fs::rename(at("state"), at("state.previous")).unwrap();
    fs::create_dir(at("state.new")).unwrap();
    // An old gateway made only folders and its lock: once it is closed, the world that was here goes back.
    fs::create_dir_all(at("state/characters")).unwrap();
    let old_gateway = fs::File::create(at("state/characters/.osfr-gateway.lock")).unwrap();
    old_gateway.try_lock().unwrap();
    assert!(host.refused(&["setup", "--yes"]).contains("is in use"));
    drop(old_gateway);
    assert!(host.refused(&["doctor"]).contains("was cut off") && folders() == [true; 3]);
    assert!(host.ok(&["setup", "--yes"]).contains("back in its place"));
    assert_eq!(fs::read(at("state/identity.accounts.json")).unwrap(), mine);

    // The same three, and the world in use has saves.
    for name in ["state.previous", "state.new"] {
        fs::create_dir(at(name)).unwrap();
        fs::write(at(name).join("identity.json"), "earlier").unwrap();
    }
    for command in [&["doctor"][..], &["run"], &["setup", "--yes"], &["backup"], &["invite"]] {
        let text = host.refused(command);
        assert!(text.contains("To play state (") && text.contains("To play state.previous ("), "{text}");
        assert!(text.contains("Stop the server and the game first") && text.contains("state.new is a copy"), "{text}");
        assert!(folders() == [true; 3] && fs::read(at("state/identity.accounts.json")).unwrap() == mine);
    }
    // A server that plays would go on in the world that the steps put in place.
    let playing = osfr_tools::save_lease::take(&at("state/character.json"), true).unwrap();
    for command in [&["doctor"][..], &["invite"], &["setup", "--yes"]] {
        let text = host.refused(command);
        assert!(text.contains("Stop the server and the game first") && !text.contains("mv "), "{text}");
    }
    playing.iter().for_each(|file| file.unlock().unwrap());
    fs::rename(at("state.previous"), at("earlier-world")).unwrap();
    host.ok(&["doctor"]);

    // Half restored, and a server plays on it: its identity and settings are still to come.
    fs::create_dir(at("state/.arriving")).unwrap();
    let playing = osfr_tools::save_lease::take(&at("state/character.json"), true).unwrap();
    for command in [&["invite"][..], &["registry-entry"], &["setup", "--yes", "--name", "Renamed"]] {
        assert!(host.refused(command).contains("not in their places"));
    }
    playing.iter().for_each(|file| file.unlock().unwrap());
    assert!(host.ok(&["setup", "--yes", "--name", "Renamed"]).contains("It is finished now"));
}

#[test]
fn a_killed_server_comes_back_and_a_killed_supervisor_leaves_nothing() {
    let host = Host::new("crash");
    host.setup();
    let run = host.start();
    let before = host.note();
    for which in 0..2 {
        let dead = host.note()["servers"][which].as_u64().unwrap();
        kill(dead);
        host.until("the restart", || {
            let note = host.note();
            note["restarts"] == which + 1 && note["servers"][which] != dead
        });
    }
    assert_eq!(host.note()["pid"], before["pid"]);
    assert!(host.ok(&["status"]).contains("Restarts      2"));
    // The hard way: no signal, no cleanup. The servers notice the closed pipe, save and end.
    kill(u64::from(run.0.id()));
    host.until("the servers to end by themselves", || host.ports_are_free());
    let log = fs::read_to_string(host.data.join("logs/osfr-gateway.log")).unwrap();
    assert!(log.trim_end().ends_with(r#"{"event":"stopped"}"#), "{log}");
    assert_eq!(host.call(&["status"]).0, 3);
    // And the same folder starts again.
    let mut again = host.start();
    host.ok(&["stop"]);
    assert!(again.0.wait().unwrap().success());
}

#[test]
fn invited_names_take_effect_while_the_server_runs() {
    let host = Host::new("invite");
    host.setup();
    let settings = fs::read_to_string(host.data.join("server.conf")).unwrap();
    fs::write(host.data.join("server.conf"), settings.replace("accounts = anyone", "accounts = invited")).unwrap();
    let mut run = host.start();
    let accounts = || AccountStore::load(&host.data.join("state/identity.accounts.json")).unwrap().account_ids().count();
    let refused = host.bot(1, &["quit"]).output().unwrap();
    assert!(String::from_utf8_lossy(&refused.stderr).contains("broker refused"));
    assert_eq!(accounts(), 1, "only the console account");
    let login = host.note()["servers"][1].clone();
    host.ok(&["invite", "hosty"]);
    host.until("the login server to read the list", || {
        let now = host.note()["servers"][1].clone();
        now.is_u64() && now != login
    });
    let _ = host.bot(1, &["quit"]).output().unwrap();
    assert_eq!(accounts(), 2);
    interrupt(&run.0);
    assert!(run.0.wait().unwrap().success(), "{}", host.said());
    assert!(host.said().contains("Everything is saved."), "{}", host.said());
    assert!(host.ports_are_free());
}

/// What Ctrl+C does in a terminal. On Windows Ctrl+Break stands in: only that can be sent to one
/// process group, so nothing else in this console hears it.
fn interrupt(child: &Child) {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
        }
        // SAFETY: a plain call with two numbers; the child was started as its own group.
        assert_ne!(unsafe { GenerateConsoleCtrlEvent(1, child.id()) }, 0, "{}", std::io::Error::last_os_error());
    }
    #[cfg(unix)]
    assert!(Command::new("kill").args(["-INT", &child.id().to_string()]).status().unwrap().success());
}
