//! The player's own cloud folder, with the accidents such folders have.
mod common;
use common::*;
use savesync::{
    Choice, Done, Error, Header, Plan, Transport, World, carry_out,
    folder::{CloudFolder, Local, new_sync_code},
    plan,
};
use std::{fs, path::PathBuf};

const CODE: &str = "7K2QF-9XMPA-41RTV-C8ZHD";

fn cloud(scratch: &Scratch) -> CloudFolder<Local> {
    fs::create_dir_all(scratch.join("cloud")).unwrap();
    CloudFolder::new(Local(scratch.join("cloud")), CODE).unwrap()
}

fn sync(world: &World, there: &mut CloudFolder<Local>) -> Done {
    let seen = plan(world, there).unwrap();
    carry_out(world, there, &seen, None).unwrap()
}

fn files(scratch: &Scratch) -> Vec<PathBuf> {
    fs::read_dir(scratch.join("cloud")).unwrap().map(|entry| entry.unwrap().path()).collect()
}

fn choices(plan: &Plan) -> (&Header, &[Header]) {
    match plan {
        Plan::Choose { mine: Some(mine), theirs } => (mine, theirs),
        other => panic!("{other:?}"),
    }
}

#[test]
fn both_devices_keep_up_through_the_folder() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let mut there = cloud(&scratch);
    assert_eq!(plan(&phone, &mut there).unwrap(), Plan::Nothing);
    assert!(matches!(sync(&pc, &mut there), Done::Sent));
    assert_eq!(plan(&pc, &mut there).unwrap(), Plan::UpToDate);
    assert!(matches!(sync(&phone, &mut there), Done::Received { .. }));
    for round in 1..8 {
        play(&scratch.join("phone"), round);
        assert!(matches!(sync(&phone, &mut there), Done::Sent));
        assert!(matches!(sync(&pc, &mut there), Done::Received { .. }));
    }
    assert_eq!(coins(&scratch.join("pc")), coins(&scratch.join("phone")));
    assert_eq!(files(&scratch).len(), 6, "the newest and five older ones");
    // The cloud sees no names and no progress.
    for path in files(&scratch) {
        let bytes = fs::read(path).unwrap();
        assert!(!bytes.windows(3).any(|part| part == b"Ari") && !bytes.windows(7).any(|part| part == b"FRWORLD"));
    }
    // Typed the way people type; and someone else's code.
    let folder = || Local(scratch.join("cloud"));
    let mut typed = CloudFolder::new(folder(), "7k2qf 9xmpa 4irtv c8zhd").unwrap();
    assert_eq!(plan(&pc, &mut typed).unwrap(), Plan::UpToDate);
    let mut wrong = CloudFolder::new(folder(), &new_sync_code().unwrap()).unwrap();
    assert!(matches!(plan(&pc, &mut wrong), Err(Error::WrongKey)));
    assert!(CloudFolder::new(folder(), "short").is_err());
}

#[test]
fn copies_and_half_downloaded_files_do_no_harm() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let mut there = cloud(&scratch);
    sync(&pc, &mut there);
    let first = files(&scratch).remove(0);
    let name = first.file_stem().unwrap().to_str().unwrap().to_owned();
    let bytes = fs::read(&first).unwrap();
    let put = |name: &str, bytes: &[u8]| fs::write(scratch.join("cloud").join(name), bytes).unwrap();
    put(&format!("{name} (PC's conflicted copy 2026-12-23).frworld"), &bytes);
    put(&format!("{name} (1).frworld"), &bytes[..bytes.len() / 2]);
    put(&format!("{name}.frworld.part"), &bytes[..10]);
    put("holiday.jpg", b"not ours");
    assert_eq!(plan(&pc, &mut there).unwrap(), Plan::UpToDate);
    assert_eq!(there.unreadable(), 0, "a broken copy of what we have is no loss");
    sync(&phone, &mut there);

    // The newest file has not come down whole: the player can be told, and nothing is overwritten.
    play(&scratch.join("phone"), 3);
    sync(&phone, &mut there);
    let newest = phone.snapshot().unwrap().unwrap().header().revision;
    let path = scratch.join("cloud").join(format!("{newest}.frworld"));
    let whole = fs::read(&path).unwrap();
    fs::write(&path, &whole[..whole.len() - 1]).unwrap();
    assert_eq!(plan(&pc, &mut there).unwrap(), Plan::UpToDate);
    assert_eq!(there.unreadable(), 1);
    play(&scratch.join("pc"), 4);
    sync(&pc, &mut there);
    fs::write(&path, &whole).unwrap();
    assert!(matches!(plan(&pc, &mut there).unwrap(), Plan::Choose { .. }), "found as soon as it is whole");
}

/// Anyone who can write there can leave a pipe, and opening one waits for ever.
#[cfg(unix)]
#[test]
fn only_ordinary_files_are_opened() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    let mut there = cloud(&scratch);
    let made = std::process::Command::new("mkfifo").arg(scratch.join("cloud/a.frworld")).status().unwrap();
    assert!(made.success());
    assert!(matches!(sync(&pc, &mut there), Done::Sent));
    assert_eq!(plan(&pc, &mut there).unwrap(), Plan::UpToDate);
}

/// Both played since the last sync; the phone's copy is in the folder already.
fn forked(scratch: &Scratch) -> (World, World, CloudFolder<Local>) {
    let (pc, phone) = pc_and_phone(scratch);
    let mut there = cloud(scratch);
    sync(&pc, &mut there);
    sync(&phone, &mut there);
    play(&scratch.join("pc"), 1000);
    play(&scratch.join("phone"), 2000);
    sync(&phone, &mut there);
    (pc, phone, there)
}

