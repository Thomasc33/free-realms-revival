//! Vendor stock coverage for the playtest hubs.
//!
//! The pre-T108 runtime baseline was reproduced from `vendors.json`, `stores.json`,
//! and `Inventory::load`: 96 populated vendor records, 96 of them fully grantable,
//! and 1,081 grantable stock rows. The stale T019 note said 62 of 192; that number
//! predates the later ride-vendor additions and does not match the checked catalogue.
//!
//! The six selected hubs include Farmer Wug (client 436188) among the fully
//! grantable `vendors.json` records (T275 made Bordon Cloo a vendor; T372 spawns
//! the ten stocked rows that had no runtime actor; P-vendor-stock reconstructed
//! the stock of 23 more by analogy, (R) per `vendors.json`
//! `provenance.p_vendor_stock`, and gave the undrawn ones a body) and 6 records
//! with nothing a coin shop sells: the Pet Adoption Center building, an
//! aggregate record for anonymous shopkeepers, Edwin (his paintings are T871
//! Station Cash fixtures), Gulsh (no Vaultberry row), Saffron (pets are earned,
//! owner's call) and the Sanctuary Luau host (not a private ticket shop).
//! Every one is enumerated and either stocked or listed as an explicit,
//! evidence-backed exception, so a new vendor or a newly empty window fails here
//! instead of passing silently.
//!
//! The T108 completion target (20 additional fully grantable vendor records,
//! 49 of 59 stocked and 39 reachable) was unmet while the lead's 2026-10-19
//! decision kept stock to retained evidence (`notes/Autopilot/F192.md`). The
//! owner's 2026-11-07 standing order to reconstruct missing server-side data by
//! analogy lifted that limit, so the target test below now runs.

#[path = "common/gateway_vendor.rs"]
mod gateway_vendor;
#[path = "common/vendor_purchase.rs"]
mod vendor_purchase;

