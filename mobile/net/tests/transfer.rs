//! A world that `savesync` moves in, and the solo server: the real ones, and a real kill in between.
//! Needs `FREEREALMS_NET_FIXTURE` as `tests/solo.rs` does.
use freerealms_net::*;
use savesync::{Device, Replace, Snapshot, Version, World};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn config(root: &Path) -> Option<SoloConfig> {
    let fixture = PathBuf::from(std::env::var_os("FREEREALMS_NET_FIXTURE")?);
    Some(SoloConfig {
        content: fixture.join("content"),
        terrain: None,
        client: fixture.join("client"),
        state: root.join("state"),
        device: root.join("device"),
    })
}

fn open(root: &Path) -> World {
    let login_key = device_key(&root.join("device")).unwrap();
    World::open(root, Device { name: "Phone".into(), server: Version(0, 5, 0), login_key }, None).unwrap()
}

/// One solo server runs on one save per process, and only a process can be killed.
fn another_process(part: &str, root: &Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_other_process", "--ignored"])
        .env("TRANSFER_PART", part)
        .env("TRANSFER_ROOT", root)
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
#[ignore = "started by the other test"]
fn the_other_process() {
    let Some(root) = std::env::var_os("TRANSFER_ROOT").map(PathBuf::from) else { return };
    let world = root.with_file_name("world");
    if std::env::var("TRANSFER_PART").unwrap() == "play" {
        let config = config(&root).unwrap();
        let solo = Solo::start(&config).unwrap();
        let new = new_character(&config.client, StartingLook::HumanFemale, "Willow", "Tester").unwrap();
        drop(Client::connect(solo.realm(), Character::New(new)).unwrap());
        solo.stop().unwrap();
        fs::write(world, open(&root).snapshot().unwrap().unwrap().encode().unwrap()).unwrap();
    } else {
        let world = Snapshot::decode(&fs::read(world).unwrap()).unwrap();
        open(&root).import(&world, Replace::IfNewer).unwrap();
    }
}

#[test]
fn a_server_waits_for_a_killed_import_to_be_finished() {
    let scratch = std::env::temp_dir().join(format!("freerealms-net-transfer-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let phone = scratch.join("phone");
    let Some(config) = config(&phone) else {
        eprintln!("skipped: FREEREALMS_NET_FIXTURE is not set");
        return;
    };
    fs::create_dir_all(&phone).unwrap();
    assert!(another_process("play", &scratch.join("pc")).wait().unwrap().success());

    // Killed as soon as the old folder has moved aside. Sometimes that is too late.
    let replaced = phone.join("state.replaced");
    for _ in 0..50 {
        let mut import = another_process("import", &phone);
        let until = Instant::now() + Duration::from_secs(20);
        while !replaced.exists() && import.try_wait().unwrap().is_none() && Instant::now() < until {}
        import.kill().unwrap();
        import.wait().unwrap();
        if replaced.exists() {
            break;
        }
        fs::remove_dir_all(&phone).unwrap();
        fs::create_dir_all(&phone).unwrap();
    }
    let here = || ["state", "state.ready", "state.replaced"].map(|name| phone.join(name).exists());
    let left = here();
    println!("state, ready, replaced after the kill: {left:?}");
    assert!(left[2], "no kill hit an import");

    assert_eq!(Solo::start(&config).err(), Some(StartError::Unfinished));
    assert_eq!(here(), left, "nothing made in the gap");
    open(&phone);
    let solo = Solo::start(&config).unwrap();
    let who: Vec<_> = characters(solo.realm()).unwrap().into_iter().map(|row| row.name).collect();
    assert_eq!(who, ["Willow Tester"]);
    solo.stop().unwrap();
    fs::remove_dir_all(&scratch).unwrap();
}
