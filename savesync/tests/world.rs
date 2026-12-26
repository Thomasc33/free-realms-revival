//! One device's world: round trips, choices, hostile files and interrupted imports.
mod common;
use common::*;
use osfr_tools::{account_store::AccountStoreLock, game_store, profiles};
use savesync::{Device, Error, Replace, Snapshot, Version, World};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

fn snapshot(world: &World) -> Snapshot {
    world.snapshot().unwrap().unwrap()
}

/// Every file of a folder but the empty locks, to show that nothing at all changed.
fn everything(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let (mut found, mut folders) = (Vec::new(), vec![root.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_none_or(|end| end != "lock") {
                let bytes = fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_world_goes_to_the_phone_and_back() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let (pc_root, phone_root) = (scratch.join("pc"), scratch.join("phone"));
    play(&pc_root, 100);
    pc.add_play_time(600).unwrap();
    assert!(phone.snapshot().unwrap().is_none());

    let sent = Snapshot::decode(&snapshot(&pc).encode().unwrap()).unwrap();
    let done = phone.import(&sent, Replace::IfNewer).unwrap();
    assert_eq!((done.account, done.backup), (Some(1), None));
    // The phone's server loads it and lets only the phone's key in; the PC's own files stayed there.
    let (from, to) = (accounts(&pc_root), accounts(&phone_root));
    assert_eq!(to.public_keys(1).unwrap(), [key(2)]);
    assert_eq!(from.character(1), to.character(1));
    assert_eq!((from.account(1), from.account_role(1)), (to.account(1), to.account_role(1)));
    assert_eq!(fs::read(save_path(&pc_root)).unwrap(), fs::read(save_path(&phone_root)).unwrap());
    assert!(!phone_root.join("state/whitelist.txt").exists() && !phone_root.join("keys").exists() && !done.closed);
    // A new key is not progress.
    assert_eq!(snapshot(&phone).header().revision, sent.header().revision);

    play(&phone_root, 50);
    let back = snapshot(&phone);
    assert_eq!((back.header().device.as_str(), back.header().played_seconds), ("Phone", 600));
    assert!(back.header().replaces(sent.header()));
    let done = pc.import(&back, Replace::IfNewer).unwrap();
    assert_eq!(coins(&pc_root), coins(&phone_root));
    assert_eq!(accounts(&pc_root).public_keys(1).unwrap(), [key(1)]);
    assert_eq!(fs::read(pc_root.join("state/whitelist.txt")).unwrap(), b"friend\n", "who may join stays the PC's");
    assert_eq!(fs::read(pc_root.join("keys/server.id")).unwrap(), [7; 32]);
    assert_eq!(coins_in(&done.backup.unwrap()) + 50, coins(&pc_root));
}

#[test]
fn no_login_key_of_the_player_leaves_the_device() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    let key: Vec<String> = key(1).iter().map(u8::to_string).collect();
    let holds_it = |root: &Path| {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace(char::is_whitespace, "");
        everything(root).iter().any(|(_, bytes)| text(bytes).contains(&key.join(",")))
    };
    assert!(holds_it(&scratch.join("pc")) && !holds_it(&scratch.join("phone")));
}

#[test]
fn an_older_copy_or_a_fork_never_replaces_a_world_by_itself() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let (pc_root, phone_root) = (scratch.join("pc"), scratch.join("phone"));
    let first = snapshot(&pc);
    phone.import(&first, Replace::IfNewer).unwrap();
    play(&phone_root, 5);
    play(&pc_root, 7);
    let before = coins(&phone_root);
    for older_or_other in [&first, &snapshot(&pc)] {
        assert!(matches!(phone.import(older_or_other, Replace::IfNewer), Err(Error::NeedsChoice)));
        assert_eq!(coins(&phone_root), before);
    }
    // The player takes the PC's: the phone's is kept, and can come back.
    phone.import(&snapshot(&pc), Replace::Chosen).unwrap();
    assert_eq!(coins(&phone_root), coins(&pc_root));
    let kept = phone.backups().unwrap();
    assert_eq!((kept.len(), kept[0].header.as_ref().unwrap().device.as_str()), (1, "Phone"));
    let settled = snapshot(&phone);
    phone.restore(&kept[0].name).unwrap();
    assert_eq!(coins(&phone_root), before);
    assert!(snapshot(&phone).header().replaces(settled.header()), "going back is the newest step");
    assert_eq!(phone.backups().unwrap().len(), 2);
}

#[test]
fn a_newer_minor_release_is_refused_and_a_patch_or_an_older_one_welcome() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let mut old = device("Phone", 2);
    old.server = Version(0, 4, 9);
    let phone = World::open(&scratch.join("old"), old, None).unwrap();
    let error = phone.import(&snapshot(&pc), Replace::Chosen).unwrap_err();
    assert!(matches!(error, Error::NewerServer { .. }) && error.to_string().contains("Update this device first"));
    assert!(phone.snapshot().unwrap().is_none());
    // The PC has 0.5.1.
    for (name, server) in [("patch before", Version(0, 5, 0)), ("patch after", Version(0, 5, 2)), ("new", Version(0, 6, 0))] {
        let phone = World::open(&scratch.join(name), Device { server, ..device("Phone", 2) }, None).unwrap();
        phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        // What it plays carries its own release, and the PC takes it back unless that is a newer minor one.
        play(&scratch.join(name), 3);
        let back = snapshot(&phone);
        assert_eq!((back.header().server, pc.accepts(back.header()).is_ok()), (server, server.1 == 5), "{name}");
    }
}

