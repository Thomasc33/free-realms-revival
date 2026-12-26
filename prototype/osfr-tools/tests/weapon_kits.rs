//! Weapon-driven action bars, attack families and job traits
//! (`data/content/weapon_kits.json`). Damage numbers are the wiki tooltips' ladder by weapon
//! Power tier; the bar shape and the six captured ability-id pairs are the March 2014 capture's.
use osfr_tools::encounter::{
    FightFact, wire,
    kits::{Bar, Body, Caster, Kind, Kit, KitTable, Shape, StatusTable, Targets, WeaponFacts, bar_for, resolve},
};
use serde_json::Value;
use std::sync::Arc;

#[path = "common/kit_fixture.rs"]
mod kit_fixture;
use kit_fixture::{Fixture, dealt, energy, refusal, shipped};

/// Profile ids of the six combat jobs.
const JOBS: [u32; 6] = [2, 11, 12, 32, 35, 43];
/// Per-hit damage read from the original tooltips by Power tier.
const LADDERS: &[(&str, [u32; 5])] = &[
    ("basic_rider", [254, 444, 776, 1357, 2372]),
    ("basic_plain", [279, 488, 853, 1492, 2609]),
    ("super_utility", [640, 1118, 1955, 3420, 5977]),
    ("super_standard", [889, 1554, 2716, 4750, 8302]),
    ("super_heavy", [1143, 1998, 3492, 6107, 10674]),
    ("super_triple", [506, 885, 1548, 2707, 4732]),
    ("super_flail", [377, 659, 1152, 2015, 3522]),
    ("super_chaotic", [977, 1709, 2987, 5225, 9132]),
    ("basic_twice", [127, 222, 388, 678, 1186]),
    ("super_utility_low", [640, 1118, 1955, 3419, 5977]),
];

fn table() -> &'static Arc<KitTable> {
    KitTable::builtin().expect("the shipped weapon_kits.json parses")
}

fn ladder(class: &str) -> [u32; 5] {
    LADDERS.iter().find(|(name, _)| *name == class).expect("a known class").1
}

fn caster(profile: u32, level: u8, tier: u8, now_ms: u64) -> Caster {
    Caster {
        guid: 1,
        position: [0.0; 3],
        heading: [0.0; 3],
        profile,
        level,
        tier,
        energy: 100,
        now_ms,
    }
}

fn body(guid: u64, x: f32, z: f32) -> Body {
    Body {
        guid,
        kind: if guid < 50 { 0 } else { 400 },
        position: [x, 0.0, z],
        health: 1000,
        max_health: 1000,
    }
}

fn kit(id: &str) -> &'static Kit {
    table().kit(id).unwrap_or_else(|| panic!("kit {id} exists"))
}

fn default_weapon() -> WeaponFacts {
    WeaponFacts::default()
}

/// An item the table lists for `kit_id`, with the Power it lists it at.
fn item_of(kit_id: &str) -> (i32, u8) {
    let content: Value = serde_json::from_slice(&std::fs::read(shipped("weapon_kits.json")).unwrap()).unwrap();
    let items = content["kits"][kit_id]["items"].as_object().expect("the kit has items");
    let (power, ids) = items.iter().next().expect("at least one item");
    (ids[0].as_i64().unwrap() as i32, power.parse().unwrap())
}

#[test]
fn all_jobs_have_weapon_pairs_an_awakened_skill_and_four_traits() {
    let t = table();
    for job in JOBS {
        let of = |kind: Kind| t.abilities().filter(|a| a.job == job && a.kind == kind).count();
        // A basic can be shared by versions with different supers. Check each actual pair.
        for kit in t.kits().filter(|k| k.job == job) {
            assert_eq!(kit.slot(0).unwrap().kind, Kind::Basic, "{}", kit.id);
            assert_eq!(kit.slot(1).unwrap().kind, Kind::Super, "{}", kit.id);
        }
        assert_eq!(of(Kind::Third), 1, "job {job}");
        assert_eq!(t.traits(job, 20).count(), 4, "job {job} has four traits");
        for (level, count) in [(4, 0), (5, 1), (10, 2), (15, 3), (20, 4)] {
            assert_eq!(t.traits(job, level).count(), count, "job {job} traits at level {level}");
        }
        assert!(t.kits().filter(|k| k.job == job).count() >= 12, "job {job} has its twelve weapon families");
    }
    for &(class, steps) in LADDERS {
        assert_eq!(t.class(class), Some(steps), "class {class} is the wiki ladder");
    }
}

/// Table sweep: every ability at every tier resolves without a refusal and each hit is the
/// ladder value of its class (or the tooltip's own Power 5 number scaled along that ladder).
#[test]
fn every_ability_resolves_at_every_tier_on_the_ladder() {
    let enemies: Vec<Body> = (0..6).map(|i| body(100 + i, (i as f32 - 2.5) * 0.6, 3.0)).collect();
    let allies = [body(1, 0.0, 0.0), body(2, 1.0, 0.0)];
    let mut swept = std::collections::BTreeSet::new();
    for k in table().kits() {
        for slot in 0..8u8 {
            let Some(ability) = k.slot(slot) else { continue };
            let steps = ladder(&ability.class);
            for tier in 1..=5u8 {
                let targets = Targets { selected: None, enemies: &enemies, allies: &allies };
                let strike = resolve(k, slot, &caster(k.job, 20, tier, 1000 + u64::from(tier)), &targets)
                    .unwrap_or_else(|id| panic!("{} tier {tier} refused with {id}", ability.key));
                let i = usize::from(tier) - 1;
                let per_hit = ability.damage[i];
                let expected = if ability.damage[4] == steps[4] {
                    steps[i]
                } else {
                    (f64::from(ability.damage[4]) * f64::from(steps[i]) / f64::from(steps[4])).round() as u32
                };
                assert_eq!(per_hit, expected, "{} tier {tier}", ability.key);
                if per_hit > 0 {
                    let first = strike.hits[0].0;
                    let plain = strike.hits.iter().filter(|h| h.0 == first && h.1 == per_hit).count();
                    assert!(plain >= usize::from(ability.hits), "{} lands its {} hits", ability.key, ability.hits);
                } else {
                    assert!(
                        !strike.heals.is_empty() || !strike.statuses.is_empty() || strike.summon.is_some() || !strike.dots.is_empty(),
                        "{} does something without damage",
                        ability.key
                    );
                }
                assert_eq!(strike.energy_cost, ability.cost);
                // A Warrior can change weapons mid-quest. Credit Kick once per basic
                // cast, even for a cleave or a multi-hit attack.
                let kicks = strike.credit_ids.iter().filter(|&&id| id == 62004).count();
                assert_eq!(kicks, usize::from(k.job == 32 && slot == 0), "{} tier {tier}", ability.key);
                swept.insert((ability.ability_id, tier));
            }
        }
    }
    assert_eq!(swept.len(), table().abilities().count() * 5, "every listed attack is reachable");
}

#[test]
fn tooltip_numbers_are_the_damage() {
    let at = |key: &str| {
        let a = table().ability(key).unwrap_or_else(|| panic!("{key}"));
        (a.damage, a.hits)
    };
    assert_eq!(at("flame_flash"), ([279, 488, 853, 1492, 2609], 1));
    assert_eq!(at("glancing_blow"), ([254, 444, 776, 1357, 2372], 1));
    assert_eq!(at("dragonstrike"), ([1143, 1998, 3492, 6107, 10674], 1));
    assert_eq!(at("leg_sweep").0[1], 1554, "the Power 2 super read off a video frame");
    assert_eq!((at("volley").0[4], at("volley").1), (4732, 3));
    assert_eq!((at("pummel").0[4], at("pummel").1), (3522, 4));
    assert_eq!((at("frenzy").0[4], at("frenzy").1), (2348, 5));
    assert_eq!((at("cauterize").0[4], at("cauterize").1), (1186, 2));
    assert_eq!(at("twisted_edge").0[4], 2870);
    assert_eq!(at("sniper_shot").0[4], 11741);
    assert_eq!(at("leg_sweep_awakened").0[4], 9132);
    let triage = table().ability("triage").unwrap();
    assert_eq!(triage.damage[0], 889, "Triage at Power 1");
    assert_eq!(triage.heal, Some((true, [254, 444, 776, 1357, 2372])), "and its group heal");
    let mend = table().ability("mend").unwrap();
    assert_eq!((mend.cost, mend.heal.map(|h| h.1[4])), (50, Some(2609)), "Mend costs 50 energy");
}

fn check_bar(bar: &Bar, basic_range: f32) {
    let basic = bar.slots[0].as_ref().expect("slot 0 is the basic");
    let sup = bar.slots[1].as_ref().expect("slot 1 is the super");
    assert_eq!((basic.energy_cost, sup.energy_cost), (0, 100));
    assert_eq!((basic.range, sup.range), (basic_range, 15.0));
    assert!(bar.slots[2..].iter().all(Option::is_none), "two slots filled, as captured");
}