use gateway_vendor::{select, vendor_buy_packet};
use osfr_tools::{
    inventory::Inventory,
    npc_interaction::{MerchantWindow, NpcAction, NpcInteraction, NpcSelection},
    world::NpcVisibility,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const SELECTED_HUB_FILES: &[&str] = &[
    "cobblestone_village.json",
    "farnum_farmstead.json",
    "lakeshore.json",
    "sanctuary.json",
    "highroad_junction.json",
    "blackspore_swamp.json",
];

/// Added by T108. Each pair is one name listed twice in the retained wiki
/// revision and two exact catalogue rows with complementary GenderUsage 1/2.
const ADDED_STOCK: &[(u64, i32)] = &[
    (9_500_000_045, 76_427),
    (9_500_000_045, 76_428),
    (9_500_000_071, 76_003),
    (9_500_000_071, 76_004),
    (9_500_000_128, 76_443),
    (9_500_000_128, 76_444),
    (9_500_000_504, 76_387),
    (9_500_000_504, 76_388),
    (9_500_000_602, 76_395),
    (9_500_000_602, 76_396),
    (9_500_000_660, 76_017),
    (9_500_000_660, 76_018),
    (9_500_000_746, 76_411),
    (9_500_000_746, 76_412),
    (9_500_000_787, 76_419),
    (9_500_000_787, 76_420),
    (9_500_000_793, 75_996),
    (9_500_000_793, 75_997),
    (9_500_000_934, 76_403),
    (9_500_000_934, 76_404),
    (9_500_000_972, 75_982),
    (9_500_000_972, 75_983),
];

/// T230 moved the ride stock (54 Seaside and 3 Mysterious Merchant rows) to the Station Cash
/// Marketplace and T275 added Bordon Cloo's 12 recovered cooking-supply rows. This tip recomputes
/// 1,061 grantable rows, so with the T108 20-row addition the floor is exactly 1,061; the content's
/// own coverage block declares `items_with_stores_price` 1,061. Any further stock loss fails here.
const BASELINE_GRANTABLE_STOCK_ROWS: usize = 1_041;
/// The brief's row floor. T108 added 22 rows; this only guards the row-level
/// content, not the completion target (see the selected-hub test below).
const REQUIRED_ADDITIONAL_ROWS: usize = 20;
/// Measured fully grantable vendor records. T230 emptied exactly Delvin and Cragara; T275's
/// recovered Bordon Cloo stock brought the measured count to 96; P-vendor-stock's reconstructed
/// stock (67 vendors, Delvin and Cragara among them) and P-kart-garage's two mechanics brought it
/// to 165. It may be raised with a content change, never lowered silently.
const REPRODUCED_FULLY_GRANTABLE_VENDORS: usize = 165;
/// `NpcVisibility::load` sends every data-backed `legacy_data` row and every
/// renderable `npc_spawns_extra` row. T372 added the ten stocked selected-hub
/// vendor spawns, so the spawned set was 40 (30 stocked, 10 unstocked) and no
/// stocked vendor is left unspawned. T470 drew eight more unstocked vendor-role
/// NPCs at their Sanctuary-main spawns (48: 30 stocked, 18 unstocked). Pin the
/// stocked/unresolved split too, so a placement swap between the two groups
/// cannot keep the total while hiding a reachable-stock regression. L924 gave six
/// more unstocked vendor-role NPCs a body, so the world draws them (54: 30 stocked, 24 unstocked).
/// P-vendor-stock stocked 23 hub vendors and drew the seven of them that had no body
/// (Edwin, Gulsh and Saffron are drawn without stock). The filmed Sanctuary Tiger
/// also stands without stock. The Adoption Center building and aggregate stay undrawn.
const SELECTED_HUB_SPAWNED_UNSTOCKED_VENDOR_COUNT: usize = 4;
/// Stocked `vendors.json` records whose NPC placement has neither a `legacy_data`
/// row nor an `npc_spawns_extra` actor, so the production visibility loader never
/// spawns them. T372 spawned the last ten; this stays zero so a regression that
/// drops a spawn fails here.
const SELECTED_HUB_STOCKED_UNSPAWNED_VENDOR_COUNT: usize = 0;
const SELECTED_HUB_STOCKED_UNSPAWNED_VENDOR_IDS: &[u64] = &[];
/// The brief's 20-additional-vendor target leaves 49 of the 59 selected-hub
/// vendor rows fully grantable. P-vendor-stock's reconstruction reaches 53; the
/// target test below records the requirement. Reachability is checked
/// separately: 20 more *spawned* fully grantable vendors than the pre-T275 19,
/// so unspawned stock cannot make the target look complete.
const T108_REQUIRED_STOCKED_VENDOR_COUNT: usize = 49;
const T108_REQUIRED_SPAWNED_STOCKED_VENDOR_COUNT: usize = 39;
const REPRESENTATIVE_ITEM: i32 = 76_427;

/// A vendor that cannot expose grantable stock yet. Every entry is a positioned
/// vendor-role NPC in a selected hub. The test resolves `source` against the
/// content: a `vendors.json` record with an empty `item_ids`, or a
/// `vendors_unresolved.json` record whose `resolved_item_ids` is empty and whose
/// own `source`/`reason` carry the per-NPC evidence.
struct StockException {
    npc_id: u64,
    source: &'static str,
    reason: &'static str,
}

const UNRESOLVED_SOURCE: &str = "data/content/vendors_unresolved.json record";

const fn unresolved(npc_id: u64) -> StockException {
    StockException {
        npc_id,
        source: UNRESOLVED_SOURCE,
        reason: "No item-level final-era stock evidence; no resolved_item_ids.",
    }
}

const fn unresolved_named(npc_id: u64) -> StockException {
    StockException {
        npc_id,
        source: UNRESOLVED_SOURCE,
        reason: "Named stock is unmatched or variant-ambiguous; no resolved_item_ids.",
    }
}

/// Every empty selected-hub vendor, with the evidence the counts rely on. Each is
/// also listed with its reason in `vendors.json` `unstocked_vendors`.
const SELECTED_HUB_STOCK_EXCEPTIONS: &[StockException] = &[
    unresolved(9_500_000_005),
    unresolved(9_500_000_463),
    unresolved_named(9_500_000_473),
    unresolved(9_500_000_492),
    unresolved(9_500_000_529),
    unresolved(9_500_000_540),
];

fn content_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content")
}

fn inventory_content_dir() -> PathBuf {
    // The shipped item table: the lab package predates the newer shop rows.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/release")
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).expect("content file reads"))
        .unwrap_or_else(|error| panic!("{} parses: {error}", path.display()))
}

fn prices(content: &Path) -> BTreeMap<i64, u64> {
    let stores = read_json(&content.join("stores.json"));
    stores["items"]
        .as_array()
        .expect("store items are an array")
        .iter()
        .filter_map(|row| {
            let id = row["item_id"]
                .as_i64()
                .expect("store item ID is an integer");
            row["purchase_price_coins"]
                .as_u64()
                .map(|price| (id, price))
        })
        .collect()
}

