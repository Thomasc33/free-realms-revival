//! W150 patch proof: the `gameplay.rs` wiring of `activity_portal`. Drop this file in as
//! `tests/activity_portal_route.rs` AFTER `apply_gameplay_patch.py` is applied; before the patch
//! the Refresh/Play/world-entry assertions fail (family 167 is ignored).
//!
//! It drives the real `Gameplay` as an ordinary player (no dev tools, role Player) with raw inner
//! packets. Needs the private opening content like `tests/warpstone_gameplay.rs`
//! (`OSFR_ACTIVITY_CONTENT` overrides the default directory).
use osfr_tools::{
    account_store::AccountRole,
    card_game,
    character_store::CharacterState,
    chat,
    gameplay::{Gameplay, Outcome},
};
use std::{fs, path::PathBuf};

#[path = "common/content_copy.rs"]
#[allow(dead_code)] // this suite copies, links and overlays; not every helper is used
mod content_copy;
#[path = "common/field_battle_fixture.rs"]
mod field_battle_fixture;
use field_battle_fixture::{battles, decode_list};

const LAKESHORE: [f32; 3] = [-733.952, 9.09, 945.973];
const BATTLE: u32 = 96;
/// Brawler, the combat job the opening gives every player.
const COMBAT_JOB: i32 = 43;

/// The opening reference, with the release item table beside it as a release ships one: the
/// reference's own `inventory.json` lacks one of the Brawler's battle-96 prizes, and the card and
/// the prize preflight read the player's job's wheel (rc-0137).
fn content() -> PathBuf {
    if let Some(dir) = std::env::var_os("OSFR_ACTIVITY_CONTENT") {
        return PathBuf::from(dir);
    }
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    (DIR.get_or_init(|| content_copy::opening_with_release_items("activity-portal-route-content")))
        .clone()
}

fn character() -> CharacterState {
    CharacterState {
        guid: 1,
        zone_id: 0,
        position: LAKESHORE,
        rotation: [0.0, 0.0, 1.0],
    }
}

/// An ordinary player: no dev tools, default role.
fn game() -> Gameplay {
    Gameplay::load(&content(), None).unwrap()
}

fn play(activity: u32) -> Vec<u8> {
    let mut inner = vec![167, 0, 1, 2];
    inner.extend(activity.to_le_bytes());
    inner.extend(0u32.to_le_bytes());
    inner
}

const REFRESH: [u8; 4] = [167, 0, 1, 4];

/// The class window's ordinary request (26/13), as an ordinary player sends it.
fn switch_to_combat(game: &mut Gameplay) {
    let mut inner = vec![26, 0, 13, 0];
    inner.extend(COMBAT_JOB.to_le_bytes());
    let out = game.handle_in_world(&inner, &character(), 600).unwrap();
    assert!(out.changed, "class switch accepted");
}

fn lists(out: &Outcome) -> Vec<&Vec<u8>> {
    out.replies
        .iter()
        .filter(|reply| reply.starts_with(&[167, 0, 1, 1]))
        .collect()
}

/// Every row of every 167/1/1 (L095: the world list, then the minigame list).
fn all_rows(out: &Outcome) -> Vec<field_battle_fixture::PortalRow> {
    lists(out)
        .into_iter()
        .flat_map(|list| decode_list(list))
        .collect()
}

/// CanPlayerJoin of the field battle's own row in the world list.
fn battle_can_join(list: &[u8]) -> bool {
    let rows = decode_list(list);
    rows.iter().find(|row| row.id == BATTLE).unwrap().can_join
}

