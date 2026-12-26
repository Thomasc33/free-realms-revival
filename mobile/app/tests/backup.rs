//! A phone's world after its backup was put on a phone: a new one, a second one, or the same.
#[path = "../../../savesync/tests/common/mod.rs"]
mod common;
use common::*;
use fr_app::{
    backup::{after_stop, arrive, before_start, entered, not_let_in, undecided},
    transfer::{Answer, Change, Phase, Standing, Status, Transfer, broken_but_sealed, standing},
};
use freerealms_net::{SoloConfig, device_key};
use osfr_tools::{game_store, gameplay::Gameplay};
use savesync::{Header, Replace, Sealed, Version, World, nearby::Offer};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    process::Command,
    sync::{Once, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

/// The shared helpers look for it beside their own crate.
fn content_here() {
    static SET: Once = Once::new();
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prototype/osfr-tools/data/release");
    // SAFETY: every test of this program begins here, and nothing but Rust's own functions reads it.
    SET.call_once(|| unsafe { std::env::set_var("SAVESYNC_CONTENT", source) });
}

/// `app` is the phone's Application Support.
fn config(app: &Path) -> SoloConfig {
    let solo = app.join("solo");
    SoloConfig { content: content(), terrain: None, client: solo.join("client"), state: solo.join("state"), device: solo.join("device") }
}

fn wait(transfer: &Transfer, phases: &[Phase]) -> Status {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let status = transfer.status();
        if phases.contains(&status.phase) {
            return status;
        }
        assert!(Instant::now() < until, "{status:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    assert!(Command::new("cp").arg("-R").args([from, to]).status().unwrap().success());
}

fn header(app: &Path) -> Header {
    open(&app.join("solo"), "Phone", 9).look().unwrap().unwrap().header().clone()
}

fn earlier(app: &Path) -> Vec<u32> {
    let kept = fs::read_dir(app.join("backup/earlier")).unwrap();
    let mut coins: Vec<u32> = kept.map(|world| coins_in(&world.unwrap().path())).collect();
    coins.sort();
    coins
}

#[test]
fn a_backup_brings_the_world_and_never_a_false_one() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let solo = phone.join("solo");
    new_world(&solo, key(1));
    // An earlier world of the time before there were backups.
    new_world(&scratch.join("old"), key(1));
    play(&scratch.join("old"), 7000);
    // Guest lists stay with the device when a world is put away.
    fs::remove_file(scratch.join("old/state/whitelist.txt")).unwrap();
    copy(&scratch.join("old/state"), &solo.join("state-backups/1700000000-unknown"));
    let begin = coins(&solo);

    let old = config(&phone);
    arrive(&solo, "first", "iPhone").unwrap();
    assert_eq!(standing(&old), Standing::World, "with nothing sealed there is nothing to ask");
    before_start(&old).unwrap();
    assert!(!undecided(&old) && earlier(&phone) == [begin + 7000]);
    open(&solo, "PC", 1).snapshot().unwrap();
    let secret = fs::read(solo.join("device/player.key")).unwrap();
    // The same phone, and one whose keychain does not answer.
    for mark in ["first", ""] {
        arrive(&solo, mark, "iPhone").unwrap();
        assert_eq!((undecided(&old), fs::read(solo.join("device/player.key")).unwrap()), (false, secret.clone()));
    }
    play(&solo, 10);
    before_start(&old).unwrap();
    let sealed = header(&phone);

    // Nothing in the folder of the backup is this phone's own.
    for name in ["player.key", "handoff.key", "mark", "whitelist.txt"] {
        let found = Command::new("find").arg(phone.join("backup")).args(["-name", name]).output().unwrap();
        assert!(found.stdout.is_empty(), "{name}");
    }

    // Two phones from one backup: each its own identity, and neither world passes for the newer one.
    let [one, two] = ["one", "two"].map(|name| {
        let (app, config) = (scratch.join(name), config(&scratch.join(name)));
        copy(&phone.join("backup"), &app.join("backup"));
        arrive(&app.join("solo"), name, name).unwrap();
        assert_eq!(standing(&config), Standing::Kept);
        let back = Transfer::from_backup(config.clone(), name.into());
        let asked = wait(&back, &[Phase::Ask]);
        assert!(asked.mine.is_empty() && asked.theirs.len() == 1 && asked.saved > 1_700_000_000, "{asked:?}");
        back.answer(Answer::Yes);
        wait(&back, &[Phase::Done]);
        assert_eq!((standing(&config), undecided(&config), coins(&app.join("solo"))), (Standing::World, false, begin + 10));
        assert_eq!(earlier(&app), [begin + 7000]);
        assert_eq!(accounts(&app.join("solo")).public_keys(1).unwrap(), [device_key(&config.device).unwrap()]);
        assert_ne!(fs::read(config.device.join("player.key")).unwrap(), secret);
        assert!(header(&app).same_saves(&sealed) && !header(&app).replaces(&sealed));
        play(&app.join("solo"), 1);
        app
    });
    play(&two.join("solo"), 1);
    let (a, b) = (header(&one), header(&two));
    assert!(!a.replaces(&b) && !b.replaces(&a) && a.world == b.world);

    // The live folder came along, half of it older than its history says.
    let torn = scratch.join("torn");
    copy(&solo.join("state/characters/1.json"), &scratch.join("half"));
    play(&solo, 100);
    open(&solo, "Phone", 9).snapshot().unwrap();
    let real = header(&phone);
    copy(&phone, &torn);
    fs::copy(scratch.join("half"), torn.join("solo/state/characters/1.json")).unwrap();
    play(&torn.join("solo"), 3);
    assert!(header(&torn).replaces(&real), "what would go wrong without all this");
    let config = config(&torn);
    arrive(&torn.join("solo"), "third", "iPhone").unwrap();
    assert!(!header(&torn).replaces(&real) && header(&torn).ancestors.is_empty());
    assert!(!torn.join("solo/device/player.key").exists());
    // Cut off before the player answered: asked again.
    for _ in 0..2 {
        arrive(&torn.join("solo"), "third", "iPhone").unwrap();
        assert_eq!(standing(&config), Standing::Kept);
    }
    let which = |answer| {
        let back = Transfer::from_backup(config.clone(), "iPhone".into());
        let asked = wait(&back, &[Phase::Ask]);
        assert_eq!((asked.mine.len(), asked.theirs.len(), asked.older), (1, 1, false));
        back.answer(answer);
        wait(&back, &[Phase::Done]);
        assert_eq!(standing(&config), Standing::World);
    };
    let again = scratch.join("again");
    copy(&torn, &again);
    which(Answer::Mine);
    assert_eq!((coins(&torn.join("solo")), earlier(&torn)), (begin + 13, vec![begin + 10, begin + 7000]));
    assert!(header(&torn).ancestors.is_empty(), "nobody knows how it compares with the PC's");
    fs::remove_dir_all(&torn).unwrap();
    fs::rename(&again, &torn).unwrap();
    which(Answer::Theirs);
    assert_eq!((coins(&torn.join("solo")), earlier(&torn)), (begin + 10, vec![begin + 13, begin + 7000]));

    // A backup that cannot be read is said to be one, and a new world does not write over it.
    let bad = scratch.join("bad");
    copy(&phone.join("backup"), &bad.join("backup"));
    for name in ["world.frworld", "before.frworld"] {
        let file = bad.join("backup").join(name);
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, &bytes[..bytes.len() - 9]).unwrap();
    }
    // With a world that came along there is no question: that one goes on.
    let both = scratch.join("both");
    copy(&bad.join("backup"), &both.join("backup"));
    copy(&solo, &both.join("solo"));
    arrive(&both.join("solo"), "fifth", "iPhone").unwrap();
    let live = coins(&both.join("solo"));
    wait(&Transfer::from_backup(self::config(&both), "iPhone".into()), &[Phase::Done]);
    assert_eq!((standing(&self::config(&both)), coins(&both.join("solo"))), (Standing::World, live));

    arrive(&bad.join("solo"), "fourth", "iPhone").unwrap();
    let config = self::config(&bad);
    assert_eq!(standing(&config), Standing::Kept);
    let failed = wait(&Transfer::from_backup(config.clone(), "iPhone".into()), &[Phase::Failed]);
    assert!(failed.why.contains("damaged"), "{failed:?}");
    before_start(&config).unwrap();
    assert_eq!(standing(&config), Standing::Nothing);
    assert_eq!(aside(&bad), 2);
}