fn item_id(item: &Value) -> i64 {
    item["item_id"]
        .as_i64()
        .expect("vendor item ID is an integer")
}

fn positive_purchase_price(prices: &BTreeMap<i64, u64>, id: i64) -> bool {
    prices.get(&id).is_some_and(|price| *price > 0)
}

fn grantable(item: &Value, inventory: &Inventory, prices: &BTreeMap<i64, u64>) -> bool {
    let id = item_id(item);
    item["runtime_eligible"].as_bool() == Some(true)
        && i32::try_from(id).is_ok_and(|id| inventory.has_definition(id))
        && positive_purchase_price(prices, id)
}

fn fully_grantable(vendor: &Value, inventory: &Inventory, prices: &BTreeMap<i64, u64>) -> bool {
    let items = vendor["items"]
        .as_array()
        .expect("vendor items are an array");
    !items.is_empty() && items.iter().all(|item| grantable(item, inventory, prices))
}

fn vendor_items(vendors: &Value) -> BTreeMap<u64, &Value> {
    vendors["vendors"]
        .as_array()
        .expect("vendor records are an array")
        .iter()
        .map(|vendor| {
            (
                vendor["npc_id"]
                    .as_u64()
                    .expect("vendor NPC ID is an integer"),
                vendor,
            )
        })
        .collect()
}

struct VendorNpc {
    file: String,
    npc_id: u64,
    name: String,
    placement: String,
    position: [f32; 3],
}

/// Enumerate the vendor-role records in the six selected-hub NPC files. The
/// role test mirrors `npc_interaction::has_role` (the exact `vendor` value).
fn selected_hub_vendors(content: &Path) -> Vec<VendorNpc> {
    let mut vendors = Vec::new();
    for file in SELECTED_HUB_FILES {
        let document = read_json(&content.join("npcs").join(file));
        for record in document["records"]
            .as_array()
            .expect("NPC records are an array")
        {
            let vendor_role = record["roles"]
                .as_array()
                .is_some_and(|roles| roles.iter().any(|role| role.as_str() == Some("vendor")));
            if !vendor_role {
                continue;
            }
            vendors.push(VendorNpc {
                file: (*file).to_string(),
                npc_id: record["npc_id"].as_u64().expect("NPC ID is an integer"),
                name: record["name"]
                    .as_str()
                    .expect("NPC name is a string")
                    .to_string(),
                placement: record["placement"]
                    .as_str()
                    .expect("NPC placement is a string")
                    .to_string(),
                position: {
                    let position = record["position"]
                        .as_array()
                        .expect("vendor NPC has a position");
                    assert_eq!(position.len(), 3, "vendor NPC position is XYZ");
                    [
                        position[0].as_f64().expect("X is a number") as f32,
                        position[1].as_f64().expect("Y is a number") as f32,
                        position[2].as_f64().expect("Z is a number") as f32,
                    ]
                },
            });
        }
    }
    vendors.sort_by_key(|vendor| vendor.npc_id);
    vendors
}

fn exception(npc_id: u64) -> Option<&'static StockException> {
    SELECTED_HUB_STOCK_EXCEPTIONS
        .iter()
        .find(|exception| exception.npc_id == npc_id)
}

/// Open one vendor's coin stock through the production interaction service.
/// The 26/10 body is the u64 NPC GUID plus the i32 choice (client constructor
/// `00a36f80`); the gameplay caller then sends it as the 165/10 coin merchant list
/// (`00c78fb0`) whose rows use the shared `00b33020`/`00b29cd0` reader.
fn open_shop(interaction: &mut NpcInteraction, npc_id: u64) -> MerchantWindow {
    let (zone, position) = interaction
        .location(npc_id)
        .unwrap_or_else(|| panic!("NPC {npc_id} has a spawn location"));
    let menu = interaction
        .interact(npc_id, zone, position, None)
        .unwrap_or_else(|error| panic!("NPC {npc_id} interaction failed: {error:?}"));
    let option = menu
        .options
        .iter()
        .find(|option| option.action == NpcAction::Shop)
        .unwrap_or_else(|| panic!("NPC {npc_id} exposes no shop option"));
    let choice = u32::try_from(option.id).expect("the shop choice id fits the wire field");
    let NpcSelection::Shop(window) = interaction
        .select(&select(npc_id, choice), zone, position, None)
        .unwrap_or_else(|error| panic!("NPC {npc_id} shop did not open: {error:?}"))
    else {
        panic!("NPC {npc_id} selected a non-shop action");
    };
    window
}

