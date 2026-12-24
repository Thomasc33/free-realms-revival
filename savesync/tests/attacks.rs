//! What a review broke or could have: hostile peers, a server that starts in the middle, kills,
//! power loss, and worlds the player could no longer reach.
mod common;
use common::*;
use osfr_tools::{
    account::{AccountFlags, SlotPolicy},
    account_store::AccountRole,
    game_store,
    login_auth::login_handle_hash,
};
use savesync::{
    Access, Check, Error, Plan, Replace, Snapshot, Times, Transport, World, carry_out,
    nearby::{Event, Incoming, Offer, join},
    plan,
};
use std::{
    fs::{self, File},
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::SeqCst}},
    thread,
    time::{Duration, Instant},
};

fn snapshot(world: &World) -> Snapshot {
    world.snapshot().unwrap().unwrap()
}

fn offer() -> Offer {
    Offer::open(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], Duration::from_secs(60)).unwrap()
}

/// A phone world with a friend's account of this role, as one who saw the code could make it.
fn plant(root: &Path, role: AccountRole) {
    let mut store = accounts(root);
    let handle = login_handle_hash("friend").unwrap();
    let id = store.create_account(handle, AccountFlags::NEW_ACCOUNT, SlotPolicy { max_characters: 6 }).unwrap();
    store.add_public_key(id, &key(99)).unwrap();
    store.set_account_role_offline(id, role).unwrap();
    store.save(&root.join("state/identity.accounts.json")).unwrap();
}

/// Without the slow check, so that the moves are most of the time.
fn quick(root: &Path) -> World {
    World::open(root, device("Phone", 2), None).unwrap()
}

#[test]
fn closing_the_window_ends_a_session_that_is_connected() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let offer = offer();
    let code = offer.code().to_owned();
    let stop = AtomicBool::new(false);
    thread::scope(|threads| {
        let serving = threads.spawn(|| offer.serve(&pc, &stop, &mut |_| (), &mut |_| true));
        let mut thief = join(&code, "Anna's phone").unwrap();
        assert_eq!(thief.heads().unwrap().len(), 1);
        stop.store(true, SeqCst);
        let since = Instant::now();
        assert!(matches!(serving.join().unwrap(), Err(Error::Stopped)));
        assert!(since.elapsed() < Duration::from_secs(2));
        assert!(thief.heads().is_err());
    });
}

#[test]
fn the_pc_takes_one_world_and_only_after_its_player_saw_who_comes_with_it() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    plant(&root, AccountRole::Admin);
    let before = coins(&scratch.join("pc"));
    for (says, taken) in [(false, 0), (true, 1)] {
        let offer = offer();
        let code = offer.code().to_owned();
        let (mut asked, mut events) = (Vec::new(), Vec::new());
        let done = thread::scope(|threads| {
            let sending = threads.spawn(|| {
                let mut pc = join(&code, "Phone").unwrap();
                (0..3).filter(|_| {
                    play(&root, 1);
                    pc.store(&snapshot(&phone)).is_ok()
                }).count()
            });
            let accept = &mut |incoming: &Incoming| {
                asked.extend(incoming.access.clone());
                says
            };
            let done = offer.serve(&pc, &AtomicBool::new(false), &mut |event| events.push(event), accept);
            assert_eq!(sending.join().unwrap(), taken);
            done
        });
        assert_eq!(matches!(done, Err(Error::Declined)), !says);
        assert_eq!(events.iter().filter(|event| **event == Event::Received).count(), taken);
        let planted = Access { you: false, characters: vec![], before: None, after: Some("admin".into()), keys: true, sanctions: false };
        assert_eq!(asked, [planted]);
        assert_eq!(coins(&scratch.join("pc")) > before, says);
        assert_eq!(pc.backups().unwrap().len(), taken);
    }
    // So are a changed key of someone the PC knows, an account that is gone, and the player's own
    // role and sanctions.
    let path = root.join("state/identity.accounts.json");
    let mut store = accounts(&root);
    store.add_public_key(2, &key(98)).unwrap();
    store.save(&path).unwrap();
    let document: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut without = document.clone();
    for part in ["accounts", "roles", "public_keys"] {
        without["store"][part].as_object_mut().unwrap().remove("2");
    }
    let mut demoted = without.clone();
    demoted["store"]["roles"]["1"] = "player".into();
    demoted["store"]["sanctions"] = serde_json::json!({"1": {"banned_until": 9_999_999_999u64}});
    let friend = |after: Option<&str>| Access {
        you: false,
        characters: vec![],
        before: Some("admin".into()),
        after: after.map(str::to_owned),
        keys: true,
        sanctions: false,
    };
    let you = Access { you: true, after: Some("player".into()), keys: false, sanctions: true, ..friend(None) };
    for (document, changes) in [(document, vec![friend(Some("admin"))]), (without, vec![friend(None)]), (demoted, vec![you, friend(None)])] {
        fs::write(&path, document.to_string()).unwrap();
        assert_eq!(question(&pc, &snapshot(&phone).encode().unwrap()).unwrap().access, changes);
    }
}

/// With no world to compare with, and with one that cannot be read.
#[test]
fn a_device_without_a_world_hears_who_comes_with_the_first_one() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    assert_eq!(phone.access(&snapshot(&pc)).unwrap(), [], "nobody but the player");
    plant(&scratch.join("pc"), AccountRole::Admin);
    let theirs = snapshot(&pc);
    let planted = [Access { you: false, characters: vec![], before: None, after: Some("admin".into()), keys: true, sanctions: false }];
    assert_eq!(phone.access(&theirs).unwrap(), planted);
    // The same world as an earlier one, with none in its place.
    phone.import(&theirs, Replace::IfNewer).unwrap();
    fs::create_dir_all(root.join("state-backups")).unwrap();
    fs::rename(root.join("state"), root.join("state-backups/1-x")).unwrap();
    assert_eq!(phone.access_to("1-x").unwrap().unwrap(), planted);
    fs::create_dir_all(root.join("state")).unwrap();
    fs::write(root.join("state/identity.accounts.json"), "{").unwrap();
    assert_eq!(phone.access(&theirs).unwrap(), planted);
    phone.import(&theirs, Replace::Chosen).unwrap();
}