#[test]
fn each_job_shows_the_captured_bar() {
    for (job, range) in [(2, 5.0), (11, 5.0), (12, 10.0), (32, 5.0), (35, 15.0), (43, 5.0)] {
        for level in [1, 4, 8, 12, 16, 19] {
            let bar = table().bar(job, level, &default_weapon());
            check_bar(&bar, range);
            assert_eq!(bar, bar_for(job, level, &default_weapon()), "the free function is the shipped table");
        }
    }
    let ids = |bar: Bar| (bar.slots[0].clone().unwrap(), bar.slots[1].clone().unwrap());
    // p12 36/5 t=546232.0 (Ninja) and t=546359.0 (Archer), a level-20 character.
    let (basic, sup) = ids(table().bar(2, 20, &default_weapon()));
    assert_eq!((basic.ability_id, basic.name_id), (4895, 419883));
    assert_eq!((sup.ability_id, sup.name_id), (4899, 419930));
    let (basic, sup) = ids(table().bar(35, 20, &default_weapon()));
    assert_eq!((basic.ability_id, basic.name_id), (5060, 420256));
    assert_eq!((sup.ability_id, sup.name_id, sup.icon_id), (5061, 420258, 22802));
    // The tier-4 definitions in the same capture carry 4894 and 4898.
    let (basic, sup) = ids(table().bar(2, 12, &default_weapon()));
    assert_eq!((basic.ability_id, sup.ability_id), (4894, 4898));
    // p12 also includes Medic's Laser Surgery and Warrior's Warlord Axe of Berserking.
    let medic = kit("medic/cauterize+laser_surgery");
    let (basic, sup) = (medic.slot(0).unwrap(), medic.slot(1).unwrap());
    assert_eq!((basic.wire_id(5), sup.wire_id(5), sup.icon_id), (4646, 4645, 22951));
    let axe = WeaponFacts { item_id: 75146, ..Default::default() };
    let (basic, sup) = ids(table().bar(32, 20, &axe));
    assert_eq!((basic.ability_id, basic.name_id, sup.ability_id, sup.name_id), (4974, 35612, 4975, 7933));
    assert_eq!(sup.icon_id, 22999);
}

#[test]
fn treasure_trader_gear_is_not_the_same_named_shop_gear() {
    let t = table();
    for (job, trader, shop, skill) in [
        (32, 9027, 13670, 7933), (11, 9032, 13661, 3800), (12, 9035, 13675, 421256),
    ] {
        let super_name = |item_id| {
            let weapon = WeaponFacts { item_id, ..Default::default() };
            t.bar(job, 20, &weapon).slots[1].as_ref().unwrap().name_id
        };
        assert_eq!(super_name(trader), skill);
        assert_ne!(super_name(shop), skill);
    }
}

#[test]
fn equipped_skills_use_the_weapons_art_even_at_the_same_power() {
    for (job, item_id, name, image) in [
        (12, 4962, 442459, 2236), (12, 75170, 442459, 296), (35, 75027, 421273, 22900),
    ] {
        let weapon = WeaponFacts { item_id, ..Default::default() };
        let bar = table().bar(job, 20, &weapon);
        let skill = bar.slots[1].as_ref().unwrap();
        assert_eq!((skill.name_id, skill.icon_id), (name, image));
    }
}

#[test]
fn atlas_hammer_has_its_own_basic_icon_and_knockout_keeps_its_skill_icon() {
    let atlas = WeaponFacts { item_id: 75059, icon_id: 4212, ..Default::default() };
    let bar = table().bar(43, 16, &atlas);
    let pair = |i: usize| bar.slots[i].as_ref().map(|s| (s.ability_id, s.icon_id));
    assert_eq!(pair(0), Some((62518, 4212)));
    assert_eq!(pair(1), Some((62519, 22924)));
    assert!(bar.slots[2..].iter().all(Option::is_none));
}

#[test]
fn same_label_three_eras_and_seasonal_gear_resolve_by_definition() {
    let t = table();
    for (job, item_id, name_id, icon) in [
        (43, 13657, 429160, 11637), // New School Exploding Hammer: Detonate
        (43, 55364, 442455, 11637), // Old School: Leg Sweep
        (43, 9034, 21374, 11634),   // Treasure Trader: Enrage
        (35, 16340, 45406, 3733),
        (12, 76562, 426408, 27727),
        (12, 76811, 427021, 30188),
    ] {
        let weapon = WeaponFacts { item_id, ..Default::default() };
        let bar = t.bar(job, 20, &weapon);
        let skill = bar.slots[1].as_ref().unwrap();
        assert_eq!((skill.name_id, skill.icon_id), (name_id, icon), "item {item_id}");
    }
    let shop = |id| t.kit_for(35, &WeaponFacts { item_id: id, ..Default::default() }).unwrap();
    // The wheel bow shares Anniversary Arrow, but Party Crasher is stronger than the shop version.
    assert_eq!(shop(16340).slot(1).unwrap().damage[4], 7685);
    assert_eq!(shop(77444).slot(1).unwrap().damage[4], 8453);
    assert_eq!(shop(13656).slot(1).unwrap().damage, [889, 1554, 2716, 4750, 8302]);
    assert!(shop(13656).slot(3).is_none(), "New School sniper is a super, not the Awakened third");
}

#[test]
fn wheel_sword_uses_the_captured_actions_and_storm_breakers_keep_their_own_eras() {
    let t = table();
    let sword = WeaponFacts { item_id: 77447, ..Default::default() };
    let bar = t.bar(2, 16, &sword);
    let pair = |i: usize| bar.slots[i].as_ref().map(|s| (s.ability_id, s.icon_id));
    assert_eq!(pair(0), Some((5220, 31010)));
    assert_eq!(pair(1), Some((5216, 3744)));
    let shop = t.kit_for(2, &WeaponFacts { item_id: 16355, ..Default::default() }).unwrap();
    assert_eq!(shop.slot(0).unwrap().damage[4], 2372);
    assert_eq!(shop.slot(1).unwrap().damage[4], 7685);
    for (item_id, name) in [(55360, 419930), (9031, 419521), (13669, 429219)] {
        let bar = t.bar(2, 20, &WeaponFacts { item_id, ..Default::default() });
        assert_eq!(bar.slots[1].as_ref().unwrap().name_id, name, "Storm Breaker {item_id}");
    }
}

#[test]
fn forged_weapons_use_their_level_16_pairs_instead_of_the_recipe_donors() {
    let t = table();
    let supplement: Value = serde_json::from_slice(
        &std::fs::read(shipped("../release/item-table-supplement.json")).unwrap(),
    ).unwrap();
    let rows = supplement["rows"].as_array().unwrap();
    for (item_id, job, basic, image) in [
        (910200, 35, 439518, 39646), (910201, 43, 439519, 39658), (910210, 11, 439520, 39730),
        (910219, 2, 439521, 39724), (910225, 32, 439522, 39640), (910226, 12, 439523, 39766),
    ] {
        let fields = &rows.iter().find(|r| r[0] == item_id).unwrap()[1];
        assert_eq!(fields[1], basic - 6, "Red Stonehammer description for {item_id}");
        assert_eq!(fields[13], 5, "Power for {item_id}");
        assert_eq!(fields[14], 16, "rank for {item_id}");
        let bar = t.bar(job, 16, &WeaponFacts { item_id, ..Default::default() });
        let first = bar.slots[0].as_ref().unwrap();
        assert_eq!((first.name_id, first.icon_id), (basic, image));
        assert_eq!(bar.slots[1].as_ref().unwrap().name_id, basic + 6);
    }
}

#[test]
fn balloon_blast_hits_behind_but_only_stuns_ahead() {
    let enemies = [body(100, 0.0, 3.0), body(101, 0.0, -3.0), body(102, 11.0, 0.0)];
    let targets = Targets { selected: Some(100), enemies: &enemies, allies: &[] };
    let archer = caster(35, 16, 5, 1000);
    let k = kit("archer/anniversary_arrow+archer_party_crasher");
    let hit = resolve(k, 1, &archer, &targets).unwrap();
    assert_eq!(hit.hits, [(100, 7685), (101, 7685)]);
    assert_eq!(hit.statuses.iter().map(|s| (s.0, s.1.as_str())).collect::<Vec<_>>(), [(100, "stun")]);
    assert_eq!(hit.effect, 16511);
}

