//! The phone's side of moving a world, against a PC made of savesync's `Offer`.
#[path = "../../../savesync/tests/common/mod.rs"]
mod common;
use common::*;
use fr_app::transfer::{Answer, Change, Phase, Status, Transfer, Way, has_world};
use freerealms_net::SoloConfig;
use savesync::{Error, World, nearby::Offer};
use std::{
    fs,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

fn config(root: &Path) -> SoloConfig {
    SoloConfig {
        content: content(),
        terrain: None,
        client: root.join("client"),
        state: root.join("state"),
        device: root.join("device"),
    }
}

fn wait(transfer: &Transfer, phases: &[Phase]) -> Status {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let status = transfer.status();
        if phases.contains(&status.phase) {
            return status;
        }
        assert!(Instant::now() < until && status.phase != Phase::Failed, "{status:?}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// One code on the PC, and what the phone does with it.
fn meet<T>(pc: &World, phone: &SoloConfig, yes: bool, act: impl FnOnce(Transfer) -> T) -> (Result<(), Error>, T) {
    let offer = Offer::open(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], Duration::from_secs(60)).unwrap();
    let transfer = Transfer::with_pc(phone.clone(), "iPhone".into(), offer.code().to_lowercase());
    thread::scope(|threads| {
        let served = threads.spawn(|| offer.serve(pc, &AtomicBool::new(false), &mut |_| {}, &mut |_| yes));
        let result = act(transfer);
        (served.join().unwrap(), result)
    })
}

#[test]
fn a_world_goes_to_the_phone_and_back_and_no_choice_is_made_for_the_player() {
    let content = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prototype/osfr-tools/data/release");
    // SAFETY: the only test of this program, before it starts threads of its own.
    unsafe { std::env::set_var("SAVESYNC_CONTENT", content) };
    let scratch = Scratch::new();
    let (pc_root, root) = (scratch.join("pc"), scratch.join("phone"));
    new_world(&pc_root, key(1));
    // The PC runs the server release this phone has.
    let mut release = device("PC", 1);
    release.server = env!("FREEREALMS_SERVER_RELEASE").parse().unwrap();
    let (pc, phone) = (World::open(&pc_root, release, Some(check())).unwrap(), config(&root));
    assert!(!has_world(&phone));

    // A player who says no gets nothing, and the PC hears of it at once.
    let (served, cancelled) = meet(&pc, &phone, true, |mut transfer| {
        let status = wait(&transfer, &[Phase::Ask]);
        assert_eq!((status.way, status.pc.as_str(), status.older), (Way::Receive, "PC", false));
        assert!(status.mine.is_empty() && status.theirs.len() == 1, "{status:?}");
        transfer.cancel()
    });
    assert!(cancelled && served.is_ok(), "{served:?}");
    assert!(!has_world(&phone));

    let agree = |transfer: Transfer| {
        wait(&transfer, &[Phase::Ask]);
        transfer.answer(Answer::Yes);
        wait(&transfer, &[Phase::Done])
    };
    assert_eq!(meet(&pc, &phone, true, agree).1.way, Way::Receive);
    assert!(has_world(&phone));
    assert_eq!(coins(&root), coins(&pc_root));

    play(&root, 25);
    assert_eq!(meet(&pc, &phone, true, agree).1.way, Way::Send);
    assert_eq!(coins(&root), coins(&pc_root));

    // Both were played. The PC's player refuses first, and then nothing is lost on either side.
    play(&root, 1);
    play(&pc_root, 2);
    let (here, there) = (coins(&root), coins(&pc_root));
    let keep = |transfer: Transfer| {
        let status = wait(&transfer, &[Phase::Ask]);
        assert_eq!((status.way, status.mine.len(), status.theirs.len()), (Way::Choose, 1, 1));
        transfer.answer(Answer::Mine);
        ended(&transfer)
    };
    let (_, refused) = meet(&pc, &phone, false, keep);
    assert!(refused.phase == Phase::Failed && refused.why.contains("not accepted"), "{refused:?}");
    assert_eq!((coins(&root), coins(&pc_root)), (here, there));
    assert_eq!(meet(&pc, &phone, true, agree).1.way, Way::Send);
    assert_eq!((coins(&root), coins(&pc_root)), (here, here));

    // The PC's world, which the phone kept, comes back from the list.
    let list = Transfer::earlier(phone.clone(), "iPhone".into(), None);
    let worlds = wait(&list, &[Phase::Worlds]).worlds;
    let kept = worlds.iter().find(|kept| coins_in(&root.join("state-backups").join(&kept.name)) == there).unwrap();
    assert!(kept.kept > 1_700_000_000 && kept.characters.len() == 1);
    let back = Transfer::earlier(phone.clone(), "iPhone".into(), Some((kept.name.clone(), Change::Restore)));
    assert_eq!(wait(&back, &[Phase::Done]).way, Way::Restored);
    assert_eq!(coins(&root), there);

    // Who may do what differs in the PC's world, so that is asked before it comes here.
    let mut store = accounts(&pc_root);
    store.set_account_role_offline(1, osfr_tools::account_store::AccountRole::Player).unwrap();
    store.save(&pc_root.join("state/identity.accounts.json")).unwrap();
    play(&pc_root, 9);
    let theirs = |transfer: Transfer| {
        assert_eq!(wait(&transfer, &[Phase::Ask]).way, Way::Choose);
        // Tapped twice: the second one agrees to nothing.
        transfer.answer(Answer::Theirs);
        transfer.answer(Answer::Yes);
        assert_eq!(wait(&transfer, &[Phase::AskPeople]).people, ["You would be player, not admin."]);
        transfer.answer(Answer::Yes);
        thread::sleep(Duration::from_millis(200));
        assert_eq!((transfer.status().phase, coins(&root)), (Phase::AskPeople, there));
        transfer.answer(Answer::People);
        ended(&transfer)
    };
    let done = meet(&pc, &phone, true, theirs).1;
    assert_eq!((done.phase, done.way, done.why.as_str()), (Phase::Done, Way::Receive, ""));
    assert_eq!(coins(&root), coins(&pc_root));

    // The same question before going back.
    let back = Transfer::earlier(phone.clone(), "iPhone".into(), Some((kept.name.clone(), Change::Restore)));
    assert_eq!(wait(&back, &[Phase::AskPeople]).people, ["You would be admin, not player."]);
    assert_eq!(coins(&root), coins(&pc_root));
    back.answer(Answer::People);
    assert_eq!(wait(&back, &[Phase::Done]).way, Way::Restored);

    // A world here that cannot be read is not said to be one that was played, and does not keep the PC's out.
    fs::write(root.join("state/identity.accounts.json"), "{").unwrap();
    let instead = |transfer: Transfer| {
        let status = wait(&transfer, &[Phase::Ask]);
        assert_eq!((status.way, status.mine.len(), status.theirs.len()), (Way::Choose, 0, 1));
        assert!(status.why.contains("cut off while saving"), "it says why: {}", status.why);
        transfer.answer(Answer::Theirs);
        wait(&transfer, &[Phase::AskPeople]);
        transfer.answer(Answer::People);
        ended(&transfer)
    };
    assert_eq!(meet(&pc, &phone, true, instead).1.phase, Phase::Done);
    assert_eq!(coins(&root), coins(&pc_root));

    let wrong = Transfer::with_pc(phone, "iPhone".into(), "FRW1/nothing".into());
    assert_eq!(ended(&wrong).why, "That is not a Free Realms code.");
}

fn ended(transfer: &Transfer) -> Status {
    let until = Instant::now() + Duration::from_secs(60);
    while !matches!(transfer.status().phase, Phase::Done | Phase::Failed) && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    transfer.status()
}