fn chat_text(out: &Outcome) -> String {
    out.replies
        .iter()
        .filter(|reply| reply.starts_with(&[15, 0, 3, 0]))
        .map(|reply| {
            let length = u32::from_le_bytes(reply[4..8].try_into().unwrap()) as usize;
            String::from_utf8_lossy(&reply[8..8 + length]).into_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn world_entry_and_refresh_publish_the_same_populated_list() {
    let mut game = game();
    let entry = game.initialize_world(&character(), 500).unwrap();
    let published = lists(&entry);
    assert_eq!(
        published.len(),
        2,
        "L095: the world list and the minigame list"
    );
    assert!(
        !battle_can_join(published[0]),
        "a non-combat job cannot join"
    );

    let refreshed = game.handle_in_world(&REFRESH, &character(), 1_000).unwrap();
    assert_eq!(lists(&refreshed), published, "refresh re-sends the list");
    assert!(!refreshed.changed && refreshed.zoning.is_none());

    // A refresh after a class change says Join.
    switch_to_combat(&mut game);
    let after = game.handle_in_world(&REFRESH, &character(), 1_500).unwrap();
    assert!(battle_can_join(lists(&after)[0]));
}

/// The real client keeps Games > Battles greyed after an ordinary job switch until a new list
/// comes, so the switch itself brings it: one list per change, none without a change.
#[test]
fn a_job_switch_refreshes_what_the_games_window_may_join() {
    const MINER: i32 = 14;
    const WARRIOR: i32 = 32;
    let open_battles = |out: &Outcome| {
        assert_eq!(lists(out).len(), 2, "the world and the minigame list, once");
        all_rows(out).iter().filter(|row| row.category == 10 && row.can_join).count()
    };
    let mut state = preview_game().state();
    let profiles = state.profiles.as_mut().unwrap();
    profiles.unlocked.extend([MINER, COMBAT_JOB, WARRIOR]);
    profiles.active = MINER;
    let curves = osfr_tools::profiles::load_curves(&field_battle_fixture::manifest_dir().join("data/release")).unwrap();
    profiles.experience.insert(COMBAT_JOB, curves[&COMBAT_JOB].xp_for(5));
    let mut game = preview_game_with(Some(state));
    let entry = game.initialize_world(&character(), 500).unwrap();
    assert_eq!(open_battles(&entry), 0, "a Miner cannot join");

    let mut now = 600;
    let mut switch = |job: i32| {
        now += 100;
        let packet = field_battle_fixture::switch_job(job);
        let out = game.handle_in_world(&packet, &character(), now).unwrap();
        now += 100;
        let quiet = game.handle_in_world(&[26, 0, 99, 0], &character(), now).unwrap();
        assert!(lists(&quiet).is_empty(), "job {job}: a packet that changes nothing");
        let tick = game.tick(&character(), now).unwrap();
        assert!(lists(&tick).is_empty(), "job {job}: the clock alone");
        open_battles(&out)
    };
    let brawler = switch(COMBAT_JOB);
    assert_eq!(switch(MINER), 0, "back to the Miner: every battle closed");
    assert_eq!(switch(COMBAT_JOB), brawler);
    let warrior = switch(WARRIOR);
    assert!(0 < warrior && warrior < brawler, "level 1 loses the battles for level 5");
}

/// T399/L095: Games > Battles opens the finder on `Activities.Category10` (client
/// `ActivityCategories.txt` row 10, "Battles"), and the client files each row under its
/// Category dword (`00cea720`). Every shipped battle is listed once: as the live Battles row with
/// its name when there is one, otherwise by its own id under the hidden category 99 the live
/// server gave its field battles. A combat job gets PLAY! for every battle without a level floor.
#[test]
fn world_entry_lists_every_battle_once() {
    const BATTLES_CATEGORY: u32 = 10;
    const HIDDEN: u32 = 99;
    let mut game = game();
    let entry = game.initialize_world(&character(), 500).unwrap();
    let rows = decode_list(lists(&entry)[0]);
    switch_to_combat(&mut game);
    let refreshed =
        decode_list(lists(&game.handle_in_world(&REFRESH, &character(), 1_000).unwrap())[0]);
    let file = battles();
    let shipped = file["battles"].as_array().unwrap();
    assert!(!shipped.is_empty());
    for battle in shipped {
        let id = battle["id"].as_u64().unwrap() as u32;
        let field = |name: &str| battle[name].as_i64().unwrap_or(0);
        let named = |row: &&field_battle_fixture::PortalRow| {
            row.category == BATTLES_CATEGORY && i64::from(row.name) == field("title_id")
        };
        let live: Vec<_> = rows.iter().filter(named).collect();
        let own: Vec<_> = rows.iter().filter(|row| row.id == id).collect();
        let row = match (live.as_slice(), own.as_slice()) {
            ([row], []) => row,
            ([], [row]) => {
                assert_eq!(row.category, HIDDEN, "battle {id} is hidden");
                assert_eq!(i64::from(row.name), field("title_id"), "battle {id} name");
                assert_eq!(
                    i64::from(row.icon),
                    field("icon_id").max(0),
                    "battle {id} icon"
                );
                row
            }
            _ => panic!("battle {id} is listed once"),
        };
        assert!(!row.can_join, "battle {id}: no PLAY! before a combat job");
        let after = refreshed.iter().find(|r| r.id == row.id).unwrap();
        if field("required_combat_level") == 0 {
            assert!(after.can_join, "battle {id}: PLAY! for a combat job");
        }
    }
}

#[test]
fn play_needs_a_combat_job_then_starts_the_battle_once() {
    let mut game = game();
    game.initialize_world(&character(), 500).unwrap();
    let wrong_job = game
        .handle_in_world(&play(BATTLE), &character(), 1_000)
        .unwrap();
    assert!(wrong_job.zoning.is_none());
    assert!(chat_text(&wrong_job).contains("combat job"));
    switch_to_combat(&mut game);

    let started = game
        .handle_in_world(&play(BATTLE), &character(), 2_000)
        .unwrap();
    assert!(started.zoning.is_some(), "Play zones into the arena");
    assert!(started.changed);

    let again = game
        .handle_in_world(&play(BATTLE), &character(), 3_000)
        .unwrap();
    assert!(again.zoning.is_none(), "a second Play cannot restart");
    assert!(chat_text(&again).contains("Finish what you are doing"));
}

fn preview_game() -> Gameplay {
    preview_game_with(None)
}

fn preview_game_with(state: Option<osfr_tools::gameplay::GameplayState>) -> Gameplay {
    static ROOT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("battle-preview-{}", std::process::id()));
        content_copy::copy_release(&dir);
        dir
    });
    Gameplay::load(ROOT.as_path(), state).unwrap()
}