#[test]
fn awakened_basics_follow_their_tooltip_and_flame_flash_hits_two_distinct_targets() {
    let enemies = [body(100, 0.0, 2.0), body(101, 1.0, 2.0), body(102, 0.0, -2.0)];
    let targets = Targets { selected: Some(100), enemies: &enemies, allies: &[] };
    for k in table().kits().filter(|k| k.slot(3).is_some() || k.id == "ninja/flame_flash+dragonstrike") {
        let result = resolve(k, 0, &caster(k.job, 20, 5, 50), &targets).unwrap();
        let expected: &[u64] = if k.job == 32 { &[100, 101, 102] } else { &[100, 101] };
        let mut victims: Vec<_> = result.hits.iter().map(|h| h.0).collect();
        victims.sort_unstable();
        assert_eq!(victims, expected, "{}", k.id);
    }
}

#[test]
fn another_weapon_changes_both_abilities() {
    let content: Value = serde_json::from_slice(&std::fs::read(shipped("weapon_kits.json")).unwrap()).unwrap();
    for job in JOBS {
        // The first other weapon family of the job that the item table knows.
        let default = table().kit_for(job, &default_weapon()).unwrap().id.clone();
        let other = content["kits"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(id, row)| row["job"] == job && **id != default && !row["items"].as_object().unwrap().is_empty())
            .map(|(id, _)| id.as_str())
            .unwrap_or_else(|| panic!("job {job} has a second weapon family with items"));
        let starter = table().bar(job, 1, &default_weapon());
        let (item, _) = item_of(other);
        let weapon = WeaponFacts { item_id: item, ..Default::default() };
        let swapped = table().bar(job, 1, &weapon);
        check_bar(&swapped, starter.slots[0].as_ref().unwrap().range);
        for slot in 0..2 {
            let (a, b) = (starter.slots[slot].as_ref().unwrap(), swapped.slots[slot].as_ref().unwrap());
            assert_ne!(a.ability_id, b.ability_id, "job {job} slot {slot}");
            assert_ne!(a.name_id, b.name_id, "job {job} slot {slot}");
        }
        assert_eq!(table().kit_for(job, &weapon).unwrap().id, other);
        // A weapon of another job never gives its kit.
        let wrong = JOBS.iter().copied().find(|j| *j != job).unwrap();
        assert_ne!(table().kit_for(wrong, &weapon).unwrap().id, other);
    }
}

#[test]
fn the_suffix_rule_and_the_default_follow_item_ids() {
    let mut content: Value = serde_json::from_slice(&std::fs::read(shipped("weapon_kits.json")).unwrap()).unwrap();
    content["weapons"]["by_suffix"] = serde_json::json!({"2": {"of Storms": "ninja/lightning_strike+1000_storms"}});
    let t = KitTable::parse(&serde_json::to_vec(&content).unwrap(), StatusTable::builtin()).unwrap();
    let named = WeaponFacts { item_id: 999_999, name: "Katana of Storms".into(), power: 3, ..Default::default() };
    assert_eq!(t.kit_for(2, &named).unwrap().id, "ninja/lightning_strike+1000_storms");
    assert_eq!(t.tier(2, 20, &named), 3, "its own Power");
    let unknown = WeaponFacts { item_id: 999_999, name: "Katana".into(), power: 0, ..Default::default() };
    assert_eq!(t.kit_for(2, &unknown).unwrap().id, "ninja/flame_flash+dragonstrike");
    assert!(t.kit_for(1, &unknown).is_none(), "a job without a kit has none");
}

#[test]
fn ordinary_variants_keep_their_power_at_high_level_without_changing_unknown_gear() {
    let t = table();
    for (job, item_id, power) in [
        (35, 4259, 1), (35, 4260, 1), // Both Elite Shortbow colors
        (2, 4078, 3), (12, 7180, 2),  // Elite Scythe and Bolt Wand
        (43, 4365, 1), (43, 7592, 1), // Baseball Bat and Tomahawk Hammer
        (12, 55231, 1), (12, 55302, 5), // Two Ice Cream Scoopers, different Power
        (35, 48208, 3), (35, 22112, 4), // Rocky and Juiced bows
        (12, 48245, 2), (12, 55779, 1), // Supernova and non-scaling Forked wands
    ] {
        let weapon = WeaponFacts { item_id, ..Default::default() };
        assert_eq!(t.tier(job, 20, &weapon), power, "item {item_id}");
        assert_eq!(t.tier(job, 1, &weapon), 1, "level cap for item {item_id}");
    }
    let unknown = WeaponFacts { item_id: 999_999, ..Default::default() };
    assert_eq!(t.tier(35, 20, &unknown), 5);
}

#[test]
fn restricted_bows_use_their_own_volley_and_do_not_convert_other_tints_or_jobs() {
    let t = table();
    let skill = |job, item_id| {
        t.kit_for(job, &WeaponFacts { item_id, ..Default::default() }).unwrap().slot(1).unwrap()
    };
    for item in [7628, 7655, 55309] {
        assert_eq!(skill(35, item).damage[4], 6143, "item {item}");
    }
    for item in [7627, 6900, 6901, 37314, 37316] {
        assert_eq!(skill(35, item).damage[4], 4732, "item {item}");
    }
    assert_eq!(skill(35, 13656).name_id, 5101079, "the scaling bow keeps Sniper Shot");
    assert_eq!(skill(2, 55310).damage[4], 13876, "Torque Burst Blade");
    assert_eq!(skill(11, 55570).name_id, 420186, "Medic Torque Trasher keeps Triage");
}

#[test]
fn forged_scalpel_uses_vitals_and_injure_hits_nearby_opponents_on_both_sides() {
    let t = table();
    let weapon = WeaponFacts { item_id: 910211, ..Default::default() };
    let kit = t.kit_for(11, &weapon).unwrap();
    assert_eq!(kit.slot(1).unwrap().name_id, 3810, "Target Vitals, not Triage");
    let enemies = [body(100, 0.0, 2.0), body(101, 0.0, -3.0), body(102, 0.0, 9.0)];
    let targets = Targets { selected: Some(100), enemies: &enemies, allies: &[] };
    let tier = t.tier(11, 20, &weapon);
    let strike = resolve(kit, 0, &caster(11, 20, tier, 1000), &targets).unwrap();
    assert_eq!(strike.hits, [(100, 254), (101, 254)]);
}

#[test]
fn the_tier_is_the_weapons_power_capped_by_the_level() {
    let t = table();
    let (strong, power) = item_of("ninja/hidden_strike+fan_of_blades");
    assert_eq!(power, 5);
    let strong = WeaponFacts { item_id: strong, ..Default::default() };
    for (level, tier) in [(1, 1), (3, 1), (4, 2), (8, 3), (12, 4), (16, 5), (20, 5)] {
        assert_eq!(t.tier(2, level, &strong), tier, "a Power 5 weapon at level {level}");
        assert_eq!(t.tier(2, level, &default_weapon()), tier, "the starter weapon follows the level");
    }
    let weak = WeaponFacts { item_id: 1, name: String::new(), power: 1, ..Default::default() };
    assert_eq!(t.tier(2, 20, &weak), 1, "a Power 1 weapon stays tier 1 at level 20");
}

#[test]
fn the_third_ability_needs_the_weapon_and_level_twenty() {
    let t = table();
    let third = usize::from(t.slots.third);
    assert_eq!(third, 3);
    let f = Fixture::new(100_000, 0, false);
    for (job, name, skill) in [
        (35, 442436, 5101079), (43, 442437, 5101085), (11, 442438, 5101089),
        (2, 442439, 5101093), (32, 442440, 5101097), (12, 442441, 5101105),
    ] {
        let mut weapon = WeaponFacts { item_text: [name, name + 6], ..Default::default() };
        assert!(t.bar(job, 19, &weapon).slots[third].is_none());
        let bar = t.bar(job, 20, &weapon);
        assert_eq!(bar.slots[third].as_ref().map(|s| s.name_id), Some(skill));
        assert!(bar.slots[2].is_none(), "power-up slot");
        for level in [19, 20] {
            let mut e = f.load(job as i32, level);
            e.equip_weapon(job as i32, weapon.clone());
            let out = e.cast_slot(third as u8, 101, [0.0; 3], job as i32, 1000).unwrap();
            if level == 19 {
                assert_eq!(refusal(&out), Some(286));
            } else {
                let id = bar.slots[third].as_ref().unwrap().ability_id;
                assert_eq!(out.replies[0], wire::cast(1, 1, id), "job {job}");
            }
        }
        if job == 43 {
            assert_eq!(bar.slots[1].as_ref().map(|s| s.name_id), Some(5101083), "Awakened Leg Sweep");
            weapon.item_id = 75059;
            assert!(t.bar(job, 20, &weapon).slots[third].is_none(), "explicit Atlas Hammer wins");
            weapon.item_id = 0;
        }
        let other = if job == 43 { 35 } else { 43 };
        assert!(t.bar(other, 20, &weapon).slots[third].is_none());
        weapon.item_text[1] = 0;
        assert!(t.bar(job, 20, &weapon).slots[third].is_none(), "a name alone cannot unlock it");
        assert!(t.bar(job, 20, &default_weapon()).slots[third].is_none());
    }
}

