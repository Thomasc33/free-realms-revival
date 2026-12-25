//! T521: the job toolbar follows the equipped slot-7 weapon.
//!
//! The 36/5 basic slot's name argument is what the client displays
//! (`0x008ee3d0` passes the row's fourth dword through the string table to
//! `0x009cf920` / `HandlerActionBar:setButtonData`; `ScriptsBase.lua:5211-5244`
//! takes the name from the ActionBar data source and only re-reads the icon).
//! A matching weapon names the basic slot with its `ClientItemDefinition`
//! `name_id`; no matching weapon empties the combat bar like a noncombat job
//! (R, OSFR #124). These tests drive the production request path in
//! `Gameplay::handle_in_world`.
use osfr_tools::{
    account_store::AccountRole,
    character_admin::{Change, Edit, JobSet},
    character_store::CharacterState,
    chat,
    gameplay::{Gameplay, Outcome},
    inventory::Inventory,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "common/content_copy.rs"]
mod content_copy;
#[path = "common/job_playtest.rs"]
mod job_playtest;

use job_playtest::bar_ids;

static SERIAL: AtomicU64 = AtomicU64::new(0);

const BRAWLER: i32 = 43;
const STARTER_NAME: i32 = 131914;
/// Second Brawler hammer of the same class, `name_id` 131915.
const SECOND: i32 = 75031;
const SECOND_NAME: i32 = 131915;
/// A class-5 two-handed hammer: Brawler's other hammer class, the same client wield type (13)
/// as the starter's class 71 (`ItemClasses.txt`), so it arms the job (L1243).
const TWO_HANDED: i32 = 13658;
/// Bit Basher (class 181, wield 8) fits the Brawler outfit, but is outside the
/// supported hammer family (wield 13).
const WRONG_CLASS: i32 = 78558;
/// A class-21 slot-7 item profile 45 may wear, but class 45 is not unlocked.
const LOCKED_PROFILE_ITEM: i32 = 75587;