/// What the PC's player was asked before saying no.
#[derive(Default)]
struct Asked {
    access: Vec<Access>,
    levels: Vec<u32>,
    before: Option<Vec<u32>>,
    only_history: bool,
    times: [Times; 2],
    without: Vec<String>,
}

fn question(pc: &World, sent: &[u8]) -> Result<Asked, Error> {
    let sent = Snapshot::decode(sent)?;
    let offer = offer();
    let code = offer.code().to_owned();
    let mut asked = Asked::default();
    thread::scope(|threads| {
        threads.spawn(|| join(&code, "Phone").unwrap().store(&sent).unwrap_err());
        let accept = &mut |incoming: &Incoming| {
            let levels = |all: &Vec<savesync::Sheet>| all.iter().map(|one| one.level).collect();
            asked = Asked {
                access: incoming.access.clone(),
                levels: levels(&incoming.characters),
                before: incoming.present.as_ref().map(levels),
                only_history: incoming.only_history,
                times: [incoming.times, incoming.present_times],
                without: incoming.without.clone(),
            };
            false
        };
        assert!(matches!(offer.serve(pc, &AtomicBool::new(false), &mut |_| (), accept), Err(Error::Declined)));
    });
    Ok(asked)
}

#[test]
fn a_time_that_nobody_knows_stays_unknown() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&scratch.join("phone"), 1);
    let (here, there) = (snapshot(&pc), snapshot(&phone));
    let times = |played, saved| Times { last_played: played, saved_at: saved };
    let both = |header: &savesync::Header| times(Some(header.last_played), Some(header.saved_at));
    assert_eq!(question(&pc, &there.encode().unwrap()).unwrap().times, [both(there.header()), both(here.header())]);
    let made_up = forge(&there, |header| (header.last_played, header.saved_at) = (0, u64::MAX));
    assert_eq!(question(&pc, &made_up).unwrap().times[0], times(None, None));
}

/// Whoever saw the code can write any header, and seal it correctly.
#[test]
fn the_question_says_what_the_files_say_and_history_never_changes_in_silence() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let (pc_root, root) = (scratch.join("pc"), scratch.join("phone"));
    let set = |root: &Path, xp| {
        let mut save = game_store::read_snapshot(&save_path(root)).unwrap();
        save.gameplay.as_mut().unwrap().profiles.as_mut().unwrap().experience.insert(1, xp);
        game_store::save(&save_path(root), &save).unwrap();
    };
    set(&pc_root, 450);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    set(&root, 0);
    let wiped = snapshot(&phone);
    let asked = question(&pc, &wiped.encode().unwrap()).unwrap();
    assert_eq!((asked.levels, asked.before, asked.only_history), (vec![1], Some(vec![5]), false));
    for lie in [|header: &mut savesync::Header| header.characters[0].xp = 450, |header: &mut savesync::Header| header.characters.clear()] {
        assert!(matches!(question(&pc, &forge(&wiped, lie)), Err(Error::Damaged(_))));
    }
    // The PC's own files under a history of the sender's making.
    let mine = snapshot(&pc);
    let rewritten = forge(&mine, |header| header.ancestors.insert(0, mine.header().revision));
    let asked = question(&pc, &rewritten).unwrap();
    assert!(asked.only_history && asked.access.is_empty());
    assert_eq!(snapshot(&pc).header().revision, mine.header().revision);
}

#[test]
fn accounts_larger_than_the_server_reads_are_never_parsed() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let path = scratch.join("pc/state/identity.accounts.json");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str(&" ".repeat(1 << 20));
    fs::write(&path, text).unwrap();
    assert!(matches!(pc.snapshot(), Err(Error::Damaged("the accounts are too large"))));
}

#[test]
fn full_backups_refuse_the_next_world_and_only_the_player_deletes() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let old = coins(&root);
    play(&scratch.join("pc"), 5);
    // Sparse: it takes no room on this disk.
    fs::create_dir_all(root.join("state-backups/9-old")).unwrap();
    File::create(root.join("state-backups/9-old/a.json")).unwrap().set_len(256 << 20).unwrap();
    assert!(matches!(phone.import(&snapshot(&pc), Replace::IfNewer), Err(Error::BackupsFull(256))));
    assert_eq!(coins(&root), old);
    assert!(phone.forget("../state").is_err() && phone.forget("..").is_err());
    phone.forget("9-old").unwrap();
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    assert_eq!(coins(&root), old + 5);
}

/// The start of the phone's server (`Solo::start`) as far as it knows only the locks inside, and
/// removes an account lock that stays the same for half a second as a leftover.
fn start_older_server(root: &Path) -> Option<Server> {
    let state = root.join("state");
    fs::create_dir_all(state.join("characters")).ok()?;
    let mut held = Server(Vec::new());
    for name in ["characters/.osfr-gateway.lock", "character.json.gateway.lock"] {
        let file = File::options().read(true).write(true).create(true).truncate(false).open(state.join(name)).ok()?;
        file.try_lock().ok()?;
        held.0.push(file);
    }
    let accounts = state.join("identity.accounts.json.lock");
    if accounts.exists() {
        thread::sleep(Duration::from_millis(500));
        fs::remove_file(accounts).ok()?;
    }
    Some(held)
}