/// A phone whose world was sealed as it is.
fn sealed_phone(app: &Path) -> SoloConfig {
    new_world(&app.join("solo"), key(1));
    let config = config(app);
    arrive(&app.join("solo"), "first", "iPhone").unwrap();
    before_start(&config).unwrap();
    config
}

fn aside(app: &Path) -> usize {
    fs::read_dir(app.join("backup/aside")).map_or(0, Iterator::count)
}

#[test]
fn the_player_hears_which_world_is_which_and_reaches_both() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let solo = phone.join("solo");
    let config = sealed_phone(&phone);
    let begin = coins(&solo);

    // That somebody cheated is part of the world.
    osfr_tools::server_rules::remember_cheats(&solo.join("state")).unwrap();
    play(&solo, 5);
    before_start(&config).unwrap();
    let sealed = || Sealed::new(&phone.join("backup")).newest().unwrap().unwrap();
    let bytes = fs::read(phone.join("backup/world.frworld")).unwrap();
    let name = b"cheats-used.json";
    assert!(bytes.windows(name.len()).any(|part| part == name));
    // A file that nobody has looked at yet stops the sealing, and the player gets to read that.
    fs::write(solo.join("state/characters/1.later.json"), "{}").unwrap();
    assert!(!before_start(&config).unwrap_err().is_empty());
    fs::remove_file(solo.join("state/characters/1.later.json")).unwrap();

    // The one here was played later. Then its files do not say when.
    thread::sleep(Duration::from_millis(1100));
    play(&solo, 900);
    arrive(&solo, "again", "iPhone").unwrap();
    let ask = || {
        let back = Transfer::from_backup(config.clone(), "iPhone".into());
        let asked = wait(&back, &[Phase::Ask]);
        (back, asked)
    };
    let asked = ask().1;
    assert!(asked.played[0] > asked.played[1] && asked.played[1] > Some(1_700_000_000) && !asked.lost, "{asked:?}");
    assert!(!asked.dated, "it lost its history, so the dates do not say which is newer");

    // Nobody played in a year that has not come yet.
    let newest = phone.join("backup/world.frworld");
    let whole = fs::read(&newest).unwrap();
    fs::write(&newest, forge(&sealed(), |header| header.last_played = 4_000_000_000)).unwrap();
    assert_eq!(ask().1.played[1], None);

    // The newest file of the backup is damaged: the one before it is said to be that.
    fs::write(&newest, &whole[..whole.len() / 2]).unwrap();
    assert!(ask().1.lost);
    fs::write(&newest, &whole).unwrap();

    // No room for the other one: that is the reason given, and nothing has moved. The start that could not
    // seal had put it with the earlier worlds; the player deletes it there.
    fs::remove_dir_all(phone.join("backup/earlier")).unwrap();
    let large = phone.join("backup/earlier/1700000000-x/characters");
    fs::create_dir_all(&large).unwrap();
    fs::File::create(large.join("1.json")).unwrap().set_len(257 << 20).unwrap();
    let (back, _) = ask();
    back.answer(Answer::Mine);
    let failed = wait(&back, &[Phase::Failed, Phase::Done]);
    assert!(failed.phase == Phase::Failed && failed.full && undecided(&config), "{failed:?}");
    fs::remove_dir_all(large.parent().unwrap()).unwrap();

    // The world here breaks: the sealed one comes back from there, and the broken one is kept.
    let (back, _) = ask();
    back.answer(Answer::Mine);
    wait(&back, &[Phase::Done]);
    before_start(&config).unwrap();
    assert!(!broken_but_sealed(&config));
    let save = save_path(&solo);
    fs::write(&save, "{").unwrap();
    assert!(broken_but_sealed(&config));
    let (back, asked) = ask();
    assert!(asked.mine.is_empty() && asked.older, "{asked:?}");
    back.answer(Answer::Yes);
    wait(&back, &[Phase::Done]);
    assert_eq!((coins(&solo), broken_but_sealed(&config)), (begin + 905, false));
}

