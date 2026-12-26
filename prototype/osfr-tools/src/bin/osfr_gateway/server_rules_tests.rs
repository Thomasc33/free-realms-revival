//! The host's rules through the production path, on the L043 rig: a real `Server` in account-store
//! mode, sessions bound by login tickets and `realm` chat, on this repository's own content (as
//! `freerealms-server` runs it), so no lab file is needed.
use super::*;
use osfr_tools::server_rules::ServerRules;
use sha2::{Digest, Sha256};

/// The item and the active job of [`with_an_item_and_a_job`].
const ITEM: i32 = 100;
const JOB: i32 = 1;

/// This repository's content has neither items nor jobs (both come from a player's own client), so
/// `give` and `level` need synthetic ones: the smallest files the loaders take.
fn with_an_item_and_a_job(options: &mut Options) {
    let Some(content) = &options.content else { return };
    let out = options.state.with_file_name("content-with-an-item");
    osfr_tools::mods::build(content, &[], &out).unwrap();
    let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let span = |kind: &str, offset: u32, job: i32| {
        serde_json::json!({"kind": kind, "offset": offset, "length": 4, "sha256": hash(&[0; 4]), "profile_id": job})
    };
    let inventory = serde_json::json!({
        "schema_version": 1, "player_guid": 1, "definitions": [],
        "profiles": [{"id": JOB, "allowed_classes": [1], "slots": [3, 4, 5]}],
        "default_state": {"coins": 0, "items": [], "equipment": []},
        "spans": [span("coins", 13, 0), span("items", 17, 0), span("equipment", 21, JOB)],
    });
    fs::write(out.join("inventory.json"), inventory.to_string()).unwrap();
    // 201, 189 and 199 are the clothes the rig's characters are made with, each for its own slot.
    let items = [(ITEM, 0), (201, 5), (189, 4), (199, 3)];
    test_support::item_catalogue(&out, &items.map(|(id, _)| (id as u32, 64)));
    let mut catalogue = json(&out.join("item-catalogue.json"));
    for (row, (_, slot)) in catalogue["definitions"].as_array_mut().unwrap().iter_mut().zip(items) {
        row["slot"] = slot.into();
    }
    fs::write(out.join("item-catalogue.json"), catalogue.to_string()).unwrap();
    // The jobs of the self data, blank but with the rank where those records hold it: 20 bytes
    // before the end, in records that are 4 longer than there because `map_key` is left out.
    let jobs = json(&out.join("startup/self_data.json"))["jobs"]["profiles"].take();
    let job = |row: &serde_json::Value| {
        let length = row["opaque_before_equipment_without_key"].as_str().unwrap().len() / 2 + 4;
        let record = vec![0; length];
        serde_json::json!({
            "id": row["map_key"], "offset": 0, "length": length, "sha256": hash(&record), "serialized_hex": hex(&record),
            "rank_offset": length - 20, "equipment_offset": length, "equipment_length": 0,
        })
    };
    let jobs = serde_json::json!({
        "schema_version": 1, "active_offset": 0, "active_sha256": hash(&JOB.to_le_bytes()), "starter_items": {},
        "default_state": {"version": 1, "active": JOB, "unlocked": [JOB], "experience": {}},
        "profiles": jobs.as_array().unwrap().iter().map(job).collect::<Vec<_>>(),
    });
    fs::write(out.join("profiles.json"), jobs.to_string()).unwrap();
    options.content = Some(out);
}

fn rig(tag: &str, rules: ServerRules) -> Rig {
    rig_with(tag, rules, |_| ())
}

fn rig_with(tag: &str, rules: ServerRules, change: impl FnOnce(&mut Options)) -> Rig {
    use AccountRole::{Admin, Player};
    let people = [("Alpha", Admin), ("Bravo", Player), ("Charlie", Player)];
    let mut rig = Rig::with(tag, &people, true, |options| {
        options.reference = PathBuf::new();
        options.content = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content"));
        options.rules = rules;
        change(options);
    });
    for (first, _) in people {
        rig.login(first, true);
    }
    rig
}