/// T774: a vendor with no priced stock offers no Shop choice, so the client can
/// never open an empty merchant window (`npc_interaction::build_options`).
fn assert_no_shop_option(interaction: &mut NpcInteraction, npc_id: u64) {
    let (zone, position) = interaction
        .location(npc_id)
        .unwrap_or_else(|| panic!("NPC {npc_id} has a spawn location"));
    let menu = interaction
        .interact(npc_id, zone, position, None)
        .unwrap_or_else(|error| panic!("NPC {npc_id} interaction failed: {error:?}"));
    assert!(
        !menu
            .options
            .iter()
            .any(|option| option.action == NpcAction::Shop),
        "NPC {npc_id} offers Shop without eligible stock"
    );
}

/// Every vendor-role row in a selected hub must have grantable stock or an
/// explicit exception. The T108 minimum is checked separately below.
#[test]
fn the_selected_hub_vendors_have_nonempty_grantable_stock() {
    let content = content_dir();
    let vendor_document = read_json(&content.join("vendors.json"));
    let selected_records: BTreeMap<u64, &Value> = vendor_items(&vendor_document)
        .into_iter()
        .filter(|(_, vendor)| {
            vendor["npc_content_file"]
                .as_str()
                .is_some_and(|file| SELECTED_HUB_FILES.contains(&file))
        })
        .collect();
    let unresolved = read_json(&content.join("vendors_unresolved.json"));
    let unresolved: BTreeMap<u64, &Value> = unresolved["unresolved"]
        .as_array()
        .expect("unresolved vendor records are an array")
        .iter()
        .map(|record| {
            (
                record["npc_id"]
                    .as_u64()
                    .expect("unresolved NPC ID is an integer"),
                record,
            )
        })
        .collect();
    let stores = prices(&content);
    let catalogue = Inventory::load(&inventory_content_dir(), None)
        .expect("the runtime inventory catalogue loads");
    let mut interaction = NpcInteraction::load(&content.join("npcs"), &content.join("stores.json"))
        .expect("the production NPC loader accepts the selected hubs");

    let vendors = selected_hub_vendors(&content);
    assert_eq!(vendors.len(), selected_records.len() + SELECTED_HUB_STOCK_EXCEPTIONS.len());
    let vendor_ids: BTreeSet<u64> = vendors.iter().map(|vendor| vendor.npc_id).collect();
    for npc_id in selected_records.keys() {
        assert!(
            vendor_ids.contains(npc_id),
            "vendors.json records NPC {npc_id}, but its NPC file no longer has the vendor role"
        );
    }

    let mut stocked_ids = BTreeSet::new();
    let mut empty = BTreeSet::new();
    for vendor in &vendors {
        let npc_id = vendor.npc_id;
        if let Some(record) = selected_records.get(&npc_id) {
            let ids: Vec<i64> = record["item_ids"]
                .as_array()
                .expect("runtime item_ids are an array")
                .iter()
                .map(|id| id.as_i64().expect("runtime item ID is an integer"))
                .collect();
            if !ids.is_empty() {
                stocked_ids.insert(npc_id);
                let items = record["items"]
                    .as_array()
                    .expect("vendor items are an array");
                assert_eq!(
                    ids.len(),
                    items.len(),
                    "NPC {npc_id} has partial stock rows"
                );
                for item in items {
                    assert!(
                        grantable(item, &catalogue, &stores),
                        "NPC {npc_id} exposes non-grantable item {}",
                        item_id(item)
                    );
                }
                // The source still records Tiger's souvenirs. No venue charges admission.
                if ids.iter().all(|id| (70_455..=70_457).contains(id)) {
                    assert_eq!(vendor.name, "Tiger the Party Animal");
                    assert_no_shop_option(&mut interaction, npc_id);
                    continue;
                }
                // No journal here. npc_shop_stock exercises the briefed member's window.
                if matches!(npc_id, 9_000_000_376 | 9_600_000_003) {
                    assert_eq!(ids, [if npc_id == 9_000_000_376 { 49_605 } else { 45_094 }]);
                    assert_no_shop_option(&mut interaction, npc_id);
                    continue;
                }
                let window = open_shop(&mut interaction, npc_id);
                let window_ids: BTreeSet<i32> =
                    window.items.iter().map(|item| item.item_id).collect();
                let ids: BTreeSet<i32> = ids
                    .iter()
                    .map(|id| i32::try_from(*id).expect("vendor item ID fits i32"))
                    .collect();
                assert_eq!(window_ids, ids, "NPC {npc_id} shop is incomplete");
                for item in &window.items {
                    assert!(
                        item.purchase_price_coins.is_some_and(|price| price > 0),
                        "NPC {npc_id} item {} has no positive purchase price",
                        item.item_id
                    );
                    assert!(
                        catalogue.has_definition(item.item_id),
                        "NPC {npc_id} item {} has no runtime definition",
                        item.item_id
                    );
                }
            } else {
                panic!("NPC {npc_id} has a stock record without grantable items");
            }
            continue;
        }

        let recorded = exception(npc_id);
        assert_exception(vendor, recorded);
        let record = unresolved.get(&npc_id).unwrap_or_else(|| {
            panic!(
                "NPC {npc_id} ({}) has no vendors.json record and no vendors_unresolved.json record",
                vendor.name
            )
        });
        assert_eq!(
            record["source"].as_str(),
            Some(vendor.file.as_str()),
            "NPC {npc_id} unresolved evidence points at another content file"
        );
        assert!(
            record["resolved_item_ids"]
                .as_array()
                .is_some_and(|ids| ids.is_empty()),
            "NPC {npc_id} has resolved item IDs but no runtime stock"
        );
        assert!(
            record["reason"]
                .as_str()
                .is_some_and(|reason| !reason.trim().is_empty()),
            "NPC {npc_id} unresolved record has no reason"
        );
        empty.insert(npc_id);
        assert_no_shop_option(&mut interaction, npc_id);
    }

    let expected_exceptions: BTreeSet<u64> = SELECTED_HUB_STOCK_EXCEPTIONS
        .iter()
        .map(|exception| exception.npc_id)
        .collect();
    assert_eq!(
        empty, expected_exceptions,
        "the selected-hub empty vendors changed; every exception needs a source and reason"
    );
    assert_eq!(stocked_ids.len(), selected_records.len());

    assert_selected_hub_vendor_spawns(&content, &vendors, &stocked_ids);
}