#[test]
fn a_backup_of_a_newer_app_is_in_nobodys_way_and_stays_within_reach() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    sealed_phone(&phone);
    let newest = phone.join("backup/world.frworld");
    let sealed = Sealed::new(&phone.join("backup")).newest().unwrap().unwrap();
    fs::write(&newest, forge(&sealed, |header| header.server = Version(99, 0, 0))).unwrap();
    let bring = |name: &str, live: bool| {
        let app = scratch.join(name);
        copy(&phone.join("backup"), &app.join("backup"));
        if live {
            copy(&phone.join("solo"), &app.join("solo"));
            play(&app.join("solo"), 3);
        }
        arrive(&app.join("solo"), name, "iPhone").unwrap();
        (config(&app), app)
    };

    // The world that is here goes on, the reason is given, and the other joins the earlier ones.
    let (with, app) = bring("with", true);
    let done = wait(&Transfer::from_backup(with.clone(), "iPhone".into()), &[Phase::Done, Phase::Failed]);
    assert!(done.phase == Phase::Done && done.why.contains("99"), "{done:?}");
    assert_eq!((standing(&with), earlier(&app).len(), aside(&app)), (Standing::World, 1, 0));
    before_start(&with).unwrap();
    assert!(Sealed::new(&app.join("backup")).newest().unwrap().unwrap().header().server < Version(99, 0, 0));

    // It does not stand between the player and the PC: only the code is wrong here.
    let (without, app) = bring("without", false);
    let failed = wait(&Transfer::from_backup(without.clone(), "iPhone".into()), &[Phase::Failed]);
    assert!(failed.why.contains("99"), "{failed:?}");
    let failed = wait(&Transfer::with_pc(without.clone(), "iPhone".into(), "nonsense".into()), &[Phase::Failed]);
    assert!(failed.why.contains("code"), "{failed:?}");
    assert_eq!(standing(&without), Standing::Kept);
    // A new world: the other one is on the list of the earlier worlds.
    before_start(&without).unwrap();
    assert_eq!((standing(&without), earlier(&app).len(), aside(&app)), (Standing::Nothing, 1, 0));
}