fn game(rig: &Rig, first: &str) -> osfr_tools::gameplay::GameplayState {
    rig.session(rig.guid(first)).gateway.snapshot().gameplay.unwrap()
}

fn place(rig: &Rig, first: &str) -> [f32; 3] {
    rig.session(rig.guid(first)).gateway.state().position
}

/// What a cheat can change, for "nothing happened to them".
fn facts(rig: &Rig, first: &str) -> String {
    let game = game(rig, first);
    format!("{:?} {:?} {:?} {:?} {}", game.inventory, game.profiles, game.sc_wallet, place(rig, first), game.cheats_used)
}

const ON: ServerRules =
    ServerRules { cheats: true, starting_coins: None, starting_station_cash: None, coin_rate: 100, xp_rate: 100 };

#[test]
fn server_rules_cheats_are_for_admins_only_when_off() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig("rules-off", ServerRules::default());
    let before = facts(&rig, "Bravo");
    for cheat in ["coins 500", "level 5", "give 5", "goto 1 2 3", "goto Alpha Test", "coins Bravo Test 500"] {
        let said = rig.realm("Bravo", cheat);
        assert!(said.iter().any(|line| line.starts_with("Cannot do that")), "{cheat}: {said:?}");
    }
    assert_eq!(facts(&rig, "Bravo"), before);
    // The log batches refusals, at most one row a second.
    assert!(!rig.audit_rows("dev_command_denial").is_empty(), "refusals are still logged");
    let said = rig.realm("Alpha", "coins 500");
    assert!(said.contains(&"Gave 500 coins.".to_owned()), "{said:?}");
    assert!(game(&rig, "Alpha").cheats_used && !game(&rig, "Bravo").cheats_used);
}

#[test]
fn server_rules_a_players_cheats_stay_on_their_own_character() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig_with("rules-on", ON, with_an_item_and_a_job);
    let others = [facts(&rig, "Alpha"), facts(&rig, "Charlie")];
    let coins = game(&rig, "Bravo").inventory.coins;
    assert!(rig.realm("Bravo", "coins 500").contains(&"Gave 500 coins.".to_owned()));
    assert_eq!(game(&rig, "Bravo").inventory.coins, coins + 500);
    let said = rig.realm("Bravo", &format!("give {ITEM}"));
    assert!(said.contains(&format!("Gave 1 x item {ITEM}.")), "{said:?}");
    assert!(game(&rig, "Bravo").inventory.items.iter().any(|owned| owned.definition_id == ITEM));
    let said = rig.realm("Bravo", "level 7");
    assert!(said.iter().any(|line| line.ends_with("is now level 7.")), "{said:?}");
    let [x, y, z] = place(&rig, "Bravo");
    rig.realm("Bravo", &format!("goto {} {y} {z}", x + 20.0));
    assert_eq!(place(&rig, "Bravo"), [x + 20.0, y, z]);
    assert!(rig.realm("Bravo", "goto 1e30 0 0").iter().any(|line| line.contains("outside the world")));

    // Nothing that names someone else, and no staff power, came along.
    let mine = facts(&rig, "Bravo");
    for refused in [
        "coins Charlie Test 500", "coins Alpha Test 500", "give Charlie Test 100", "take Bravo Test 100 all", "take Charlie Test 100 all", "goto Charlie Test",
        "goto Alpha Test", "bring Charlie Test", "send Charlie Test 1 2 3", "move Charlie Test 1 2 3", "freeze Charlie Test",
        "spectate Charlie Test", "kick Charlie Test", "ban Charlie Test", "mute Charlie Test", "role Bravo Test admin",
        "sc 500", "god", "win", "season on winter", "broadcast hello", "reload all", "goto mark base", "mark base",
    ] {
        // Past ten commands at once the gateway drops them unread, which would prove nothing.
        rig.server.world.security.lock().unwrap().budgets = Default::default();
        let said = rig.realm("Bravo", refused);
        let no = ["Cannot do that", "This server allows these", "Unknown zone"];
        assert!(said.iter().any(|line| no.iter().any(|no| line.contains(no))), "{refused}: {said:?}");
        assert_eq!(facts(&rig, "Bravo"), mine, "{refused}: {said:?}");
        assert!(rig.keys.contains_key(&rig.guid("Charlie")));
    }
    assert_eq!([facts(&rig, "Alpha"), facts(&rig, "Charlie")], others);

    // The mark is in the save, comes back, and only the one who cheated has it.
    rig.logout("Bravo");
    rig.logout("Charlie");
    let saved = |rig: &Rig, first: &str| json(&rig.save_path(first))["gameplay"]["cheats_used"].clone();
    assert_eq!(saved(&rig, "Bravo"), true);
    assert!(saved(&rig, "Charlie").is_null());
    rig.server.options.rules.cheats = false;
    rig.login("Bravo", true);
    assert!(game(&rig, "Bravo").cheats_used);
    assert!(rig.realm("Bravo", "coins 5").iter().any(|line| line.starts_with("Cannot do that")));
}

