//! The host's rules through the production path, on the L043 rig: a real `Server` in account-store
//! mode, sessions bound by login tickets and `realm` chat, on this repository's own content (as
//! `freerealms-server` runs it), so no lab file is needed.
use super::*;
use osfr_tools::server_rules::ServerRules;

fn rig(tag: &str, rules: ServerRules) -> Rig {
    use AccountRole::{Admin, Player};
    let people = [("Alpha", Admin), ("Bravo", Player), ("Charlie", Player)];
    let mut rig = Rig::with(tag, &people, true, |options| {
        options.reference = PathBuf::new();
        options.content = Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content"));
        options.rules = rules;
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
    let mut rig = rig("rules-on", ON);
    let others = [facts(&rig, "Alpha"), facts(&rig, "Charlie")];
    let coins = game(&rig, "Bravo").inventory.coins;
    assert!(rig.realm("Bravo", "coins 500").contains(&"Gave 500 coins.".to_owned()));
    assert_eq!(game(&rig, "Bravo").inventory.coins, coins + 500);
    // Any item this content knows.
    let known = rig.session(rig.guid("Bravo")).gateway.gameplay().unwrap().panel_item_rows(|_| None);
    let item: i32 = known[0].iter().find_map(|cell| cell.parse().ok()).unwrap();
    let said = rig.realm("Bravo", &format!("give {item}"));
    assert!(said.contains(&format!("Gave 1 x item {item}.")), "{said:?}");
    assert!(game(&rig, "Bravo").inventory.items.iter().any(|owned| owned.definition_id == item));
    let said = rig.realm("Bravo", "level 7");
    assert!(said.iter().any(|line| line.ends_with("is now level 7.")), "{said:?}");
    let [x, y, z] = place(&rig, "Bravo");
    rig.realm("Bravo", &format!("goto {} {y} {z}", x + 20.0));
    assert_eq!(place(&rig, "Bravo"), [x + 20.0, y, z]);
    assert!(rig.realm("Bravo", "goto 1e30 0 0").iter().any(|line| line.contains("outside the world")));

    // Nothing that names someone else, and no staff power, came along.
    let mine = facts(&rig, "Bravo");
    for refused in [
        "coins Charlie Test 500", "coins Alpha Test 500", "give Charlie Test 5", "take Charlie Test 5 all", "goto Charlie Test",
        "goto Alpha Test", "bring Charlie Test", "send Charlie Test 1 2 3", "move Charlie Test 1 2 3", "freeze Charlie Test",
        "spectate Charlie Test", "kick Charlie Test", "ban Charlie Test", "mute Charlie Test", "role Bravo Test admin",
        "sc 500", "god", "win", "season on winter", "broadcast hello", "reload all", "goto mark base", "mark base",
    ] {
        let said = rig.realm("Bravo", refused);
        assert!(!said.is_empty(), "{refused} got no answer");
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
}