#[test]
fn an_app_from_before_there_were_backups_keeps_its_key_and_history() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), config(&phone));
    new_world(&solo, key(1));
    let from_pc = open(&solo, "PC", 1).snapshot().unwrap().unwrap();
    let key = device_key(&config.device).unwrap();
    play(&solo, 10);
    arrive(&solo, "first", "iPhone").unwrap();
    assert_eq!((standing(&config), device_key(&config.device).unwrap()), (Standing::World, key));
    assert!(header(&phone).replaces(from_pc.header()));
    // It is known from now on.
    arrive(&solo, "first", "iPhone").unwrap();
    assert!(!undecided(&config));
    // And on another phone it is a stranger, although nothing was sealed there either.
    arrive(&solo, "second", "iPhone").unwrap();
    assert!(header(&phone).ancestors.is_empty() && !config.device.join("player.key").exists());
}

/// Bo, a second character, who has never entered the world.
fn add_bo(root: &Path) {
    let store = root.join("state/identity.accounts.json");
    let mut all: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
    let mut bo = all["store"]["characters"]["1"].clone();
    (bo["guid"], bo["identity"]["first_name"], bo["identity"]["last_name"]) = (2.into(), "Bo".into(), "Reed".into());
    all["store"]["characters"]["2"] = bo;
    all["store"]["next_character_guid"] = 3.into();
    all["store"]["accounts"]["1"]["character_guids"] = serde_json::json!([1, 2]);
    fs::write(&store, all.to_string()).unwrap();
}