/// A server holds its world in memory, and its next save would put that over whatever is on the
/// disk. So none may start while an import runs, however long that takes, also where no world is yet.
#[test]
fn no_server_starts_during_a_long_import_not_even_the_first() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    let tries = root.clone();
    let check: Check = Box::new(move |_| {
        for _ in 0..12 {
            // On Windows an older one is only seen before the moves, and then the import stops.
            if start_server(&tries).is_ok() || (cfg!(not(windows)) && start_older_server(&tries).is_some()) {
                return Err("a server started".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    });
    let phone = World::open(&root, device("Phone", 2), Some(check)).unwrap();
    for backups in 0..2 {
        phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        assert_eq!(phone.backups().unwrap().len(), backups, "what was no world is no backup");
        play(&scratch.join("pc"), 100);
    }
}

/// The same at any other moment. One that takes `state.lock` waits for the whole import. An older
/// one can still get in between the two moves; then it has made an empty world, the import says so,
/// and goes on once that server has stopped.
#[test]
fn a_server_that_starts_during_the_moves_never_holds_the_old_world_over_the_new() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    let phone = quick(&root);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    for round in 0..30 {
        play(&scratch.join("pc"), 100);
        let new = coins(&scratch.join("pc"));
        let sent = snapshot(&pc);
        // Windows moves no folder in which an older one holds a file: nothing to show there.
        let older = cfg!(not(windows)) && round % 2 == 1;
        thread::scope(|threads| {
            let server = threads.spawn(|| {
                let until = Instant::now() + Duration::from_secs(5);
                while !root.join("state.ready").exists() && Instant::now() < until {}
                let locks = loop {
                    let locks = if older { start_older_server(&root) } else { start_server(&root).ok() };
                    if let Some(locks) = locks {
                        break locks;
                    }
                };
                (save_path(&root).exists().then(|| coins(&root)), locks)
            });
            let imported = phone.import(&sent, Replace::IfNewer);
            let (held, _locks) = server.join().unwrap();
            assert!(if imported.is_ok() { held == Some(new) } else { older && held.is_none() }, "{imported:?} {held:?} {new}");
        });
        quick(&root);
        assert_eq!(coins(&root), new);
    }
}

/// A program that starts has copies of all open files for a moment, the locks among them. An app
/// that starts its server or the game must not hear that the world is being played.
#[test]
fn starting_other_programs_does_not_look_like_a_running_server() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let done = AtomicBool::new(false);
    thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                while !done.load(SeqCst) {
                    Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(Stdio::null()).status().unwrap();
                }
            });
        }
        let results: Vec<_> = (0..500).map(|_| pc.snapshot().err()).collect();
        done.store(true, SeqCst);
        let failed = results.iter().flatten().count();
        assert_eq!(failed, 0, "of {}: {:?}", results.len(), results.iter().flatten().next());
    });
}

/// The app died between the two moves, and an older server then ran without `World::open` before it. On
/// Windows this also shows that nothing in a folder is open while it moves.
#[test]
fn a_world_a_server_made_in_the_gap_is_put_aside_once_it_has_stopped() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let old = coins(&root);
    play(&scratch.join("pc"), 11);
    let done = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    fs::rename(root.join("state"), root.join("state.ready")).unwrap();
    fs::rename(done.backup.unwrap(), root.join("state.replaced")).unwrap();
    assert!(start_server(&root).is_err(), "a server of today waits");
    enrol(&root, key(2));
    // One from before that knows only the locks inside.
    fs::create_dir_all(root.join("state/characters")).unwrap();
    let lock = fs::File::create(root.join("state/characters/.osfr-gateway.lock")).unwrap();
    lock.lock().unwrap();
    let server = Server(vec![lock]);
    assert!(matches!(World::open(&root, device("Phone", 2), None), Err(Error::Running)));
    assert!(root.join("state.ready").exists() && root.join("state.replaced").exists());
    drop(server);
    let phone = quick(&root);
    assert_eq!(coins(&root), old + 11);
    // Both of the others are kept, and named: the one without a character too.
    let kept: Vec<bool> = phone.backups().unwrap().iter().map(|kept| kept.header.is_some()).collect();
    assert_eq!((kept.len(), kept.iter().filter(|known| **known).count()), (2, 1));
}

/// The app died before the first move of a first import, and `osfr-account` or a login then made a
/// `state/` with nothing but an account.
#[test]
fn an_account_made_in_the_gap_never_costs_the_arriving_world() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    fs::rename(root.join("state"), root.join("state.ready")).unwrap();
    enrol(&root, key(2));
    let phone = quick(&root);
    assert_eq!(coins(&root), coins(&scratch.join("pc")));
    assert_eq!(phone.backups().unwrap().len(), 1);
}

/// As after a command with `sudo`: the gateway starts with such a lock too.
#[cfg(unix)]
#[test]
fn a_lock_that_can_only_be_read_is_enough() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    for name in ["state.lock", "state.accounts.lock", "savesync.lock"] {
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o444)).unwrap();
    }
    let server = start_server(&root).unwrap();
    assert!(matches!(phone.snapshot(), Err(Error::Running)));
    drop(server);
    for name in ["characters/.osfr-gateway.lock", "character.json.gateway.lock"] {
        fs::set_permissions(root.join("state").join(name), fs::Permissions::from_mode(0o444)).unwrap();
    }
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
}

/// The replaced world is put away last, so that this is possible must be known first.
#[test]
fn a_world_that_cannot_be_kept_is_not_replaced() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let before = coins(&root);
    play(&scratch.join("pc"), 1);
    // Fails on every system, and for root too.
    fs::write(root.join("state-backups"), "").unwrap();
    let why = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap_err().to_string();
    assert!(why.contains("state-backups"), "{why}");
    assert_eq!(coins(&root), before);
    assert!(!root.join("state.ready").exists() && !root.join("state.replaced").exists());
    fs::remove_file(root.join("state-backups")).unwrap();
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    assert_eq!(coins(&root), coins(&scratch.join("pc")));
    assert_eq!(phone.backups().unwrap().len(), 1);
}