/// Every exception must name its evidence and pass the non-empty sanity check.
/// A stale exception (a vendor that gained stock) fails the caller's set check;
/// the unresolved record itself is checked against the NPC file in the test.
fn assert_exception(vendor: &VendorNpc, recorded: Option<&StockException>) {
    let exception = recorded.unwrap_or_else(|| {
        panic!(
            "NPC {} ({}) exposes no stock and has no recorded exception",
            vendor.npc_id, vendor.name
        )
    });
    assert!(
        !exception.source.is_empty() && !exception.reason.is_empty(),
        "NPC {} exception needs a source and reason",
        vendor.npc_id
    );
    assert!(
        exception.source.starts_with("data/content/"),
        "NPC {} exception source must name a content file",
        vendor.npc_id
    );
}

/// The production loader (`world::NpcVisibility::load`) spawns every data-backed
/// `legacy_data` regional row and every renderable `npc_spawns_extra` row.
/// Pin both outcomes so a placement or spawn regression cannot silently drop a
/// visible vendor, and confirm the spawn list carries the content position.
/// Also pin the stocked rows the loader cannot spawn: their stock is real but
/// unreachable, so it must not count toward the T108 completion target. T372
/// added extra spawns for all ten previously unspawned stocked selected-hub
/// vendors, so this count is now zero.
fn assert_selected_hub_vendor_spawns(
    content: &Path,
    vendors: &[VendorNpc],
    stocked_ids: &BTreeSet<u64>,
) {
    let visibility = NpcVisibility::load(content)
        .expect("the production NPC visibility loader accepts the selected hubs");
    let spawned: BTreeMap<u64, [f32; 3]> = visibility
        .teleport_targets(0)
        .into_iter()
        .map(|target| (target.guid, target.position))
        .collect();
    let mut spawned_stocked = 0usize;
    let mut spawned_unstocked = 0usize;
    let mut stocked_unspawned = BTreeSet::new();
    for vendor in vendors {
        if visibility.content_key(vendor.npc_id) == Some(vendor.npc_id) {
            if stocked_ids.contains(&vendor.npc_id) {
                spawned_stocked += 1;
            } else {
                spawned_unstocked += 1;
            }
            let position = spawned.get(&vendor.npc_id).unwrap_or_else(|| {
                panic!(
                    "vendor NPC {} ({}) is content-keyed but missing from the spawn list",
                    vendor.npc_id, vendor.name
                )
            });
            for axis in 0..3 {
                assert!(
                    (position[axis] - vendor.position[axis]).abs() < 1e-3,
                    "vendor NPC {} spawn position differs from its content row",
                    vendor.npc_id
                );
            }
        } else {
            assert_ne!(
                vendor.placement, "legacy_data",
                "vendor NPC {} ({}) is data-backed but has no spawned actor",
                vendor.npc_id, vendor.name
            );
            if stocked_ids.contains(&vendor.npc_id) {
                stocked_unspawned.insert(vendor.npc_id);
            }
            assert_eq!(
                visibility.content_key(vendor.npc_id),
                None,
                "vendor NPC {} ({}) is not spawned but resolves to a content key",
                vendor.npc_id,
                vendor.name
            );
        }
    }
    assert_eq!(spawned_stocked, stocked_ids.len(), "a stocked vendor did not spawn");
    assert_eq!(
        spawned_unstocked, SELECTED_HUB_SPAWNED_UNSTOCKED_VENDOR_COUNT,
        "the spawned non-stocked vendor set changed"
    );
    assert_eq!(
        stocked_unspawned.len(),
        SELECTED_HUB_STOCKED_UNSPAWNED_VENDOR_COUNT,
        "the stocked-but-unspawned vendor set changed; these rows are unreachable"
    );
    assert_eq!(
        stocked_unspawned.iter().copied().collect::<Vec<_>>(),
        SELECTED_HUB_STOCKED_UNSPAWNED_VENDOR_IDS,
        "a stocked vendor's spawn changed; do not count an unreachable vendor as complete"
    );
}