#[test]
fn server_rules_a_held_player_cannot_teleport_away_and_full_coins_are_refused() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig("rules-held", ON);
    let said = rig.realm("Alpha", "freeze Bravo Test");
    assert!(!said.iter().any(|line| line.starts_with("Cannot")), "{said:?}");
    rig.drain(rig.guid("Bravo"));
    let [x, y, z] = place(&rig, "Bravo");
    let said = rig.realm("Bravo", &format!("goto {} {y} {z}", x + 20.0));
    assert!(said.iter().any(|line| line.contains("a GM holds you here")), "{said:?}");
    assert_eq!(place(&rig, "Bravo"), [x, y, z]);

    rig.logout("Charlie");
    let path = rig.save_path("Charlie");
    let mut save = json(&path);
    save["gameplay"]["inventory"]["coins"] = (i32::MAX - 10).into();
    fs::write(&path, save.to_string()).unwrap();
    rig.login("Charlie", true);
    let said = rig.realm("Charlie", "coins 1000000");
    assert!(said.iter().any(|line| line.starts_with("Could not give coins")), "{said:?}");
    assert_eq!(i64::from(game(&rig, "Charlie").inventory.coins), i64::from(i32::MAX - 10));
    assert!(!game(&rig, "Charlie").cheats_used, "a cheat that did nothing leaves no mark");

    for (command, marked) in [("sc 5000", false), ("sc 5001", true)] {
        let said = rig.realm("Alpha", command);
        assert!(said.contains(&format!("Gave {} Station Cash.", &command[3..])), "{said:?}");
        assert_eq!(game(&rig, "Alpha").cheats_used, marked, "{command}: only the shop's button leaves no mark");
    }
    let before = facts(&rig, "Bravo");
    assert_eq!(rig.realm("Bravo", "sc 5000"), ["On this server the host decides about Station Cash."]);
    assert_ne!(rig.realm("Bravo", "sc 5001"), ["On this server the host decides about Station Cash."]);
    assert_eq!(facts(&rig, "Bravo"), before);
}