/// One code on the PC, and what the phone does with it.
fn meet(pc: &World, phone: &SoloConfig, act: impl FnOnce(&mut Transfer)) {
    let offer = Offer::open(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], Duration::from_secs(60)).unwrap();
    let mut transfer = Transfer::with_pc(phone.clone(), "iPhone".into(), offer.code().to_owned());
    thread::scope(|threads| {
        threads.spawn(|| offer.serve(pc, &AtomicBool::new(false), &mut |_| {}, &mut |_| true));
        act(&mut transfer);
    });
}

#[test]
fn an_older_world_that_came_back_does_not_push_the_sealed_one_out() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), sealed_phone(&phone));
    let (begin, half) = (coins(&solo), scratch.join("half"));
    copy(&solo, &scratch.join("old"));
    copy(&save_path(&solo), &half);
    play(&solo, 50);
    before_start(&config).unwrap();
    // As it was sealed: nothing to ask, and nothing more to keep.
    arrive(&solo, "first", "iPhone").unwrap();
    before_start(&config).unwrap();
    assert!(!undecided(&config));
    let before = earlier(&phone);

    // Only some files are older ones. The history and the note say nothing then.
    fs::copy(&half, save_path(&solo)).unwrap();
    arrive(&solo, "first", "iPhone").unwrap();
    before_start(&config).unwrap();
    assert!(!before.contains(&(begin + 50)) && earlier(&phone).contains(&(begin + 50)), "{:?}", earlier(&phone));

    // The whole folder is an older one, with the right mark.
    play(&solo, 200);
    before_start(&config).unwrap();
    fs::remove_dir_all(&solo).unwrap();
    copy(&scratch.join("old"), &solo);
    arrive(&solo, "first", "iPhone").unwrap();
    assert_eq!(standing(&config), Standing::Kept);
    let back = Transfer::from_backup(config.clone(), "iPhone".into());
    let asked = wait(&back, &[Phase::Ask]);
    assert!(asked.mine.len() == 1 && asked.dated, "{asked:?}");
    back.answer(Answer::Theirs);
    wait(&back, &[Phase::Done]);
    assert_eq!((coins(&solo), standing(&config)), (begin + 200, Standing::World));
    before_start(&config).unwrap();

    // Sealing works although there is no room to put another file away, and then nothing is said. The world
    // that is sealed next is no known successor of this one, as after an app that was cut off.
    play(&solo, 1);
    before_start(&config).unwrap();
    let large = phone.join("backup/earlier/1700000000-x/characters");
    fs::create_dir_all(&large).unwrap();
    fs::File::create(large.join("1.json")).unwrap().set_len(257 << 20).unwrap();
    play(&solo, 1);
    before_start(&config).unwrap();
    assert_eq!(aside(&phone), 1);
    fs::remove_dir_all(large.parent().unwrap()).unwrap();
    before_start(&config).unwrap();
    assert_eq!(aside(&phone), 0);

    // The only save is gone: the server will begin a new one, so the sealed world is put away before.
    let (save, now) = (fs::read(save_path(&solo)).unwrap(), coins(&solo));
    for file in ["1.json", "1.json.last-good"] {
        fs::remove_file(solo.join("state/characters").join(file)).unwrap();
    }
    assert!(before_start(&config).unwrap_err().starts_with("The save of Ari Vale is missing."));
    assert!(earlier(&phone).contains(&now));
    fs::write(save_path(&solo), save).unwrap();

    // A damaged accounts file keeps nobody from the PC's world.
    let pc_root = scratch.join("pc");
    new_world(&pc_root, key(1));
    play(&pc_root, 4000);
    // Nothing here tells that Bo never played, so Bo is named as well.
    add_bo(&pc_root);
    fs::write(solo.join("state/identity.accounts.json"), "{").unwrap();
    meet(&open(&pc_root, "PC", 1), &config, |transfer| {
        wait(transfer, &[Phase::Ask]);
        transfer.answer(Answer::Theirs);
        let asked = wait(transfer, &[Phase::AskPeople]);
        assert!(asked.people.contains(&"Bo Reed has no save in it and would start anew.".into()), "{asked:?}");
        transfer.answer(Answer::People);
        wait(transfer, &[Phase::Done]);
    });
    assert_eq!(coins(&solo), begin + 4000);
}