/// The eight-slot bar of an armed Brawler at level 1: basic, Leg Sweep (row 1).
const ARMED_BAR: [Option<i32>; 8] = [Some(4895), Some(62018), None, None, None, None, None, None];

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../lab/references/opening-anvil-placement-v1/content");
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "t521-weapon-bar-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let source = entry.unwrap().path();
            if source.is_file() {
                fs::copy(&source, path.join(source.file_name().unwrap())).unwrap();
            }
        }
        // The pinned campaign predates the canonical class requirements.
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content/opening-abilities.json"),
            path.join("opening-abilities.json"),
        )
        .unwrap();
        // The Warrior starter cudgel, used for an inactive job's outfit.
        job_playtest::install_starter_weapon_definitions(&path);
        Self(path)
    }

    fn content(&self) -> &Path {
        &self.0
    }

    /// A Brawler session entered through the real 26/13 request. The opening
    /// package's initial save equips the Brawler starter hammer, so the bar is
    /// armed from the first packet.
    fn game(&self) -> (Gameplay, CharacterState) {
        let mut seed = Gameplay::load(self.content(), None).unwrap().state();
        {
            let profiles = seed.profiles.as_mut().unwrap();
            profiles.active = 1;
            profiles.unlocked.extend([2, 11, 12, 32, 35, BRAWLER]);
        }
        let mut game = Gameplay::load(self.content(), Some(seed)).unwrap();
        game.set_dev_tools(true);
        game.set_role(AccountRole::Admin);
        let character = CharacterState {
            guid: 1,
            zone_id: 0,
            position: [0.0; 3],
            rotation: [0.0; 3],
        };
        let switched = game
            .handle_in_world(&select(BRAWLER), &character, 100)
            .unwrap();
        assert!(
            switched
                .replies
                .iter()
                .any(|packet| packet.starts_with(&[36, 0, 5, 0])),
            "the job switch sends the toolbar"
        );
        (game, character)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(family: u16, sub: u16, fields: &[i32]) -> Vec<u8> {
    [
        family.to_le_bytes().to_vec(),
        sub.to_le_bytes().to_vec(),
        fields
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect(),
    ]
    .concat()
}

fn select(job: i32) -> Vec<u8> {
    command(26, 13, &[job])
}

fn unequip(slot: i32, profile: i32) -> Vec<u8> {
    command(42, 2, &[slot, profile])
}

fn equip(item: i32, profile: i32, slot: i32) -> Vec<u8> {
    command(42, 3, &[item, profile, slot])
}

fn equipped_item(game: &Gameplay, profile: i32, slot: i32) -> i32 {
    game.state()
        .inventory
        .equipment
        .iter()
        .find(|entry| entry.profile_id == profile && entry.slot == slot)
        .map_or(0, |entry| entry.item_id)
}

/// Grant one definition through the production `realm give` path and return
/// the new instance id.
fn give(game: &mut Gameplay, character: &CharacterState, definition: i32, now: u64) -> i32 {
    let out = game
        .handle_in_world(
            &chat::local_request(&format!("realm give {definition}")),
            character,
            now,
        )
        .unwrap();
    assert!(!out.replies.is_empty(), "realm give {definition}");
    game.state()
        .inventory
        .items
        .iter()
        .rev()
        .find(|item| item.definition_id == definition)
        .expect("the granted item instance exists")
        .id
}

#[test]
fn ring_energy_follows_the_active_outfit_not_the_bag() {
    let f = Fixture::new();
    let (mut game, character) = f.game();
    let ring = give(&mut game, &character, 75260, 110);
    let capacity = |out: &Outcome| {
        out.replies.iter().rev().find(|p| p.starts_with(&[38, 0, 13, 0]))
            .map(|p| i32::from_le_bytes(p[8..12].try_into().unwrap()))
    };
    let worn = game.handle_in_world(&equip(ring, BRAWLER, 8), &character, 120).unwrap();
    let full = capacity(&worn).expect("putting on the energy ring changes capacity");
    let replay = game.handle_in_world(&equip(ring, BRAWLER, 8), &character, 130).unwrap();
    assert_eq!(capacity(&replay), None);
    let removed = game.handle_in_world(&unequip(8, BRAWLER), &character, 140).unwrap();
    assert!(capacity(&removed).expect("the ring came off") < full);
}

fn toolbars(out: &Outcome) -> Vec<&Vec<u8>> {
    out.replies
        .iter()
        .filter(|packet| packet.starts_with(&[36, 0, 5, 0]))
        .collect()
}

/// The one toolbar a committed weapon change resends.
fn sole_bar(out: &Outcome) -> &Vec<u8> {
    let bars = toolbars(out);
    assert_eq!(bars.len(), 1, "one toolbar resend");
    bars[0]
}

fn slots(bar: &Vec<u8>) -> Vec<Option<i32>> {
    bar_ids(std::slice::from_ref(bar))
}

/// The name id in the type-3 basic entry (toolbar header 12, kind, id, energy,
/// icon, then the name the client resolves at `0x008ee3d0`).
fn basic_name(bar: &[u8]) -> i32 {
    assert!(bar.starts_with(&[36, 0, 5, 0]));
    assert_eq!(
        i32::from_le_bytes(bar[12..16].try_into().unwrap()),
        3,
        "the basic slot is a filled type-3 entry"
    );
    i32::from_le_bytes(bar[28..32].try_into().unwrap())
}

fn definitions(out: &Outcome) -> Vec<i32> {
    out.replies
        .iter()
        .filter(|packet| packet.starts_with(&[36, 0, 13, 0]))
        .map(|packet| i32::from_le_bytes(packet[4..8].try_into().unwrap()))
        .collect()
}

#[test]
fn equip_relabels_the_basic_attack() {
    let fixture = Fixture::new();
    let (mut game, character) = fixture.game();
    let second = give(&mut game, &character, SECOND, 200);
    let out = game
        .handle_in_world(&equip(second, BRAWLER, 7), &character, 300)
        .unwrap();
    let bar = sole_bar(&out);
    assert_eq!(slots(bar), ARMED_BAR);
    assert_eq!(
        basic_name(bar),
        SECOND_NAME,
        "the basic slot names the equipped hammer"
    );
    // Only the bar label changes: the basic ability definition still carries
    // the ability's own name (420172), not the weapon's.
    let basic = out
        .replies
        .iter()
        .find(|packet| {
            packet.starts_with(&[36, 0, 13, 0]) && packet[4..8] == 4895_i32.to_le_bytes()
        })
        .expect("the basic ability definition precedes the bar");
    assert_eq!(
        i32::from_le_bytes(basic[10..14].try_into().unwrap()),
        420172
    );
    // The label derives from the saved equipment: a reconnect rebuilds it.
    let saved = game.state();
    let mut reconnected = Gameplay::load(fixture.content(), Some(saved)).unwrap();
    let entered = reconnected.initialize_world(&character, 500).unwrap();
    let bar = toolbars(&entered)
        .into_iter()
        .next()
        .expect("world entry sends the toolbar");
    assert_eq!(
        basic_name(bar),
        SECOND_NAME,
        "a reconnect keeps the equipped weapon's name"
    );
    // Replaying the same equip is a no-op and sends no second bar.
    let replay = game
        .handle_in_world(&equip(second, BRAWLER, 7), &character, 400)
        .unwrap();
    assert!(toolbars(&replay).is_empty(), "a no-op replay sends no bar");
}

/// A weapon of a newer release or of a mod that is off, on a device that has the older one: the
/// save keeps it in the hand, and the job fights with a starter weapon meanwhile.
#[test]
fn a_job_whose_weapon_is_unknown_here_fights_with_a_starter_until_it_is_known() {
    let fixture = Fixture::new();
    let (game, character) = fixture.game();
    let mut saved = game.state();
    let hammer = equipped_item(&game, BRAWLER, 7);
    let row = saved.inventory.items.iter_mut().find(|item| item.id == hammer).unwrap();
    let known = std::mem::replace(&mut row.definition_id, 900_001);
    saved.profiles.as_mut().unwrap().active = 1;
    let load = |saved| Gameplay::load(fixture.content(), Some(saved)).unwrap();
    let mut away = load(saved);
    let out = away.handle_in_world(&select(BRAWLER), &character, 100).unwrap();
    assert_eq!(slots(sole_bar(&out)), ARMED_BAR);
    assert!(out.replies.iter().any(|packet| packet.starts_with(&[38, 0, 5, 0])), "it is in the hand");
    let count = away.state().inventory.items.len();
    away.handle_in_world(&select(1), &character, 5_000).unwrap();
    away.handle_in_world(&select(BRAWLER), &character, 10_000).unwrap();
    assert_eq!(away.state().inventory.items.len(), count, "one starter is enough");
    assert_eq!(equipped_item(&away, BRAWLER, 7), hammer, "the save still wears its own");

    // Another player who inspects this one sees that starter too.
    let look = away.public_look().unwrap().items;
    assert!(look.iter().any(|item| item.slot == 7 && item.definition_id != 900_001));

    // Where the weapon is known it is back in the hand.
    let mut home = away.state();
    home.inventory.items.iter_mut().find(|item| item.id == hammer).unwrap().definition_id = known;
    let home = load(home);
    let worn = |game: &Gameplay| {
        let state = game.state().inventory;
        let shown = Inventory::load(fixture.content(), Some(state)).unwrap().client_visible_state();
        shown.equipment.iter().find(|entry| entry.profile_id == BRAWLER && entry.slot == 7).unwrap().item_id
    };
    assert_eq!(worn(&home), hammer);
    assert_ne!(worn(&away), hammer);

    // Unless the player has taken another since.
    away.set_dev_tools(true);
    away.set_role(AccountRole::Admin);
    let second = give(&mut away, &character, SECOND, 15_000);
    away.handle_in_world(&equip(second, BRAWLER, 7), &character, 16_000).unwrap();
    assert_eq!(equipped_item(&away, BRAWLER, 7), second);
}

/// The job's learned state is compared with the save, which also names the jobs that wait there.
#[test]
fn an_operator_teaches_a_job_and_undoes_it_while_an_unknown_job_waits() {
    const NEW: i32 = 900_001;
    let fixture = Fixture::new();
    let mut saved = Gameplay::load(fixture.content(), None).unwrap().state();
    let profiles = saved.profiles.as_mut().unwrap();
    profiles.active = NEW;
    profiles.unlocked = [1, NEW].into();
    profiles.experience = [(NEW, 250)].into();
    let jobs = saved.profiles.clone();
    let mut game = Gameplay::load(fixture.content(), Some(saved)).unwrap();
    let before = game.state();
    game.admin_edit(&Edit::Job(BRAWLER, JobSet::Learn { active: false }), 1, 100).unwrap();
    let after = game.state();
    assert_eq!(after.profiles.as_ref().unwrap().unlocked, [1, BRAWLER, NEW].into());
    let undo = Change::between(&before, &after).inverse();
    game.admin_edit(&Edit::Apply(undo), 1, 200).unwrap();
    assert_eq!(game.state().profiles, jobs);
}

/// Two hammers of one kind in other colours: the undo puts on the one that was worn, and the
/// others nearby see it.
#[test]
fn the_undo_of_a_clothes_change_puts_the_same_piece_on_again() {
    let fixture = Fixture::new();
    let (game, _) = fixture.game();
    let mut worn = game.state();
    let first = equipped_item(&game, BRAWLER, 7);
    let second = 9_000;
    let mut item = worn.inventory.items.iter().find(|item| item.id == first).unwrap().clone();
    (item.id, item.tint) = (second, item.tint + 5);
    worn.inventory.items.push(item);
    worn.inventory.next_instance_id = Some(i64::from(second) + 1);
    let hand = |row: &&mut osfr_tools::inventory::EquippedItem| (row.profile_id, row.slot) == (BRAWLER, 7);
    worn.inventory.equipment.iter_mut().find(hand).unwrap().item_id = second;
    let mut bare = worn.clone();
    bare.inventory.equipment.iter_mut().find(hand).unwrap().item_id = 0;
    let undo = Change::between(&worn, &bare).inverse();
    let mut game = Gameplay::load(fixture.content(), Some(bare)).unwrap();
    let undone = game.admin_edit(&Edit::Apply(undo), 1, 200).unwrap();
    assert_eq!(equipped_item(&game, BRAWLER, 7), second);
    assert!(undone.nearby.iter().any(|packet| packet.starts_with(&[35, 0, 6, 0])));
}

/// The Night Light (of the pack Odd Jobs) goes into the weapon hand of any job, and the job's own
/// weapon comes back after it with the same bar.
#[test]
fn every_jobs_own_weapon_comes_back_after_the_night_light() {
    const NIGHT_LIGHT: i32 = 3_504_004;
    let bar = |out: &Outcome| {
        let bars = out.replies.iter().filter(|packet| packet.starts_with(&[36, 0, 5, 0]));
        bars.last().cloned()
    };
    let character = CharacterState { guid: 1, zone_id: 0, position: [0.0; 3], rotation: [0.0; 3] };
    // What players have, with every job.
    let fixture = Fixture(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("night-light-{}", std::process::id())));
    for from in ["data/content", "data/release"] {
        content_copy::copy_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join(from), fixture.content());
    }
    let world = Fixture(fixture.0.with_extension("world"));
    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/plus-outfits-oddjobs");
    osfr_tools::mods::build(fixture.content(), &[pack], world.content()).unwrap();
    let released = |state| {
        let mut game = Gameplay::load(world.content(), state).unwrap();
        game.set_dev_tools(true);
        game.set_role(AccountRole::Admin);
        game
    };
    let mut armed_jobs = Vec::new();
    for job in [2, 4, 11, 12, 14, 16, 32, 35, 43, 45, 48, 49, 52, 120, 137] {
        let mut game = released(None);
        // A new character knows one of them already.
        if game.admin_edit(&Edit::Job(job, JobSet::Learn { active: true }), 1, 100).is_err() {
            game.admin_edit(&Edit::Job(job, JobSet::Activate), 1, 100).unwrap();
        }
        let own = equipped_item(&game, job, 7);
        if own == 0 {
            continue;
        }
        let off = game.handle_in_world(&unequip(7, job), &character, 1_000).unwrap();
        let armed = game.handle_in_world(&equip(own, job, 7), &character, 2_000).unwrap();
        assert_eq!(equipped_item(&game, job, 7), own, "job {job}");
        // A pickaxe and the like are tools: they have no bar.
        let fights = bar(&armed).is_some();
        assert!(!fights || bar(&armed) != bar(&off), "job {job}");
        let light = give(&mut game, &character, NIGHT_LIGHT, 3_000);
        let held = game.handle_in_world(&equip(light, job, 7), &character, 4_000).unwrap();
        assert!(!fights || bar(&held) != bar(&armed), "job {job}");
        assert_eq!(equipped_item(&game, job, 7), light, "job {job}");
        // The player leaves with the light in hand and comes back.
        let mut game = released(Some(game.state()));
        let again = game.handle_in_world(&equip(own, job, 7), &character, 5_000).unwrap();
        assert_eq!(equipped_item(&game, job, 7), own, "job {job}");
        assert_eq!(bar(&again), bar(&armed), "job {job}");
        if fights {
            armed_jobs.push(job);
        }
    }
    println!("jobs with a weapon bar: {armed_jobs:?}");
    assert!(armed_jobs.len() > 5, "{armed_jobs:?}");
}