fn battle_preview() -> (Gameplay, CharacterState, Vec<u8>) {
    let mut game = preview_game();
    let file = battles();
    let marker = &field_battle_fixture::battle(&file, BATTLE)["spawner"];
    let mut player = character();
    player.position = field_battle_fixture::position(&marker["position"]);
    game.initialize_world(&player, 500).unwrap();
    let switch = field_battle_fixture::switch_job(COMBAT_JOB);
    game.handle_in_world(&switch, &player, 600).unwrap();
    let click = field_battle_fixture::interact(marker["guid"].as_u64().unwrap());
    (game, player, click)
}

fn preview_go(game: &mut Gameplay, player: &CharacterState, click: &[u8], now: u64) -> Vec<u8> {
    let before = game.state();
    let opened = game.handle_in_world(click, player, now).unwrap();
    assert!(!opened.changed && opened.zoning.is_none());
    assert_eq!(game.state(), before, "a preview grants no progress");
    let card = opened.replies.iter().find(|p| p.starts_with(&[41, 0, 114, 0])).unwrap();
    field_battle_fixture::go(card)
}

#[test]
fn battle_preview_rejects_unrelated_controls_and_reenters_after_quit() {
    let (mut game, player, click) = battle_preview();
    let go = preview_go(&mut game, &player, &click, 700);
    let mut wrong = go.clone();
    wrong[4] ^= 1;
    let mut stale = go.clone();
    stale[8] ^= 1;
    let mut extra = go.clone();
    extra.push(0);
    for packet in [&go[..4], &go[..11], &go[..19], &extra, &wrong, &stale] {
        let refused = game.handle_in_world(packet, &player, 800).unwrap();
        assert!(refused.zoning.is_none() && !refused.changed);
    }
    let mut wrong_leave = wrong[..12].to_vec();
    wrong_leave[2] = 109;
    game.handle_in_world(&wrong_leave, &player, 900).unwrap();

    let zone = game.handle_in_world(&go, &player, 1_000).unwrap().zoning.unwrap();
    let arena = CharacterState { zone_id: zone.zone_id, position: zone.position, ..player.clone() };
    game.initialize_world(&arena, 1_100).unwrap();
    let active = game.state();
    let duplicate = game.handle_in_world(&go, &arena, 1_200).unwrap();
    assert!(duplicate.zoning.is_none() && !duplicate.changed);
    assert_eq!(game.state(), active);

    let mut leave = vec![41, 0, 109, 0, 0, 0, 0, 0];
    leave.extend(&go[8..12]);
    let quit = game.handle_in_world(&leave, &arena, 1_300).unwrap();
    let origin = quit.zoning.unwrap();
    assert_eq!((origin.zone_id, origin.position), (player.zone_id, player.position));
    // Leaving an unfinished run closes the hub and reports a loss, not a win.
    let end = quit.replies.iter().find(|p| p.starts_with(&[41, 0, 121, 0])).unwrap();
    assert_eq!(end[4..12], go[4..12]);
    let result = quit.replies.iter().find(|p| p.starts_with(&[39, 0, 18])).unwrap();
    assert_eq!(result[15], 0);
    assert!(quit.replies.iter().any(|p| p.starts_with(&[39, 0, 19])));
    assert!(quit.granted_items.is_empty());
    game.initialize_world(&player, 1_400).unwrap();
    let fresh = preview_go(&mut game, &player, &click, 1_500);
    assert_ne!(fresh[8..12], go[8..12]);
    for packet in [&leave, &go] {
        let ignored = game.handle_in_world(packet, &player, 1_600).unwrap();
        assert!(ignored.zoning.is_none() && !ignored.changed);
    }
    assert!(game.handle_in_world(&fresh[..12], &player, 1_700).unwrap().zoning.is_some());
}