/// macOS moves no folder to another place that may not be written to, and no system moves a file out of one.
#[cfg(unix)]
#[test]
fn a_world_in_read_only_folders_is_replaced_and_kept() {
    use std::os::unix::fs::PermissionsExt;
    for folder in ["state", "state/admin-audit"] {
        let scratch = Scratch::new();
        let (pc, phone) = pc_and_phone(&scratch);
        let root = scratch.join("phone");
        phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        fs::create_dir_all(root.join("state/admin-audit")).unwrap();
        fs::write(root.join("state/admin-audit/1.json"), "{}").unwrap();
        snapshot(&phone);
        play(&scratch.join("pc"), 1);
        fs::set_permissions(root.join(folder), fs::Permissions::from_mode(0o555)).unwrap();
        let done = phone.import(&snapshot(&pc), Replace::Chosen);
        // For the clean-up, if this fails.
        for left in ["state", "state.replaced", "state.replaced/admin-audit"] {
            let _ = fs::set_permissions(root.join(left), fs::Permissions::from_mode(0o755));
        }
        assert!(done.unwrap_or_else(|error| panic!("{folder}: {error}")).backup.unwrap().exists());
        assert_eq!(coins(&root), coins(&scratch.join("pc")));
        assert!(root.join("state/admin-audit/1.json").exists() && start_server(&root).is_ok());
        // Played, and not to be written to: no revision can be noted, and the player hears where.
        play(&root, 1);
        fs::set_permissions(root.join("state"), fs::Permissions::from_mode(0o555)).unwrap();
        let why = phone.snapshot().map(drop).unwrap_err().to_string();
        fs::set_permissions(root.join("state"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(why.contains("phone/state"), "{why}");
    }
}

/// The path of a folder names the person who uses the device: only its own player reads it.
#[cfg(unix)]
#[test]
fn no_device_hears_where_the_other_keeps_its_files() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let (here, there) = (scratch.join("pc"), scratch.join("phone"));
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&there, 1);
    let next = snapshot(&phone);
    for root in [&here, &there] {
        fs::create_dir_all(root.join("state/admin-audit")).unwrap();
    }
    let lock = |root: &Path, mode| fs::set_permissions(root.join("state/admin-audit"), fs::Permissions::from_mode(mode)).unwrap();
    // The app's own words may hold any path, whole or cut off.
    let words = Arc::new(Mutex::new(String::new()));
    let said = words.clone();
    let pc = World::open(&here, device("PC", 1), Some(Box::new(move |_| Some(said.lock().unwrap().clone()).filter(|why| !why.is_empty()).map_or(Ok(()), Err)))).unwrap();

    let (offer, stop, mut events) = (offer(), AtomicBool::new(false), Vec::new());
    let code = offer.code().to_owned();
    let mut heard = Vec::new();
    thread::scope(|threads| {
        let serving = threads.spawn(|| offer.serve(&pc, &stop, &mut |event| events.push(event), &mut |_| true));
        let mut wire = join(&code, "Phone").unwrap();
        lock(&here, 0);
        let own = pc.snapshot().map(drop).unwrap_err().to_string();
        heard.push((wire.heads().map(drop), "state/admin-audit: Permission denied"));
        lock(&here, 0o755);
        assert!(own.contains(here.to_str().unwrap()), "{own}");
        fs::write(here.join("state/new.bin"), "{}").unwrap();
        heard.push((wire.heads().map(drop), "(new.bin)"));
        fs::remove_file(here.join("state/new.bin")).unwrap();
        for (why, expected) in [
            (format!("{}/state.incoming/a.json is bad", here.display()), "state.incoming/a.json is bad"),
            ("no content in /Users/anna/games".into(), "cannot be used"),
            (r"no content in C:\Users\anna".into(), "cannot be used"),
            ("level 3/20 is bad".into(), "level 3/20 is bad"),
        ] {
            *words.lock().unwrap() = why;
            heard.push((wire.store(&next), expected));
        }
        words.lock().unwrap().clear();
        fs::write(here.join("state-backups"), "").unwrap();
        heard.push((wire.store(&next), "state-backups"));
        // The other way: what fails on the phone stays there.
        lock(&there, 0);
        let own = plan(&phone, &mut wire).map(drop).unwrap_err().to_string();
        lock(&there, 0o755);
        assert!(own.contains(there.to_str().unwrap()), "{own}");
        drop(wire);
        serving.join().unwrap().unwrap();
    });
    for (answer, expected) in heard {
        let why = answer.expect_err(expected).to_string();
        assert!(why.contains(expected), "{why}");
        assert!(!why.contains("savesync-") && !why.contains("anna"), "{why}");
    }
    assert!(matches!(&events[..], [Event::Connected { device }] if device == "Phone"), "{events:?}");
}

/// Files in a folder that may not be written to cannot be deleted, and half a world must not be left.
#[cfg(unix)]
#[test]
fn an_earlier_world_with_read_only_folders_can_be_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&scratch.join("pc"), 1);
    let kept = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap().backup.unwrap();
    // Not followed: what a link leads to is not part of the world.
    let outside = scratch.join("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, kept.join("characters/link")).unwrap();
    let locked = [outside.clone(), kept.join("characters"), kept.clone()];
    locked.iter().for_each(|folder| fs::set_permissions(folder, fs::Permissions::from_mode(0o555)).unwrap());
    let done = phone.forget(kept.file_name().unwrap().to_str().unwrap());
    // For the clean-up, if this fails.
    locked[1..].iter().rev().for_each(|folder| drop(fs::set_permissions(folder, fs::Permissions::from_mode(0o755))));
    done.unwrap();
    assert!(!kept.exists());
    assert_eq!(fs::metadata(&outside).unwrap().permissions().mode() & 0o777, 0o555);
}

