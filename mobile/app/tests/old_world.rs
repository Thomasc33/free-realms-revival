//! A world that the app with the server 0.6.0 made and played, opened by this one. `world-0.6` has what that app
//! left, without the keys of its device.
#[path = "../../../savesync/tests/common/mod.rs"]
mod common;
use common::Scratch;
use fr_app::{
    backup::{self, after_stop, arrive, before_start, before_upgrade, entered, undecided},
    transfer::{Answer, Phase, Standing, Transfer, standing, start},
};
use freerealms_net::{Character, Client, SoloConfig};
use osfr_tools::game_store;
use savesync::{Backup, Device, Version, World};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

const OLD: Version = Version(0, 6, 0);

/// A game folder. The world was played with all of the server's content, and only that content loads it again.
fn game() -> Option<PathBuf> {
    let game = std::env::var_os("FREEREALMS_NET_FIXTURE").map(PathBuf::from);
    if game.is_none() {
        eprintln!("skipped: FREEREALMS_NET_FIXTURE is not set");
    }
    game
}

/// The app's folder as the old app left it.
fn old_app(app: &Path) -> SoloConfig {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/world-0.6");
    fs::create_dir_all(app.parent().unwrap()).unwrap();
    assert!(Command::new("cp").arg("-R").args([from.as_path(), app]).status().unwrap().success());
    let solo = app.join("solo");
    fs::create_dir_all(solo.join("device")).unwrap();
    fs::write(solo.join("device/mark"), "test").unwrap();
    arrive(&solo, "test", "iPhone").unwrap();
    let own = || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../prototype/osfr-tools/data/release");
    SoloConfig { content: game().map_or_else(own, |game| game.join("content")), terrain: None, client: solo.join("client"), state: solo.join("state"), device: solo.join("device") }
}

fn world(config: &SoloConfig) -> World {
    let device = Device { name: "iPhone".into(), server: Version(0, 7, 3), login_key: [0; 32] };
    World::open(config.state.parent().unwrap(), device, None).unwrap()
}

fn earlier(config: &SoloConfig) -> Vec<Backup> {
    world(config).backups().unwrap()
}

fn save(config: &SoloConfig) -> PathBuf {
    let mut saves = fs::read_dir(config.state.join("characters")).unwrap().map(|file| file.unwrap().path());
    saves.find(|path| path.file_name().unwrap().to_str().unwrap().trim_end_matches(".json").parse::<u64>().is_ok()).unwrap()
}

#[test]
fn a_world_of_0_6_is_kept_and_goes_on() {
    let scratch = Scratch::new();
    let config = old_app(&scratch.join("phone"));
    let before = world(&config).look().unwrap().unwrap();
    for _ in 0..2 {
        before_upgrade(&config).unwrap();
        before_start(&config).unwrap();
        let kept = earlier(&config);
        assert_eq!(kept.len(), 1, "one copy, however often it starts");
        let header = kept[0].header.as_ref().unwrap();
        assert!(header.server == OLD && header.same_saves(before.header()));
        assert!(!undecided(&config) && standing(&config) == Standing::World);
        assert!(world(&config).look().unwrap().unwrap().header().same_saves(before.header()));
    }
    // Played on: the copy stays as it was.
    let mut played = game_store::read_snapshot(&save(&config)).unwrap();
    played.gameplay.as_mut().unwrap().inventory.coins += 5;
    game_store::save(&save(&config), &played).unwrap();
    after_stop(&config);
    before_upgrade(&config).unwrap();
    before_start(&config).unwrap();
    assert!(earlier(&config).iter().any(|kept| kept.header.as_ref().unwrap().same_saves(before.header())));
}