#[test]
fn battle_preview_cannot_outlive_a_session_or_start_over_another_offer() {
    let (mut game, player, click) = battle_preview();
    let go = preview_go(&mut game, &player, &click, 700);
    game.reset_session();
    assert!(game.handle_in_world(&go, &player, 800).unwrap().zoning.is_none());
    game.initialize_world(&player, 900).unwrap();
    let go = preview_go(&mut game, &player, &click, 920);
    game.initialize_world(&player, 940).unwrap();
    assert!(game.handle_in_world(&go, &player, 960).unwrap().zoning.is_none());
    let go = preview_go(&mut game, &player, &click, 1_000);
    let chess = game.handle_in_world(&play(515), &player, 1_100).unwrap();
    let offer = chess.replies.iter().find(|p| p.starts_with(&[39, 0, 16])).unwrap();
    let quit = [&[39, 0, 6], &offer[3..7], &[0xff; 8]].concat();
    let busy = game.handle_in_world(&go, &player, 1_200).unwrap();
    assert!(busy.zoning.is_none() && chat_text(&busy).contains("Finish what you are doing"));
    game.handle_in_world(&quit, &player, 1_300).unwrap();
    assert!(game.handle_in_world(&go, &player, 1_400).unwrap().zoning.is_none());
    assert!(game.handle_in_world(&play(BATTLE), &player, 1_500).unwrap().zoning.is_some());
}