#[test]
fn a_world_that_the_server_refuses_does_not_push_the_sealed_one_out() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), sealed_phone(&phone));
    let begin = coins(&solo);
    play(&solo, 50);
    before_start(&config).unwrap();
    let files = || ["world", "before"].map(|name| fs::read(phone.join(format!("backup/{name}.frworld"))).unwrap());
    let sealed = files();
    assert!(!broken_but_sealed(&config));

    // Every file can be read, but the server does not let this character in.
    play(&solo, 7);
    let mut save = game_store::read_snapshot(&save_path(&solo)).unwrap();
    save.gameplay.as_mut().unwrap().inventory.next_instance_id = Some(0);
    game_store::save(&save_path(&solo), &save).unwrap();
    for _ in 0..2 {
        assert!(before_start(&config).unwrap_err().contains("The game cannot load it"));
        after_stop(&config);
        assert!(files() == sealed && broken_but_sealed(&config));
    }

    // The backup's is offered, and this one is kept.
    let back = Transfer::from_backup(config.clone(), "iPhone".into());
    wait(&back, &[Phase::Ask]);
    back.answer(Answer::Theirs);
    wait(&back, &[Phase::Done]);
    before_start(&config).unwrap();
    assert!(coins(&solo) == begin + 50 && !broken_but_sealed(&config));
    assert!(earlier(&phone).contains(&(begin + 57)));

    // What the server saves from then on is sealed again.
    play(&solo, 1);
    after_stop(&config);
    let newest = Sealed::new(&phone.join("backup")).newest().unwrap().unwrap();
    assert!(newest.header().same_saves(&header(&phone)));
}

#[test]
fn a_world_that_nobody_can_enter_leaves_the_last_one_that_was_entered() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), sealed_phone(&phone));
    let begin = coins(&solo);
    play(&solo, 50);
    before_start(&config).unwrap();
    entered(&config);

    // Pets that only the server looks at, when the character enters.
    play(&solo, 7);
    let mut save = game_store::read_snapshot(&save_path(&solo)).unwrap();
    save.pets = Some(serde_json::json!({"pets": "none"}));
    let mut game = Gameplay::load(&config.content, save.gameplay.clone()).unwrap();
    assert!(game.adopt_pets(save.pets.clone()).is_err());
    game_store::save(&save_path(&solo), &save).unwrap();
    let place = || Sealed::new(&phone.join("backup"));
    for _ in 0..3 {
        // Each try is sealed as another state, and none of them pushes out the good one.
        play(&solo, 1);
        before_start(&config).unwrap();
        not_let_in(&config);
        after_stop(&config);
        assert!(place().newest().unwrap().unwrap().header().same_saves(&header(&phone)));
        assert!(place().entered().is_some() && broken_but_sealed(&config));
    }

    let back = Transfer::from_backup(config.clone(), "iPhone".into());
    wait(&back, &[Phase::Ask]);
    back.answer(Answer::Theirs);
    wait(&back, &[Phase::Done]);
    before_start(&config).unwrap();
    assert!(coins(&solo) == begin + 50 && !broken_but_sealed(&config));
    entered(&config);
    // What is played now is newer, and the last one that was entered moves on with it.
    play(&solo, 1);
    after_stop(&config);
    before_start(&config).unwrap();
    entered(&config);
    assert!(place().entered().unwrap().header().same_saves(&header(&phone)));
}

#[test]
fn another_character_that_enters_leaves_the_good_world_under_the_earlier_ones() {
    content_here();
    // The damage is sealed before the first refusal, or only after it.
    [true, false].into_iter().for_each(another_character_enters);
}