#[test]
fn a_running_an_unfinished_and_a_hosted_world_are_left_alone() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let sent = snapshot(&pc);
    let state = scratch.join("pc/state");
    // The server of this release, and one from before `state.lock`.
    let old = || {
        let lock = fs::File::options().write(true).open(state.join("character.json.gateway.lock")).unwrap();
        lock.try_lock().unwrap();
        Server(vec![lock])
    };
    let new = || start_server(&scratch.join("pc")).unwrap();
    for server in [&old as &dyn Fn() -> _, &new] {
        let _running = server();
        assert!(matches!(pc.snapshot(), Err(Error::Running)));
        assert!(matches!(pc.import(&sent, Replace::Chosen), Err(Error::Running)));
    }
    fs::create_dir_all(state.join("gifts")).unwrap();
    for (name, says) in [
        ("characters/trade-1-1-2.trade-journal", "cut off"),
        ("gifts/claim-undo.json", "cut off"),
        ("new.bin", "new.bin"),
    ] {
        fs::write(state.join(name), b"{}").unwrap();
        assert!(pc.snapshot().unwrap_err().to_string().contains(says), "{name}");
        fs::remove_file(state.join(name)).unwrap();
    }
    assert_eq!(snapshot(&pc).header().revision, sent.header().revision);
    fs::write(scratch.join("pc/server.conf"), "").unwrap();
    assert!(matches!(pc.import(&sent, Replace::Chosen), Err(Error::HostedServer)));
}

#[test]
fn a_lock_of_the_server_goes_only_when_its_writer_is_certainly_gone() {
    let scratch = Scratch::new();
    drop(pc_and_phone(&scratch));
    let root = scratch.join("pc");
    let open = || World::open(&root, device("PC", 1), None).map(drop);
    for name in ["identity.accounts.json", "shop-stock.json", "marketplace-sales.json", "redeem-codes.json"] {
        let store = root.join("state").join(name);
        let lock = root.join(format!("state/{name}.lock"));
        let minutes_old = || {
            let file = fs::File::options().write(true).open(&lock).unwrap();
            file.set_modified(std::time::SystemTime::now() - Duration::from_secs(120)).unwrap();
        };

        // In use by a program of this release, however long it takes.
        let writer = AccountStoreLock::acquire(&store).unwrap();
        minutes_old();
        assert!(matches!(open(), Err(Error::Running)) && lock.exists(), "{name}");
        drop(writer);

        // By one from before 0.6.0, which holds nothing else.
        fs::write(&lock, "pid=1\n").unwrap();
        open().unwrap();
        assert!(lock.exists() && AccountStoreLock::acquire(&store).is_err(), "{name}");

        // Left by one that was killed.
        minutes_old();
        open().unwrap();
        drop(AccountStoreLock::acquire(&store).unwrap());
    }
}

#[test]
fn damaged_and_hostile_files_change_nothing() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
    play(&scratch.join("pc"), 9);
    let good = snapshot(&pc).encode().unwrap();
    let before = everything(&scratch.join("phone"));
    for at in (0..good.len()).step_by(97) {
        assert!(Snapshot::decode(&good[..at]).is_err(), "cut at {at}");
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert!(Snapshot::decode(&bad).is_err(), "changed at {at}");
    }
    let mut newer = good;
    newer[11] = 2;
    assert!(matches!(Snapshot::decode(&newer), Err(Error::NewerFormat(2))));
    // Whole and well-formed, but the server cannot load it.
    fs::write(save_path(&scratch.join("pc")), br#"{"schema_version":99}"#).unwrap();
    assert!(matches!(phone.import(&snapshot(&pc), Replace::IfNewer), Err(Error::Refused(_))));
    assert_eq!(everything(&scratch.join("phone")), before);
}