#[test]
fn server_rules_the_start_is_given_once() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let start = ServerRules { starting_coins: Some(500), starting_station_cash: Some(300), ..Default::default() };
    let mut rig = rig("rules-start", start);
    let has = |rig: &Rig, first: &str| {
        let game = game(rig, first);
        (i64::from(game.inventory.coins), game.sc_wallet.map(|wallet| i64::from(wallet.balance)))
    };
    assert_eq!(has(&rig, "Bravo"), (500, Some(300)));
    // It was on disk before the first command.
    assert_eq!(json(&rig.save_path("Bravo"))["gameplay"]["inventory"]["coins"], 500);
    // Nobody plays the template that new characters are drawn from.
    let template = rig.server.options.state.clone();
    assert!(!template.exists() || json(&template)["gameplay"].is_null());

    // Relogs, a spent purse and new rules never pay a second time.
    rig.logout("Bravo");
    let path = rig.save_path("Bravo");
    let mut save = json(&path);
    save["gameplay"]["inventory"]["coins"] = 0.into();
    save["gameplay"]["sc_wallet"]["balance"] = 0.into();
    fs::write(&path, save.to_string()).unwrap();
    rig.server.options.rules.starting_coins = Some(900);
    for _ in 0..2 {
        rig.login("Bravo", true);
        assert_eq!(has(&rig, "Bravo"), (0, Some(0)));
        rig.logout("Bravo");
    }
    assert!(!game(&rig, "Charlie").cheats_used, "a start is not a cheat");

    // Before the change: made but never entered is new; only pets or houses is not.
    rig.logout("Charlie");
    let path = rig.save_path("Charlie");
    let character = json(&path)["character"].take();
    let pets = serde_json::to_value(osfr_tools::pets::PetRoster::default()).unwrap();
    for (key, value, coins) in [("housing", serde_json::json!({}), 0), ("pets", pets, 0), ("none", serde_json::Value::Null, 900)] {
        let mut save = serde_json::json!({"schema_version": 6, "character": character});
        if !value.is_null() {
            save[key] = value;
        }
        fs::write(&path, save.to_string()).unwrap();
        rig.login("Charlie", true);
        assert_eq!(has(&rig, "Charlie").0, coins, "{key}");
        rig.logout("Charlie");
    }
}

#[test]
fn server_rules_listed_words_reach_nobody_but_the_message_does() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig("rules-words", ServerRules::default());
    // The word itself is only in the list.
    let list = include_str!("../../../data/name_filter.txt").lines();
    let word = list.filter_map(|line| line.strip_prefix('*')).next().unwrap();
    let stars = "*".repeat(word.len());
    let mut at = 1_000;
    // Different texts, or the spam gate holds the later ones back.
    for (channel, before, after) in [
        (ChatChannel::Say, "Hello, ", " snowman!"),
        (ChatChannel::Yell, "Who comes along to Sanctuary? ", " it is late"),
        (ChatChannel::Tell, "12 + 30 = 42 ", "\u{1f642} é"),
    ] {
        let bytes = social_chat::encode_packet_chat(&social_chat::PacketChat {
            channel,
            sender_guid: 0,
            target_guid: 0,
            sender_name: NameData::default(),
            target_name: if channel == ChatChannel::Tell { NameData::new("Charlie", "Test") } else { NameData::default() },
            message: format!("{before}{word}{after}"),
            position: [0.0; 4],
            guild_guid: 0,
            language: 0,
            area_id: None,
        });
        let (from, to) = (rig.guid("Bravo"), rig.guid("Charlie"));
        // The spam gate reads the real clock.
        std::thread::sleep(std::time::Duration::from_millis(social_chat::CHAT_SPEED_ANY_MS + 50));
        at += 5_000;
        rig.drain(to);
        rig.dispatch(from, &wrap_application(&bytes.unwrap()), at).unwrap();
        let heard: Vec<_> = (rig.drain(to).iter())
            .filter_map(|message| social_chat::decode_packet_chat(message.get(7..)?).ok())
            .map(|line| (line.sender_guid, line.message))
            .collect();
        assert_eq!(heard, [(from, format!("{before}{stars}{after}"))]);
    }
    // Only the text changed: Bravo is still there and may write on.
    assert!(rig.keys.contains_key(&rig.guid("Bravo")));
}