fn another_character_enters(sealed_first: bool) {
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), sealed_phone(&phone));
    let begin = coins(&solo);
    play(&solo, 50);
    before_start(&config).unwrap();
    entered(&config);
    let good = header(&phone);

    // One is damaged and refused.
    if !sealed_first {
        before_start(&config).unwrap();
        not_let_in(&config);
    }
    play(&solo, 7);
    let mut save = game_store::read_snapshot(&save_path(&solo)).unwrap();
    save.pets = Some(serde_json::json!({"pets": "none"}));
    game_store::save(&save_path(&solo), &save).unwrap();
    if !sealed_first {
        after_stop(&config);
    }
    for _ in 0..2 * usize::from(sealed_first) {
        before_start(&config).unwrap();
        not_let_in(&config);
        after_stop(&config);
    }
    // Another one enters the same world and plays on, until neither sealed file has the good state any more.
    for _ in 0..3 {
        before_start(&config).unwrap();
        entered(&config);
        play(&solo, 1);
        after_stop(&config);
    }
    let place = Sealed::new(&phone.join("backup"));
    for sealed in [place.newest().unwrap(), place.entered()] {
        assert!(!sealed.unwrap().header().same_saves(&good));
    }
    assert_eq!(earlier(&phone).iter().filter(|&&coins| coins == begin + 50).count(), 1);
}

/// The loaders refuse a world again and again, and then somebody gets in after all.
#[test]
fn the_good_world_is_kept_once_however_often_the_loaders_refuse() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), sealed_phone(&phone));
    let begin = coins(&solo);
    play(&solo, 50);
    before_start(&config).unwrap();
    entered(&config);
    let set = |next| {
        let mut save = game_store::read_snapshot(&save_path(&solo)).unwrap();
        let old = std::mem::replace(&mut save.gameplay.as_mut().unwrap().inventory.next_instance_id, next);
        game_store::save(&save_path(&solo), &save).unwrap();
        old
    };
    play(&solo, 7);
    let whole = set(Some(0));
    for _ in 0..3 {
        before_start(&config).unwrap_err();
    }
    assert_eq!(aside(&phone), 1);
    set(whole);
    for _ in 0..3 {
        before_start(&config).unwrap();
        entered(&config);
        play(&solo, 1);
        after_stop(&config);
    }
    assert_eq!(earlier(&phone).iter().filter(|&&coins| coins == begin + 50).count(), 1);
}

#[test]
fn a_new_phone_goes_on_with_the_last_entered_world_when_the_newest_is_refused() {
    content_here();
    let scratch = Scratch::new();
    let phone = scratch.join("phone");
    let (solo, config) = (phone.join("solo"), sealed_phone(&phone));
    let begin = coins(&solo);
    play(&solo, 50);
    before_start(&config).unwrap();
    entered(&config);
    play(&solo, 7);
    after_stop(&config);
    // The newest one came from an app whose loaders took it; here they do not.
    let place = Sealed::new(&phone.join("backup"));
    let mut save = game_store::read_snapshot(&save_path(&solo)).unwrap();
    save.gameplay.as_mut().unwrap().inventory.next_instance_id = Some(0);
    game_store::save(&save_path(&solo), &save).unwrap();
    place.put(&open(&solo, "Phone", 9).look().unwrap().unwrap()).unwrap();

    let app = scratch.join("new");
    copy(&phone.join("backup"), &app.join("backup"));
    arrive(&app.join("solo"), "new", "iPhone").unwrap();
    let new = self::config(&app);
    let go_on = |ends: Phase| {
        let back = Transfer::from_backup(new.clone(), "iPhone".into());
        wait(&back, &[Phase::Ask]);
        back.answer(Answer::Theirs);
        wait(&back, &[ends]);
    };
    go_on(Phase::Failed);
    go_on(Phase::Done);
    assert_eq!((coins(&app.join("solo")), standing(&new)), (begin + 50, Standing::World));
}