/// A refused world of which one file could not be deleted: as a world it would be an empty one.
#[test]
fn what_is_left_of_a_deleted_world_is_no_earlier_world() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let left = root.join("state-backups/9-left");
    fs::create_dir_all(&left).unwrap();
    fs::copy(root.join("state/savesync.json"), left.join("savesync.json")).unwrap();
    assert!(phone.backups().unwrap().is_empty());
    assert!(matches!(phone.restore("9-left"), Err(Error::NoWorld)));
    assert!(left.join("savesync.json").exists() && save_path(&root).exists());
}

/// Something that no look beforehand finds: here a file that may not be moved at all.
#[cfg(target_os = "macos")]
#[test]
fn a_world_that_cannot_be_put_away_after_all_comes_back() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let own = ["admin-audit/1.json", "characters/savestates/a.json"];
    for name in own {
        fs::create_dir_all(root.join("state").join(name).parent().unwrap()).unwrap();
        fs::write(root.join("state").join(name), "{}").unwrap();
    }
    let before = coins(&root);
    play(&scratch.join("pc"), 1);
    let next = snapshot(&pc);
    let flag = |flag: &str, file: PathBuf| assert!(Command::new("chflags").arg(flag).arg(file).status().unwrap().success());
    for stuck in own {
        flag("uchg", root.join("state").join(stuck));
        let failed = phone.import(&next, Replace::IfNewer);
        let back = root.join("state").join(stuck);
        let at = if back.exists() { back } else { root.join("state.replaced").join(stuck) };
        // As an earlier version left it: the new world in place, the old one beside it.
        let half = || {
            fs::rename(root.join("state"), root.join("state.replaced")).unwrap();
            let there = scratch.join("other");
            World::open(&there, device("Other", 3), None).unwrap().import(&next, Replace::IfNewer).unwrap();
            fs::rename(there.join("state"), root.join("state")).unwrap();
        };
        let whole = failed.is_err() && coins(&root) == before && start_server(&root).is_ok();
        let opened = whole.then(|| {
            half();
            World::open(&root, device("Phone", 2), None).is_ok() && coins(&root) == before && start_server(&root).is_ok()
        });
        let left = if opened == Some(true) || !whole { at } else { root.join("state.replaced").join(stuck) };
        flag("nouchg", left);
        assert_eq!((whole, opened), (true, Some(true)), "{stuck}");
        assert!(own.iter().all(|name| root.join("state").join(name).exists()));
        assert!(["incoming", "ready", "replaced"].iter().all(|name| !root.join(format!("state.{name}")).exists()));
    }
    phone.import(&next, Replace::IfNewer).unwrap();
    assert_eq!(coins(&root), before + 1);
}

/// Killed, it could not tidy up itself.
#[test]
fn a_killed_first_import_leaves_no_empty_world() {
    let scratch = Scratch::new();
    let root = scratch.join("phone");
    fs::create_dir_all(root.join("state/characters")).unwrap();
    for name in ["characters/.osfr-gateway.lock", "character.json.gateway.lock", "savesync-try.tmp"] {
        fs::write(root.join("state").join(name), "").unwrap();
    }
    quick(&root);
    assert!(!root.join("state").exists());
}

/// Its player decides, and hears that it is not a missing world that would be replaced.
#[test]
fn a_pc_whose_world_cannot_be_read_can_take_the_phones() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&scratch.join("phone"), 5);
    fs::write(scratch.join("pc/state/identity.accounts.json"), "{").unwrap();
    for yes in [false, true] {
        let offer = offer();
        let code = offer.code().to_owned();
        thread::scope(|threads| {
            threads.spawn(|| {
                let mut there = join(&code, "Phone").unwrap();
                let seen = plan(&phone, &mut there).unwrap();
                assert!(matches!(seen, Plan::Send(_)), "{seen:?}");
                assert_eq!(carry_out(&phone, &mut there, &seen, None).is_ok(), yes);
            });
            let mut asked = 0;
            let accept = &mut |incoming: &Incoming| {
                asked += 1;
                assert!(incoming.unreadable.is_some() && incoming.present.as_ref().is_some_and(Vec::is_empty));
                yes
            };
            assert_eq!(offer.serve(&pc, &AtomicBool::new(false), &mut |_| (), accept).is_ok(), yes);
            assert_eq!(asked, 1);
        });
        assert_eq!(pc.backups().unwrap().len(), usize::from(yes));
    }
    assert_eq!(coins(&scratch.join("pc")), coins(&scratch.join("phone")));
}

/// Once replaced, it could not come back before the same update.
#[test]
fn a_world_of_a_newer_app_asks_for_the_update_first() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    fs::write(scratch.join("phone/state/savesync.json"), r#"{"format":99}"#).unwrap();
    fs::write(scratch.join("phone/state/new.dat"), "").unwrap();
    let offer = offer();
    let code = offer.code().to_owned();
    thread::scope(|threads| {
        threads.spawn(|| offer.serve(&pc, &AtomicBool::new(false), &mut |_| (), &mut |_| false));
        let seen = plan(&phone, &mut join(&code, "Phone").unwrap());
        assert!(matches!(seen, Err(Error::NewerFormat(99))), "{seen:?}");
    });
}

/// The apps take a `state/` for a world, and so would offer nothing else any more.
#[test]
fn a_refused_first_import_leaves_no_empty_world() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    let refuse: savesync::Check = Box::new(|_| Err("no".into()));
    let phone = World::open(&root, device("Phone", 2), Some(refuse)).unwrap();
    assert!(matches!(phone.import(&snapshot(&pc), Replace::IfNewer), Err(Error::Refused(_))));
    assert!(!root.join("state").exists());
}

/// The app died after the second move of a first import, so nobody heard `Imported::account`.
#[test]
fn the_account_of_a_recovered_first_import_can_still_be_asked_for() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    assert_eq!(phone.account().unwrap(), None);
    let told = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap().account;
    fs::rename(root.join("state"), root.join("state.ready")).unwrap();
    let phone = quick(&root);
    assert!(told.is_some() && phone.account().unwrap() == told);
}