#[test]
fn single_target_basics_hit_only_the_selected_enemy_or_the_nearest() {
    let enemies = [body(100, 0.0, 2.0), body(101, 0.0, 3.0), body(102, 0.0, -1.0)];
    for id in ["brawler/glancing_blow+leg_sweep", "brawler/wallop+ready_to_rumble"] {
        for (selected, expected) in [(None, 102), (Some(101), 101)] {
            let targets = Targets { selected, enemies: &enemies, allies: &[] };
            let hit = resolve(kit(id), 0, &caster(43, 1, 1, 5), &targets).unwrap();
            assert_eq!(hit.primary, Some(expected));
            assert_eq!(hit.hits.iter().map(|h| h.0).collect::<Vec<_>>(), [expected]);
        }
    }
}

#[test]
fn cheapshot_hammer_wild_swing_hits_the_front_pack_without_spending_energy() {
    let mut brawler = caster(43, 10, 3, 5);
    brawler.heading = [0.0, 0.0, 1.0];
    brawler.energy = 0;
    let enemies = [body(100, 0.0, 2.0), body(101, 2.0, 3.0), body(102, 0.0, -1.0), body(103, 0.0, 7.0)];
    let targets = Targets { selected: Some(100), enemies: &enemies, allies: &[] };
    let hit = resolve(kit("brawler/wild_swing+sucker_punch"), 0, &brawler, &targets).unwrap();
    assert_eq!(hit.hits, [(100, 776), (101, 776)]);
}

#[test]
fn a_cone_hits_what_is_in_front_up_to_its_cap() {
    let k = kit("brawler/wild_swing+sucker_punch");
    let Shape::Front { cone_deg, targets: cap } = k.slot(1).unwrap().shape else {
        panic!("Sucker Punch is frontal");
    };
    assert_eq!((cone_deg, cap), (120.0, 5));
    let enemies = [body(100, 0.0, 3.0), body(101, 2.0, 3.0), body(102, 0.0, -3.0), body(103, 4.9, 0.5), body(104, 0.0, 16.0)];
    let targets = Targets { selected: Some(100), enemies: &enemies, allies: &[] };
    let strike = resolve(k, 1, &caster(43, 1, 1, 5), &targets).unwrap();
    let hit: Vec<u64> = strike.hits.iter().map(|h| h.0).collect();
    assert_eq!(hit, [100, 101], "behind, beside and out of reach are missed");
    assert_eq!(strike.primary, Some(100));
    let crowd: Vec<Body> = (0..9).map(|i| body(100 + i, (i as f32 - 4.0) * 0.3, 3.0)).collect();
    let targets = Targets { selected: Some(104), enemies: &crowd, allies: &[] };
    let strike = resolve(k, 1, &caster(43, 1, 1, 5), &targets).unwrap();
    assert_eq!(strike.hits.len(), 5, "target cap");
    assert_eq!(strike.hits[0].0, 104, "the selected enemy is hit first");
    // A heading given by the caller is used instead of the line to the target.
    let mut turned = caster(43, 1, 1, 5);
    turned.heading = [0.0, 0.0, -1.0];
    let targets = Targets { selected: None, enemies: &enemies, allies: &[] };
    let hit: Vec<u64> = resolve(k, 1, &turned, &targets).unwrap().hits.iter().map(|h| h.0).collect();
    assert_eq!(hit, [102]);
}

#[test]
fn a_radius_hits_around_the_caster() {
    let k = kit("warrior/sweeping_slash+spinning_attack");
    assert_eq!(k.slot(1).unwrap().shape, Shape::Circle { radius: 6.0, targets: 5 });
    let enemies = [body(100, 0.0, 5.9), body(101, -3.0, -3.0), body(102, 0.0, 6.2)];
    let targets = Targets { selected: None, enemies: &enemies, allies: &[] };
    let hit = resolve(k, 0, &caster(32, 1, 1, 5), &targets).unwrap();
    assert_eq!(hit.hits, [(101, hit.hits[0].1)], "only the nearest on a basic");
    // Spinning Attack: three hits on each.
    let strike = resolve(k, 1, &caster(32, 1, 1, 5), &targets).unwrap();
    assert_eq!(strike.hits.len(), 6);
    let around = kit("brawler/glancing_blow+leg_sweep").slot(1).unwrap();
    assert_eq!(around.shape, Shape::Circle { radius: 8.0, targets: 8 });
}

#[test]
fn a_chain_jumps_enemy_to_enemy_without_repeats() {
    let k = kit("archer/cover_fire+ricochet");
    assert_eq!(k.slot(1).unwrap().shape, Shape::Chain { jumps: 3, jump_range: 8.0 });
    let line: Vec<Body> = (0..6).map(|i| body(100 + i, 0.0, 10.0 + 7.0 * i as f32)).collect();
    let targets = Targets { selected: Some(100), enemies: &line, allies: &[] };
    let hit: Vec<u64> = resolve(k, 1, &caster(35, 20, 5, 5), &targets).unwrap().hits.iter().map(|h| h.0).collect();
    assert_eq!(hit, [100, 101, 102, 103], "the target and three jumps");
    let gap = [body(100, 0.0, 10.0), body(101, 0.0, 19.0)];
    let targets = Targets { selected: Some(100), enemies: &gap, allies: &[] };
    assert_eq!(resolve(k, 1, &caster(35, 20, 5, 5), &targets).unwrap().hits.len(), 1, "9 m is too far to jump");
}

#[test]
fn an_area_lands_around_the_target() {
    let k = kit("archer/charged_shot+explosive_shot");
    assert_eq!(k.slot(1).unwrap().shape, Shape::AtTarget { radius: 5.0, targets: 5 });
    let enemies = [body(100, 0.0, 12.0), body(101, 3.0, 12.0), body(102, 0.0, 2.0), body(103, 0.0, 17.5)];
    let targets = Targets { selected: Some(100), enemies: &enemies, allies: &[] };
    let hit: Vec<u64> = resolve(k, 1, &caster(35, 4, 2, 5), &targets).unwrap().hits.iter().map(|h| h.0).collect();
    assert_eq!(hit, [100, 101], "the one beside the caster and the one 5.5 m behind the target are missed");
    // The single-target basic takes the nearest enemy when the client names none.
    let targets = Targets { selected: None, enemies: &enemies, allies: &[] };
    assert_eq!(resolve(k, 0, &caster(35, 4, 2, 5), &targets).unwrap().hits, [(102, 444)]);
}

#[test]
fn refusals_use_the_clients_strings() {
    let k = kit("ninja/flame_flash+dragonstrike");
    let enemies = [body(100, 0.0, 3.0)];
    let near = Targets { selected: None, enemies: &enemies, allies: &[] };
    let mut tired = caster(2, 1, 1, 5);
    tired.energy = 99;
    assert_eq!(resolve(k, 1, &tired, &near).unwrap_err(), 285, "not enough energy");
    assert!(resolve(k, 0, &tired, &near).is_ok(), "the basic is free");
    assert_eq!(resolve(k, 3, &caster(2, 20, 5, 5), &near).unwrap_err(), 286, "an empty slot");
    let nobody = Targets { selected: None, enemies: &[], allies: &[] };
    assert_eq!(resolve(k, 0, &caster(2, 1, 1, 5), &nobody).unwrap_err(), 288, "no target");
    let far = [body(100, 0.0, 3.0), body(101, 0.0, 40.0)];
    let chosen = Targets { selected: Some(101), enemies: &far, allies: &[] };
    assert_eq!(resolve(k, 0, &caster(2, 1, 1, 5), &chosen).unwrap_err(), 288, "a chosen enemy out of reach");
    let dead = [Body { health: 0, ..body(100, 0.0, 3.0) }, body(101, 0.0, 1.0)];
    let dead = Targets { selected: Some(100), enemies: &dead, allies: &[] };
    assert_eq!(resolve(k, 0, &caster(2, 1, 1, 5), &dead).unwrap_err(), 288);
}