#[test]
fn whoever_would_start_anew_is_named_and_no_changes_nothing() {
    content_here();
    let scratch = Scratch::new();
    let (phone, pc_root) = (scratch.join("phone"), scratch.join("pc"));
    let (solo, config) = (phone.join("solo"), config(&phone));
    new_world(&pc_root, key(1));
    // The second character, with a save.
    add_bo(&pc_root);
    let save = "state/characters/2.json";
    let mut own = game_store::read_snapshot(&save_path(&pc_root)).unwrap();
    let mut game = Gameplay::load(&content(), None).unwrap();
    game.apply_identity(&accounts(&pc_root).characters().find(|one| one.guid == 2).unwrap().identity).unwrap();
    (own.character.guid, own.gameplay) = (2, Some(game.state()));
    game_store::save(&pc_root.join(save), &own).unwrap();
    let pc = open(&pc_root, "PC", 1);
    fs::create_dir_all(phone.join("backup")).unwrap();
    open(&solo, "iPhone", 9).import(&pc.snapshot().unwrap().unwrap(), Replace::IfNewer).unwrap();
    arrive(&solo, "first", "iPhone").unwrap();
    play(&solo, 5);
    before_start(&config).unwrap();

    // The same question on each of the three ways to another world. After "No" this one is as it was.
    let asks = |transfer: &mut Transfer, yes: bool| {
        let asked = wait(transfer, &[Phase::AskPeople, Phase::Done, Phase::Failed]);
        assert!(asked.phase == Phase::AskPeople && asked.anew, "{asked:?}");
        assert_eq!(asked.people, ["Bo Reed has no save in it and would start anew."]);
        if yes {
            transfer.answer(Answer::People);
            wait(transfer, &[Phase::Done]);
        } else {
            assert!(transfer.cancel());
        }
    };
    let as_it_was = |coins_then: u32| assert!(solo.join(save).exists() && coins(&solo) == coins_then);

    // The PC's.
    fs::remove_file(pc_root.join(save)).unwrap();
    play(&pc_root, 9);
    let now = coins(&solo);
    meet(&pc, &config, |transfer| {
        wait(transfer, &[Phase::Ask]);
        transfer.answer(Answer::Theirs);
        asks(transfer, false);
    });
    as_it_was(now);

    // An earlier one, which came from elsewhere and does not know what it once had.
    let bo = fs::read(solo.join(save)).unwrap();
    let world = open(&solo, "iPhone", 9);
    fs::remove_file(solo.join(save)).unwrap();
    world.keep(&World::open(&solo, device("iPhone", 9), None).unwrap().look().unwrap().unwrap()).unwrap();
    fs::write(solo.join(save), &bo).unwrap();
    let kept = world.backups().unwrap().remove(0);
    assert!(kept.without.is_empty());
    asks(&mut Transfer::earlier(config.clone(), "iPhone".into(), Some((kept.name, Change::Restore))), false);
    as_it_was(now);

    // Lost here: said once, and the sealed world that still has it stays within reach.
    before_start(&config).unwrap();
    fs::remove_file(solo.join(save)).unwrap();
    play(&solo, 0);
    let with_bo = || fs::read_dir(phone.join("backup/earlier")).unwrap().filter(|kept| kept.as_ref().unwrap().path().join("characters/2.json").exists()).count();
    let had = with_bo();
    assert!(before_start(&config).unwrap_err().starts_with("The save of Bo Reed is missing."));
    assert_eq!((with_bo(), before_start(&config)), (had + 1, Ok(())));

    // The sealed one.
    fs::write(solo.join(save), &bo).unwrap();
    play(&solo, 3);
    arrive(&solo, "second", "iPhone").unwrap();
    for yes in [false, true] {
        let mut back = Transfer::from_backup(config.clone(), "iPhone".into());
        wait(&back, &[Phase::Ask]);
        back.answer(Answer::Theirs);
        asks(&mut back, yes);
        if !yes {
            as_it_was(now + 3);
            assert!(undecided(&config));
        }
    }
    assert!(!solo.join(save).exists() && coins(&solo) == now);

    // The one here is the one without it.
    fs::write(solo.join(save), &bo).unwrap();
    before_start(&config).unwrap();
    fs::remove_file(solo.join(save)).unwrap();
    play(&solo, 3);
    arrive(&solo, "third", "iPhone").unwrap();
    let mut back = Transfer::from_backup(config.clone(), "iPhone".into());
    wait(&back, &[Phase::Ask]);
    back.answer(Answer::Mine);
    asks(&mut back, false);
    assert!(undecided(&config) && coins(&solo) == now + 3);
}
