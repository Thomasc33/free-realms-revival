//! The one file that the phone's own backup takes along.
mod common;
use common::*;
use osfr_tools::{
    gifts,
    realm_events::{Content, Deed, Done, ledger::Ledger, run::Person},
};
use savesync::{Error, Sealed, Snapshot, World};
use serde_json::Value;
use std::{fs, path::Path};

fn look(world: &World) -> Snapshot {
    world.look().unwrap().unwrap()
}

#[test]
fn a_sealed_world_is_replaced_whole_or_not_at_all() {
    let scratch = Scratch::new();
    let (root, folder) = (scratch.join("phone"), scratch.join("backup"));
    fs::create_dir_all(&folder).unwrap();
    new_world(&root, key(1));
    let (world, sealed) = (open(&root, "Phone", 1), Sealed::new(&folder));
    let newest = || sealed.newest().unwrap().unwrap().header().revision;
    let (current, before) = (folder.join("world.frworld"), folder.join("before.frworld"));
    assert!(!sealed.any() && sealed.newest().unwrap().is_none());

    look(&world);
    assert!(!root.join("state/savesync.json").exists(), "looking writes nothing");
    // Without a history no two of its states would count as the same world.
    let first = world.known().unwrap().unwrap();
    assert_eq!(world.known().unwrap().unwrap().header().revision, first.header().revision);
    sealed.put(&first).unwrap();
    assert!(newest() == first.header().revision && !before.exists());
    let bytes = fs::read(&current).unwrap();
    sealed.put(&first).unwrap();
    assert!(!before.exists(), "the same world is no reason to write");

    play(&root, 5);
    let second = look(&world);
    assert!(second.header().replaces(first.header()));
    sealed.put(&second).unwrap();
    assert_eq!((newest(), fs::read(&before).unwrap()), (second.header().revision, bytes.clone()));

    // Cut off or changed, the newest file does not count, and the one before it does.
    let whole = fs::read(&current).unwrap();
    for damaged in [&whole[..whole.len() / 2], &[&whole[..200], b"?", &whole[201..]].concat()[..], b""] {
        fs::write(&current, damaged).unwrap();
        assert_eq!(newest(), first.header().revision);
    }
    // It is not made the one before, either.
    play(&root, 5);
    let third = look(&world);
    sealed.put(&third).unwrap();
    assert_eq!((newest(), fs::read(&before).unwrap()), (third.header().revision, bytes));
    assert_eq!(fs::read_dir(folder.join("aside")).unwrap().count(), 1);

    // A disk that takes nothing.
    play(&root, 5);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        assert!(sealed.put(&look(&world)).is_err());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(newest(), third.header().revision);
    }

    // One of a newer app is neither used in part nor replaced.
    let mut newer = fs::read(&current).unwrap();
    newer[11] = 9;
    fs::write(&current, &newer).unwrap();
    assert!(matches!(sealed.newest(), Err(Error::NewerFormat(9))));
    assert!(sealed.put(&third).is_err() && fs::read(&current).unwrap() == newer);
    sealed.set_aside().unwrap();
    assert!(!sealed.any() && sealed.newest().unwrap().is_none());

    // What waits there is handed over once it can be read, also from where earlier versions put it.
    let old = fs::read_dir(folder.join("aside")).unwrap().map(|file| file.unwrap().path());
    let old = old.filter(|file| file.to_string_lossy().ends_with("before.frworld")).next().unwrap();
    fs::copy(&old, folder.join("aside-1-0-world.frworld")).unwrap();
    let handed = std::cell::Cell::new(0);
    sealed.hand_over(|_| Ok(handed.set(handed.get() + 1))).unwrap();
    assert_eq!((handed.get(), old.exists(), folder.join("aside-1-0-world.frworld").exists()), (2, false, false));
    assert_eq!(fs::read_dir(folder.join("aside")).unwrap().count(), 2, "what cannot be read waits");
}

