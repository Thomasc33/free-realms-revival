//! A failed save in the shared-field tick ends only that player's session: three players bring one
//! enemy down, one of the two shared rewards cannot be saved, and the fight goes on. Later both
//! remaining saves fail too, so the last player leaves that way, and the field serves whoever comes
//! next. Real `Server` steps over `test_support::Table`; a save is broken as L011 breaks it.
#[path = "../../../tests/common/round70_content.rs"]
#[allow(dead_code)] // this test uses the paths, not the fixture builder
mod round70_content;
#[path = "../../../tests/support/quest_loadout.rs"]
#[allow(dead_code)] // this test only equips a weapon
mod quest_loadout;
use super::test_support::{self, Scratch, Table};
use super::*;
use osfr_tools::{gameplay::Gameplay, world::WorldPose};

pub(super) const ENEMY: u64 = 131000110001;
/// In the open-combat region: elsewhere a field enemy only starts its battle.
pub(super) const AT: [f32; 3] = [502.4146, 3.399731, 2168.283];
const BRAWLER: i32 = 43;
const REWARD_COINS: u32 = 2;

/// 26/10 with the field attack choice.
pub(super) fn attack() -> Vec<u8> {
    [&[26, 0, 10, 0][..], &ENEMY.to_le_bytes(), &103_i32.to_le_bytes()].concat()
}

fn coins(server: &Server, key: SessionKey) -> u32 {
    server.sessions[&key].gateway.gameplay().unwrap().state().inventory.coins
}

/// One enemy that stands still, hits whoever is in reach once a second and pays two coins.
pub(super) fn table() -> Option<Table> {
    table_with(|content| content)
}

/// `table` with its content changed by `prepare`, which answers the folder to load.
pub(super) fn table_with(prepare: impl FnOnce(PathBuf) -> PathBuf) -> Option<Table> {
    let scratch = Scratch::new("shared-save");
    let content = test_support::repo_and_runtime_content(&scratch, &round70_content::source());
    // The stand-in content lacks weapon definitions; without one the field ignores a blow.
    let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/release");
    for name in ["item-table.json", "item-table-supplement.json"] {
        fs::copy(release.join(name), content.join(name)).unwrap();
    }
    let write = |name: &str, value: serde_json::Value| {
        fs::write(content.join(name), value.to_string()).unwrap();
    };
    write("field_enemies.json", json!({"schema_version": 1, "enemies": [{
        "guid": ENEMY, "definition_id": 930108, "model_id": 3, "name_id": 100,
        "name": "Synthetic field reward", "texture_alias": "", "position": AT,
        "max_health": 400, "damage": 1, "boss": false, "level": 1, "respawn_seconds": 60,
        "aggro_range": 8.0, "leash_radius": 12.0,
        "behaviour": {"mode": "stationary", "reach": 2.5, "attack_ms": 1000}, "quest_ids": []
    }]}));
    write("field_kill_rewards.json", json!({"schema_version": 1, "level_rewards": [{
        "min_level": 1, "max_level": 2, "coins": REWARD_COINS, "job_xp": 5,
        "source": [{"kind": "reconstructed", "evidence": "(R) local test balance"}]
    }], "definition_overrides": []}));
    let content = prepare(content);
    let players: Vec<_> = (1..=4_u64)
        .map(|guid| {
            let mut character = Gateway::reference_state(&round70_content::reference()).unwrap();
            character.guid = guid;
            character.zone_id = 0;
            character.position = [AT[0] + 1.0, AT[1], AT[2]];
            let mut game = Gameplay::load(&content, None).unwrap();
            game.initialize_world(&character, 0).unwrap();
            let mut saved = game.state();
            saved.inventory.coins = 0;
            let profiles = saved.profiles.as_mut().unwrap();
            profiles.unlocked.insert(BRAWLER);
            profiles.active = BRAWLER;
            quest_loadout::equip_weapon(&mut saved, BRAWLER);
            (character, saved)
        })
        .collect();
    Table::new(scratch, &content, &round70_content::reference(), &players)
}