#[test]
fn unarmed_bar_is_empty_and_rearm_restores_it() {
    let fixture = Fixture::new();
    let (mut game, character) = fixture.game();
    let starter = equipped_item(&game, BRAWLER, 7);
    assert_ne!(starter, 0, "the starter hammer is equipped");

    // Unequip: eight empty slots and no ability definitions (R, OSFR #124).
    let out = game
        .handle_in_world(&unequip(7, BRAWLER), &character, 200)
        .unwrap();
    let bar = sole_bar(&out);
    assert!(
        slots(bar).iter().all(Option::is_none),
        "an unarmed combat job gets the empty bar"
    );
    assert!(
        definitions(&out).is_empty(),
        "no ability definitions while unarmed"
    );

    // A two-handed hammer is the job's weapon too (L1243): the bar comes back.
    let two_handed = give(&mut game, &character, TWO_HANDED, 250);
    let out = game
        .handle_in_world(&equip(two_handed, BRAWLER, 7), &character, 260)
        .unwrap();
    assert_eq!(slots(sole_bar(&out)), ARMED_BAR, "a two-handed hammer arms the Brawler");

    // Wearing Bit Basher must not give it the starter hammer's attacks.
    let wrong = give(&mut game, &character, WRONG_CLASS, 300);
    let out = game
        .handle_in_world(&equip(wrong, BRAWLER, 7), &character, 400)
        .unwrap();
    assert!(
        slots(sole_bar(&out)).iter().all(Option::is_none),
        "a wrong-class weapon empties the bar"
    );

    // Re-equipping the starter through the item-record request (42/8) restores
    // the full job bar and its name.
    let starter_item = game
        .state()
        .inventory
        .items
        .iter()
        .find(|item| item.id == starter)
        .expect("the starter instance exists")
        .clone();
    let out = game
        .handle_in_world(
            &command(
                42,
                8,
                &[starter_item.definition_id, starter_item.tint, BRAWLER, 7],
            ),
            &character,
            500,
        )
        .unwrap();
    let bar = sole_bar(&out);
    assert_eq!(slots(bar), ARMED_BAR);
    assert_eq!(basic_name(bar), STARTER_NAME);
}