#[test]
fn busy_entrance_go_leaves_chess_playable_and_requires_a_new_card() {
    // An entrance and a roaming Hooligan both offer to switch a non-combat job on Go.
    for (guid, position) in [
        (100_003_000_070, [428.47, 71.53, 1840.53]),
        (131_000_102_004, [-1779.455, -28.88, 562.833]),
    ] {
        let mut game = preview_game();
        let player = CharacterState { position, ..character() };
        game.initialize_world(&player, 500).unwrap();
        let click = field_battle_fixture::interact(guid);
        let old = preview_go(&mut game, &player, &click, 600);
        let chess = game.handle_in_world(&play(515), &player, 700).unwrap();
        let offer = chess.replies.iter().find(|p| p.starts_with(&[39, 0, 16])).unwrap();
        let instance = i32::from_le_bytes(offer[3..7].try_into().unwrap());
        let control = |sub| [&[39, 0, sub][..], &offer[3..7], &[255; 8]].concat();
        let movie = |text| osfr_tools::chess::payload_packet(instance, text).unwrap();
        game.handle_in_world(&control(5), &player, 800).unwrap();
        game.handle_in_world(&movie("OnConnectMsg"), &player, 900).unwrap();
        game.handle_in_world(&movie("OnStartGameMsg\t0"), &player, 1_000).unwrap();

        let before = game.state();
        let busy = game.handle_in_world(&old, &player, 1_100).unwrap();
        assert!(!busy.changed && busy.zoning.is_none() && busy.scene_zoning.is_none());
        assert!(busy.granted_items.is_empty());
        assert!(!chat_text(&busy).is_empty());
        assert!(busy.replies.iter().all(|p| p.starts_with(&[15, 0, 3, 0])),
            "no hub termination, HUD unlock, result, removal or replacement card");
        assert_eq!(game.state(), before);
        let moved = game.handle_in_world(&movie("OnMoveMsg\t52\t36"), &player, 1_200).unwrap();
        assert!(moved.replies.iter().any(|p| p.starts_with(&[39, 0, 14])
            && p[19..].starts_with(b"OnChessEventMsg\t31\t")), "the same table accepted e2-e4");
        let quit = game.handle_in_world(&control(6), &player, 1_300).unwrap();
        assert!(quit.replies.iter().any(|p| p.starts_with(&[39, 0, 19]) && p[3..7] == offer[3..7]));

        assert!(game.handle_in_world(&old, &player, 1_400).unwrap().zoning.is_none());
        let fresh = preview_go(&mut game, &player, &click, 1_500);
        assert_ne!(fresh[8..12], old[8..12]);
        let stale_leave = [&[41, 0, 109, 0, 0, 0, 0, 0][..], &old[8..12]].concat();
        for stale in [&old, &stale_leave] {
            let ignored = game.handle_in_world(stale, &player, 1_600).unwrap();
            assert!(!ignored.changed && ignored.zoning.is_none());
        }
        let entered = game.handle_in_world(&fresh, &player, 1_700).unwrap();
        assert!(entered.zoning.is_some(), "{}", chat_text(&entered));
        let (_, run, _) = game.joinable_run().unwrap();
        assert_eq!(run.to_le_bytes(), fresh[8..12]);
    }
}

#[test]
fn forged_and_unlisted_ids_neither_zone_nor_change_anything() {
    let mut game = game();
    game.initialize_world(&character(), 500).unwrap();
    switch_to_combat(&mut game);
    // Canary: the listed id works on a fresh game, so the refusals below are the id's fault.
    let mut control = self::game();
    control.initialize_world(&character(), 500).unwrap();
    switch_to_combat(&mut control);
    assert!(
        control
            .handle_in_world(&play(BATTLE), &character(), 2_000)
            .unwrap()
            .zoning
            .is_some()
    );

    for id in [0, 1, BATTLE + 1, 9_999, 0x8000_0000, u32::MAX] {
        let out = game
            .handle_in_world(&play(id), &character(), 2_000)
            .unwrap();
        assert!(
            out.zoning.is_none() && out.scene_zoning.is_none(),
            "id {id}"
        );
        assert!(!out.changed, "id {id}");
        assert!(chat_text(&out).contains("not available"), "id {id}");
    }
    // L095: a listed live row nothing here runs (a harvesting row) is refused and changes nothing.
    let closed = game
        .handle_in_world(&play(411), &character(), 2_000)
        .unwrap();
    assert!(closed.zoning.is_none() && closed.scene_zoning.is_none() && !closed.changed);
    assert!(chat_text(&closed).contains("not open yet"));
    // Malformed Play is an error, not a start.
    assert!(
        game.handle_in_world(&[167, 0, 1, 2, 96, 0, 0, 0], &character(), 2_500)
            .is_err()
    );
    // And the real one still works afterwards: nothing above consumed or poisoned state.
    assert!(
        game.handle_in_world(&play(BATTLE), &character(), 3_000)
            .unwrap()
            .zoning
            .is_some()
    );
}

#[test]
fn play_is_refused_away_from_the_open_world() {
    let mut game = game();
    game.initialize_world(&character(), 500).unwrap();
    switch_to_combat(&mut game);
    let mut elsewhere = character();
    elsewhere.zone_id = 411;
    let out = game
        .handle_in_world(&play(BATTLE), &elsewhere, 2_000)
        .unwrap();
    assert!(out.zoning.is_none());
    assert!(chat_text(&out).contains("cannot start that activity here"));
}

