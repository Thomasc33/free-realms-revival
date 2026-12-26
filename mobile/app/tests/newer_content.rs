//! A PC's world played with newer game content than this phone has: the kart races' file, whose hash
//! every character saves.
#[path = "../../../savesync/tests/common/mod.rs"]
mod common;
use common::*;
use fr_app::transfer::{Answer, Phase, Status, Transfer};
use freerealms_net::SoloConfig;
use osfr_tools::{game_store, gameplay::Gameplay};
use savesync::{Replace, Version, World, nearby::Offer};
use std::{
    collections::BTreeMap,
    fs,
    net::{IpAddr, Ipv4Addr},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

const OLD: &str = "b01169529a08a9314dc921860fa9c543eeb7772ee64f31d4f070cc9790c8a62a";
const NEW: &str = "3afed1e3ec560ff21975648b597452a7841c187b0012c8acc6f3ded8e654bfd5";

/// The small content of the tests, with the races.
fn with_races(folder: &Path, claims: &str) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../prototype/osfr-tools/data");
    // The server takes regular files only, no links.
    assert!(Command::new("cp").arg("-R").args([&data.join("release"), folder]).status().unwrap().success());
    let races = fs::read_to_string(data.join("content/kart_entry.json")).unwrap();
    assert_eq!(races.matches("\"max_claims\": 279,").count(), 1);
    fs::write(folder.join("kart_entry.json"), races.replace("\"max_claims\": 279,", claims)).unwrap();
}

/// The server of a newer release loads the save and writes it again.
fn play_with(content: &Path, root: &Path, coins: u32) {
    let mut save = game_store::read_snapshot(&save_path(root)).unwrap();
    let game = Gameplay::load(content, save.gameplay.take()).unwrap();
    save.gameplay = Some(game.state());
    game_store::save(&save_path(root), &save).unwrap();
    play(root, coins);
}

fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let (mut all, mut folders) = (BTreeMap::new(), vec![folder.to_owned()]);
    while let Some(folder) = folders.pop() {
        for path in fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            if path.is_dir() { folders.push(path) } else { drop(all.insert(path.clone(), fs::read(path).unwrap())) }
        }
    }
    all
}

/// The phone reads the PC's code and says yes to everything it is asked.
fn meet(pc: &World, phone: &SoloConfig) -> (Status, bool) {
    let offer = Offer::open(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], Duration::from_secs(60)).unwrap();
    let transfer = Transfer::with_pc(phone.clone(), "iPhone".into(), offer.code().to_owned());
    thread::scope(|threads| {
        threads.spawn(|| drop(offer.serve(pc, &AtomicBool::new(false), &mut |_| {}, &mut |_| true)));
        let (until, mut asked) = (Instant::now() + Duration::from_secs(60), false);
        loop {
            let status = transfer.status();
            match status.phase {
                Phase::Done | Phase::Failed => return (status, asked),
                Phase::Ask if !asked => {
                    asked = true;
                    transfer.answer(Answer::Yes);
                }
                _ => {}
            }
            assert!(Instant::now() < until, "{status:?}");
            thread::sleep(Duration::from_millis(5));
        }
    })
}

#[test]
fn a_world_with_newer_races_is_refused_and_the_phones_own_stays() {
    let scratch = Scratch::new();
    let (old, new) = (scratch.join("old"), scratch.join("new"));
    with_races(&old, "\"max_claims\": 128,");
    with_races(&new, "\"max_claims\": 279,");
    // SAFETY: the only test of this program, before it starts threads of its own.
    unsafe { std::env::set_var("SAVESYNC_CONTENT", &old) };
    let (pc_root, root) = (scratch.join("pc"), scratch.join("phone"));
    new_world(&pc_root, key(1));
    let phone = SoloConfig {
        content: old,
        terrain: None,
        client: root.join("client"),
        state: root.join("state"),
        device: root.join("device"),
    };
    open(&root, "iPhone", 2).import(&open(&pc_root, "PC", 1).snapshot().unwrap().unwrap(), Replace::IfNewer).unwrap();
    let hash = |root: &Path| {
        let save = fs::read_to_string(save_path(root)).unwrap();
        [OLD, NEW].map(|hash| save.contains(hash))
    };
    assert_eq!(hash(&root), [true, false]);

    // The PC was updated and played, the phone was not.
    play_with(&new, &pc_root, 9);
    assert_eq!(hash(&pc_root), [false, true]);
    let before = files(&root.join("state"));
    let pc = |server| {
        let mut device = device("PC", 1);
        device.server = server;
        World::open(&pc_root, device, None).unwrap()
    };
    // Content that changed without a new version, which no release does: the server's own check is left.
    let (refused, asked) = meet(&pc(env!("FREEREALMS_SERVER_RELEASE").parse().unwrap()), &phone);
    assert_eq!((refused.phase, asked), (Phase::Failed, true), "{refused:?}");
    assert!(refused.why.contains("cannot be used") && refused.why.contains("Nothing was changed."), "{}", refused.why);

    // As it is with a release: a newer server, and nothing is asked.
    play(&pc_root, 1);
    let (refused, asked) = meet(&pc(Version(99, 0, 0)), &phone);
    assert_eq!((refused.phase, asked), (Phase::Failed, false), "{refused:?}");
    assert!(refused.why.contains("Update this device first. Nothing was changed."), "{}", refused.why);

    assert_eq!(files(&root.join("state")).into_iter().filter(|(path, _)| before.contains_key(path)).collect::<BTreeMap<_, _>>(), before);
    assert!(fs::read_dir(root.join("state-backups")).map_or(0, Iterator::count) == 0, "nothing was put aside");
}