#[test]
fn a_world_of_0_6_that_cannot_be_kept_or_loaded_stays_whole() {
    let scratch = Scratch::new();
    let config = old_app(&scratch.join("full"));
    let bytes = fs::read(save(&config)).unwrap();
    fs::write(scratch.join("full/backup/aside"), "in the way").unwrap();
    let why = start(&config, |_| panic!("it got further")).err().unwrap();
    assert!(why.contains("Your world is as it was"), "{why}");
    assert_eq!(fs::read(save(&config)).unwrap(), bytes);

    if game().is_none() {
        return;
    }
    let config = old_app(&scratch.join("refused"));
    let mut odd = game_store::read_snapshot(&save(&config)).unwrap();
    odd.gameplay.as_mut().unwrap().inventory.next_instance_id = Some(0);
    game_store::save(&save(&config), &odd).unwrap();
    let odd = world(&config).look().unwrap().unwrap();
    before_upgrade(&config).unwrap();
    let why = before_start(&config).unwrap_err();
    assert!(why.contains("The game cannot load it") && !why.contains("No such file"), "{why}");
    let kept: Vec<_> = earlier(&config).into_iter().map(|kept| kept.header.unwrap()).collect();
    let sealed = fs::read_dir(scratch.join("refused/backup/aside")).map_or(0, |files| files.count());
    assert!(sealed > 0 || kept.iter().any(|kept| kept.same_saves(odd.header())), "the copy waits or is there");
    assert!(world(&config).look().unwrap().unwrap().header().same_saves(odd.header()));
}

/// The old app ended in the middle of a save. Its files are no world that can be copied, but its backup is.
#[test]
fn an_unfinished_world_of_0_6_leaves_its_backup_before_the_update() {
    let scratch = Scratch::new();
    for (name, file, starts) in [("cut", "characters/1.json", true), ("damaged", "identity.accounts.json", false)] {
        let config = old_app(&scratch.join(name));
        let before = world(&config).look().unwrap().unwrap();
        let file = config.state.join(file);
        if starts { fs::write(&file, "{").unwrap() } else { fs::remove_file(&file).unwrap() }
        for _ in 0..2 {
            let said = before_upgrade(&config);
            assert_eq!(said.is_ok(), starts, "{said:?}");
            assert!(said.err().is_none_or(|why| why.contains("cannot read your world") && why.contains("copy")));
            assert_eq!(fs::read_dir(scratch.join(name).join("backup/aside")).unwrap().count(), 1, "one copy");
        }
        backup::hand_over(&config, &world(&config));
        let kept = earlier(&config);
        let header = kept[0].header.as_ref().unwrap();
        assert!(kept.len() == 1 && header.server == OLD && header.same_saves(before.header()));
    }
}

/// The phone's own backup of the old app, on a new phone with this one.
#[test]
fn a_backup_of_0_6_comes_in() {
    if game().is_none() {
        return;
    }
    let scratch = Scratch::new();
    let there = old_app(&scratch.join("old"));
    let app = scratch.join("new");
    let config = old_app(&app);
    fs::remove_dir_all(app.join("solo")).unwrap();
    arrive(&app.join("solo"), "another", "New iPhone").unwrap();
    assert_eq!(standing(&config), Standing::Kept);
    let back = Transfer::from_backup(config.clone(), "New iPhone".into());
    let wait = |phase| {
        let until = Instant::now() + Duration::from_secs(60);
        while back.status().phase != phase {
            assert!(Instant::now() < until, "{:?}", back.status());
            thread::sleep(Duration::from_millis(5));
        }
    };
    wait(Phase::Ask);
    back.answer(Answer::Yes);
    wait(Phase::Done);
    let (old, new) = (world(&there).look().unwrap().unwrap(), world(&config).look().unwrap().unwrap());
    assert_eq!(fs::read(save(&there)).unwrap(), fs::read(save(&config)).unwrap());
    assert_eq!(old.header().world, new.header().world);
    before_upgrade(&config).unwrap();
    before_start(&config).unwrap();
}

/// With a game folder, as in `freerealms-net`'s test: the real server lets the character of 0.6 in.
#[test]
fn the_server_lets_a_character_of_0_6_in() {
    let Some(fixture) = game() else { return };
    let scratch = Scratch::new();
    let config = SoloConfig {
        terrain: Some(fixture.join("terrain")),
        client: fixture.join("client"),
        ..old_app(&scratch.join("phone"))
    };
    for _ in 0..2 {
        let server = start(&config, |sealed| sealed.unwrap()).unwrap();
        let client = Client::connect(server.realm(), Character::First).unwrap();
        entered(&config);
        client.leave();
        server.stop().unwrap();
        after_stop(&config);
    }
    assert!(earlier(&config).iter().any(|kept| kept.header.as_ref().unwrap().server == OLD));
}