#[test]
fn unrelated_or_refused_equip_sends_no_bar() {
    let fixture = Fixture::new();
    let (mut game, character) = fixture.game();

    // Another slot: unequip and re-equip the active job's chest.
    let chest = equipped_item(&game, BRAWLER, 3);
    assert_ne!(chest, 0, "the Brawler wears a chest");
    let out = game
        .handle_in_world(&unequip(3, BRAWLER), &character, 200)
        .unwrap();
    assert!(
        toolbars(&out).is_empty(),
        "another slot's unequip sends no bar"
    );
    let out = game
        .handle_in_world(&equip(chest, BRAWLER, 3), &character, 300)
        .unwrap();
    assert!(
        toolbars(&out).is_empty(),
        "another slot's equip sends no bar"
    );

    // An inactive job's outfit: the Warrior cudgel for profile 32. It is a
    // real accepted equip, but the active Brawler bar does not change.
    let cudgel = give(&mut game, &character, 29963, 400);
    let out = game
        .handle_in_world(&equip(cudgel, 32, 7), &character, 500)
        .unwrap();
    assert!(
        toolbars(&out).is_empty(),
        "an inactive job's equip sends no bar"
    );

    // A refused equip (class 45 is not unlocked) changes nothing.
    let locked = give(&mut game, &character, LOCKED_PROFILE_ITEM, 600);
    let before = game.state();
    let out = game
        .handle_in_world(&equip(locked, 45, 7), &character, 700)
        .unwrap();
    assert_eq!(game.state(), before, "a refused equip changes nothing");
    assert!(toolbars(&out).is_empty(), "a refused equip sends no bar");

    // A no-op replay of the equipped starter.
    let starter = equipped_item(&game, BRAWLER, 7);
    let out = game
        .handle_in_world(&equip(starter, BRAWLER, 7), &character, 800)
        .unwrap();
    assert!(toolbars(&out).is_empty(), "a no-op replay sends no bar");
}

