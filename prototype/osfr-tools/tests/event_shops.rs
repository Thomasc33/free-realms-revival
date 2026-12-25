//! B2 event shops (2026-11-11 event audits; owner: everything available, limited stock).
//!
//! Event stock is sold only while its `live_event` runs (the calendar's one gate), on the
//! currency and at the price `stores.json` gives it (`scripts/event_shops.py` writes them from the
//! audits), and a limited row keeps one shared stock counter per event run plus an optional
//! per-player cap.
use osfr_tools::{
    character_store::CharacterState,
    coin_shop::{self, CoinShop, StoreCatalogue},
    gameplay::Gameplay,
    inventory::Inventory,
    shop_stock::{Ledger, Limit},
    station_cash::{self, Wallet},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[path = "common/gateway_packets.rs"]
#[allow(dead_code)]
mod gateway_packets;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;

/// 2026-10-15 12:00 UTC: inside Halloween (Oct 1 - Nov 12).
const OCTOBER: u64 = 1_792_065_600_000;
/// 2026-07-15 12:00 UTC: Summer Camp only.
const JULY: u64 = 1_784_116_800_000;
/// Graveyard Fence: a Halloween Coin Shop housing piece (fanbyte: only in the Coin Shop).
const FENCE: i32 = 16_840;
/// Broomstick: a ride the fandom Rides table sells only during the Super Spooktacular.
const BROOMSTICK: i32 = 79_433;
/// Spooky Chair: one of B3's new Halloween item rows, priced by `scripts/event_shops.py`.
const SPOOKY_CHAIR: i32 = 22_940;
/// Camp Chatty Banner: Summer Camp Coin Shop stock, year-round (the camp is permanent).
const BANNER: i32 = 14_299;
/// LIMITED EDITION Werewolf Outfit (client NameId 119208): its three sold rows share one stock.
const LIMITED: [i32; 3] = [69_193, 69_194, 69_195];
const LIMITED_GROUP: &str = "limited_edition_werewolf_outfit";

fn release() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/release")
}

fn stores() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content/stores.json")
}