#[test]
fn a_finished_battle_closes_and_play_works_again() {
    let mut game = game();
    game.initialize_world(&character(), 500).unwrap();
    switch_to_combat(&mut game);
    game.handle_in_world(&play(BATTLE), &character(), 2_000)
        .unwrap();
    // The fight itself is outside this proof: a developer win stands in for it, then the
    // ordinary end-screen Close (26/42) returns the player exactly like a real player's.
    game.initialize_world(&character(), 3_000).unwrap();
    game.set_dev_tools(true);
    game.set_role(AccountRole::Admin);
    game.handle_in_world(&chat::local_request("realm win"), &character(), 4_000)
        .unwrap();
    game.set_dev_tools(false);
    game.set_role(AccountRole::Player);
    let closed = game
        .handle_in_world(&[26, 0, 42, 0], &character(), 5_000)
        .unwrap();
    assert!(closed.zoning.is_some(), "Close returns to the open world");
    game.initialize_world(&character(), 6_000).unwrap();
    let again = game
        .handle_in_world(&play(BATTLE), &character(), 7_000)
        .unwrap();
    assert!(
        again.zoning.is_some(),
        "the portal works again after returning"
    );
}

/// T504: the card-game rows ride the same 167/1/1 as everything else: the lobby, the 14 decks and
/// the tutorial under Trading Card Game (category 11, client `ActivityCategories.txt` row 11).
/// Treasure War (row 1078), alone on its tile (category 26), is listed greyed while it is closed.
#[test]
fn world_entry_lists_the_card_game_rows() {
    const TRADING_CARD: u32 = 11;
    let mut game = game();
    let entry = game.initialize_world(&character(), 500).unwrap();
    let rows = all_rows(&entry);
    let mut expected: Vec<u32> = vec![7];
    expected.extend([
        490, 491, 492, 494, 495, 496, 497, 498, 499, 500, 502, 503, 504, 505,
    ]);
    expected.push(1049);
    let war: Vec<_> = rows.iter().filter(|row| row.id == 1078).collect();
    assert!(matches!(war[..], [row] if row.category == 26 && !row.can_join), "listed once, closed");
    for id in expected {
        let mut listed = rows.iter().filter(|row| row.id == id);
        let row = listed
            .next()
            .unwrap_or_else(|| panic!("card row {id} is listed"));
        assert!(listed.next().is_none(), "card row {id} is listed once");
        assert_eq!(row.category, TRADING_CARD, "card row {id} category");
        // B4: PLAY! is Play's own gate, and the duels are open.
        assert!(row.can_join, "card row {id}");
    }
    // The field battle keeps its own (hidden) row beside them.
    assert_eq!(
        rows.iter().find(|row| row.id == BATTLE).unwrap().category,
        99
    );
}

fn card_ids() -> Vec<u32> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content");
    let cards = card_game::Content::load_optional(&dir).unwrap().unwrap();
    cards.rows().iter().map(|row| row.id).collect()
}

/// An ordinary player in the production-shaped gateway session.
fn player(fixture: &field_battle_fixture::Fixture, guid: u64) -> osfr_tools::gateway::Gateway {
    let mut gateway = fixture.gateway(LAKESHORE, guid);
    gateway.set_dev_tools(false);
    gateway.set_role(AccountRole::Player);
    gateway
}

fn only_chat(outcome: &osfr_tools::gateway::GatewayOutcome) -> String {
    assert_eq!(outcome.replies.len(), 3, "one line, then the HUD's way back");
    assert!(!outcome.state_changed && !outcome.gameplay_changed && !outcome.began_zoning);
    field_battle_fixture::chat_text(outcome)
}

/// L935: the production-shaped fixture with the shipped card rows but no launch block. The shipped
/// file opens the card service since L935; this suite pins the closed answer, so the file is
/// overlaid in a private content copy.
fn closed_card_fixture() -> field_battle_fixture::Fixture {
    let mut fixture = field_battle_fixture::Fixture::new();
    let root = fixture.root.join("content");
    fs::create_dir_all(&root).unwrap();
    let mut cards: serde_json::Value = serde_json::from_slice(
        &fs::read(field_battle_fixture::content_dir().join("card_game.json")).unwrap(),
    )
    .unwrap();
    cards.as_object_mut().unwrap().remove("launch");
    fs::write(
        root.join("card_game.json"),
        serde_json::to_vec(&cards).unwrap(),
    )
    .unwrap();
    for entry in fs::read_dir(&fixture.content).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            content_copy::hard_link_or_copy(&entry.path(), &root.join(entry.file_name()));
        }
    }
    content_copy::copy_missing(&field_battle_fixture::content_dir(), &root);
    fixture.content = root;
    fixture
}