#[test]
fn riders_heals_and_buffs_land_where_the_tooltip_says() {
    let enemies = [body(100, 0.0, 3.0), body(101, 1.0, 3.0)];
    let allies = [body(1, 0.0, 0.0), body(2, 5.0, 0.0), body(3, 40.0, 0.0)];
    let targets = Targets { selected: None, enemies: &enemies, allies: &allies };
    // "Sometimes stuns": the reconstructed 15 %, rolled per target from the cast itself.
    let ninja = kit("ninja/flame_flash+dragonstrike");
    let stuns: usize = (0..2000)
        .map(|t| resolve(ninja, 0, &caster(2, 1, 1, t * 650), &targets).unwrap().statuses.len())
        .sum();
    assert!((480..=720).contains(&stuns), "about 15 % of 4000 victim rolls, got {stuns}");
    let again = |t| resolve(ninja, 0, &caster(2, 1, 1, t), &targets).unwrap();
    assert_eq!(again(777), again(777), "the same cast resolves the same way");
    // Leg Sweep always knocks down everyone it hits.
    let sweep = resolve(kit("brawler/glancing_blow+leg_sweep"), 1, &caster(43, 4, 2, 5), &targets).unwrap();
    assert_eq!(sweep.hits, [(100, 1554), (101, 1554)]);
    assert_eq!(sweep.statuses, [(100, "knock_down".into(), 2000), (101, "knock_down".into(), 2000)]);
    // Triage heals the caster and the group member in range, not the one 40 m away.
    let triage = resolve(kit("medic/incision+triage"), 1, &caster(11, 1, 1, 5), &targets).unwrap();
    assert_eq!(triage.heals, [(1, 254), (2, 254)]);
    assert_eq!(triage.group_heal, 254);
    assert_eq!(triage.hits.len(), 2, "and still strikes");
    // Ready to Rumble raises the caster's damage; Warcry the whole group's.
    let rumble = resolve(kit("brawler/wallop+ready_to_rumble"), 1, &caster(43, 1, 1, 5), &targets).unwrap();
    assert!(rumble.statuses.contains(&(1, "damage_up".into(), 10_000)));
    let warcry = resolve(kit("warrior/dual_strike+warcry"), 1, &caster(32, 4, 2, 5), &targets).unwrap();
    assert!(warcry.statuses.contains(&(1, "damage_up".into(), 10_000)) && warcry.statuses.contains(&(2, "damage_up".into(), 10_000)));
    assert!(!warcry.statuses.iter().any(|s| s.0 == 3));
    // A buff needs no enemy; a summon neither.
    let nobody = Targets { selected: None, enemies: &[], allies: &allies };
    let nurse = resolve(kit("medic/assist+nurse"), 1, &caster(11, 4, 2, 5), &nobody).unwrap();
    assert_eq!(nurse.summon, Some((2, 15_000, 444, 2000)));
    // Burning Slash burns for 6 s; Ninja's Purge hits burning targets again.
    let forged = kit("ninja/burning_slash+ninja_s_purge");
    let slash = resolve(forged, 0, &caster(2, 16, 5, 5), &targets).unwrap();
    assert_eq!((slash.hits[0].1, slash.dots[0].damage, slash.dots[0].every_ms, slash.dots[0].ms), (1304, 711, 3000, 6000));
    // Promise helps the group in range, not just its caster; the attack hits both opponents.
    let promise = kit("medic/revitalizing_slice+medic_s_promise");
    let aid = resolve(promise, 1, &caster(11, 16, 5, 5), &targets).unwrap();
    assert_eq!(aid.heals, [(1, 3083), (2, 3083)]);
    assert_eq!(aid.hits, [(100, 3083), (101, 3083)]);
    assert_eq!(aid.group_heal, 3083);
    // Concussive Blast splashes around the selected opponent, not the Wizard.
    let line = [body(100, 0.0, 1.0), body(101, 0.0, 9.0), body(102, 0.0, 11.0)];
    let far = Targets { selected: Some(101), enemies: &line, allies: &[] };
    let wand = kit("wizard/concussive_blast+wizard_s_cunning");
    let blast = resolve(wand, 0, &caster(12, 16, 5, 5), &far).unwrap();
    assert_eq!(blast.hits, [(101, 1779), (102, 1779)]);
    let purge = resolve(forged, 1, &caster(2, 16, 5, 5), &targets).unwrap();
    assert_eq!(purge.conditional, [(100, "burn".into(), 7471), (101, "burn".into(), 7471)]);
    // Perfect Shot adds 1186 against a lone target only.
    let perfect = kit("archer/perfect_shot+archer_s_advantage");
    assert_eq!(resolve(perfect, 0, &caster(35, 16, 5, 5), &targets).unwrap().hits, [(100, 2372), (101, 2372)]);
    let lone = Targets { selected: None, enemies: &enemies[..1], allies: &allies };
    assert_eq!(resolve(perfect, 0, &caster(35, 16, 5, 5), &lone).unwrap().hits, [(100, 2372), (100, 1186)]);
}

#[test]
fn the_loader_refuses_broken_tables() {
    let good: Value = serde_json::from_slice(&std::fs::read(shipped("weapon_kits.json")).unwrap()).unwrap();
    let parse = |change: &dyn Fn(&mut Value)| {
        let mut content = good.clone();
        change(&mut content);
        KitTable::parse(&serde_json::to_vec(&content).unwrap(), StatusTable::builtin())
    };
    assert!(parse(&|_| {}).is_ok());
    assert!(parse(&|c| c["abilities"]["flame_flash"]["riders"][0]["status"] = "dizzy".into()).is_err(), "unknown status");
    assert!(parse(&|c| c["abilities"]["zap"]["ability_id"] = c["abilities"]["chill"]["ability_id"].clone()).is_err(), "duplicate id");
    assert!(parse(&|c| c["abilities"]["zap"]["class"] = "basic_huge".into()).is_err(), "unknown class");
    assert!(parse(&|c| c["abilities"]["zap"]["shape"] = "spiral".into()).is_err(), "unknown shape");
    assert!(parse(&|c| c["weapons"]["default"]["2"] = "medic/incision+triage".into()).is_err(), "another job's kit");
    assert!(parse(&|c| c["kits"]["ninja/flame_flash+dragonstrike"]["super"] = "zap".into()).is_err(), "a basic as a super");
    assert!(parse(&|c| c["kits"]["medic/incision+triage"]["items"]["1"] = c["kits"]["wizard/zap+lightning_blast"]["items"]["1"].clone()).is_err(), "an item in two kits");
    assert!(parse(&|c| c["classes"]["basic_plain"]["tier_damage"][0] = 0.into()).is_err());
    assert!(parse(&|c| c["abilities"]["ember_arrow"]["wire"] = "".into()).is_err());
    assert!(parse(&|c| c["schema_version"] = 2.into()).is_err());
    assert!(parse(&|c| c["traits"]["2"][0]["on"] = "sneeze".into()).is_err(), "unknown trait trigger");
    // Without the kit file the engine keeps its older job skills.
    let f = Fixture::new(10_000, 0, false);
    std::fs::remove_file(f.0.join("weapon_kits.json")).unwrap();
    let mut e = f.load(2, 1);
    assert!(!e.kits_live());
    assert_eq!(refusal(&e.cast_slot(1, 100, [0.0; 3], 2, 0).unwrap()), Some(286));
}

#[test]
fn self_addressed_basic_honours_a_click_over_a_nearer_enemy_until_defeat() {
    let f = Fixture::new(1, 0, false);
    // Incision is single-target; Flame Flash now hits all enemies in its cone.
    let mut e = f.load(11, 1);
    let at = [0.0; 3];
    let click = [vec![26, 0, 8, 0], 102_u64.to_le_bytes().to_vec(), vec![0]].concat();
    e.handle(&click, 1, at, 11, 900).unwrap();
    // In 234635Z the client named the Tunnel on click, but sent the avatar on key 1.
    for (now, target, expected) in [(1000, 100, 100), (1700, 1, 102), (2400, 1, 101)] {
        let out = e.cast_slot(0, target, at, 11, now).unwrap();
        let hits = kit_fixture::hits(&out);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, expected);
        assert_eq!(out.kills[0].guid, expected);
    }
}

/// The engine's hit path: slot 0 lands the kit's basic on the tier ladder, once per 650 ms.
#[test]
fn the_basic_lands_the_ladder_once_per_650_ms() {
    let f = Fixture::new(100_000, 0, false);
    for (job, level, hit) in [(2, 1, 279), (2, 14, 1492), (43, 4, 444), (35, 1, 279), (32, 8, 853), (12, 12, 1492), (11, 1, 279)] {
        let mut e = f.load(job, level);
        assert!(e.kits_live());
        let out = e.attack(101, [0.0; 3], job, 0, 1000).unwrap();
        let landed = dealt(&out);
        let expected = if matches!(job, 2 | 35) { 3 } else { 1 };
        assert_eq!(landed.len(), expected, "job {job}: one hit per victim");
        let unique: std::collections::BTreeSet<_> = kit_fixture::hits(&out).iter().map(|h| h.1).collect();
        assert_eq!(unique.len(), expected, "job {job}: no duplicate victims");
        for damage in landed {
            assert!(damage == hit || damage == hit * 3 / 2, "job {job} level {level}: {damage} is {hit} or its critical");
        }
        assert!(dealt(&e.attack(101, [0.0; 3], job, 0, 1649).unwrap()).is_empty(), "the gate is silent");
        assert!(refusal(&e.attack(101, [0.0; 3], job, 0, 1649).unwrap()).is_none());
        assert!(!dealt(&e.attack(101, [0.0; 3], job, 0, 1650).unwrap()).is_empty(), "650 ms later it lands");
    }
}