/// A world cut off in a trade comes back file by file. Once the server has undone the trade, its
/// files may be those of a revision that the other device has gone on from.
#[test]
fn a_world_restored_file_by_file_is_never_replaced_without_a_question() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let journal = root.join("state/characters/trade-1-1-2.trade-journal");
    fs::write(&journal, "{}").unwrap();
    play(&scratch.join("pc"), 1);
    phone.import(&snapshot(&pc), Replace::Chosen).unwrap();
    phone.restore(&phone.backups().unwrap()[0].name).unwrap();
    fs::remove_file(&journal).unwrap();
    assert_eq!(snapshot(&phone).header().last_played, 0, "the copies are new, but nobody played");
    assert!(matches!(phone.import(&snapshot(&pc), Replace::IfNewer), Err(Error::NeedsChoice)));
}

/// `GATEWAY`, `GAME` and `AT` as in `common::Gateway`. The same as above with the real program:
/// started before an import, during it, between the moves after a crash, and afterwards.
#[test]
#[ignore = "needs a built osfr-gateway and the game's content"]
fn a_real_gateway_and_an_import() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    fs::create_dir_all(&root).unwrap();
    let during = root.clone();
    let check: Check = Box::new(move |_| {
        let mut gateway = Gateway::start(&during);
        if gateway.runs() || !gateway.said().contains("save lease") { Err(gateway.said()) } else { Ok(()) }
    });
    let phone = World::open(&root, device("Phone", 2), Some(check)).unwrap();
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    println!("refused during a first import");
    play(&scratch.join("pc"), 11);
    let done = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    println!("refused during an import over a world");

    let mut gateway = Gateway::start(&root);
    assert!(gateway.runs(), "{}", gateway.said());
    assert!(matches!(phone.import(&snapshot(&pc), Replace::Chosen), Err(Error::Running)));
    drop(gateway);
    println!("before an import: the import is refused");

    let new = coins(&root);
    fs::rename(root.join("state"), root.join("state.ready")).unwrap();
    fs::rename(done.backup.unwrap(), root.join("state.replaced")).unwrap();
    enrol(&root, key(2));
    let mut gateway = Gateway::start(&root);
    assert!(!gateway.runs() && gateway.said().contains("still being moved in"), "{}", gateway.said());
    drop(gateway);
    let phone = quick(&root);
    assert_eq!((coins(&root), phone.backups().unwrap().len()), (new, 2));
    println!("between the moves: refused, then finished by the next open");
    let mut gateway = Gateway::start(&root);
    assert!(gateway.runs(), "{}", gateway.said());
    println!("afterwards: it runs on the new world");
}

#[test]
#[ignore = "started by the next test"]
fn the_importing_process() {
    let Some(root) = std::env::var_os("SAVESYNC_VICTIM") else { return };
    let root = Path::new(&root);
    let world = quick(root);
    let worlds = ["a", "b"].map(|name| Snapshot::decode(&fs::read(root.with_file_name(name)).unwrap()).unwrap());
    loop {
        for next in &worlds {
            world.import(next, Replace::Chosen).unwrap();
        }
    }
}

/// Real kills, each as soon as a folder of the import is seen, and some at any time.
#[test]
fn a_killed_import_leaves_one_whole_world_and_every_backup() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    let first = coins(&scratch.join("pc"));
    fs::write(scratch.join("a"), snapshot(&pc).encode().unwrap()).unwrap();
    play(&scratch.join("pc"), 11);
    fs::write(scratch.join("b"), snapshot(&pc).encode().unwrap()).unwrap();
    let count = || fs::read_dir(root.join("state-backups")).map_or(0, |all| all.count());
    let mut cut_off = 0;
    for round in 0..40u64 {
        let mut children: Vec<_> = (0..1 + round / 4 % 2)
            .map(|_| {
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "the_importing_process", "--ignored"])
                    .env("SAVESYNC_VICTIM", &root)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        let (backups, until) = (count(), Instant::now() + Duration::from_secs(10));
        while count() < backups + 2 && Instant::now() < until {}
        match ["state.incoming", "state.ready", "state.replaced"].get(round as usize % 4) {
            Some(name) => while !root.join(name).exists() && Instant::now() < until {},
            None => thread::sleep(Duration::from_millis(round * 7919 % 43)),
        }
        for child in &mut children {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        let left = ["state.incoming", "state.ready", "state.replaced"].map(|name| root.join(name).exists());
        cut_off += usize::from(left.contains(&true));
        let backups = count();
        let world = quick(&root);
        check()(&root.join("state")).unwrap();
        assert!([first, first + 11].contains(&coins(&root)));
        assert!(root.join("state/savesync.json").exists() && count() >= backups);
        assert!(world.backups().unwrap().iter().all(|kept| kept.header.is_some()));
    }
    println!("{cut_off} of 40 kills left an import half done");
    assert!(cut_off > 10);
}

#[test]
fn an_import_the_power_cut_damaged_gives_way_to_the_old_world() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let old = coins(&root);
    play(&scratch.join("pc"), 11);
    let done = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    // Between the two moves, and one file's bytes never reached the disk.
    fs::rename(root.join("state"), root.join("state.ready")).unwrap();
    fs::rename(done.backup.unwrap(), root.join("state.replaced")).unwrap();
    let save = root.join("state.ready/characters/1.json");
    fs::write(&save, vec![0; fs::metadata(&save).unwrap().len() as usize]).unwrap();
    let phone = open(&root, "Phone", 2);
    assert_eq!(coins(&root), old);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    assert_eq!(coins(&root), old + 11);
}