/// The brief's completion target: 20 additional fully grantable vendor records
/// leave 49 of 59 stocked, and 20 more spawned fully grantable vendors leave 39
/// reachable. It was ignored while the lead's 2026-10-19 decision kept stock to
/// retained evidence (`notes/Autopilot/F192.md`); P-vendor-stock's (R)
/// reconstruction by analogy (owner's standing order, 2026-11-07) reaches 53
/// stocked and 53 reachable, so it runs.
#[test]
fn at_least_twenty_more_selected_hub_vendors_are_fully_grantable() {
    let content = content_dir();
    let vendors = read_json(&content.join("vendors.json"));
    let stores = prices(&content);
    let inventory = Inventory::load(&inventory_content_dir(), None)
        .expect("the runtime inventory catalogue loads");
    let visibility = NpcVisibility::load(&content)
        .expect("the production NPC visibility loader accepts the selected hubs");
    let selected: Vec<(u64, &Value)> = vendor_items(&vendors)
        .into_iter()
        .filter(|(_, vendor)| {
            vendor["npc_content_file"]
                .as_str()
                .is_some_and(|file| SELECTED_HUB_FILES.contains(&file))
        })
        .filter(|(_, vendor)| fully_grantable(vendor, &inventory, &stores))
        .collect();
    let fully_grantable_count = selected.len();
    let spawned_count = selected
        .iter()
        .filter(|(npc_id, _)| visibility.content_key(*npc_id) == Some(*npc_id))
        .count();
    assert!(
        spawned_count >= T108_REQUIRED_SPAWNED_STOCKED_VENDOR_COUNT,
        "expected {T108_REQUIRED_SPAWNED_STOCKED_VENDOR_COUNT} spawned fully grantable \
         selected-hub vendors, got {spawned_count}; unspawned stock is not reachable completion"
    );
    assert!(
        fully_grantable_count >= T108_REQUIRED_STOCKED_VENDOR_COUNT,
        "expected {T108_REQUIRED_STOCKED_VENDOR_COUNT} fully grantable selected-hub vendors, \
         got {fully_grantable_count}"
    );
}