#[test]
fn a_super_costs_100_and_energy_returns_at_4_a_second() {
    let f = Fixture::new(100_000, 0, false);
    let mut e = f.load(2, 1);
    let out = e.cast_slot(1, 101, [0.0; 3], 2, 1000).unwrap();
    assert_eq!(energy(&out), Some(0), "Dragonstrike spends the whole bar");
    assert!(dealt(&out).iter().all(|d| *d == 1143 || *d == 1143 * 3 / 2) && dealt(&out).len() == 3);
    assert_eq!(refusal(&e.cast_slot(1, 101, [0.0; 3], 2, 1500).unwrap()), Some(287), "not ready inside its recast");
    assert_eq!(refusal(&e.cast_slot(1, 101, [0.0; 3], 2, 2100).unwrap()), Some(285), "then not enough energy");
    let mut seen = Vec::new();
    for t in (1000..=27_000).step_by(250) {
        seen.extend(energy(&e.tick([0.0; 3], 2, t).unwrap()));
    }
    assert_eq!(seen.len(), 25, "one step a second");
    assert!(seen.windows(2).all(|w| w[1] - w[0] == 4), "{seen:?}");
    assert_eq!(seen.last(), Some(&100));
    assert!(refusal(&e.cast_slot(1, 101, [0.0; 3], 2, 27_100).unwrap()).is_none());
    // An empty slot and a locked third ability are refused, not ignored.
    assert_eq!(refusal(&e.cast_slot(3, 101, [0.0; 3], 2, 27_200).unwrap()), Some(286));
    let mut e = f.load(2, 1);
    let far = e.cast_slot(1, 101, [500.0, 0.0, 500.0], 2, 1000).unwrap();
    assert_eq!((refusal(&far), far.feedback.as_deref()), (None, Some(CLOSER)), "nothing in reach");
    assert_eq!(energy(&e.cast_slot(1, 101, [0.0; 3], 2, 1100).unwrap()), Some(0), "and a refusal spent nothing");
}

/// What a chosen enemy out of reach is answered with; 288 says "You need to choose a target!".
const CLOSER: &str = "Move closer to attack.";

#[test]
fn bow_circles_reach_ten_metres_and_beyond_that_ask_for_a_step_closer() {
    let f = Fixture::new(100_000, 0, false);
    for item_id in [6863, 75029] {
        for (metres, lands) in [(9.0, true), (14.0, false)] {
            let mut e = f.load(35, 20);
            e.equip_weapon(35, WeaponFacts { item_id, power: 4, ..Default::default() });
            let out = e.cast_slot(1, 101, [0.0, 0.0, 2.0 - metres], 35, 1000).unwrap();
            assert_eq!(kit_fixture::hits(&out).iter().any(|h| h.1 == 101), lands, "{item_id} at {metres} m");
            assert_eq!(out.feedback.as_deref(), (!lands).then_some(CLOSER));
            assert_eq!((refusal(&out), energy(&out)), (None, lands.then_some(0)));
        }
    }
}

/// The client never ends these looping effects: without a lifetime (bytes 28..32) Volley's arrows
/// rained on for minutes, also in the next battle.
#[test]
fn a_cast_ends_its_looping_effect() {
    let f = Fixture::new(100_000, 0, false);
    for (job, kit, bursts) in [(35, "archer/barrage+volley", 1), (12, "wizard/shock+chain_lightning", 3)] {
        let mut e = f.load(job, 20);
        let skill = kit.split_once('+').unwrap().1;
        let (item_id, _) = item_of(kit);
        e.equip_weapon(job, WeaponFacts { item_id, ..Default::default() });
        let out = e.cast_slot(1, 101, [0.0; 3], job, 1000).unwrap();
        let effect = table().ability(skill).unwrap().effect;
        let sent: Vec<_> = out.replies.iter()
            .filter(|p| p.starts_with(&[35, 0, 16, 0]) && p[20..24] == effect.to_le_bytes())
            .map(|p| u32::from_le_bytes(p[28..32].try_into().unwrap()))
            .collect();
        assert!(sent.len() == bursts && sent.iter().all(|ms| (1_000..=5_000).contains(ms)), "{skill}: {sent:?}");
    }
}

/// Every victim of a cast shows one impact: the cast's own, or else the flash of the 32/7. A
/// critical and a knockout keep their own flash beside the cast's impact.
#[test]
fn a_hit_shows_one_impact_on_its_victim() {
    let f = Fixture::new(100_000, 0, false);
    std::fs::copy(shipped("combat_wire.json"), f.0.join("combat_wire.json")).unwrap();
    let id = |p: &[u8], at: usize| i32::from_le_bytes(p[at..at + 4].try_into().unwrap());
    for (job, kit, slot, launch, own) in [
        (35, "archer/ember_arrow+firebomb", 0, Some(5415), None), // the launch carries it
        (2, "ninja/flame_flash+dragonstrike", 1, None, Some(16186)), // the ability plays it
        (11, "medic/incision+triage", 0, None, None),             // nothing else shows
    ] {
        let mut e = f.load(job, 20);
        let (item_id, _) = item_of(kit);
        e.equip_weapon(job, WeaponFacts { item_id, ..Default::default() });
        let out = e.cast_slot(slot, 101, [0.0; 3], job, 1000).unwrap();
        let of = |head: [u8; 4]| out.replies.iter().filter(move |p| p.starts_with(&head));
        let landing = of([36, 0, 4, 0]).next().map(|p| id(p, 16 + 32 * id(p, 12) as usize + 26));
        assert_eq!(landing, launch, "{kit}");
        assert!(slot == 0 && launch.is_none() || kit_fixture::hits(&out).len() > 1, "{kit}: several victims");
        for hit in of([32, 0, 7, 0]) {
            let played = of([35, 0, 16, 0]).filter(|p| p[4..12] == hit[20..28] && Some(id(p, 20)) == own).count();
            assert_eq!(played, usize::from(own.is_some()), "{kit}");
            let critical = hit[40] == 1;
            assert_eq!(id(hit, 36) == 0, !critical && (launch.is_some() || own.is_some()), "{kit}: the flash only fills in");
        }
        let weak = Fixture::new(1, 0, false);
        std::fs::copy(shipped("combat_wire.json"), weak.0.join("combat_wire.json")).unwrap();
        let mut e = weak.load(job, 20);
        e.equip_weapon(job, WeaponFacts { item_id, ..Default::default() });
        let out = e.cast_slot(slot, 101, [0.0; 3], job, 1000).unwrap();
        let hits: Vec<_> = out.replies.iter().filter(|p| p.starts_with(&[32, 0, 7, 0])).collect();
        assert!(!hits.is_empty() && hits.iter().all(|p| id(p, 36) == 5631), "{kit}: a knockout shows");
    }
}

#[test]
fn wizard_circles_refuse_a_distant_target_without_spending_the_nearby_cast() {
    let f = Fixture::new(100_000, 0, false);
    f.patch("field_enemies.json", |data| {
        data["enemies"][2]["position"][2] = 40.into();
    });
    for (item_id, skill) in [(75154, "firestorm"), (75179, "mass_transfigure")] {
        let mut e = f.load(12, 16);
        e.equip_weapon(12, WeaponFacts { item_id, ..Default::default() });
        let far = e.cast_slot(1, 102, [0.; 3], 12, 1000).unwrap();
        assert_eq!((refusal(&far), far.feedback.as_deref()), (None, Some(CLOSER)));
        assert!(dealt(&far).is_empty() && far.abilities_used.is_empty());
        let cast = e.cast_slot(1, 100, [0.; 3], 12, 1000).unwrap();
        assert_eq!(energy(&cast), Some(0));
        assert_eq!(cast.abilities_used[0].0, table().ability(skill).unwrap().ability_id);
        let victims: std::collections::BTreeSet<_> = kit_fixture::hits(&cast).iter().map(|h| h.1).collect();
        assert_eq!(victims, [100, 101].into_iter().collect());
        if skill == "mass_transfigure" {
            assert!(e.has_status(100, "transfigure", 1000));
            assert!(!e.has_status(102, "transfigure", 1000));
        }
    }
}