#[test]
fn a_hosted_world_lets_nobody_new_in_on_the_next_device() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    // The PC began to host after the phone had the world.
    assert!(!phone.import(&snapshot(&pc), Replace::IfNewer).unwrap().closed);
    plant(&scratch.join("pc"), AccountRole::Player);
    let list = scratch.join("phone/state/whitelist.txt");
    assert!(phone.import(&snapshot(&pc), Replace::IfNewer).unwrap().closed);
    assert!(fs::read_to_string(&list).unwrap().lines().all(|line| line.starts_with('#')));
    // Opening it is the player's decision, and the next import respects it.
    fs::remove_file(&list).unwrap();
    play(&scratch.join("pc"), 1);
    assert!(!phone.import(&snapshot(&pc), Replace::IfNewer).unwrap().closed && !list.exists());
    // Going back to it from a world of one's own closes it again.
    let own = scratch.join("own");
    new_world(&own, key(2));
    fs::remove_file(own.join("state/whitelist.txt")).unwrap();
    let hosted = phone.import(&snapshot(&open(&own, "Phone", 2)), Replace::Chosen).unwrap().backup.unwrap();
    assert!(!list.exists());
    assert!(phone.restore(hosted.file_name().unwrap().to_str().unwrap()).unwrap().closed && list.exists());
}

#[test]
fn every_earlier_world_is_listed_and_can_come_back() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    let state = root.join("state");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    // Played after its last revision, never had one, and cut off in the middle of a trade.
    type Change = fn(&Path);
    let kinds: [(Change, u32); 3] = [
        (|_| (), 20),
        (|state| fs::remove_file(state.join("savesync.json")).unwrap(), 300),
        (|state| fs::write(state.join("characters/trade-1-1-2.trade-journal"), "{}").unwrap(), 4000),
    ];
    for (change, more) in kinds {
        play(&root, more);
        change(&state);
        let (played, name) = (coins(&root), format!("5-{more}"));
        // As if moved there by an import that was cut off.
        fs::create_dir_all(root.join("state-backups")).unwrap();
        fs::rename(&state, root.join("state-backups").join(&name)).unwrap();
        phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        assert_ne!(coins(&root), played);
        assert!(phone.backups().unwrap().iter().any(|kept| kept.name == name && (kept.header.is_some())), "{name}");
        phone.restore(&name).unwrap();
        assert_eq!(coins(&root), played);
        assert_eq!(state.join("characters/trade-1-1-2.trade-journal").exists(), more == 4000);
    }
}

#[test]
fn a_world_without_its_accounts_is_not_taken_for_none() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&scratch.join("phone"), 50);
    let played = coins(&scratch.join("phone"));
    fs::remove_file(scratch.join("phone/state/identity.accounts.json")).unwrap();
    assert!(matches!(phone.snapshot(), Err(Error::Damaged(_))));
    assert!(matches!(phone.import(&snapshot(&pc), Replace::IfNewer), Err(Error::Damaged(_))));
    assert_eq!(coins(&scratch.join("phone")), played);
}

/// It may be lost, or the character never entered on that device and the player chose that world.
#[test]
fn whoever_would_start_anew_is_named_and_the_player_decides() {
    let scratch = Scratch::new();
    drop(pc_and_phone(&scratch));
    let (pc_root, root) = (scratch.join("pc"), scratch.join("phone"));
    // Without the tests' check, which wants every save. The phone app's does not.
    let (pc, phone) = (World::open(&pc_root, device("PC", 1), None).unwrap(), quick(&root));
    // Bo, who has not entered yet.
    let store = pc_root.join("state/identity.accounts.json");
    let mut all: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
    let mut bo = all["store"]["characters"]["1"].clone();
    (bo["guid"], bo["identity"]["first_name"], bo["identity"]["last_name"]) = (2.into(), "Bo".into(), "Reed".into());
    all["store"]["characters"]["2"] = bo;
    all["store"]["next_character_guid"] = 3.into();
    all["store"]["accounts"]["1"]["character_guids"] = serde_json::json!([1, 2]);
    fs::write(&store, all.to_string()).unwrap();
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    assert!(phone.without(&snapshot(&pc)).unwrap().is_empty());
    let save = pc_root.join("state/characters/2.json");
    fs::copy(save_path(&pc_root), &save).unwrap();
    play(&root, 5);

    // Both were played, and the phone's player keeps the world that Bo never entered.
    let chosen = phone.keep_mine(&[snapshot(&pc)]).unwrap();
    assert_eq!(question(&pc, &chosen.encode().unwrap()).unwrap().without, ["Bo Reed"]);
    // Bo's save is lost: said on the phone, and before going back to that world later.
    phone.import(&snapshot(&pc), Replace::Chosen).unwrap();
    let with_bo = snapshot(&pc);
    fs::remove_file(&save).unwrap();
    play(&pc_root, 9);
    let played = coins(&pc_root);
    assert_eq!(phone.without(&snapshot(&pc)).unwrap(), ["Bo Reed"]);
    // Also when the phone has lost its history and its world counts as another one. Nobody else is named.
    let other = quick(&scratch.join("other"));
    other.import(&with_bo, Replace::IfNewer).unwrap();
    fs::remove_file(scratch.join("other/state/savesync.json")).unwrap();
    let theirs = snapshot(&pc);
    let here = snapshot(&other).header().clone();
    assert_ne!(here.world, theirs.header().world);
    assert_eq!(other.without(&theirs).unwrap(), ["Bo Reed"]);
    // Chosen on the device that sends it.
    let chosen_there = forge(&theirs, |header| header.ancestors = vec![here.revision]);
    assert_eq!(question(&other, &chosen_there).unwrap().without, ["Bo Reed"]);
    let file = scratch.join("other/state/identity.accounts.json");
    fs::write(&file, fs::read_to_string(&file).unwrap().replace("Reed", "Rush")).unwrap();
    assert!(other.without(&theirs).unwrap().is_empty());
    pc.import(&chosen, Replace::Chosen).unwrap();
    let kept = pc.backups().unwrap().remove(0);
    assert_eq!(kept.without, ["Bo Reed"]);
    pc.restore(&kept.name).unwrap();
    assert_eq!(coins(&pc_root), played);

    // With no world to compare with, and with one that cannot be read.
    let bare = scratch.join("bare");
    let new = quick(&bare);
    for broken in [false, true] {
        if broken {
            fs::write(bare.join("state/identity.accounts.json"), "{").unwrap();
        } else {
            fs::create_dir_all(bare.join("state")).unwrap();
        }
        let asked = question(&new, &theirs.encode().unwrap()).unwrap();
        assert_eq!((asked.without, asked.before.is_some()), (vec!["Bo Reed".to_owned()], broken));
        assert_eq!(new.without(&theirs).unwrap(), ["Bo Reed"]);
        assert!(new.without(&with_bo).unwrap().is_empty());
    }
}