#[test]
fn server_rules_a_held_repeat_is_told_to_its_sender_alone() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig("rules-repeat", ServerRules::default());
    let bytes = social_chat::encode_packet_chat(&social_chat::PacketChat {
        channel: ChatChannel::Yell,
        sender_guid: 0,
        target_guid: 0,
        sender_name: NameData::default(),
        target_name: NameData::default(),
        message: "Who wants to dance?".into(),
        position: [0.0; 4],
        guild_guid: 0,
        language: 0,
        area_id: None,
    });
    let line = wrap_application(&bytes.unwrap());
    let notice = wrap_application(&osfr_tools::chat::system(quick_chat_routing::REPEAT_NOTICE));
    let (from, to) = (rig.guid("Bravo"), rig.guid("Charlie"));
    // Said four times by the tenth second of a session that began 10 s ago: the next ones are held
    // back for 30 s, however slow this computer is.
    let session = rig.server.sessions.values_mut().find(|session| session.character_guid == from).unwrap();
    session.session_start = Instant::now() - Duration::from_secs(10);
    for at in [0, 1_000, 2_000, 4_000] {
        assert!(session.spam_gate.allow(at, "Who wants to dance?"));
    }
    let mut told = Vec::new();
    for at in [1_000, 2_000] {
        rig.drain(from);
        rig.drain(to);
        rig.dispatch(from, &line, at).unwrap();
        let count = |rig: &mut Rig, guid| rig.drain(guid).iter().filter(|message| **message == notice).count();
        told.push((count(&mut rig, from), count(&mut rig, to)));
    }
    assert_eq!(told, [(1, 0), (0, 0)]);
}

#[test]
fn server_rules_a_report_reaches_the_host_with_what_was_really_said() {
    use osfr_tools::player_reports::{self as reports, Kind, Outcome};
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig("rules-reports", ServerRules::default());
    let (from, to, other) = (rig.guid("Bravo"), rig.guid("Charlie"), rig.guid("Alpha"));
    let ask = [68, 0, 100, 0];
    let about = |guid: u64, words: &str| {
        let words = [&(words.len() as u32).to_le_bytes()[..], words.as_bytes()].concat();
        [&[68, 0, 102, 0, 7, 0, 0, 0][..], &guid.to_le_bytes(), &[2], &words].concat()
    };
    let mut at = 1_000;
    let mut send = |rig: &mut Rig, who: u64, inner: &[u8]| {
        at += 5_000;
        rig.drain(who);
        rig.dispatch(who, &wrap_application(inner), at).unwrap();
        let replies = rig.drain(who).into_iter().filter_map(|message| Some(message.get(7..)?.to_vec()));
        replies.filter(|inner| inner.starts_with(&[68, 0]) || inner.starts_with(&[15, 0, 3, 0])).collect::<Vec<_>>()
    };
    // A server without them stays silent, as every older one does.
    assert!(send(&mut rig, to, &ask).is_empty());
    let file = rig.server.options.state.with_file_name("reports").join("player-reports.jsonl");
    rig.server.world.reports = report_routing::open(&file);
    assert_eq!(send(&mut rig, to, &ask), [reports::yes()]);

    let list = include_str!("../../../data/name_filter.txt").lines();
    let word = list.filter_map(|line| line.strip_prefix('*')).next().unwrap();
    for (channel, target, text) in [
        (ChatChannel::Tell, "Charlie", format!("you {word}, go away")),
        (ChatChannel::Tell, "Alpha", "a secret for somebody else".to_owned()),
        (ChatChannel::Say, "", "Who wants to dance at the castle?".to_owned()),
    ] {
        let chat = social_chat::PacketChat {
            channel,
            sender_guid: 0,
            target_guid: 0,
            sender_name: NameData::default(),
            target_name: if target.is_empty() { NameData::default() } else { NameData::new(target, "Test") },
            message: text,
            position: [0.0; 4],
            guild_guid: 0,
            language: 0,
            area_id: None,
        };
        // The spam gate reads the real clock.
        std::thread::sleep(std::time::Duration::from_millis(social_chat::CHAT_SPEED_ANY_MS + 50));
        send(&mut rig, from, &social_chat::encode_packet_chat(&chat).unwrap());
    }
    assert_eq!(send(&mut rig, to, &about(from, "They are mean")), [reports::answer(7, from, Outcome::Taken)]);
    assert_eq!(send(&mut rig, to, &about(to, "")), [reports::answer(7, to, Outcome::Yourself)]);
    assert_eq!(send(&mut rig, to, &about(77, "")), [reports::answer(7, 77, Outcome::Unknown)]);
    let read = || reports::read(&file).unwrap().reports;
    let [report] = &read()[..] else { panic!("one report") };
    assert_eq!((report.from.character, report.about.character, report.kind), (to, from, Kind::Bullying));
    let account = |rig: &Rig, guid: u64| rig.server.sessions.values().find(|session| session.character_guid == guid).unwrap().account_guid;
    let theirs = account(&rig, from);
    assert_eq!((report.account, report.about_account), (account(&rig, to), theirs));
    assert_ne!(report.account, theirs);
    assert_eq!((report.about.name.as_str(), report.words.as_str()), ("Bravo Test", "They are mean"));
    let lines: Vec<_> = report.lines.iter().map(|line| (line.channel.as_str(), line.text.clone())).collect();
    assert_eq!(lines, [("tell", format!("you {word}, go away")), ("say", "Who wants to dance at the castle?".into())]);

    // The original client: a name, and lines of its own that the server does not believe. Bravo has left.
    rig.logout("Bravo");
    let string = |text: &str| [&(text.len() as u32).to_le_bytes()[..], text.as_bytes()].concat();
    let old = [&[68, 0, 1, 0][..], &string("bravo test"), &[1, 0, 0, 0], &[0; 4], &string("made up"), &[0; 8]].concat();
    let said = send(&mut rig, other, &old);
    assert!(said.len() == 1 && String::from_utf8_lossy(&said[0]).contains("is kept for the host"), "{said:?}");
    let newest = read().remove(0);
    assert_eq!((newest.from.character, newest.about.character, newest.kind), (other, from, Kind::NotSaid));
    assert_eq!(newest.about_account, theirs, "also after they left");
    let lines: Vec<_> = newest.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(lines, ["a secret for somebody else", "Who wants to dance at the castle?"]);

    // Five in an hour, then no more.
    let more: Vec<_> = (0..5).flat_map(|_| send(&mut rig, to, &about(from, ""))).map(|answer| answer[16]).collect();
    assert_eq!(more, [0, 0, 0, 0, Outcome::TooMany as u8]);
}