#[test]
fn at_least_twenty_more_vendor_rows_are_fully_grantable() {
    // Row-level content regression only. Neither this row count nor the
    // 96-vendor baseline proves a newly completed vendor; the T108
    // 20-vendor target is the ignored test above and remains unmet. T108 added
    // 22 rows to existing records, which is exactly why rows alone cannot be
    // the completion gate.
    let content = content_dir();
    let vendors = read_json(&content.join("vendors.json"));
    let stores = prices(&content);
    let inventory = Inventory::load(&inventory_content_dir(), None)
        .expect("the runtime inventory catalogue loads");

    let mut grantable_rows = 0usize;
    let mut fully_grantable_vendors = 0usize;
    for vendor in vendors["vendors"]
        .as_array()
        .expect("vendor records are an array")
    {
        let items = vendor["items"]
            .as_array()
            .expect("vendor items are an array");
        let all_grantable = fully_grantable(vendor, &inventory, &stores);
        if all_grantable {
            fully_grantable_vendors += 1;
        }
        grantable_rows += items
            .iter()
            .filter(|item| grantable(item, &inventory, &stores))
            .count();

        let expected: Vec<i64> = items
            .iter()
            .filter(|item| grantable(item, &inventory, &stores))
            .map(item_id)
            .collect();
        let actual: Vec<i64> = vendor["item_ids"]
            .as_array()
            .expect("runtime item_ids are an array")
            .iter()
            .map(|id| id.as_i64().expect("runtime item ID is an integer"))
            .collect();
        assert_eq!(
            actual, expected,
            "NPC {} runtime stock differs from its grantable rows",
            vendor["npc_id"]
        );
    }

    // T230 emptied exactly two records (Cragara 9500000569 and Delvin 9500000572: every row they
    // listed was ride stock, now in the Station Cash Marketplace); P-vendor-stock restocked both
    // with non-ride goods. Any empty record is now a silent stock loss and must be a deliberate
    // content change.
    let emptied: BTreeMap<u64, &str> = vendors["vendors"]
        .as_array()
        .expect("vendor records are an array")
        .iter()
        .filter(|vendor| {
            vendor["items"]
                .as_array()
                .is_some_and(|items| items.is_empty())
        })
        .map(|vendor| {
            (
                vendor["npc_id"]
                    .as_u64()
                    .expect("vendor NPC ID is an integer"),
                vendor["npc_name"]
                    .as_str()
                    .expect("vendor record has a name"),
            )
        })
        .collect();
    assert_eq!(
        emptied,
        BTreeMap::new(),
        "no vendor record may be left empty; a vendor without sellable goods leaves vendors.json"
    );

    assert!(
        grantable_rows >= BASELINE_GRANTABLE_STOCK_ROWS + REQUIRED_ADDITIONAL_ROWS,
        "expected at least {} grantable stock rows, got {grantable_rows}",
        BASELINE_GRANTABLE_STOCK_ROWS + REQUIRED_ADDITIONAL_ROWS
    );
    assert!(
        fully_grantable_vendors >= REPRODUCED_FULLY_GRANTABLE_VENDORS,
        "expected at least {REPRODUCED_FULLY_GRANTABLE_VENDORS} fully grantable vendor records, \
         got {fully_grantable_vendors}"
    );
}

#[test]
fn no_vendor_stock_row_uses_a_fuzzy_or_family_substitute() {
    let content = content_dir();
    let vendors = read_json(&content.join("vendors.json"));
    let by_vendor = vendor_items(&vendors);
    let stores = prices(&content);
    let store_rows = read_json(&content.join("stores.json"));
    let store_rows: BTreeMap<i64, &Value> = store_rows["items"]
        .as_array()
        .expect("store items are an array")
        .iter()
        .map(|row| {
            (
                row["item_id"]
                    .as_i64()
                    .expect("store item ID is an integer"),
                row,
            )
        })
        .collect();
    let inventory = Inventory::load(&inventory_content_dir(), None)
        .expect("the runtime inventory catalogue loads");

    for &(npc_id, item_id) in ADDED_STOCK {
        let vendor = by_vendor
            .get(&npc_id)
            .unwrap_or_else(|| panic!("vendor {npc_id} is missing"));
        let item = vendor["items"]
            .as_array()
            .expect("vendor items are an array")
            .iter()
            .find(|item| item_id_value(item) == i64::from(item_id))
            .unwrap_or_else(|| panic!("vendor {npc_id} is missing new item {item_id}"));
        assert!(grantable(item, &inventory, &stores));
        let store = store_rows
            .get(&i64::from(item_id))
            .expect("new item has an exact store row");
        assert!(
            store["category_id"].as_i64().is_some_and(|id| id > 0),
            "new item {item_id} has no valid store category"
        );
        assert_eq!(store["no_sale"], false);
        let (_, max_stack) = inventory
            .trade_flags(item_id)
            .expect("new item has a runtime definition and stack");
        assert!(
            max_stack.is_none_or(|stack| stack > 0),
            "new item {item_id} has an invalid maximum stack"
        );
        assert_eq!(item["source_tags"][0], "client");
        assert_eq!(item["stock_source"]["kind"], "wiki");
        assert_eq!(item["stock_source"]["listed_occurrences"], 2);
        assert!(
            item["stock_source"]["variant_basis"]
                .as_str()
                .is_some_and(|basis| basis.starts_with("(R)") && basis.contains("GenderUsage"))
        );
        assert_eq!(item["item_source"]["kind"], "catalogue_with_client_locale");
        assert_eq!(item["item_source"]["name_id"], item["item_name_id"]);
        assert!(
            item["item_source"]["mapping_policy"]
                .as_str()
                .is_some_and(|policy| policy.contains("exact default locale display name"))
        );
        assert_eq!(item["price_source"]["item_id"], item_id);
        assert!(
            [1, 2].contains(
                &item["gender_usage"]
                    .as_u64()
                    .expect("gender usage is an integer")
            )
        );
        let siblings = item["variant_sibling_item_ids"]
            .as_array()
            .expect("variant siblings are an array");
        assert_eq!(siblings.len(), 1);
        let sibling_id = siblings[0]
            .as_i64()
            .expect("variant sibling ID is an integer");
        let sibling = vendor["items"]
            .as_array()
            .expect("vendor items are an array")
            .iter()
            .find(|row| item_id_value(row) == sibling_id)
            .expect("the paired gender variant is present");
        assert_eq!(item["source_stock_name"], sibling["source_stock_name"]);
        assert_ne!(item["gender_usage"], sibling["gender_usage"]);
        assert_eq!(
            sibling["variant_sibling_item_ids"][0], item_id,
            "gender pairing must be reciprocal"
        );
        let english = item["item_source"]["english_text"]
            .as_str()
            .expect("locale display text exists");
        let source_name = item["source_stock_name"]
            .as_str()
            .expect("stock display name exists");
        assert!(
            english.contains(source_name),
            "item {item_id} does not retain its exact source display name"
        );
    }
}