#[test]
fn playing_a_card_row_says_unavailable_and_changes_nothing() {
    use field_battle_fixture::{portal_play, send};
    let fixture = closed_card_fixture();
    let mut gateway = player(&fixture, 5_041);
    let before = gateway.snapshot();
    let before_json = serde_json::to_vec(&before.gameplay).unwrap();
    for (n, id) in [1049, 490, 7, 1078, 490].into_iter().enumerate() {
        let out = send(&mut gateway, &portal_play(id), 1_000 + 10_000 * n as u64);
        let text = only_chat(&out);
        if id == 1078 {
            assert_eq!(text, "Treasure War is not open yet.");
        } else {
            assert!(
                text.contains("Trading Card Game is currently unavailable"),
                "{text}"
            );
        }
        assert_eq!(gateway.snapshot(), before, "row {id} left the save alone");
        assert_eq!(
            serde_json::to_vec(&gateway.snapshot().gameplay).unwrap(),
            before_json
        );
    }

    // An unlisted id is refused first, whatever the player is doing.
    let unknown = send(&mut gateway, &portal_play(9_999), 90_000);
    assert!(only_chat(&unknown).contains("not available"));

    // A busy player gets the Busy refusal before the card one (the gateway drops packets while
    // the arena loads, so this phase drives `Gameplay` directly); the unlisted id still wins.
    let mut game = self::game();
    game.initialize_world(&character(), 500).unwrap();
    switch_to_combat(&mut game);
    let started = game
        .handle_in_world(&play(BATTLE), &character(), 2_000)
        .unwrap();
    assert!(
        started.zoning.is_some(),
        "the battle row works on this content"
    );
    for id in card_ids() {
        let busy = game
            .handle_in_world(&play(id), &character(), 3_000)
            .unwrap();
        assert!(
            chat_text(&busy).contains("Finish what you are doing"),
            "row {id}"
        );
        assert!(busy.zoning.is_none() && !busy.changed, "row {id}");
    }
    let still_unknown = game
        .handle_in_world(&play(9_999), &character(), 4_000)
        .unwrap();
    assert!(chat_text(&still_unknown).contains("not available"));
}

/// The catalogue is assembled by one function: after `realm reload battles` the lists still hold the
/// chess, soccer and card rows (the old reload dropped soccer); L095: chess and soccer under their
/// live ids (chess 515, soccer 72/73/18).
#[test]
fn reload_battles_keeps_chess_soccer_and_card_rows() {
    use field_battle_fixture::{chat_text, send};
    let fixture = field_battle_fixture::Fixture::new();
    let (mut gateway, loaded) = fixture.session(LAKESHORE, 5_042);
    let listed = |out: &osfr_tools::gateway::GatewayOutcome| {
        let packets: Vec<&[u8]> = out
            .replies
            .iter()
            .map(|r| field_battle_fixture::unframe(r))
            .filter(|r| r.starts_with(&[167, 0, 1, 1]))
            .collect();
        assert_eq!(packets.len(), 2);
        (packets.into_iter().flat_map(decode_list))
            .map(|row| (row.id, row.category, row.can_join))
            .collect::<Vec<_>>()
    };
    let at_startup = listed(&loaded);
    // Treasure War (1078) is closed: listed greyed, as the only row of its tile.
    for id in card_ids().into_iter().chain([515, 72, 73, 18, 511, 195]) {
        let row = at_startup.iter().find(|row| row.0 == id);
        let row = row.unwrap_or_else(|| panic!("{id} at startup"));
        assert!(id != 1078 || !row.2, "Treasure War is closed");
    }
    let reloaded = send(
        &mut gateway,
        &chat::local_request("realm reload battles"),
        1_000,
    );
    assert!(
        chat_text(&reloaded).contains("battles"),
        "{}",
        chat_text(&reloaded)
    );
    let refreshed = send(&mut gateway, &REFRESH, 20_000);
    assert_eq!(
        listed(&refreshed),
        at_startup,
        "reload publishes the startup list"
    );
}