#[test]
fn forged_challenge_heals_only_after_surviving_the_taunt() {
    let f = Fixture::new(100_000, 0, false);
    let mut engine = f.load(43, 20);
    engine.equip_weapon(43, WeaponFacts { item_id: 910201, ..Default::default() });
    let skill = table().ability("brawler_s_challenge").unwrap();
    let window = u64::from(skill.riders.iter().find(|r| r.status == "taunt").unwrap().ms);
    let due = 1_000 + window;
    let at = [0.; 3];
    let hurt = engine.player_health().1 / 2;
    engine.receive_arena_damage(hurt, 900);
    let before = engine.player_health();
    let out = engine.cast_slot(1, 100, at, 43, 1_000).unwrap();
    assert!(!dealt(&out).is_empty());
    assert!(engine.has_status(100, "taunt", due - 1));
    assert_eq!(engine.player_health(), before, "no up-front heal");

    let mut knocked_out = engine.clone();
    knocked_out.receive_arena_damage(u32::MAX, 1_100);
    assert_eq!(knocked_out.player_health().0, 0);
    knocked_out.heal_full();
    knocked_out.receive_arena_damage(hurt, 1_200);
    let mut switched = engine.clone();
    switched.set_player_job(11, 20);
    switched.set_player_job(43, 20);
    let healed = |out: &osfr_tools::encounter::EncounterOutcome| {
        out.replies.iter().filter(|p| p.starts_with(&[35, 0, 35, 0])
            && p[4..12] == 1u64.to_le_bytes() && p[12..20] == 1u64.to_le_bytes()).count()
    };
    assert_eq!(healed(&engine.tick(at, 43, due - 100).unwrap()), 0);
    let hp = engine.player_health().0;
    assert_eq!(healed(&engine.tick(at, 43, due).unwrap()), 1);
    assert_eq!(engine.player_health().0, (hp + 4_750).min(before.1));
    for mut other in [engine, knocked_out, switched] {
        assert_eq!(healed(&other.tick(at, 43, due + 500).unwrap()), 0);
    }
}

#[test]
fn helpers_keep_their_cast_origin_and_lifetime_but_not_an_inactive_job() {
    let f = Fixture::new(100_000, 0, false);
    for (profile, item_id) in [(11, 75064), (2, 75100)] {
        let mut e = f.load(profile, 8);
        e.equip_weapon(profile, WeaponFacts { item_id, ..Default::default() });
        let cast = e.cast_slot(1, 0, [0.; 3], profile, 1000).unwrap();
        assert_eq!(energy(&cast), Some(0));
        assert!(dealt(&cast).is_empty());
        // A rejected basic cannot redirect the pending helpers.
        assert!(e.cast_slot(0, 999, [100.; 3], profile, 2000).unwrap().replies.is_empty());
        assert!(dealt(&e.tick([0.; 3], profile, 2900).unwrap()).is_empty());
        let first = kit_fixture::hits(&e.tick([0.; 3], profile, 3000).unwrap());
        assert_eq!(first.iter().map(|h| h.1).collect::<Vec<_>>(), [101, 100]);
        let mut switched = e.clone();
        switched.set_player_job(43, 8);
        assert_eq!(refusal(&switched.cast_slot(1, 0, [0.; 3], profile, 5000).unwrap()), Some(286));
        assert!(dealt(&switched.tick([0.; 3], 43, 5000).unwrap()).is_empty());
        // A late tick catches up only the six remaining pairs in the 15 s window.
        assert_eq!(dealt(&e.tick([0.; 3], profile, 18000).unwrap()).len(), 12);
        assert!(dealt(&e.tick([0.; 3], profile, 20000).unwrap()).is_empty());
    }
}

#[test]
fn firebomb_triples_damage_not_rings_energy_or_kill_credit() {
    let weapon = WeaponFacts { item_id: 75029, power: 5, ..Default::default() };
    let f = Fixture::new(100_000, 0, false);
    let mut e = f.load(35, 16);
    e.equip_weapon(35, weapon.clone());
    let out = e.cast_slot(1, 101, [0.; 3], 35, 1000).unwrap();
    let hits = kit_fixture::hits(&out);
    let effects: Vec<_> = out.replies.iter().filter(|p| p.starts_with(&[35, 0, 16, 0]))
        .map(|p| (u64::from_le_bytes(p[4..12].try_into().unwrap()), i32::from_le_bytes(p[20..24].try_into().unwrap())))
        .collect();
    assert_eq!(effects.len(), 4);
    assert!(effects.contains(&(1, 16118)), "one MIRV at the Archer");
    for guid in 100..103 {
        assert!(effects.contains(&(guid, 15377)), "one ring at {guid}");
        assert_eq!(hits.iter().filter(|h| h.1 == guid).count(), 3);
    }
    assert!(out.replies.contains(&wire::animation(1, 1051111, false)));
    assert_eq!(energy(&out), Some(0));
    assert_eq!(out.abilities_used, [(62542, Some(400)), (62019, Some(400))]);
    let weak = Fixture::new(1, 0, false);
    let mut e = weak.load(35, 16);
    e.equip_weapon(35, weapon);
    let out = e.cast_slot(1, 101, [0.; 3], 35, 1000).unwrap();
    assert_eq!(out.kills.len(), 3);
    assert_eq!(kit_fixture::hits(&out).len(), 3, "no repeat hit on a fallen target");
}

#[test]
fn casts_and_kills_name_the_ability() {
    let f = Fixture::new(1, 0, false);
    let mut e = f.load(35, 1);
    let volley = table().ability("volley").unwrap().ability_id;
    let barrage = table().ability("barrage").unwrap().ability_id;
    let out = e.cast_slot(1, 100, [0.0; 3], 35, 1000).unwrap();
    // Our id, and the 2009 skill id quest 3010011 still names.
    assert_eq!(out.abilities_used, [(volley, Some(400)), (62019, Some(400))]);
    assert!(out.facts.contains(&FightFact::Used { ability: volley, on_kind: Some(400) }));
    assert!(out.facts.contains(&FightFact::Used { ability: 62019, on_kind: Some(400) }));
    assert_eq!(out.kills.len(), 3, "Volley fells the three weak enemies");
    assert!(out.kills.iter().all(|k| k.ability == Some(volley) && k.kind == 400 && k.job == 35));
    let mut e = f.load(35, 1);
    let out = e.attack(100, [0.0; 3], 35, 0, 1000).unwrap();
    assert!(!out.kills.is_empty() && out.kills.iter().all(|k| k.ability == Some(barrage)));
    assert_eq!(out.abilities_used, [(barrage, Some(400))]);
}

#[test]
fn the_engine_casts_the_equipped_weapons_kit() {
    let f = Fixture::new(100_000, 0, false);
    let mut e = f.load(2, 20);
    assert_eq!(e.kit_of(2).unwrap().0.id, "ninja/flame_flash+dragonstrike");
    // The Blade of 1000 Storms, not the lower-tier Training Sword from the same family.
    e.equip_weapon(2, WeaponFacts { item_id: 75093, ..Default::default() });
    let (k, tier) = e.kit_of(2).unwrap();
    assert_eq!((k.id.as_str(), tier), ("ninja/lightning_strike+1000_storms", 2), "a Power 2 weapon at level 20");
    let out = e.attack(100, [0.0; 3], 2, 0, 1000).unwrap();
    assert_eq!(out.abilities_used[0].0, table().ability("lightning_strike").unwrap().ability_id);
    assert_eq!(dealt(&out).len(), 1, "Lightning Strike is single target");
    // 444 at Power 2, and the level-15 trait Ninja's Grace adds 5 %.
    assert!(matches!(dealt(&out)[0], 466 | 699), "{:?}", dealt(&out));
    // Another job's weapon record does not leak across a job switch.
    e.set_player_job(43, 20);
    assert_eq!(e.kit_of(43).unwrap().0.id, "brawler/glancing_blow+leg_sweep");
}

#[test]
fn captured_cast_uses_the_bar_tier_once_not_once_per_damage_roll() {
    let f = Fixture::new(100_000, 0, false);
    std::fs::copy(shipped("combat_wire.json"), f.0.join("combat_wire.json")).unwrap();
    f.patch("field_enemies.json", |v| v["enemies"].as_array_mut().unwrap().truncate(1));
    let mut e = f.load(35, 20);
    let bar = table().bar(35, 20, &default_weapon());
    let out = e.cast_slot(1, 100, [0.0; 3], 35, 1000).unwrap();
    let id = bar.slots[1].as_ref().unwrap().ability_id;
    assert_eq!(out.replies[0], wire::cast(1, 1, id));
    assert_eq!(out.replies[1], e.wire_data().launch("5061", 1, 100).unwrap());
    assert_eq!(dealt(&out).len(), 3);
    assert!(out.replies[2..].iter().all(|p| !matches!(
        p.get(..4),
        Some([36, 0, 3 | 4, 0] | [35, 0, 8, 0])
    )));
    assert_eq!(out.abilities_used[0].0, table().ability("volley").unwrap().ability_id);
    let refused = e.cast_slot(1, 100, [0.0; 3], 35, 1100).unwrap();
    assert_eq!(refusal(&refused), Some(287));
    assert_eq!(refused.replies.len(), 1);

    let mut lower = f.load(2, 12);
    let out = lower.cast_slot(0, 100, [0.0; 3], 2, 1000).unwrap();
    assert_eq!(out.replies[0], wire::cast(1, 1, 4894));
    assert!(!out.replies.iter().any(|p| p.starts_with(&[36, 0, 4, 0])), "no tier-five launch");
}

