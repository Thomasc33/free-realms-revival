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
    Change, Error, Replace, Snapshot, Transport, World,
    nearby::{Event, Offer, join},
};
use std::{
    fs::{self, File},
    net::{IpAddr, Ipv4Addr},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering::SeqCst},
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
            let accept = &mut |incoming: &savesync::nearby::Incoming| {
                asked.extend(incoming.access.clone());
                says
            };
            let done = offer.serve(&pc, &AtomicBool::new(false), &mut |event| events.push(event), accept);
            assert_eq!(sending.join().unwrap(), taken);
            done
        });
        assert_eq!(matches!(done, Err(Error::Declined)), !says);
        assert_eq!(events.iter().filter(|event| **event == Event::Received).count(), taken);
        assert_eq!((asked.len(), asked[0].role.as_str(), asked[0].what), (1, "admin", Change::New));
        assert_eq!(coins(&scratch.join("pc")) > before, says);
        assert_eq!(pc.backups().unwrap().len(), taken);
    }
    // So are a changed key of someone the PC knows, and an account that is gone, as a ban on it is.
    let path = root.join("state/identity.accounts.json");
    let mut store = accounts(&root);
    store.add_public_key(2, &key(98)).unwrap();
    store.save(&path).unwrap();
    let mut without: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for part in ["accounts", "roles", "public_keys"] {
        without["store"][part].as_object_mut().unwrap().remove("2");
    }
    for (change, document) in [(Change::Changed, None), (Change::Gone, Some(without))] {
        if let Some(document) = document {
            fs::write(&path, document.to_string()).unwrap();
        }
        let offer = offer();
        let code = offer.code().to_owned();
        let mut asked = Vec::new();
        thread::scope(|threads| {
            threads.spawn(|| join(&code, "Phone").unwrap().store(&snapshot(&phone)).unwrap_err());
            let accept = &mut |incoming: &savesync::nearby::Incoming| {
                asked.extend(incoming.access.iter().map(|access| access.what));
                false
            };
            assert!(matches!(offer.serve(&pc, &AtomicBool::new(false), &mut |_| (), accept), Err(Error::Declined)));
        });
        assert_eq!(asked, [change]);
    }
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

/// What osfr-gateway does at its start: take both locks (`save_leases`), load, keep in memory.
/// Its next save would put what it holds over whatever is on the disk.
#[test]
fn a_server_that_starts_during_an_import_never_holds_the_old_world_over_the_new() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let root = scratch.join("phone");
    let phone = quick(&root);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let start = || {
        let lock = |name: &str| {
            let path = root.join(name);
            fs::create_dir_all(path.parent()?).ok()?;
            let file = File::options().read(true).write(true).create(true).truncate(false).open(path).ok()?;
            file.try_lock().ok().map(|()| file)
        };
        Some((lock("state/characters/.osfr-gateway.lock")?, lock("state/character.json.gateway.lock")?))
    };
    for _ in 0..15 {
        play(&scratch.join("pc"), 100);
        let new = coins(&scratch.join("pc"));
        let sent = snapshot(&pc);
        thread::scope(|threads| {
            let server = threads.spawn(|| {
                let until = Instant::now() + Duration::from_secs(5);
                while !root.join("state.ready").exists() && Instant::now() < until {}
                let locks = loop {
                    if let Some(locks) = start() {
                        break locks;
                    }
                };
                (game_store::read_snapshot(&save_path(&root)).ok(), locks)
            });
            let imported = phone.import(&sent, Replace::IfNewer);
            let (held, _locks) = server.join().unwrap();
            let held = held.map(|save| save.gameplay.unwrap().inventory.coins);
            // It either came after the new world, or made an empty one between the two moves.
            assert!(if imported.is_ok() { held == Some(new) } else { held.is_none() }, "{imported:?} {held:?} {new}");
        });
        quick(&root);
        assert_eq!(coins(&root), new);
    }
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
