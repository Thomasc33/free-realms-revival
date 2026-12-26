//! Making, naming, choosing and deleting characters on the real solo server, with everything the
//! creator offers. `FREEREALMS_GAME` names a folder with `client` and `server`; it is only read.
//! Without it the test skips.
use freerealms_net::*;
use std::path::{Path, PathBuf};

#[test]
fn a_player_makes_names_and_deletes_characters() {
    let Some(game) = std::env::var_os("FREEREALMS_GAME").map(PathBuf::from) else {
        eprintln!("skipped: FREEREALMS_GAME is not set");
        return;
    };
    let root = std::env::temp_dir().join(format!("freerealms-creator-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let config = SoloConfig {
        content: game.join("server/content"),
        terrain: None,
        client: game.join("client"),
        state: root.join("state"),
        device: root.join("device"),
    };
    let solo = Solo::start(&config).unwrap();
    let realm = solo.realm();
    let offer = Offer::load(&config.client).unwrap();
    let mut seed = 11usize;
    let mut random = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        seed >> 33
    };

    for (first, last, verdict) in [
        ("Luna", "Moonbee", Verdict::Good),
        ("L", "Moonbee", Verdict::FirstTooShort),
        ("Luna", "", Verdict::LastTooShort),
        ("Lunalunalunalun", "Moonbee", Verdict::FirstTooLong),
        ("Luna", "Moonbeemoonbeemoo", Verdict::LastTooLong),
        ("Luna7", "Moonbee", Verdict::Letters),
        ("Luna", "Moon--bee", Verdict::Letters),
    ] {
        assert_eq!(check_name(realm, first, last).unwrap(), verdict, "{first} {last}");
    }

    let mut made = Vec::new();
    for n in 0..MAX_CHARACTERS as usize {
        let mut draft = offer.start(n % offer.kinds.len());
        offer.shuffle(&mut draft, &mut random);
        let last = format!("Moonbee{}", ["a", "b", "c", "d", "e", "f"][n]);
        let guid = create(realm, &offer.creation(&draft, "Luna", &last).unwrap()).unwrap().unwrap();
        assert_eq!(check_name(realm, "luna", &last.to_uppercase()).unwrap(), Verdict::Taken);
        made.push((guid, format!("Luna {last}"), offer.figure(&draft).unwrap()));
    }
    let one_more = offer.creation(&offer.start(0), "Nova", "Moonbee").unwrap();
    assert_eq!(create(realm, &one_more).unwrap(), Err(Verdict::Full));

    // The list shows them as they were made.
    let rows = characters(realm).unwrap();
    assert_eq!(rows.len(), made.len());
    for (row, (guid, name, figure)) in rows.iter().zip(&made) {
        assert_eq!((row.guid, &row.name), (*guid, name));
        assert_eq!(row.look, Actor { guid: *guid, name: name.clone(), ..figure.clone() });
    }

    // The one that is chosen plays, also after another was deleted. No guid is used twice.
    let client = Client::connect(realm, Character::Guid(made[3].0)).unwrap();
    assert_eq!(client.guid(), made[3].0);
    drop(client);
    assert!(delete(realm, made[1].0).unwrap());
    assert!(!delete(realm, made[1].0).unwrap());
    assert!(Client::connect(realm, Character::Guid(made[1].0)).is_err());
    let new = create(realm, &one_more).unwrap().unwrap();
    assert!(made.iter().all(|(guid, ..)| *guid != new));
    assert_eq!(characters(realm).unwrap().len(), made.len());
    drop(Client::connect(realm, Character::Guid(made[0].0)).unwrap());
    solo.stop().unwrap();

    // A save from before the accounts: its one character is there, and no creator would open.
    let names = |config: &SoloConfig| {
        let solo = Solo::start(config).unwrap();
        let names: Vec<_> = characters(solo.realm()).unwrap().into_iter().map(|row| row.name).collect();
        assert_eq!(solo.has_characters().unwrap(), !names.is_empty());
        solo.stop().unwrap();
        names
    };
    let accounts = config.state.join("identity.accounts.json");
    let (saves, before) = (config.state.join("characters"), config.state.join("character.json"));
    let read = |file: &Path| serde_json::from_slice::<serde_json::Value>(&std::fs::read(file).unwrap()).unwrap();
    let mut save = read(&saves.join("1.json"));
    save["gameplay"]["inventory"]["coins"] = 4321.into();
    std::fs::remove_file(&accounts).unwrap();
    // Killed while it made the accounts, the app left its lock.
    let locks = ["identity.accounts.json", "shop-stock.json", "marketplace-sales.json", "redeem-codes.json"]
        .map(|name| config.state.join(format!("{name}.lock")));
    locks.iter().for_each(|lock| std::fs::write(lock, "pid=1\n").unwrap());
    let old = names(&config);
    assert!(locks.iter().all(|lock| !lock.exists()));
    assert_eq!(old, [made[0].1.clone()]);
    assert_eq!(names(&config), old, "and stays there");

    // The same with what the character had, which was one file for the whole world then.
    let away = |version: u32| {
        let _ = std::fs::remove_dir_all(&saves);
        let _ = std::fs::remove_file(&accounts);
        let old = serde_json::json!({ "schema_version": version, "character": save["character"], "gameplay": save["gameplay"] });
        std::fs::write(&before, old.to_string()).unwrap();
    };
    away(7);
    for start in 0..2 {
        let solo = Solo::start(&config).unwrap();
        drop(Client::connect(solo.realm(), Character::First).unwrap());
        solo.stop().unwrap();
        let now = read(&saves.join("1.json"));
        for kept in ["inventory", "quests", "profiles", "learned_recipes"] {
            assert_eq!(now["gameplay"][kept], save["gameplay"][kept], "{kept} after start {start}");
        }
    }
    // Nobody could prove that for this one, so it is refused and left alone.
    away(4);
    let kept = std::fs::read(&before).unwrap();
    let refused = String::from(Solo::start(&config).err().expect("version 4 is refused"));
    assert!(refused.starts_with(OLD_SAVE) && refused.contains("version 4"), "{refused}");
    assert!(!accounts.exists() && std::fs::read(&before).unwrap() == kept);

    // A new world, and the disk is full after the account store has the first character and before the rest is written.
    std::fs::remove_dir_all(&config.state).unwrap();
    let solo = Solo::start(&config).unwrap();
    let realm = solo.realm();
    let blocks: Vec<_> = (0..200).map(|n| config.state.join(format!("identity.json.{}.{n}.tmp", std::process::id()))).collect();
    blocks.iter().for_each(|file| std::fs::write(file, "").unwrap());
    let half = create(realm, &offer.creation(&offer.start(0), "Half", "Moonbee").unwrap()).unwrap().unwrap();
    blocks.iter().for_each(|file| drop(std::fs::remove_file(file)));
    assert_eq!(characters(realm).unwrap().iter().map(|row| row.guid).collect::<Vec<_>>(), [half]);
    assert_eq!(Client::connect(realm, Character::Guid(half)).unwrap().guid(), half);
    solo.stop().unwrap();
    std::fs::remove_dir_all(&root).unwrap();
}