fn rows() -> BTreeMap<i64, Value> {
    let stores: Value = serde_json::from_slice(&fs::read(stores()).unwrap()).unwrap();
    (stores["items"].as_array().unwrap().iter())
        .map(|row| (row["item_id"].as_i64().unwrap(), row.clone()))
        .collect()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("osfr-b2-shops-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn shop_from(catalogue: &Path, coins: u32, sc: u32) -> CoinShop {
    let directory = release();
    let mut state = Inventory::load(&directory, None).unwrap().state().clone();
    state.coins = coins;
    let inventory = Inventory::load(&directory, Some(state)).unwrap();
    let catalogue = StoreCatalogue::load(catalogue).expect("store catalogue loads");
    let wallet = Wallet {
        balance: sc,
        ..Wallet::default()
    };
    CoinShop::new(&directory, inventory, catalogue, usize::MAX, None, wallet).unwrap()
}

/// The calendar's word, as `Gameplay` passes it: `halloween` runs as run `run`, or nothing runs.
fn halloween(shop: &mut CoinShop, run: Option<u64>) {
    shop.follow_events(|key| run.filter(|_| key == "halloween"));
}

fn coin_buy(item: i32, quantity: u32) -> Vec<u8> {
    let mut packet = vec![165, 0, 4, 0];
    packet.extend(0u64.to_le_bytes());
    packet.extend(0u32.to_le_bytes());
    packet.extend(item.to_le_bytes());
    packet.extend(0i32.to_le_bytes());
    packet.extend(quantity.to_le_bytes());
    packet
}

fn put_string(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend((value.len() as i32).to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

/// The client's 66/3 order (`00b3fc60`/`00b3af80`) for one bundle of store 1.
fn order(tracking: u32, bundle: i32) -> Vec<u8> {
    let mut bytes = vec![66, 0, 3, 0];
    put_string(&mut bytes, "");
    put_string(&mut bytes, "");
    bytes.extend(tracking.to_le_bytes());
    put_string(&mut bytes, "en_US");
    for _ in 0..3 {
        put_string(&mut bytes, "");
    }
    bytes.extend(1u32.to_le_bytes());
    bytes.extend((bundle as u32).to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    put_string(&mut bytes, "0");
    put_string(&mut bytes, "");
    bytes
}

fn says(replies: &[Vec<u8>], text: &str) -> bool {
    replies
        .iter()
        .any(|reply| String::from_utf8_lossy(reply).contains(text))
}

fn contains_u32(packet: &[u8], value: u32) -> bool {
    packet
        .windows(4)
        .any(|window| window == value.to_le_bytes())
}

#[test]
fn an_event_row_is_hidden_out_of_season_and_offered_in_season() {
    let mut shop = shop_from(&stores(), 100_000, 100_000);
    // No calendar has spoken yet: a bare shop sells everything, as before.
    assert!(shop.sale_block(FENCE).is_none());
    assert!(shop.sc_catalogue().listing(BROOMSTICK as u32).is_some());

    halloween(&mut shop, None);
    assert_eq!(shop.sale_block(FENCE), Some("event stock is out of season"));
    assert!(shop.sale_block(BANNER).is_none(), "untagged stock stays");
    assert!(
        shop.sc_catalogue().listing(BROOMSTICK as u32).is_none(),
        "off the Marketplace"
    );
    let coins = shop.inventory().state().coins;
    let refused = shop.handle(&coin_buy(FENCE, 1)).unwrap();
    assert_eq!(refused.result_code, coin_shop::RESULT_INVALID_ITEM);
    assert!(!refused.changed);
    let refused = shop.handle(&order(1, BROOMSTICK)).unwrap();
    assert_eq!(
        refused.result_code,
        station_cash::ORDER_FAILURE,
        "an out-of-season order"
    );
    assert!(!refused.changed);
    assert_eq!(shop.inventory().state().coins, coins);

    halloween(&mut shop, Some(1));
    assert!(shop.sale_block(FENCE).is_none());
    let bought = shop.handle(&coin_buy(FENCE, 1)).unwrap();
    assert_eq!(bought.result_code, coin_shop::RESULT_SUCCESS, "in season");
    assert_eq!(
        shop.inventory().state().coins,
        coins - 50,
        "the Coin Shop price"
    );
    let listing = *shop
        .sc_catalogue()
        .listing(BROOMSTICK as u32)
        .expect("listed again");
    assert_eq!(listing.price, 137, "549 SC at the 0.25 scale");
    // A row B3's item table added (the Spooky Chair, 299 SC) lists on the Housing shelf in season.
    let chair = *shop
        .sc_catalogue()
        .listing(SPOOKY_CHAIR as u32)
        .expect("B3's row is listed");
    assert_eq!(chair.price, 75);
    // Both cuts say Werewolf Outfit. Their portraits must match the supplied models.
    for (item, image) in [(17_736, 6919), (79_166, 6917)] {
        let outfit = shop.sc_catalogue().listing(item).unwrap();
        assert_eq!(outfit.icon_id, image);
        assert_eq!(shop.inventory().presentation(item as i32).unwrap().icon_id, image as i32);
    }
    halloween(&mut shop, None);
    assert!(
        shop.sc_catalogue().listing(SPOOKY_CHAIR as u32).is_none(),
        "and leaves after"
    );
}

/// The real entry path: a session's calendar (dates and hand toggles, `set_world_dir`) drives
/// the shop, and the store screen's 66/10 lists the Halloween ride only in October.
#[test]
fn the_session_calendar_gates_the_marketplace_screen() {
    let character = CharacterState {
        guid: 7,
        zone_id: 0,
        position: [0.0; 3],
        rotation: [1.0, 0.0, 0.0],
    };
    for (clock, listed) in [(OCTOBER, true), (JULY, false)] {
        let live = Scratch::new(&format!("live-{clock}"));
        let mut game = Gameplay::load(&release(), None).unwrap();
        game.set_event_clock(Some(clock));
        game.set_world_dir(Some(live.0.clone())).unwrap();
        let out = game
            .handle_in_world(&[66, 0, 10, 0], &character, 1_000)
            .unwrap();
        let store = (out.replies.iter())
            .find(|packet| packet.starts_with(&[66, 0, 5, 0]))
            .expect("the store's bundles");
        assert_eq!(
            contains_u32(store, BROOMSTICK as u32),
            listed,
            "clock {clock}"
        );
        // A year-round ride (76856, the Station Cash suite's ride) is listed either way.
        assert!(contains_u32(store, 76_856), "clock {clock}");
    }
}

#[test]
fn all_seasonal_stock_closes_shop_but_not_talk_or_mixed_counters() {
    use npc_quest_chain::{
        TALK_LABEL, character_at, find_menu_option, interact, menu_option, npc_location, npc_select,
        send,
    };
    use osfr_tools::npc_interaction::decode_coin_merchant_list_165_10;

    const CROFTI: u64 = 9_500_000_466;
    const ZOBS: u64 = 9_500_000_545;
    const SHOP: u32 = 30_139;
    let live = Scratch::new("seasonal-menu");
    let mut game = Gameplay::load(&release(), None).unwrap();
    let (zone, position) = npc_location(CROFTI);
    let player = character_at(zone, position);
    game.set_event_clock(Some(OCTOBER));
    game.set_world_dir(Some(live.0.clone())).unwrap();
    let open = interact(&mut game, &player, CROFTI, 1_000);
    let choice = npc_select(CROFTI, menu_option(&open, SHOP));

    game.set_event_clock(Some(JULY));
    game.tick(&player, 5_000).unwrap();
    let stale = send(&mut game, &player, &choice, 5_001);
    assert!(!stale.replies.iter().any(|p| p.starts_with(&[165, 0, 10, 0])));
    let closed = interact(&mut game, &player, CROFTI, 5_002);
    assert_eq!(find_menu_option(&closed, SHOP), None);
    assert_eq!(menu_option(&closed, TALK_LABEL), menu_option(&open, TALK_LABEL));

    let (zone, position) = npc_location(ZOBS);
    let customer = character_at(zone, position);
    let mixed = interact(&mut game, &customer, ZOBS, 5_003);
    let buy = npc_select(ZOBS, menu_option(&mixed, SHOP));
    let out = send(&mut game, &customer, &buy, 5_004);
    let window = out
        .replies
        .iter()
        .find_map(|p| decode_coin_merchant_list_165_10(p).ok())
        .expect("merchant stock");
    assert!(!window.entries.is_empty());
    assert!(window.entries.iter().all(|row| row.item_id != 69_115));

    game.set_event_clock(Some(OCTOBER));
    game.tick(&player, 9_000).unwrap();
    let reopened = interact(&mut game, &player, CROFTI, 9_001);
    let buy = npc_select(CROFTI, menu_option(&reopened, SHOP));
    let out = send(&mut game, &player, &buy, 9_002);
    let window = out
        .replies
        .iter()
        .find_map(|p| decode_coin_merchant_list_165_10(p).ok())
        .expect("merchant stock");
    assert!(window.entries.iter().any(|row| row.item_id == 69_115));
}

#[test]
fn tournament_pairs_return_together_but_the_fan_faire_ride_is_never_sold() {
    let mut shop = shop_from(&stores(), 10_000, 500);
    for run in [None, Some(1), None, Some(2)] {
        shop.follow_events(|key| run.filter(|_| key == "world_cup"));
        for (shirt, flag) in (16_294..16_326).zip(16_723..16_755) {
            assert_eq!(shop.window_lists(shirt), run.is_some(), "shirt {shirt}");
            assert_eq!(shop.sale_block(shirt).is_none(), run.is_some());
            assert_eq!(shop.sc_catalogue().listing(flag).is_some(), run.is_some(), "flag {flag}");
        }
        let before = shop.inventory().state().coins;
        let purchase = shop.handle(&coin_buy(16_300, 1)).unwrap();
        assert_eq!(purchase.changed, run.is_some());
        assert_eq!(shop.inventory().state().coins, before - if run.is_some() { 50 } else { 0 });
        assert!(shop.sc_catalogue().listing(79_464).is_none());
        assert!(!shop.window_lists(79_464));
    }
    let before = shop.sc_wallet().balance;
    assert_eq!(shop.handle(&order(1, 79_464)).unwrap().result_code, station_cash::ORDER_FAILURE);
    assert_eq!(shop.sc_wallet().balance, before);
}

/// Items of the original coin store that no shopkeeper stocks stand in the window all year, with
/// their definitions, at a price no resale can beat. Copies of chest and quest prizes do not.
#[test]
fn unshelved_coin_store_items_are_in_the_window_at_a_safe_price() {
    const SHOOSHBOOM_JACKET: i32 = 79_205;
    const ALPINE_HAT: i32 = 79_219;
    const SKATER_BEANIE: i32 = 79_493;
    let added: Vec<_> = rows().into_values().filter(|row| row["coin_shop"] == true).collect();
    assert_eq!(added.len(), 83);
    let mut shop = shop_from(&stores(), 1_000, 0);
    let window = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
    let list = window.iter().find(|p| p.starts_with(&[165, 0, 9, 0])).unwrap();
    for row in &added {
        let number = |key: &str| row[key].as_u64().unwrap_or(0) as u32;
        let id = number("item_id") as i32;
        let words = [number("item_id"), number("item_id"), number("category_id"), number("tint_group_id")];
        let record = [words.map(u32::to_le_bytes).concat(), vec![0; 3]].concat();
        assert!(list.windows(record.len()).any(|bytes| bytes == record), "{id} is not listed");
        assert!(shop.window_lists(id) && shop.sale_block(id).is_none(), "{id}");
        assert!(number("member_price_coins") > 0 && number("purchase_price_coins") > 0, "{id}");
        assert!(shop.sell_unit_price(id).unwrap_or(0) <= number("member_price_coins"), "{id}");
        let definition = shop.inventory().definition_record(id).unwrap();
        assert!(window.iter().any(|p| p.starts_with(&[35, 0, 37, 0])
            && p.windows(definition.len()).any(|bytes| bytes == definition)), "{id} has no definition");
    }
    for prize in [SHOOSHBOOM_JACKET, ALPINE_HAT] {
        assert!(!shop.window_lists(prize), "{prize}");
    }
    assert!(shop.handle(&coin_buy(SKATER_BEANIE, 1)).unwrap().changed);
    assert!((1_000 - 270..=1_000 - 243).contains(&shop.inventory().state().coins));
    let again = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
    assert!(again.iter().any(|p| p == list), "still listed when the window opens again");
}

#[test]
fn retired_cosmetics_and_holiday_supplies_follow_only_their_own_event() {
    let mut shop = shop_from(&stores(), 10_000, 500);
    for run in [1, 2] {
        for event in ["", "halloween", "festival_of_hearts", "snow_days"] {
            shop.follow_events(|key| (key == event).then_some(run));
            for (id, season) in [(1205, "festival_of_hearts"), (911_283, "halloween")] {
                assert_eq!(shop.sc_catalogue().listing(id).is_some(), event == season, "{id}");
            }
            for id in [76_554, 76_620, 76_622, 76_624, 76_625, 76_626, 76_634] {
                assert_eq!(shop.window_lists(id), event == "snow_days", "{id}");
            }
        }
    }
}

#[test]
fn halloween_purchases_match_the_witch_mask_and_monster_bag_portraits() {
    const MASK: i32 = 911_010;
    const BAG: i32 = 911_018;
    let mut shop = shop_from(&stores(), 0, 500);
    halloween(&mut shop, Some(1));
    // PC ImageSets 8038 and 6901 name the actual models and material aliases, not a
    // moon-and-stars wizard hat or the generic pumpkin bucket.
    for (item, image) in [(MASK, 8038), (BAG, 6901)] {
        let listing = *shop.sc_catalogue().listing(item as u32).unwrap();
        assert_eq!(listing.icon_id, image);
        let balance = shop.sc_wallet().balance;
        assert!(shop.handle(&order(item as u32, item)).unwrap().changed);
        assert_eq!(shop.sc_wallet().balance, balance - listing.price);
        assert!(shop.inventory().state().items.iter().any(|row| row.definition_id == item));
        assert_eq!(shop.inventory().presentation(item).unwrap().icon_id, image as i32);
    }

    let mut inventory = shop.inventory().clone();
    inventory.equip_owned_definition(MASK, 1).unwrap();
    let outfit = inventory.profile_attachments(1).unwrap();
    let mut mask = Vec::new();
    put_string(&mut mask, "freestyle_<race>_<gender>_head_witchmask.adr");
    put_string(&mut mask, "freestyle-witchmask-P");
    assert!(outfit.windows(mask.len()).any(|bytes| bytes == mask));

    let fixtures = osfr_tools::housing_service::FixtureConfig::load(
        &stores().with_file_name("housing_fixtures.json"),
    ).unwrap();
    let bag = fixtures.row_for_item_definition(BAG).unwrap();
    assert_eq!(bag.model_id, 3269);
    assert_eq!(bag.texture_alias, "fun-frankiebucket-L1");
    assert_eq!(inventory.look(BAG).unwrap().texture, bag.texture_alias);
}

#[test]
fn seasonal_pet_quotes_have_their_pc_portrait_and_grant_the_quoted_pet() {
    let mut shop = shop_from(&stores(), 250_000, 0);
    use osfr_tools::game_rules::MembershipState;
    shop.sync_pet_room(7);
    for (event, id, image, price) in [
        ("halloween", 17_514, 6924_i32, 13_500),
        ("halloween", 17_520, 6925, 45_000),
        ("halloween", 17_522, 6927, 13_500),
        ("halloween", 17_556, 6926, 13_500),
        ("halloween", 30_589, 8042, 44_999),
        ("snow_days", 17_521, 6984, 45_000),
    ] {
        halloween(&mut shop, None);
        assert!(!shop.window_lists(id));
        assert!(!shop.handle(&coin_buy(id, 1)).unwrap().changed);
        shop.follow_events(|key| (key == event).then_some(1));
        assert!(shop.window_lists(id));
        shop.set_member_status(MembershipState::default());
        let replies = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
        let row = shop.inventory().definition_record_with_coin_price(id, price).unwrap();
        assert_eq!(row[12..16], image.to_le_bytes(), "{id}");
        assert!(replies.iter().any(|p| p.starts_with(&[35, 0, 37, 0])
            && p.windows(row.len()).any(|bytes| bytes == row)), "missing pet quote {id}");
        let before = shop.inventory().state().clone();
        shop.set_member_status(MembershipState::new(true, Some(0)));
        let refused = shop.handle(&coin_buy(id, 1)).unwrap();
        assert_eq!(refused.result_code, coin_shop::RESULT_NOT_A_MEMBER, "{id}");
        assert_eq!(shop.inventory().state(), &before);
        shop.set_member_status(MembershipState::default());
        let bought = shop.handle(&coin_buy(id, 1)).unwrap();
        assert_eq!(bought.result_code, coin_shop::RESULT_SUCCESS, "{id}");
        assert_eq!(shop.inventory().state().coins, before.coins - price * 9 / 10);
        assert!(shop.inventory().state().items.iter().any(|r| r.definition_id == id));
    }
    assert_ne!(shop.inventory().presentation(17_516).unwrap().icon_id, 6923);
}

// Riley Rose, 1TNyzyI62nc at 4:10–4:12: 9,999 regular, 8,999 member, 1,000 saved.
#[test]
fn fog_machine_member_can_check_out_with_exactly_the_displayed_balance() {
    use osfr_tools::game_rules::MembershipState;
    let mut shop = shop_from(&stores(), 8_999, 0);
    halloween(&mut shop, Some(OCTOBER));
    let id = 78_579;
    let buy = coin_buy(id, 1);
    let replies = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
    let row = shop.inventory().definition_record_with_coin_price(id, 9_999).unwrap();
    assert_eq!(row[12..16], 8572_i32.to_le_bytes());
    assert!(replies.iter().any(|p| p.starts_with(&[35, 0, 37, 0])
        && p.windows(row.len()).any(|bytes| bytes == row)));
    let before = shop.inventory().state().clone();
    assert_eq!(shop.handle(&buy).unwrap().result_code, coin_shop::RESULT_INSUFFICIENT_COINS);
    assert_eq!(shop.inventory().state(), &before);

    shop.set_member_status(MembershipState::new(true, None));
    assert_eq!(shop.handle(&buy).unwrap().result_code, coin_shop::RESULT_SUCCESS);
    assert_eq!(shop.inventory().state().coins, 0);
    assert!(shop.inventory().state().items.iter().any(|r| r.definition_id == id));
}

#[test]
fn seasonal_definition_prices_arrive_before_the_list_and_match_the_debit() {
    let mut shop = shop_from(&stores(), 100_000, 0);
    for (event, id) in [("halloween", 17_753), ("festival_of_hearts", 76_617)] {
        shop.follow_events(|key| (key == event).then_some(1));
        let replies = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
        let (list, definitions) = replies.split_last().unwrap();
        assert!(list.starts_with(&[165, 0, 9, 0]));
        let balance = shop.inventory().state().coins;
        assert!(shop.handle(&coin_buy(id, 1)).unwrap().changed);
        let paid = balance - shop.inventory().state().coins;
        let row = shop.inventory().definition_record_with_coin_price(id, paid).unwrap();
        assert!(definitions.iter().any(|p| p.starts_with(&[35, 0, 37, 0])
            && p.windows(row.len()).any(|bytes| bytes == row)), "{id}: missing quote for {paid}");
    }
}

#[test]
fn seasonal_packs_quote_and_deliver_the_same_pieces_once() {
    let mut shop = shop_from(&stores(), 0, 5_000);
    for (event, id, price, pieces) in [
        ("halloween", 911014, 125, &[(51, 1), (50, 1), (69820, 1)][..]),
        ("birthday_bash", 911027, 338, &[(911021, 1), (911022, 1), (911023, 4),
            (911024, 1), (911025, 2), (911026, 4)]),
        ("festival_of_hearts", 911036, 206, &[(911029, 1), (911030, 1), (911031, 1),
            (911032, 2), (911033, 1), (911034, 1), (911035, 4)]),
        ("festival_of_hearts", 911044, 206, &[(911037, 1), (911038, 1), (911039, 1),
            (911040, 2), (911041, 1), (911042, 1), (911043, 4)]),
        ("snow_days", 911091, 75, &[(911087, 1), (911088, 1)]),
        ("snow_days", 911092, 75, &[(911089, 1), (911090, 1)]),
        ("snow_days", 911093, 99, &[(911096, 1), (911098, 1), (911095, 1), (911097, 1), (911094, 1)]),
    ] {
        let request = gateway_packets::marketplace_content(&[(1, id, &[8]), (1, id, &[])]);
        let buy = order(id, id as i32);
        let before = shop.sc_wallet().clone();
        shop.follow_events(|_| None);
        assert!(shop.handle(&request).unwrap().replies.is_empty());
        assert!(!shop.handle(&buy).unwrap().changed);
        assert_eq!(shop.sc_wallet(), &before);
        shop.follow_events(|key| (key == event).then_some(1));
        let replies = shop.handle(&request).unwrap().replies;
        // 35/37 sorts by definition ID; the grant itself follows the advertised entry order.
        let ids: BTreeSet<_> = pieces.iter().map(|&(piece, _)| piece).collect();
        let definitions: Vec<u8> = ids.into_iter().flat_map(|piece|
            shop.inventory().definition_record(piece).unwrap().iter().copied()).collect();
        assert_eq!(gateway_packets::definition_batch(&replies[0]), (pieces.len() as i32, definitions));
        assert_eq!(replies[1], station_cash::content_response_packet(&[(1, id)]));
        let bought = shop.handle(&buy).unwrap();
        assert_eq!(bought.result_code, station_cash::ORDER_SUCCESS, "{id}");
        assert_eq!(shop.sc_wallet().balance, before.balance - price);
        let bag = shop.inventory().state().clone();
        assert!(!bag.items.iter().any(|row| row.definition_id == id as i32));
        let delivered: Vec<_> = bought.granted.iter().map(|&(instance, units)| {
            (bag.items.iter().find(|row| row.id == instance).unwrap().definition_id, units)
        }).collect();
        assert_eq!(delivered, pieces, "{id}");
        let paid = shop.sc_wallet().clone();
        assert!(!shop.handle(&buy).unwrap().changed);
        assert_eq!(shop.inventory().state(), &bag);
        assert_eq!(shop.sc_wallet(), &paid);
    }
}

#[test]
fn packs_never_charge_for_missing_prizes_or_a_partial_grant() {
    let mut shop = shop_from(&stores(), 0, 1_000);
    shop.follow_events(|_| Some(1));
    let wallet = shop.sc_wallet().clone();
    let bag = shop.inventory().state().clone();
    for id in [911015, 911016, 911274] {
        assert!(!shop.lists_bundle(id));
        assert!(!shop.handle(&order(id, id as i32)).unwrap().changed);
    }
    assert!(!shop.handle(&gateway_packets::marketplace_order(3, 911091, 1, "12")).unwrap().changed);
    assert_eq!(shop.sc_wallet(), &wallet);
    assert_eq!(shop.inventory().state(), &bag);

    let buy = order(4, 911091);
    let mut short = CoinShop::new(&release(), shop.inventory().clone(),
        StoreCatalogue::load(&stores()).unwrap(), bag.bag_stacks() + 1, None, wallet.clone()).unwrap();
    short.follow_events(|_| Some(1));
    assert_eq!(short.handle(&buy).unwrap().result_code, station_cash::ORDER_FAILURE);
    assert_eq!(short.inventory().state(), &bag);
    assert_eq!(short.sc_wallet(), &wallet);

    shop.open_sc_merchant(vec![911091]);
    let paid = shop.buy_open_bundle(911091, 1, 4, false, &mut |_, _| None).unwrap();
    assert!(paid.changed);
    assert_eq!(paid.replies.iter().filter(|p| p.starts_with(&[38, 0, 2, 0])).count(), 2);
    assert!(paid.replies.iter().any(|p| p.starts_with(&[66, 0, 44, 0])));
    assert!(!paid.replies.iter().any(|p| p.starts_with(&[66, 0, 4, 0])));
    assert!(!shop.handle(&buy).unwrap().changed);
    assert_eq!(shop.sc_wallet().balance, 925);
}

#[test]
fn seasonal_shelves_grant_the_right_items_only_while_open() {
    let mut shop = shop_from(&stores(), 10_000, 500);
    for (event, item, price, exclusive) in [
        ("halloween", 17_753, 2_500, Some(69_442)),
        ("festival_of_hearts", 76_822, 2_000, Some(17_893)),
        ("snow_days", 36_154, 200, None),
        ("birthday_bash", 77_451, 100, None),
    ] {
        shop.follow_events(|key| (key == event).then_some(1));
        assert!(shop.window_lists(item));
        assert!(shop.sc_catalogue().listing(item as u32).is_none());
        if let Some(exclusive) = exclusive {
            assert!(shop.sc_catalogue().listing(exclusive).is_some());
        }
        for surface in [22_946, 22_948] {
            assert_eq!(shop.sc_catalogue().listing(surface).is_some(), event == "halloween");
        }
        let balance = shop.inventory().state().coins;
        let bought = shop.handle(&coin_buy(item, 1)).unwrap();
        assert_eq!(bought.result_code, coin_shop::RESULT_SUCCESS, "{item}");
        assert!(shop.inventory().state().items.iter().any(|row| row.definition_id == item));
        assert_eq!(shop.inventory().state().coins, balance - price);
        shop.follow_events(|_| None);
        assert!(!shop.handle(&coin_buy(item, 1)).unwrap().changed);
        assert_eq!(shop.inventory().state().coins, balance - price);
        if let Some(exclusive) = exclusive {
            assert!(shop.sc_catalogue().listing(exclusive).is_none());
        }
    }
    for (item, price) in [(53, 12), (54, 12), (57, 12), (865, 540), (867, 540)] {
        let balance = shop.inventory().state().coins;
        assert_eq!(shop.handle(&coin_buy(item, 1)).unwrap().result_code, coin_shop::RESULT_SUCCESS);
        assert_eq!(shop.inventory().state().coins, balance - price);
    }
}

/// The client greys nothing out for a refusal, so a listed row that no buyer can have looks for sale.
/// The purchase itself says which rows those are: with every event running and an empty purse, all
/// others only ask for coins.
#[test]
fn the_login_lists_hold_exactly_what_can_be_bought() {
    let mut lists = osfr_tools::startup_snapshot::StartupSnapshot::load(
        &stores().with_file_name("startup").join("snapshot.json"),
    ).unwrap().catalogues.coin_store;
    let ids = |lists: &osfr_tools::startup_snapshot::CoinStoreSnapshot| -> BTreeSet<i32> {
        lists.static_items.iter().chain(&lists.dynamic_items).map(|row| row.id).collect()
    };
    let before = ids(&lists);
    let mut game = Gameplay::load(&release(), None).unwrap();
    game.adopt_coin_store_lists(&mut lists);
    let after = ids(&lists);

    let mut shop = shop_from(&stores(), 0, 500);
    shop.follow_events(|_| Some(1));
    shop.sync_pet_room(100);
    let bank = osfr_tools::bank::Bank::load(stores().parent().unwrap()).unwrap().unwrap();
    let mut wanted: BTreeSet<i32> = (bank.coin_store_records(shop.inventory().state()).iter())
        .map(|record| record.0).filter(|id| before.contains(id)).collect();
    for &id in &before {
        shop.open_merchant(vec![id], false);
        let result = shop.buy(1, id, 1).unwrap().result_code;
        if !matches!(result, coin_shop::RESULT_INVALID_ITEM | coin_shop::RESULT_SERVICE_UNAVAILABLE) {
            wanted.insert(id);
        }
    }
    let gone: Vec<_> = before.difference(&after).collect();
    println!("{} rows before, {} after, gone: {gone:?}", before.len(), after.len());
    assert_eq!(after, wanted);
    assert!(!gone.is_empty());
}

/// One colour that only its palette has (client `TintGroupMappings.txt`); the shop knows no fourth.
/// A row whose definition comes after the list stays blank ("NaN") until its category is opened
/// again, so the first window of a session brings every one that the login lacks, and only once.
#[test]
fn the_first_window_brings_every_listed_definition_before_the_list() {
    let mut lists = osfr_tools::startup_snapshot::StartupSnapshot::load(
        &stores().with_file_name("startup").join("snapshot.json"),
    ).unwrap().catalogues.coin_store;
    let mut game = Gameplay::load(&release(), None).unwrap();
    game.adopt_coin_store_lists(&mut lists);
    let mut shop = shop_from(&stores(), 0, 0);
    shop.follow_events(|_| None);
    shop.set_store_lists(coin_shop::StoreLists {
        static_ids: lists.static_items.iter().map(|row| row.id).collect(),
        dynamic: lists.dynamic_items.iter().map(|row| (row.id, row.unknown_words, row.unknown_flags)).collect(),
    });
    let missing: Vec<i32> = lists.static_items.iter().map(|row| row.id)
        .filter(|&id| !shop.inventory().definition_was_captured(id)).collect();
    assert!(!missing.is_empty());
    let brought = |replies: &[Vec<u8>], shop: &CoinShop| {
        let (list, batches) = replies.split_last().unwrap();
        assert!(list.starts_with(&[165, 0, 9, 0]));
        let sent = |id: &&i32| {
            // Id, name, description and icon: a corrected price may follow.
            let row = &shop.inventory().definition_record(**id).unwrap()[..16];
            batches.iter().any(|batch| batch.windows(row.len()).any(|bytes| bytes == row))
        };
        missing.iter().filter(sent).count()
    };
    let first = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
    println!("{} definitions, {} bytes in {} packets", missing.len(),
        first.iter().map(Vec::len).sum::<usize>(), first.len());
    assert_eq!(brought(&first, &shop), missing.len());
    let second = shop.handle(&[165, 0, 8, 0]).unwrap().replies;
    assert!(brought(&second, &shop) * 20 < missing.len(), "only the corrected prices come again");
}

#[test]
fn no_listed_row_offers_a_colour_that_the_purchase_refuses() {
    let mut lists = osfr_tools::startup_snapshot::StartupSnapshot::load(
        &stores().with_file_name("startup").join("snapshot.json"),
    ).unwrap().catalogues.coin_store;
    let mut game = Gameplay::load(&release(), None).unwrap();
    game.adopt_coin_store_lists(&mut lists);
    let mut shop = shop_from(&stores(), 0, 500);
    shop.follow_events(|_| Some(1));
    shop.sync_pet_room(100);
    let mut offered = BTreeMap::new();
    for row in lists.static_items.iter().chain(&lists.dynamic_items) {
        let palette = row.unknown_words[2];
        let tint: i32 = match palette {
            0 => continue,
            1 => 228,
            2 => 227,
            3 => 96,
            other => panic!("item {} offers the unknown palette {other}", row.id),
        };
        let mut order = coin_buy(row.id, 1);
        order[20..24].copy_from_slice(&tint.to_le_bytes());
        let result = shop.handle(&order).unwrap().result_code;
        assert_eq!(result, coin_shop::RESULT_INSUFFICIENT_COINS, "item {} in colour {tint}", row.id);
        *offered.entry(palette).or_insert(0) += 1;
    }
    println!("rows that offer colours, by palette: {offered:?}");
    // Bermuda Shorts: the captured palette, no longer refused.
    let shorts = lists.static_items.iter().find(|row| row.id == 76_474).unwrap();
    assert_eq!(shorts.unknown_words[2], 1);
}

#[test]
fn captured_static_and_dynamic_stock_leave_and_return_with_the_event() {
    let mut lists = osfr_tools::startup_snapshot::StartupSnapshot::load(
        &stores().with_file_name("startup").join("snapshot.json"),
    ).unwrap().catalogues.coin_store;
    let raven = 17_514;
    let mut game = Gameplay::load(&release(), None).unwrap();
    let character = CharacterState {
        guid: 7, zone_id: 0, position: [0.0; 3], rotation: [1.0, 0.0, 0.0],
    };
    let live = Scratch::new("captured-shelf");
    let mut expected = [FENCE, raven].map(|id| {
        lists.static_items.iter().chain(&lists.dynamic_items).find(|r| r.id == id).unwrap().clone()
    });
    // The captured fence offers palette 1, but the item has no colours and the purchase refuses them.
    assert_eq!(expected[0].unknown_words[2], 1);
    expected[0].unknown_words[2] = 0;
    game.adopt_coin_store_lists(&mut lists);
    assert!(!lists.static_items.iter().any(|r| [FENCE, raven].contains(&r.id)));
    for (time, open) in [(JULY, false), (OCTOBER, true), (JULY, false), (OCTOBER, true)] {
        game.set_event_clock(Some(time));
        game.set_world_dir(Some(live.0.clone())).unwrap();
        let out = game.handle_in_world(&[165, 0, 8, 0], &character, 1_000).unwrap();
        let update = out.replies.iter().find(|p| p.starts_with(&[165, 0, 9, 0])).unwrap();
        for row in &expected {
            let mut records = update[8..].chunks_exact(19).filter(|r| r[..4] == row.id.to_le_bytes());
            let record = records.next();
            assert_eq!(record.is_some(), open, "item {} at {time}", row.id);
            if let Some(record) = record {
                assert_eq!(record[4..16], row.unknown_words.map(u32::to_le_bytes).as_flattened()[..]);
                assert_eq!(record[16..], row.unknown_flags);
                assert!(records.next().is_none(), "duplicate listing {}", row.id);
            }
        }
    }
}

#[test]
fn verified_finishes_sell_in_their_native_shops() {
    let mut shop = shop_from(&stores(), 100_000, 500);
    let snapshot = osfr_tools::startup_snapshot::StartupSnapshot::load(
        &stores().with_file_name("startup").join("snapshot.json"),
    ).unwrap();
    let lists = snapshot.catalogues.coin_store;
    shop.set_store_lists(coin_shop::StoreLists {
        static_ids: lists.static_items.iter().map(|row| row.id).collect(),
        dynamic: lists.dynamic_items.iter().map(|row| (row.id, row.unknown_words, row.unknown_flags)).collect(),
    });
    halloween(&mut shop, None);
    for (id, price) in [
        (27_959, 15), (27_972, 15), (76_778, 10_000), (76_780, 10_000),
        (76_788, 10_000), (76_799, 10_000),
    ] {
        assert!(shop.window_lists(id));
        let balance = shop.inventory().state().coins;
        assert!(shop.handle(&coin_buy(id, 1)).unwrap().changed, "finish {id}");
        assert_eq!(shop.inventory().state().coins, balance - price);
    }
    for id in [22_946, 22_948] {
        assert!(shop.sc_catalogue().listing(id).is_none());
    }
    halloween(&mut shop, Some(1));
    for id in [22_946, 22_948] {
        let price = shop.sc_catalogue().listing(id).unwrap().price;
        let balance = shop.sc_wallet().balance;
        assert!(shop.handle(&order(id, id as i32)).unwrap().changed, "finish {id}");
        assert_eq!(shop.sc_wallet().balance, balance - price);
        assert!(shop.inventory().state().items.iter().any(|row| row.definition_id == id as i32));
    }
}

#[test]
fn currency_and_price_come_from_the_audited_rows() {
    let rows = rows();
    let coins = |id: i64| rows[&id]["purchase_price_coins"].as_u64();
    let sc = |id: i64| {
        rows[&id]["sc_price"]
            .as_u64()
            .filter(|_| rows[&id]["earn_only"] != true)
    };
    let event = |id: i64| rows[&id]["live_event"].as_str().map(str::to_owned);
    // Coin Shop rows back on coins at the Coin Shop price, not Station Cash.
    for (id, price) in [
        (16_840, 50),
        (17_750, 100),
        (17_753, 2_500),
        (76_822, 2_000),
        (36_154, 200),
        (77_451, 100),
        (16_858, 5_000),
        (16_039, 750),
        (14_299, 50),
        (14_308, 20_000),
    ] {
        assert_eq!(
            (coins(id), sc(id)),
            (Some(price), None),
            "{id} is a Coin Shop row"
        );
    }

    // Wiki Coin Shop prices: the Halloween and Snow Days pet pals, the Lovely T-Shirt.
    for (id, price) in [
        (17_520, 45_000),
        (30_589, 44_999),
        (10_469, 9_000),
        (17_521, 45_000),
        (76_826, 34),
    ] {
        assert_eq!(coins(id), Some(price), "{id}");
    }
    // Marketplace rows off coins.
    for (id, price) in [
        (69_836, 199),
        (69_158, 199),
        (76_548, 199),
        (4_826, 250),
        (7_882, 349),
        (77_460, 49),
    ] {
        assert_eq!(
            (coins(id), sc(id)),
            (None, Some(price)),
            "{id} is a Marketplace row"
        );
        assert_eq!(rows[&id]["no_sale"], true);
    }
    // Reward-only items are not sold; a chest ride keeps its value as earn-only.
    for id in [9_091, 77_450, 77_445, 76_707, 76_538, 76_592, 14_309] {
        assert_eq!((coins(id), sc(id)), (None, None), "{id} is only a reward");
    }
    assert_eq!(rows[&79_451]["earn_only"], true);
    // Event stock is tagged with its event; the permanent camp is not.
    assert_eq!(event(16_840).as_deref(), Some("halloween"));
    assert_eq!(event(41).as_deref(), Some("turkey_dance"));
    assert_eq!(event(76_613).as_deref(), Some("childs_play"));
    assert_eq!(event(14_299), None);
    assert_eq!(event(7_882), None, "the regular Bat colours are year-round");
}

#[test]
fn every_event_tag_and_limit_is_well_formed() {
    let calendar: Value =
        serde_json::from_slice(&fs::read(stores().with_file_name("event_calendar.json")).unwrap())
            .unwrap();
    let keys: BTreeSet<&str> = (calendar["events"].as_array().unwrap().iter())
        .map(|event| event["key"].as_str().unwrap())
        .collect();
    let rows = rows();
    let mut tagged = 0;
    for (id, row) in &rows {
        if let Some(key) = row["live_event"].as_str() {
            tagged += 1;
            assert!(
                keys.contains(key),
                "{id}: {key} is not an event_calendar.json key"
            );
            assert!(
                row["source_tags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tag| tag == "B2S"),
                "{id}: an event row names its audit (B2S)"
            );
        }
        if row["stock_per_event"].is_u64() {
            assert!(
                row["live_event"].is_string(),
                "{id}: a per-event stock needs its event"
            );
        }
    }
    assert!(tagged >= 260, "the audited event stock is tagged: {tagged}");
    for id in LIMITED {
        assert_eq!(rows[&(id as i64)]["stock_per_event"], 200);
        assert_eq!(rows[&(id as i64)]["stock_group"], LIMITED_GROUP);
        assert_eq!(rows[&(id as i64)]["live_event"], "halloween");
    }
}

/// The LIMITED EDITION Werewolf Outfit: 200 per Halloween across all its rows, and a new
/// Halloween (a new run) starts the count again.
#[test]
fn a_stock_cap_is_shared_across_rows_and_resets_at_the_next_event() {
    let scratch = Scratch::new("stock");
    let ledger_path = scratch.0.join("shop-stock.json");
    let limit = Limit {
        group: LIMITED_GROUP.into(),
        event: Some("halloween".into()),
        per_event: Some(200),
        per_player: None,
    };
    // 199 already sold this run, by other characters.
    let mut ledger = Ledger::default();
    ledger.take(&limit, 1, 99, 199);
    ledger.save(&ledger_path).unwrap();

    let mut shop = shop_from(&stores(), 0, 10_000);
    shop.set_stock_file(ledger_path.clone());
    shop.set_buyer(7);
    halloween(&mut shop, Some(1));
    let bought = shop.handle(&order(1, LIMITED[1])).unwrap();
    assert_eq!(bought.result_code, station_cash::ORDER_SUCCESS, "the 200th");
    assert!(bought.changed);
    assert_eq!(
        Ledger::load(&ledger_path).unwrap().remaining(&limit, 1),
        Some(0)
    );

    let wallet = shop.sc_wallet().balance;
    let refused = shop.handle(&order(2, LIMITED[2])).unwrap();
    assert_eq!(
        refused.result_code,
        station_cash::ORDER_FAILURE,
        "another colour shares it"
    );
    assert!(!refused.changed);
    assert!(
        says(&refused.replies, "sold out"),
        "the player is told it is gone"
    );
    assert_eq!(shop.sc_wallet().balance, wallet, "nothing was paid");

    // The next Halloween is a new run: the counter starts again.
    halloween(&mut shop, Some(2));
    let bought = shop.handle(&order(3, LIMITED[0])).unwrap();
    assert_eq!(
        bought.result_code,
        station_cash::ORDER_SUCCESS,
        "next year's first"
    );
    let ledger = Ledger::load(&ledger_path).unwrap();
    assert_eq!(ledger.remaining(&limit, 2), Some(199));
    assert_eq!(ledger.counters[LIMITED_GROUP].players[&7], 1);
}

/// `per_player` counts one character's buys; another character still may.
#[test]
fn a_per_player_cap_refuses_the_second_buy() {
    let scratch = Scratch::new("per-player");
    let mut stores: Value = serde_json::from_slice(&fs::read(stores()).unwrap()).unwrap();
    for row in stores["items"].as_array_mut().unwrap() {
        if row["item_id"] == FENCE {
            row["per_player"] = 1.into();
        }
    }
    let path = scratch.0.join("stores.json");
    fs::write(&path, serde_json::to_vec(&stores).unwrap()).unwrap();
    let mut shop = shop_from(&path, 10_000, 0);
    shop.set_stock_file(scratch.0.join("shop-stock.json"));
    halloween(&mut shop, Some(1));
    shop.set_buyer(7);
    let first = shop.handle(&coin_buy(FENCE, 1)).unwrap();
    assert_eq!(first.result_code, coin_shop::RESULT_SUCCESS);
    let coins = shop.inventory().state().coins;
    let second = shop.handle(&coin_buy(FENCE, 1)).unwrap();
    assert_eq!(
        second.result_code,
        coin_shop::RESULT_INVALID_QUANTITY,
        "a second for the same buyer"
    );
    assert!(!second.changed);
    assert!(says(&second.replies, "as many of that item"), "told why");
    assert_eq!(shop.inventory().state().coins, coins, "nothing was paid");
    shop.set_buyer(8);
    let other = shop.handle(&coin_buy(FENCE, 1)).unwrap();
    assert_eq!(
        other.result_code,
        coin_shop::RESULT_SUCCESS,
        "another character may"
    );
}

/// A malformed limit is refused when the catalogue loads.
#[test]
fn a_malformed_event_or_stock_field_is_refused_at_load() {
    let scratch = Scratch::new("refused");
    let edits: [(&str, fn(&mut Value)); 4] = [
        ("stock without an event", |row| {
            row.as_object_mut().unwrap().remove("live_event");
            row["stock_per_event"] = 5.into();
        }),
        ("zero stock", |row| row["stock_per_event"] = 0.into()),
        ("a group without a cap", |row| {
            row["stock_group"] = "lonely".into()
        }),
        ("an empty event key", |row| row["live_event"] = "".into()),
    ];
    for (label, edit) in edits {
        let mut stores: Value = serde_json::from_slice(&fs::read(stores()).unwrap()).unwrap();
        for row in stores["items"].as_array_mut().unwrap() {
            if row["item_id"] == FENCE {
                edit(row);
            }
        }
        let path = scratch.0.join("stores.json");
        fs::write(&path, serde_json::to_vec(&stores).unwrap()).unwrap();
        assert!(
            StoreCatalogue::load(&path).is_err(),
            "{label} must be refused"
        );
    }
}

/// Owner follow-up: each ride family is one Marketplace sub-category under its ride type, holding
/// the family's rides (the stock client's colour picker tints one item; it cannot pick between
/// the separate ride items a family is made of).
#[test]
fn ride_families_list_together_under_their_ride_type() {
    let shop = shop_from(&stores(), 0, 0);
    let catalogue = shop.sc_catalogue();
    let config = catalogue.config();
    let dragons = (config.ride_families.iter())
        .find(|family| family.key == "dragon")
        .expect("the dragon family");
    for item in [76_856, 76_855, 77_471] {
        let listing = catalogue.listing(item).expect("a dragon is listed");
        assert_eq!(
            listing.group, dragons.category_id,
            "{item} lists in its family"
        );
    }
    let winged = (config.ride_categories.iter())
        .find(|ride| ride.key == dragons.parent)
        .expect("the family's ride type");
    // The 66/7 tree names the family under its ride type, and the 66/6 groups carry it.
    let packets = station_cash::catalogue_packets(catalogue);
    let tree = (packets.iter())
        .find(|packet| packet.starts_with(&[66, 0, 7, 0]))
        .expect("the category tree");
    assert!(
        contains_u32(tree, dragons.category_id) && contains_u32(tree, dragons.category_name_id)
    );
    assert!(contains_u32(tree, winged.category_id));
    // 25 rides in 10 families: the ride types show 52 entries where they showed 67.
    let rows = rows();
    let family_rows = (rows.values())
        .filter(|row| row["family"].is_string())
        .count();
    assert_eq!((config.ride_families.len(), family_rows), (10, 25));
    for row in rows.values().filter(|row| row["family"].is_string()) {
        assert!(
            row["variant"].is_string(),
            "{}: a family row names its variant",
            row["item_id"]
        );
    }
}

#[test]
fn an_unknown_family_is_refused_and_a_stray_one_keeps_its_ride_type() {
    let scratch = Scratch::new("families");
    let edit = |label: &str, change: fn(&mut Value)| {
        let mut stores: Value = serde_json::from_slice(&fs::read(stores()).unwrap()).unwrap();
        for row in stores["items"].as_array_mut().unwrap() {
            if row["item_id"] == 76_856 {
                change(row);
            }
        }
        let path = scratch.0.join(format!("{label}.json"));
        fs::write(&path, serde_json::to_vec(&stores).unwrap()).unwrap();
        path
    };
    // A key no family names is refused at load.
    let unknown = edit("unknown", |row| row["family"] = "no_such_family".into());
    assert!(
        StoreCatalogue::load(&unknown).is_err(),
        "an unknown family is refused"
    );
    // A row of another ride type keeps its type: a stray family tag never hides a ride.
    let stray = edit("stray", |row| row["ride_category"] = "mechanical".into());
    let shop = shop_from(&stray, 0, 0);
    let config = shop.sc_catalogue().config();
    let mechanical = (config.ride_categories.iter())
        .find(|ride| ride.category_id == 5)
        .expect("the Mechanical ride type");
    let listing = shop.sc_catalogue().listing(76_856).expect("still listed");
    assert_eq!(listing.group, mechanical.category_id);
}

/// C1 (rc-0137): Halloween stock that no login list carries (69819, one of the 21 rows L1172 priced
/// in coins that no list or vendor had) joins the gamedock window's dynamic list (165/9, every
/// flag clear) and its buys only while Halloween runs.
#[test]
fn unlisted_event_stock_is_a_window_row_only_in_season() {
    let item = 69_819;
    let mut shop = shop_from(&stores(), 10_000, 0);
    shop.set_store_lists(coin_shop::StoreLists {
        static_ids: BTreeSet::from([BANNER]),
        dynamic: Vec::new(),
    });
    let listed = |shop: &mut CoinShop| {
        let update = shop.handle(&[165, 0, 8, 0]).unwrap().replies.pop().unwrap();
        assert_eq!(&update[..4], &[165, 0, 9, 0]);
        let count = u32::from_le_bytes(update[4..8].try_into().unwrap()) as usize;
        (0..count).any(|index| {
            let at = 8 + index * 19;
            i32::from_le_bytes(update[at..at + 4].try_into().unwrap()) == item
                && update[at + 16..at + 19] == [0, 0, 0]
        })
    };
    halloween(&mut shop, Some(OCTOBER));
    assert!(shop.window_lists(item) && listed(&mut shop), "listed while Halloween runs");
    halloween(&mut shop, None);
    assert!(!shop.window_lists(item) && !listed(&mut shop), "gone once it ends");
    assert!(shop.window_lists(BANNER), "a static row stays a window row");
}
