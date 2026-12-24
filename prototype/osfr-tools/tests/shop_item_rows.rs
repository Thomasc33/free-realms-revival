//! The shop items `scripts/shop_items.py` gave a definition (`source.shop_item_ids`). One priced item of
//! every kind (type, category, class, slot) is sold for its price, goes on and off where it is worn, and the
//! whole bag and outfit survive the save and the next login. Reads only the shipped data.
use osfr_tools::{
    coin_shop::{CoinShop, RESULT_SUCCESS, StoreCatalogue},
    gameplay::{Gameplay, GameplayState},
    inventory::Inventory,
    station_cash::{ORDER_SUCCESS, Wallet},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::PathBuf};

#[path = "support/scratch.rs"]
mod scratch;
use scratch::Scratch;

const RELEASE: [&str; 3] = ["inventory.json", "item-table.json", "item-table-supplement.json"];

fn data(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data").join(file)
}

fn read(file: &str) -> Value {
    serde_json::from_slice(&std::fs::read(data(file)).unwrap()).unwrap()
}

/// The client's order 66/3 (`00b3fc60`) for one item paid in Station Cash.
fn order(item: u32, store: u32) -> Vec<u8> {
    let text = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend((value.len() as u32).to_le_bytes());
        bytes.extend(value.as_bytes());
    };
    let mut bytes = vec![66, 0, 3, 0];
    for value in ["", ""] {
        text(&mut bytes, value);
    }
    bytes.extend(item.to_le_bytes());
    for value in ["en_US", "", "", ""] {
        text(&mut bytes, value);
    }
    for value in [1, item, store, 1] {
        bytes.extend(value.to_le_bytes());
    }
    for value in ["0", ""] {
        text(&mut bytes, value);
    }
    bytes
}

/// 42/3 puts an owned item on; 42/2 empties a slot.
fn worn(opcode: u16, fields: &[i32]) -> Vec<u8> {
    let mut bytes = [42u16.to_le_bytes(), opcode.to_le_bytes()].concat();
    bytes.extend(fields.iter().flat_map(|value| value.to_le_bytes()));
    bytes
}

#[test]
fn one_of_every_added_kind_is_sold_worn_and_kept() {
    let scratch = Scratch::new("shop-item-rows");
    for file in RELEASE {
        std::fs::copy(data("release").join(file), scratch.path().join(file)).unwrap();
    }
    let supplement = read("release/item-table-supplement.json");
    let added = supplement["source"]["shop_item_ids"].as_array().unwrap();
    let stores = read("content/stores.json");
    let priced: BTreeMap<i64, &Value> = stores["items"].as_array().unwrap().iter()
        .filter(|row| ["purchase_price_coins", "sc_price"].iter().any(|key| row[key].as_f64().is_some_and(|p| p > 0.0)))
        .map(|row| (row["item_id"].as_i64().unwrap(), row))
        .collect();
    let mut kinds: BTreeMap<[i64; 4], &Value> = BTreeMap::new();
    for row in supplement["rows"].as_array().unwrap() {
        if added.contains(&row[0]) && priced.contains_key(&row[0].as_i64().unwrap()) {
            kinds.entry([9, 10, 5, 7].map(|column| row[1][column].as_i64().unwrap())).or_insert(row);
        }
    }
    assert!(kinds.len() >= 33, "{} kinds", kinds.len());

    let mut saved = Gameplay::load(scratch.path(), None).unwrap().state();
    saved.inventory.coins = 1_000_000;
    let inventory = Inventory::load(scratch.path(), Some(saved.inventory.clone())).unwrap();
    let catalogue = StoreCatalogue::load(&data("content/stores.json")).unwrap();
    let wallet = Wallet { balance: 1_000_000, welcomed: true, ..Wallet::default() };
    let mut shop = CoinShop::new(scratch.path(), inventory, catalogue, usize::MAX, None, wallet).unwrap();
    shop.sync_pet_room(10);
    let store = shop.sc_catalogue().config().store_id;
    let profiles = read("release/inventory.json")["profiles"].clone();

    for (kind, row) in &kinds {
        let id = row[0].as_i64().unwrap();
        let item = i32::try_from(id).unwrap();
        let name = row[1][0].as_u64().unwrap();
        assert!(name > 0, "{id}: no name");
        let (coins, cash) = (shop.inventory().state().coins, shop.sc_wallet().balance);
        if priced[&id]["sc_price"].as_f64().is_some() {
            let listing = shop.sc_catalogue().listing(item as u32).unwrap_or_else(|| panic!("{id} is not listed"));
            let price = listing.price;
            assert!(price > 0 && u64::from(listing.name_id) == name, "{id}: {price}");
            let bought = shop.handle(&order(item as u32, store)).unwrap();
            assert_eq!(bought.result_code, ORDER_SUCCESS, "{id} {kind:?}");
            assert_eq!((shop.inventory().state().coins, shop.sc_wallet().balance), (coins, cash - price), "{id}");
        } else {
            let price = priced[&id]["purchase_price_coins"].as_u64().unwrap() as u32;
            let bought = shop.buy(item as u32, item, 1).unwrap();
            assert_eq!(bought.result_code, RESULT_SUCCESS, "{id} {kind:?}");
            assert_eq!((shop.inventory().state().coins, shop.sc_wallet().balance), (coins - price, cash), "{id}");
        }
        let mut bag = shop.inventory().clone();
        let owned = bag.state().items.iter().find(|row| row.definition_id == item)
            .unwrap_or_else(|| panic!("{id} was paid for and not given")).id;
        let slot = kind[3] as i32;
        if slot != 0 {
            // The first job that wears it, by the server's own check.
            let job = profiles.as_array().unwrap().iter().map(|job| job["id"].as_i64().unwrap() as i32)
                .find(|&job| bag.handle(&worn(3, &[owned, job, slot])).is_ok_and(|done| done.changed))
                .unwrap_or_else(|| panic!("no job can wear {id} {kind:?}"));
            let shown = |bag: &Inventory| bag.state().equipment.iter()
                .find(|row| row.profile_id == job && row.slot == slot).unwrap().item_id;
            assert_eq!(shown(&bag), owned);
            assert!(bag.handle(&worn(2, &[slot, job])).unwrap().changed, "{id} comes off");
            assert_eq!(shown(&bag), 0);
            bag.handle(&worn(3, &[owned, job, slot])).unwrap();
        }
        shop.sync_inventory(bag);
    }

    saved.inventory = shop.inventory().state().clone();
    let bytes = serde_json::to_vec(&saved).unwrap();
    let read_back: GameplayState = serde_json::from_slice(&bytes).unwrap();
    let relogged = Gameplay::load(scratch.path(), Some(read_back)).unwrap();
    assert_eq!(relogged.inventory_state(), shop.inventory().state(), "the next login keeps bag and outfit");
}