/// L1249 (A61): the character window's weapon tab and item tooltips look up a weapon's own
/// abilities (its definition row's list: the starter Mallet of Sweeps names 4441 and 4437), which
/// no toolbar uses. Each answers with the toolbar slot it stands for (entry 0 the basic, entry 1
/// the super) in the bar that weapon gives its job, sent under the asked id, also while another
/// weapon is equipped: the client asks while it only shows the item, and never asks again. An id
/// no row names stays silent. The bar sent with a weapon carries its ids already.
#[test]
fn the_weapon_tab_resolves_the_weapons_own_abilities() {
    let fixture = Fixture::new();
    let (mut game, character) = fixture.game();
    let ask = |game: &mut Gameplay, id: i32, now: u64| {
        let out = game.handle_in_world(&command(36, 12, &[id]), &character, now).unwrap();
        out.replies.into_iter().find(|packet| packet.starts_with(&[36, 0, 13, 0]))
    };
    let pairs = [(4441, ARMED_BAR[0].unwrap()), (4437, ARMED_BAR[1].unwrap())];
    let expected: Vec<Vec<u8>> = (pairs.iter())
        .map(|&(_, slot_ability)| ask(&mut game, slot_ability, 200).expect("the toolbar's own definition resolves"))
        .collect();
    let check = |game: &mut Gameplay, now: u64, when: &str| {
        for (&(item_ability, _), expected) in pairs.iter().zip(&expected) {
            let answer = ask(game, item_ability, now).unwrap_or_else(|| panic!("{item_ability} unanswered {when}"));
            assert_eq!(answer[4..8], item_ability.to_le_bytes(), "sent under the asked id");
            assert_eq!(answer[8..], expected[8..], "{item_ability} is its toolbar slot's definition {when}");
        }
    };
    check(&mut game, 300, "with the Mallet equipped");
    let second = give(&mut game, &character, SECOND, 400);
    let out = game.handle_in_world(&equip(second, BRAWLER, 7), &character, 500).unwrap();
    assert_eq!(equipped_item(&game, BRAWLER, 7), second);
    // The bar sent with a weapon carries that weapon's own ids too (75031 names 4483 and 4484), so
    // the tab, which draws at once from the client's cache, has them on its first open.
    let sent = definitions(&out);
    assert!(sent.contains(&4483) && sent.contains(&4484), "{sent:?}");
    check(&mut game, 600, "with another hammer equipped");
    assert!(ask(&mut game, 4438, 700).is_none(), "an id no row names stays silent");
}