/// Point the session's save below its own good save file, and return that file.
fn break_save(server: &mut Server, key: SessionKey) -> PathBuf {
    let session = server.sessions.get_mut(&key).unwrap();
    let good = session.state_path.clone();
    session.state_path = good.join("blocked.json");
    good
}

/// The field tick and then a whole server step, both at the test's `now`.
pub(super) fn tick_and_step(server: &mut Server, now: u64) {
    server.start = Instant::now() - Duration::from_millis(now);
    server.tick_shared_fields(now);
    server.next_tick_ms = 0; // the step's own tick is due, however long the one above took
    test_support::step(server).unwrap();
}

#[test]
fn a_failed_save_in_a_shared_fight_ends_only_that_player() {
    if !test_support::bin_test_target("sharedsave") {
        return;
    }
    let Some(mut table) = table() else { return };
    // The fourth player comes to the field only at the end.
    let next = table.keys[3];
    assert!(table.server.membership.leave(4, 1_000));
    let mut now = 1_000;
    table.tick(now);
    // The three take turns, so whoever lands the last blow shares the kill with the other two.
    let last = (0..300)
        .map(|blow| blow % 3)
        .find(|&index| {
            now += 700;
            table.send(index, &attack(), now);
            table.field().health(ENEMY) == Some(0)
        })
        .expect("the enemy falls");
    let [killer, left, stays] = [last, (last + 1) % 3, (last + 2) % 3];
    let guid = |index: usize| index as u64 + 1;
    for index in [left, stays] {
        assert_eq!(table.field().pending_kill_credits(guid(index)), 1, "a shared kill");
    }
    let left_guid = guid(left);
    let [killer, left, stays] = [killer, left, stays].map(|index| table.keys[index]);
    let server = &mut table.server;
    let good = break_save(server, left);
    let before = fs::read(&good).expect("the good save is readable");

    now += 700;
    server.start = Instant::now() - Duration::from_millis(now);
    server.tick_shared_fields(now);
    assert_eq!(coins(server, left), 0, "an unsaved reward is not paid");
    test_support::step(server).unwrap();

    assert!(server.membership.frozen_field(0).is_none(), "the fight goes on for the others");
    assert!(!server.sessions.contains_key(&left), "the player with the failed save leaves");
    assert!(server.sessions.contains_key(&killer) && server.sessions.contains_key(&stays));
    assert!(server.membership.player_location(left_guid).is_none());
    assert_eq!(fs::read(&good).unwrap(), before, "the one who left has the old save");
    assert_eq!(coins(server, stays), REWARD_COINS, "the other reward is paid");
    let path = &server.sessions[&stays].state_path;
    let saved = osfr_tools::game_store::read_snapshot(path).unwrap();
    assert_eq!(saved.gameplay.unwrap().inventory.coins, REWARD_COINS, "and saved");

    // The enemy stands up again and hits: each hit is a save, and now both remaining ones fail.
    now += 61_000;
    for _ in 0..10 {
        now += 500;
        tick_and_step(server, now);
    }
    assert_eq!(server.sessions.len(), 3, "good saves keep both in the fight");
    for key in [killer, stays] {
        break_save(server, key);
    }
    for _ in 0..60 {
        now += 500;
        tick_and_step(server, now);
    }
    assert_eq!(server.sessions.keys().copied().collect::<Vec<_>>(), [next], "all three left");
    assert!(server.membership.frozen_field(0).is_none());

    // The field is free again: it runs for the next player. `due` stamps every real tick.
    server.membership.enter_public(4, 0, WorldPose::ORIGIN, now).unwrap();
    server.tick_shared_fields(now + 1_000);
    let mut field = server.membership.field(0).unwrap().clone();
    assert_eq!(u64::MAX - field.due(u64::MAX).unwrap(), now + 1_000);
    assert!(field.health(ENEMY).is_some_and(|health| health > 0));
}