#[test]
fn unresolved_vendor_names_keep_the_exact_utf8_evidence() {
    let text = fs::read_to_string(content_dir().join("vendors_unresolved.json"))
        .expect("unresolved vendor evidence is UTF-8");
    for name in [
        "Warrior\u{2019}s Double Axe of Berserking",
        "Warrior\u{2019}s Warlord Axe of Berserking",
    ] {
        assert!(text.contains(name), "missing exact evidence name {name:?}");
    }
    assert!(
        !text.contains("Warrior\u{00e2}\u{20ac}\u{2122}s"),
        "mojibaked Warrior name returned"
    );
}

fn item_id_value(item: &Value) -> i64 {
    item["item_id"]
        .as_i64()
        .expect("vendor item ID is an integer")
}

/// 66/43 serializer `00b3ab20` writes two dwords, three dwords, a
/// length-prefixed string and three dwords. 66/44 reader `00b32430` reads seven
/// dwords, the string and five dwords, and compares object field `+0x58`
/// (wire offset 48) with 1.
#[test]
fn vendor_buy_wire_matches_the_client_reader_layout() {
    let packet = vendor_buy_packet(0x0102_0304, REPRESENTATIVE_ITEM, 1);
    assert_eq!(packet.len(), 40);
    assert_eq!(&packet[..4], &[66, 0, 43, 0]);
    assert_eq!(
        u32::from_le_bytes(packet[4..8].try_into().unwrap()),
        REPRESENTATIVE_ITEM as u32
    );
    assert_eq!(u32::from_le_bytes(packet[8..12].try_into().unwrap()), 0);
    assert_eq!(&packet[12..24], &[0; 12]);
    assert_eq!(u32::from_le_bytes(packet[24..28].try_into().unwrap()), 0);
    assert_eq!(u32::from_le_bytes(packet[28..32].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(packet[32..36].try_into().unwrap()), 0);
    assert_eq!(
        u32::from_le_bytes(packet[36..40].try_into().unwrap()),
        0x0102_0304
    );

    let response = osfr_tools::coin_shop::merchant_buy_result_packet(true);
    assert_eq!(response.len(), 56);
    assert_eq!(&response[..4], &[66, 0, 44, 0]);
    assert_eq!(u32::from_le_bytes(response[48..52].try_into().unwrap()), 1);
}

/// Protected name. The real-content purchase/refusal proof lives in
/// `common/vendor_purchase.rs` so this file stays the content-coverage suite.
#[test]
fn representative_new_stock_buys_once_and_refuses_atomically() {
    vendor_purchase::representative_new_stock_buys_once_and_refuses_atomically();
}