/// The realm's goals and task boards, and a reward that could not be delivered yet.
#[test]
fn a_sealed_world_keeps_its_goals_and_the_rewards_still_owed() {
    let scratch = Scratch::new();
    let (root, folder) = (scratch.join("phone"), scratch.join("backup"));
    fs::create_dir_all(&folder).unwrap();
    new_world(&root, key(1));
    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packs/plus-events-lively-days/server");
    let content = Content::load(&pack).unwrap().unwrap();
    let person = Person { guid: 1, account: 1, ..Person::default() };
    let store = |root: &Path| root.join("state/identity.accounts.json");
    let gifts = |root: &Path| gifts::load(&gifts::box_path(&store(root), 1)).unwrap().pending.len();

    // Five emotes on a day that asks for them, in a week when the whole realm counts them.
    let day = (20_000..20_100)
        .find(|day| {
            let lines = Ledger::load(&store(&root)).unwrap().read(&content, &person, *day).join("\n");
            lines.contains("Do 5 emotes") && lines.contains("any emote counts")
        })
        .unwrap();
    let mut ledger = Ledger::load(&store(&root)).unwrap();
    ledger.count(&content, &person, &Done::new(Deed::Emote, 1, 5), day);
    let board = ledger.read(&content, &person, day);
    assert!(board.iter().any(|line| line.ends_with("done!")) && board.iter().any(|line| line.contains(": 5 of ")), "{board:?}");
    // The gift box cannot be written, so the reward stays owed.
    let blocked = gifts::box_path(&store(&root), 1);
    fs::create_dir_all(&blocked).unwrap();
    ledger.settle(1_000).unwrap();
    fs::remove_dir(&blocked).unwrap();
    assert_eq!(gifts(&root), 0);

    let (world, sealed) = (open(&root, "Phone", 1), Sealed::new(&folder));
    sealed.put(&look(&world)).unwrap();
    let there = scratch.join("other");
    open(&there, "Other", 2).import(&sealed.newest().unwrap().unwrap(), savesync::Replace::IfNewer).unwrap();
    for (settled, waiting) in [(1_000, 1), (2_000_000, 1)] {
        let mut ledger = Ledger::load(&store(&there)).unwrap();
        assert_eq!(ledger.read(&content, &person, day), board);
        ledger.settle(settled).unwrap();
        assert_eq!(gifts(&there), waiting, "paid once");
    }
}

#[test]
fn nothing_that_is_not_on_the_list_is_sealed() {
    let scratch = Scratch::new();
    let (root, folder) = (scratch.join("phone"), scratch.join("backup"));
    fs::create_dir_all(&folder).unwrap();
    new_world(&root, key(1));
    let (world, sealed) = (open(&root, "Phone", 1), Sealed::new(&folder));
    let state = root.join("state");
    fs::create_dir_all(state.join("mail")).unwrap();
    for name in ["guilds.json", "character.social.json", "character.chat.json", "characters/1.chat.json", "mail/1.json"] {
        fs::write(state.join(name), "{}").unwrap();
    }
    sealed.put(&look(&world)).unwrap();
    // This device's own key is in the accounts here, and not in what was sealed.
    let accounts_file = state.join("identity.accounts.json");
    let own = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap()["store"]["public_keys"]["1"].as_array().map_or(0, Vec::len);
    assert_eq!(own(&fs::read(&accounts_file).unwrap()), 1);
    let other = open(&scratch.join("other"), "Other", 2);
    other.import(&sealed.newest().unwrap().unwrap(), savesync::Replace::IfNewer).unwrap();
    assert_eq!(accounts(&scratch.join("other")).public_keys(1).unwrap(), [key(2)]);

    let kept = fs::read(folder.join("world.frworld")).unwrap();
    for name in ["servers.json", "characters/login.json", "characters/1.token.json", "gifts/1/2.json"] {
        fs::create_dir_all(state.join(name).parent().unwrap()).unwrap();
        fs::write(state.join(name), "{}").unwrap();
        assert!(matches!(sealed.put(&look(&world)), Err(Error::UnknownFile(file)) if file == name));
        fs::remove_file(state.join(name)).unwrap();
    }
    let whole = fs::read(&accounts_file).unwrap();
    for path in ["/token", "/store/token", "/store/accounts/1/token", "/store/characters/1/token"] {
        let mut document: Value = serde_json::from_slice(&whole).unwrap();
        let (parent, _) = path.rsplit_once('/').unwrap();
        document.pointer_mut(parent).unwrap()["token"] = "x".into();
        fs::write(&accounts_file, document.to_string()).unwrap();
        assert!(matches!(sealed.put(&look(&world)), Err(Error::UnknownFile(_))), "{path}");
    }
    assert_eq!(fs::read(folder.join("world.frworld")).unwrap(), kept);
}