/// Half deleted, a world still lists its characters. Who never entered the world has no save either.
#[test]
fn a_world_that_lost_every_save_is_neither_sent_nor_taken() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let (pc_root, root) = (scratch.join("pc"), scratch.join("phone"));
    // The phone app's check takes a missing save for a new character, so this one has none.
    let phone = quick(&root);
    let lost = |answer: Option<Error>| answer.is_some_and(|error| error.to_string().contains("The save of Ari Vale is missing"));
    let save = fs::read(save_path(&pc_root)).unwrap();
    fs::remove_file(save_path(&pc_root)).unwrap();
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    assert!(!save_path(&root).exists());
    fs::write(save_path(&pc_root), save).unwrap();
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let (mine, before) = (snapshot(&phone), coins(&root));

    for entry in fs::read_dir(pc_root.join("state/characters")).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    // A sender that does not notice.
    let half = scratch.join("half");
    fs::create_dir_all(half.join("state")).unwrap();
    fs::copy(pc_root.join("state/identity.accounts.json"), half.join("state/identity.accounts.json")).unwrap();
    let half = forge(&snapshot(&quick(&half)), |header| {
        (header.world, header.ancestors) = (mine.header().world, vec![mine.header().revision]);
    });
    assert!(lost(phone.import(&Snapshot::decode(&half).unwrap(), Replace::IfNewer).err()));
    assert!(lost(pc.snapshot().err()));
    assert_eq!(coins(&root), before);

    fs::create_dir_all(root.join("state-backups")).unwrap();
    fs::rename(pc_root.join("state"), root.join("state-backups/half")).unwrap();
    assert!(lost(phone.restore("half").err()));
    assert_eq!(coins(&root), before);
}

/// The accounts file was lost and the launcher enrolled its player again: the saves are still there.
#[test]
fn saves_whose_accounts_were_made_again_are_a_world_and_can_come_back() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&root, 7777);
    let played = coins(&root);
    enrol(&root, key(2));
    let left = snapshot(&phone);
    assert!(left.header().characters.is_empty());
    // Neither side takes the other's place without a choice.
    assert!(matches!(phone.import(&snapshot(&pc), Replace::IfNewer), Err(Error::NeedsChoice)));
    assert!(matches!(pc.import(&left, Replace::IfNewer), Err(Error::NeedsChoice)));
    phone.import(&snapshot(&pc), Replace::Chosen).unwrap();
    phone.restore(&phone.backups().unwrap()[0].name).unwrap();
    assert_eq!(coins(&root), played);

    // Whatever else is in a backup, it is listed, it comes back, and it can go.
    type Break = fn(&Path);
    let breaks: [(&str, Break); 4] = [
        ("no accounts", |state| fs::remove_file(state.join("identity.accounts.json")).unwrap()),
        ("broken accounts", |state| fs::write(state.join("identity.accounts.json"), "{").unwrap()),
        ("a file of a later server", |state| fs::write(state.join("new.bin"), "x").unwrap()),
        ("nobody yet", |state| {
            fs::remove_dir_all(state.join("characters")).unwrap();
            let path = state.join("identity.accounts.json");
            let mut all: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            all["store"]["characters"] = serde_json::json!({});
            all["store"]["accounts"]["1"]["character_guids"] = serde_json::json!([]);
            fs::write(path, all.to_string()).unwrap();
        }),
    ];
    for (name, break_it) in breaks {
        let folder = root.join("state-backups").join(name);
        phone.import(&snapshot(&pc), Replace::Chosen).unwrap();
        fs::rename(root.join("state"), &folder).unwrap();
        break_it(&folder);
        let files = |folder: &Path| -> Vec<PathBuf> {
            let mut all: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| PathBuf::from(entry.unwrap().file_name())).collect();
            // The revision stays behind on purpose: see `restore_as_it_is`.
            all.retain(|name| name.extension().is_none_or(|end| end != "lock") && name != Path::new("savesync.json"));
            all.sort();
            all
        };
        let before = files(&folder);
        assert!(phone.backups().unwrap().iter().any(|kept| kept.name == name && kept.size > 0), "{name}");
        phone.restore(name).unwrap();
        let after = files(&root.join("state"));
        assert!(before.iter().all(|file| after.contains(file)), "{name}: {before:?} {after:?}");
        phone.forget(name).unwrap();
        assert!(!folder.exists());
        fs::remove_dir_all(root.join("state")).unwrap();
    }
}

#[test]
fn what_belongs_to_the_device_moves_on_and_is_in_no_backup() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let own = ["characters/savestates/a.json", "admin-audit/1.json", "characters/1.json.corrupt-5"];
    for name in own {
        fs::create_dir_all(root.join("state").join(name).parent().unwrap()).unwrap();
        fs::write(root.join("state").join(name), "{}").unwrap();
    }
    fs::write(root.join("state/whitelist.txt"), "friend\n").unwrap();
    for _ in 0..3 {
        play(&scratch.join("pc"), 1);
        let backup = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap().backup.unwrap();
        assert!(own.iter().all(|name| root.join("state").join(name).exists() && !backup.join(name).exists()));
        assert_eq!(fs::read(root.join("state/whitelist.txt")).unwrap(), b"friend\n");
    }
}