#[test]
fn server_rules_level_fifteen_may_start_a_guild_at_once() {
    if !test_support::bin_test_target("server_rules") {
        return;
    }
    let mut rig = rig_with("rules-guild", ON, with_an_item_and_a_job);
    let guid = rig.guid("Bravo");
    let mut at = 1_000;
    let mut level = |rig: &mut Rig, level: i32| {
        at += 5_000;
        rig.server.world.security.lock().unwrap().budgets = Default::default();
        rig.drain(guid);
        let chat = social_chat::PacketChat {
            channel: ChatChannel::Say,
            sender_guid: 0,
            target_guid: 0,
            sender_name: NameData::default(),
            target_name: NameData::default(),
            message: format!("realm level {level}"),
            position: [0.0; 4],
            guild_guid: 0,
            language: 0,
            area_id: None,
        };
        rig.dispatch(guid, &wrap_application(&social_chat::encode_packet_chat(&chat).unwrap()), at).unwrap();
        let told = rig.drain(guid).into_iter().filter_map(|message| Some(message.get(7..)?.to_vec()));
        told.filter(|inner| inner.starts_with(&[129, 0, 32, 0])).map(|inner| inner[4]).collect::<Vec<_>>()
    };
    assert_eq!(level(&mut rig, 14), [0u8; 0]);
    assert_eq!(level(&mut rig, 15), [1]);
    assert_eq!(level(&mut rig, 16), [0u8; 0]);
}