#[test]
fn ember_arrow_draws_once_and_launches_only_at_the_six_forward_victims() {
    let f = Fixture::new(100_000, 0, false);
    std::fs::copy(shipped("combat_wire.json"), f.0.join("combat_wire.json")).unwrap();
    f.patch("field_enemies.json", |v| {
        let enemies = v["enemies"].as_array_mut().unwrap();
        for (id, x, z) in [(103, -1, 4), (104, 0, 4), (105, 1, 4), (106, 0, -1), (107, 0, 16)] {
            let mut enemy = enemies[1].clone();
            enemy["guid"] = id.into();
            enemy["position"] = serde_json::json!([x, 0, z]);
            enemies.push(enemy);
        }
    });
    let mut e = f.load(35, 16);
    e.equip_weapon(35, WeaponFacts { item_id: 75029, power: 5, ..Default::default() });
    let out = e.cast_slot(0, 104, [0.; 3], 35, 1000).unwrap();
    assert_eq!(out.replies[0], wire::cast(1, 1, 62541), "not Barrage");
    let launch = &out.replies[1];
    assert_eq!(&launch[..4], &[36, 0, 4, 0]);
    assert_eq!(launch[12..16], 6_u32.to_le_bytes());
    let (rows, data) = launch[16..].split_at(6 * 32);
    let targets: Vec<_> = rows.chunks_exact(32)
        .map(|row| u64::from_le_bytes(row[20..28].try_into().unwrap())).collect();
    assert_eq!(targets[0], 104, "lead with selection");
    let hits = kit_fixture::hits(&out);
    for guid in 100..106 {
        assert!(targets.contains(&guid));
        assert!(hits.iter().any(|h| h.1 == guid));
    }
    assert!(hits.iter().all(|h| targets.contains(&h.1)));
    assert_eq!(data[8..12], 1102_i32.to_le_bytes());
    assert_eq!(&data[143..163], b"arrow_projectile.adr");
    assert_eq!(data[70..74], 15479_i32.to_le_bytes());
    assert_eq!(data[200..204], data[70..74]);
    assert_eq!(data[26..30], 5415_i32.to_le_bytes());
    assert_eq!(data[204..208], data[26..30]);
    assert!(!out.replies[2..].iter().any(|p| matches!(p.get(..4),
        Some([36, 0, 3 | 4, 0] | [35, 0, 8 | 16, 0])
    )), "no duplicate draw or loose effects");
}

#[test]
fn dragonstrike_launch_needs_four_distinct_victims_in_aim_order() {
    let f = Fixture::new(100_000, 0, false);
    std::fs::copy(shipped("combat_wire.json"), f.0.join("combat_wire.json")).unwrap();
    let mut e = f.load(2, 20);
    let out = e.cast_slot(1, 102, [0.0; 3], 2, 1000).unwrap();
    assert_eq!(out.replies[0], wire::cast(1, 1, 4899));
    assert_eq!(out.replies[1], wire::animation(1, 1035, false));
    assert!(!out.replies.iter().any(|p| p.starts_with(&[36, 0, 4, 0])));

    f.patch("field_enemies.json", |v| {
        let enemies = v["enemies"].as_array_mut().unwrap();
        let mut fourth = enemies[1].clone();
        fourth["guid"] = 103.into();
        fourth["position"][2] = 4.into();
        enemies.push(fourth);
    });
    let mut e = f.load(2, 20);
    let out = e.cast_slot(1, 102, [0.0; 3], 2, 1000).unwrap();
    let launch = &out.replies[1];
    assert_eq!(&launch[..4], &[36, 0, 4, 0]);
    let targets: Vec<_> = e.wire_data().launches["4899/4"].target_at.iter()
        .map(|&i| u64::from_le_bytes(launch[i..i + 8].try_into().unwrap()))
        .collect();
    assert_eq!(targets, [102, 101, 100, 103]);
    assert_eq!(targets, kit_fixture::hits(&out).iter().map(|h| h.1).collect::<Vec<_>>());
}

#[test]
fn equipped_chain_impacts_follow_the_victims_not_the_wizard() {
    let f = Fixture::new(100_000, 0, false);
    let mut e = f.load(12, 20);
    let (item_id, _) = item_of("wizard/shock+chain_lightning");
    let weapon = WeaponFacts { item_id, ..Default::default() };
    let bar = table().bar(12, 20, &weapon);
    e.equip_weapon(12, weapon);
    let out = e.cast_slot(1, 102, [0.0; 3], 12, 1000).unwrap();
    assert_eq!(out.replies[0], wire::cast(1, 1, bar.slots[1].as_ref().unwrap().ability_id));
    let targets: Vec<_> = out.replies.iter().filter(|p| p.starts_with(&[32, 0, 7, 0]))
        .map(|p| {
            assert_ne!(p[36..40], 16291_i32.to_le_bytes(), "a hit cannot end the endless bolt");
            u64::from_le_bytes(p[20..28].try_into().unwrap())
        })
        .collect();
    assert_eq!(targets, [102, 101, 100]);
    let bolts: Vec<_> = out.replies.iter()
        .filter(|p| p.starts_with(&[35, 0, 16, 0]) && p[20..24] == 16291_i32.to_le_bytes())
        .map(|p| (u64::from_le_bytes(p[4..12].try_into().unwrap()), p[32..44] == [0; 12]))
        .collect();
    assert_eq!(bolts, [(102, true), (101, true), (100, true)], "on the victims, not at a place");
}

#[test]
fn traits_come_with_the_job_level() {
    // Warrior 15, High Morale: one more energy per step.
    let f = Fixture::new(100_000, 0, false);
    let mut e = f.load(32, 15);
    assert_eq!(energy(&e.cast_slot(1, 101, [0.0; 3], 32, 1000).unwrap()), Some(0));
    let mut first = None;
    for t in (1000..=2500).step_by(250) {
        first = first.or(energy(&e.tick([0.0; 3], 32, t).unwrap()));
    }
    assert_eq!(first, Some(5));
    let mut e = f.load(32, 14);
    e.cast_slot(1, 101, [0.0; 3], 32, 1000).unwrap();
    let mut first = None;
    for t in (1000..=2500).step_by(250) {
        first = first.or(energy(&e.tick([0.0; 3], 32, t).unwrap()));
    }
    assert_eq!(first, Some(4), "not before level 15");
    // Medic 20, Recovery: energy for a knockout.
    let weak = Fixture::new(1, 0, false);
    let mut e = weak.load(11, 20);
    let out = e.cast_slot(1, 101, [0.0; 3], 11, 1000).unwrap();
    assert!(out.kills.len() > 1, "Triage should knock out multiple opponents");
    let reward = table().traits(11, 20).find(|t| t.on == "kill").unwrap().energy;
    assert!(reward > 0);
    assert_eq!(energy(&out), Some((reward * out.kills.len() as i32).min(100)), "Recovery per knockout");
    let mut e = weak.load(11, 19);
    assert_eq!(energy(&e.cast_slot(1, 101, [0.0; 3], 11, 1000).unwrap()), Some(0));
    // Archer 5, Precision: 5 % more damage.
    let mut e = f.load(35, 5);
    assert!(dealt(&e.attack(101, [0.0; 3], 35, 0, 1000).unwrap()).iter().all(|d| matches!(*d, 512 | 768)), "488 x 1.05");
}

#[test]
fn pb2_a_medic_group_heal_aimed_at_a_member_goes_out_and_a_hit_aimed_at_one_does_not() {
    // The client sends the selected member's guid with the cast. A group heal treats it as the
    // ally the Medic aims at: the cast lands and the group heal goes out for the host to route.
    let f = Fixture::new(100_000, 0, false);
    let member = 0x0000_0000_0000_0303;
    let mut medic = f.load(11, 1);
    let out = medic.cast_slot(1, member, [0.0; 3], 11, 1000).unwrap();
    assert!(refusal(&out).is_none(), "the cast is not refused");
    assert!(out.group_heal.is_some(), "Triage's group heal goes out");
    // A damage ability aimed at a member is still the forged target it was: nothing happens.
    let mut ninja = f.load(2, 1);
    let out = ninja.cast_slot(1, member, [0.0; 3], 2, 1000).unwrap();
    assert!(out.replies.is_empty() && out.group_heal.is_none() && dealt(&out).is_empty());
}