/// The folders a killed import leaves behind, step by step (`World::install`).
#[test]
fn an_import_that_is_cut_off_ends_whole_on_one_side() {
    // What happened, where the new and the old world are then, whether the new one is used.
    let steps = [
        ("while writing", "state.incoming", "state", false),
        ("before the old world moved", "state.ready", "state", false),
        ("between the two moves", "state.ready", "state.replaced", true),
        ("before the old world was put away", "state", "state.replaced", true),
    ];
    for (step, new_at, old_at, used) in steps {
        let scratch = Scratch::new();
        let (pc, phone) = pc_and_phone(&scratch);
        let root = scratch.join("phone");
        phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        let old = coins(&root);
        play(&scratch.join("pc"), 11);
        let done = phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        drop(phone);
        fs::rename(root.join("state"), root.join("new")).unwrap();
        fs::rename(done.backup.unwrap(), root.join("old")).unwrap();
        fs::rename(root.join("new"), root.join(new_at)).unwrap();
        fs::rename(root.join("old"), root.join(old_at)).unwrap();

        let phone = open(&root, "Phone", 2);
        assert_eq!(coins(&root), old + if used { 11 } else { 0 }, "{step}");
        // The other of the two is kept, unless it was not yet written.
        let kept: Vec<u32> = phone.backups().unwrap().iter().map(|kept| coins_in(&root.join("state-backups").join(&kept.name))).collect();
        let other = (new_at != "state.incoming").then_some(old + if used { 0 } else { 11 });
        assert_eq!(kept, Vec::from_iter(other), "{step}");
        for left in ["state.incoming", "state.ready", "state.replaced"] {
            assert!(!root.join(left).exists(), "{step}: {left}");
        }
        phone.import(&snapshot(&pc), Replace::IfNewer).unwrap();
        assert_eq!(coins(&root), old + 11, "{step}: the next try works");
    }
}

#[test]
fn the_choice_screen_shows_the_servers_own_level() {
    let scratch = Scratch::new();
    let root = scratch.join("pc");
    new_world(&root, key(1));
    fs::create_dir_all(root.join("content")).unwrap();
    fs::copy(content().join("job_xp_curve.json"), root.join("content/job_xp_curve.json")).unwrap();
    let pc = open(&root, "PC", 1);
    let curves = profiles::load_curves(&content()).unwrap();
    for xp in [0, 19, 20, 500, 3_000, 8_999, 9_000, 1_000_000] {
        for job in [1, 43] {
            let mut save = game_store::read_snapshot(&save_path(&root)).unwrap();
            let profiles = save.gameplay.as_mut().unwrap().profiles.as_mut().unwrap();
            profiles.active = job;
            profiles.experience.insert(job, xp);
            game_store::save(&save_path(&root), &save).unwrap();
            let taken = snapshot(&pc);
            let shown = &pc.characters(taken.header())[0];
            assert_eq!((shown.name.as_str(), shown.level), ("Ari Vale", curves[&job].level(xp)), "{job} {xp}");
            assert_eq!(shown.job, if job == 1 { "Adventurer" } else { "Brawler" });
        }
    }
}

/// `SAVESYNC_COPY=<a COPY of server/> SAVESYNC_CONTENT=<server/content> cargo test -- --ignored real`
#[test]
#[ignore = "needs a copy of a real world"]
fn a_real_world_goes_there_and_back() {
    let from = PathBuf::from(std::env::var_os("SAVESYNC_COPY").unwrap());
    let scratch = Scratch::new();
    let (pc, phone) = (open(&from, "PC", 1), open(&scratch.join("phone"), "Phone", 2));
    let sent = snapshot(&pc).encode().unwrap();
    println!("{} bytes in one file", sent.len());
    phone.import(&Snapshot::decode(&sent).unwrap(), Replace::IfNewer).unwrap();
    assert_eq!(accounts(&from).character(1), accounts(&scratch.join("phone")).character(1));
    play(&scratch.join("phone"), 1);
    pc.import(&snapshot(&phone), Replace::IfNewer).unwrap();
    assert_eq!(coins(&from), coins(&scratch.join("phone")));
}