#[test]
fn after_a_fork_the_player_chooses_once_and_both_worlds_are_kept() {
    for keep_the_pc in [true, false] {
        let scratch = Scratch::new();
        let (pc, phone, mut there) = forked(&scratch);
        let (on_pc, on_phone) = (coins(&scratch.join("pc")), coins(&scratch.join("phone")));
        let seen = plan(&pc, &mut there).unwrap();
        let (mine, theirs) = choices(&seen);
        assert_eq!((mine.device.as_str(), theirs.len(), theirs[0].device.as_str()), ("PC", 1, "Phone"));
        assert!(matches!(carry_out(&pc, &mut there, &seen, None), Err(Error::NeedsChoice)));
        assert_eq!((coins(&scratch.join("pc")), files(&scratch).len()), (on_pc, 2), "nothing happened yet");

        let choice = if keep_the_pc { Choice::Mine } else { Choice::Theirs(theirs[0].revision) };
        carry_out(&pc, &mut there, &seen, Some(choice)).unwrap();
        let (kept, other) = if keep_the_pc { (on_pc, on_phone) } else { (on_phone, on_pc) };
        assert_eq!(coins(&scratch.join("pc")), kept);
        let backups = pc.backups().unwrap();
        assert!(backups.iter().any(|b| coins_in(&scratch.join("pc/state-backups").join(&b.name)) == other));
        // The phone follows without a second question.
        assert!(matches!(sync(&phone, &mut there), Done::Received { .. }));
        assert_eq!(coins(&scratch.join("phone")), kept);
        assert_eq!(plan(&pc, &mut there).unwrap(), Plan::UpToDate);
    }
}

#[test]
fn two_unrelated_worlds_are_a_choice_too_and_a_stale_answer_does_nothing() {
    let scratch = Scratch::new();
    let (pc, _) = pc_and_phone(&scratch);
    new_world(&scratch.join("tablet"), key(3));
    let tablet = open(&scratch.join("tablet"), "Tablet", 3);
    let mut there = cloud(&scratch);
    sync(&pc, &mut there);
    let seen = plan(&tablet, &mut there).unwrap();
    choices(&seen);
    play(&scratch.join("tablet"), 1);
    assert!(matches!(carry_out(&tablet, &mut there, &seen, Some(Choice::Mine)), Err(Error::Changed)));
    assert_eq!(files(&scratch).len(), 1);
}

/// Otherwise a player whose world does not start either could never bring the other one.
#[test]
fn a_world_that_cannot_be_read_gives_way_by_choice_and_is_kept() {
    let scratch = Scratch::new();
    let (pc, phone) = pc_and_phone(&scratch);
    let state = scratch.join("phone/state");
    let mut there = cloud(&scratch);
    sync(&pc, &mut there);
    for (at, broken) in ["identity.accounts.json", "characters/trade-1-1-2.trade-journal"].into_iter().enumerate() {
        sync(&phone, &mut there);
        play(&scratch.join("phone"), 5);
        let played = coins(&scratch.join("phone"));
        fs::write(state.join(broken), "{").unwrap();
        // With nothing to bring, the player hears what is wrong.
        let none = scratch.join(&format!("none-{at}"));
        fs::create_dir_all(&none).unwrap();
        assert!(plan(&phone, &mut CloudFolder::new(Local(none), CODE).unwrap()).is_err());
        let seen = plan(&phone, &mut there).unwrap();
        let Plan::Choose { mine: None, theirs } = &seen else { panic!("{seen:?}") };
        assert!(matches!(carry_out(&phone, &mut there, &seen, None), Err(Error::NeedsChoice)));
        assert!(matches!(carry_out(&phone, &mut there, &seen, Some(Choice::Mine)), Err(Error::NoWorld)));
        assert!(phone.backups().unwrap().len() == at && fs::read(state.join(broken)).unwrap() == b"{");
        let done = carry_out(&phone, &mut there, &seen, Some(Choice::Theirs(theirs[0].revision))).unwrap();
        let Done::Received { imported, untold: None } = done else { panic!("{done:?}") };
        assert_eq!(coins(&scratch.join("phone")), coins(&scratch.join("pc")));
        let kept = imported.backup.unwrap();
        assert_eq!(fs::read(kept.join(broken)).unwrap(), b"{");
        assert!(at == 0 || coins_in(&kept) == played);
        assert_eq!(plan(&phone, &mut there).unwrap(), Plan::UpToDate);
    }
}

#[test]
fn a_new_phone_may_find_two_worlds() {
    let scratch = Scratch::new();
    let (pc, _, mut there) = forked(&scratch);
    // Two devices that saved before either had seen the other's file.
    there.store(&pc.snapshot().unwrap().unwrap()).unwrap();
    let new = open(&scratch.join("new"), "New phone", 3);
    let seen = plan(&new, &mut there).unwrap();
    let Plan::Choose { mine: None, theirs } = &seen else { panic!("{seen:?}") };
    assert_eq!(theirs.len(), 2);
    let pcs = theirs.iter().find(|world| world.device == "PC").unwrap().revision;
    carry_out(&new, &mut there, &seen, Some(Choice::Theirs(pcs))).unwrap();
    assert_eq!(coins(&scratch.join("new")), coins(&scratch.join("pc")));
    assert_eq!(new.backups().unwrap().len(), 1, "the other one is kept here as well");
    assert!(matches!(sync(&pc, &mut there), Done::Received { .. }));
}
