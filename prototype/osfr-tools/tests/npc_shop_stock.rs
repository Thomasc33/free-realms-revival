//! T774: an NPC shop only opens when it has stock to list.
//!
//! A vendor-role NPC with no priced `vendors.json` stock used to offer the Shop
//! choice, and the client opened an empty merchant window (native 2026-10-26, Mr.
//! Twinkle). `npc_interaction::build_options` now offers Shop only when the
//! merchant window has a priced row, so the 165/10 list the client receives is
//! never empty. This suite is the content gate:
//!
//! - every vendor-role NPC in `npcs/*.json` either offers Shop and advertises its
//!   available stock through the real in-world dispatch, or offers no Shop at
//!   all; the declared shops and the unstocked exceptions are checked by id, so an edit cannot empty a
//!   shop or add one without stock;
//! - Mr. Twinkle (9_500_000_758) offers no Shop because no item-level stock is
//!   recovered for him (see `notes/Autopilot/T774.md`), a choice the menu does not
//!   offer is refused without consuming the menu, and his Talk choice still opens
//!   the dialogue through the real gateway.
//!
//! Client evidence: the 26/9 menu reader chain `00aa2360 -> 00aa2220 -> 00aa1600`
//! with the option reader `00a9dca0`; the 26/8/26/10 constructors `008b6bc0` /
//! `00a36f80`; the 165/10 coin merchant list `00c78fb0`, whose record/row readers
//! `00b33020`/`00b29cd0` `decode_coin_merchant_list_165_10` mirrors.

#[path = "common/gateway_vendor.rs"]
mod gateway_vendor;
#[path = "common/npc_greetings.rs"]
mod npc_greetings;
#[path = "common/round70_content.rs"]
mod round70_content;
#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[allow(dead_code)]
#[path = "../src/restoration/piece_096.rs"]
mod piece_096;

use gateway_vendor::{NOW, coin_buy_packet, completions, connect_with, count_definition, send};
use npc_greetings::{content_dir, interact, npc_position, npc_record, read_json, select, service};
use osfr_tools::{
    character_store::CharacterState,
    game_rules::{GameRuleSet, MembershipState, RulePolicy},
    gameplay::Gameplay,
    gateway::Gateway,
    inventory::Inventory,
    npc_interaction::{MerchantGroupV2, NpcAction, decode_coin_merchant_list_165_10},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

/// The vendor the owner found with an empty window (native 2026-10-26).
const MR_TWINKLE: u64 = 9_500_000_758;
const THERIN: u64 = 9_000_000_217;
const CALLAHAN: u64 = 9_000_000_072;
const DIPLOMA: i32 = 77;
const SMITTY: u64 = 9_000_000_206;
const LAVARIUS: u64 = 9_000_000_376;
const ORB: i32 = 49_605;
const BULLSEYE: u64 = 9_600_000_003;
const BLUE: i32 = 45_090;
const RED: i32 = 45_091;
/// The NPC file that carries Mr. Twinkle's row.
const MR_TWINKLE_FILE: &str = "snowhill.json";
/// Both of Tiger's catalogues contain only the three obsolete admission tickets.
const TICKET_ONLY: [u64; 2] = [9_500_000_069, 9_500_000_774];
/// First UTC hour of each town's visit, in client arrival order.
const TRAVELLER: [u64; 6] = [
    9_500_000_569, 9_500_000_739, 9_500_000_113, 9_500_000_014, 9_500_000_376, 9_500_000_811,
];
/// Vendor-role NPCs with no priced stock: no Shop choice, so no empty window.
const NO_SHOP_VENDORS: usize = NO_SHOP.len();
/// The vendor-role NPCs that offer no Shop, pinned so a stock change or a new
/// vendor without stock has to be a deliberate content edit. Each is listed with
/// its reason in `vendors.json` `unstocked_vendors`: no trade (camp guards,
/// recruits, trainers, the camp cook), aggregate records with no single NPC
/// name, Station Cash Marketplace openers, the banker, the skate-minigame host,
/// goods the coin store refuses (deeds, T871 housing fixtures), Muglap, whose
/// only client name id reads "Coin Farmer Muglap", the two Luau hosts without
/// grantable stock, the duplicate Seaside Chip Numbwing record, and
/// the owner's two calls (no ore and bars at Flashbang, no pets at Saffron).
const NO_SHOP: &[u64] = &[
    9_000_000_106,
    9_000_000_196,
    9_000_000_334,
    9_000_000_387,
    9_500_000_005,
    9_500_000_283,
    9_500_000_284,
    9_500_000_285,
    9_500_000_288,
    9_500_000_289,
    9_500_000_290,
    9_500_000_291,
    9_500_000_309,
    9_500_000_313,
    9_500_000_463,
    9_500_000_473,
    9_500_000_492,
    9_500_000_529,
    9_500_000_540,
    9_500_001_540,
    9_500_000_549,
    9_500_000_563,
    9_500_000_566,
    9_500_000_584,
    9_500_000_593,
    9_500_000_601,
    9_500_000_748,
    9_500_000_758,
    9_500_000_852,
    9_500_000_936,
];

/// Every vendor-role NPC row, keyed by id, with its name for failure messages.
/// There is no shared enumerator: `vendor_stock_coverage` scopes itself to six
/// hubs, and the content gate needs every file.
fn vendor_npcs(content: &Path) -> BTreeMap<u64, String> {
    let mut npcs = BTreeMap::new();
    for entry in fs::read_dir(content.join("npcs")).expect("NPC content directory reads") {
        let path = entry.expect("NPC directory entry reads").path();
        if !path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            continue;
        }
        for record in read_json(&path)["records"]
            .as_array()
            .expect("NPC records are an array")
        {
            let vendor = record["roles"]
                .as_array()
                .is_some_and(|roles| roles.iter().any(|role| role.as_str() == Some("vendor")));
            if !vendor {
                continue;
            }
            npcs.insert(
                record["npc_id"].as_u64().expect("NPC id is an integer"),
                record["name"]
                    .as_str()
                    .expect("NPC name is a string")
                    .into(),
            );
        }
    }
    npcs
}

/// The mapped stock the window must list, with the server's store price checked:
/// a row without a positive purchase price is not stock.
fn priced_stock(vendors: &Value, prices: &BTreeMap<i32, &Value>, npc_id: u64) -> BTreeSet<i32> {
    vendors["vendors"]
        .as_array()
        .expect("vendor records are an array")
        .iter()
        .find(|row| row["npc_id"].as_u64() == Some(npc_id))
        .into_iter()
        .flat_map(|row| {
            row["item_ids"]
                .as_array()
                .expect("runtime item_ids are an array")
        })
        .map(|value| {
            let item_id = i32::try_from(value.as_i64().expect("item ID is an integer"))
                .expect("item ID fits i32");
            let price = prices
                .get(&item_id)
                .unwrap_or_else(|| panic!("NPC {npc_id} item {item_id} has no store row"));
            assert!(
                price["purchase_price_coins"]
                    .as_u64()
                    .is_some_and(|price| price > 0),
                "NPC {npc_id} item {item_id} has no positive purchase price"
            );
            item_id
        })
        .collect()
}

/// The gateway reference character at `position` in the open world. The vendor
/// fixture cannot host a stockless vendor (`VendorFixture::for_vendor` requires a
/// Shop option), so this suite places the reference character itself.
fn reference_character_at(position: [f32; 3]) -> CharacterState {
    let mut character = Gateway::reference_state(&round70_content::reference())
        .expect("the gateway reference character loads");
    character.zone_id = 0;
    character.position = position;
    character.rotation = [1.0, 0.0, 0.0];
    character
}

/// Every vendor-role NPC: check the menu and the actual 26/8 -> 26/10 -> 165/10
/// window. Cover every item in a rotating catalogue across consecutive visits.
#[test]
fn every_vendor_shop_the_menu_offers_lists_its_priced_stock() {
    let content = content_dir();
    let vendors = read_json(&content.join("vendors.json"));
    let stores = read_json(&content.join("stores.json"));
    let prices = stores["items"].as_array().unwrap().iter()
        .map(|row| (i32::try_from(row["item_id"].as_i64().unwrap()).unwrap(), row))
        .collect::<BTreeMap<_, _>>();
    let npcs = vendor_npcs(&content);
    let mut declared: BTreeSet<_> = vendors["vendors"].as_array().unwrap().iter()
        .map(|vendor| vendor["npc_id"].as_u64().unwrap())
        .collect();
    assert_eq!(npcs.len(), declared.len() + NO_SHOP_VENDORS);
    // No quest engine is attached in this pass. The quest window is exercised below.
    assert!(declared.remove(&THERIN));
    assert!(declared.remove(&CALLAHAN));
    assert!(declared.remove(&SMITTY));
    assert!(declared.remove(&LAVARIUS));
    assert_eq!(priced_stock(&vendors, &prices, LAVARIUS), BTreeSet::from([ORB]));
    assert!(declared.remove(&BULLSEYE));
    assert_eq!(priced_stock(&vendors, &prices, BULLSEYE), BTreeSet::from([45_094]));
    assert_eq!(priced_stock(&vendors, &prices, CALLAHAN), BTreeSet::from([DIPLOMA]));
    assert_eq!(priced_stock(&vendors, &prices, SMITTY), BTreeSet::from([48_327]));
    assert_eq!(priced_stock(&vendors, &prices, THERIN), BTreeSet::from([BLUE, RED]));
    for id in TICKET_ONLY {
        assert!(declared.remove(&id));
        assert_eq!(priced_stock(&vendors, &prices, id), BTreeSet::from([70455, 70456, 70457]));
    }
    let mut service = service();
    let inventory = Inventory::load(&round70_content::with_released_items(), None)
        .expect("the runtime item catalogue loads");
    let source = round70_content::with_released_items();
    let state = qualified(&source);
    let mut game = Gameplay::load(&source, Some(state)).unwrap();
    game.set_game_rules(GameRuleSet::default());
    let mut purchases = 0;

    let mut shops = BTreeSet::new();
    let mut no_shop = BTreeSet::new();
    let mut now = NOW;
    for (npc_id, name) in &npcs {
        let (zone, position) = service
            .location(*npc_id)
            .unwrap_or_else(|| panic!("NPC {npc_id} ({name}) has a location"));
        let menu = service
            .interact(*npc_id, zone, position, None)
            .unwrap_or_else(|error| panic!("NPC {npc_id} ({name}) interaction: {error:?}"));
        let Some(shop) = menu
            .options
            .iter()
            .find(|option| option.action == NpcAction::Shop)
        else {
            no_shop.insert(*npc_id);
            continue;
        };
        let expected = priced_stock(&vendors, &prices, *npc_id);
        assert!(
            !expected.is_empty(),
            "NPC {npc_id} ({name}) offers Shop without priced stock"
        );
        for item_id in &expected {
            assert!(
                inventory.has_definition(*item_id),
                "NPC {npc_id} ({name}) item {item_id} has no runtime definition"
            );
        }

        let character = npc_greetings::character_at(position);
        let town = TRAVELLER.iter().position(|id| id == npc_id);
        let mut advertised = BTreeSet::new();
        let visits = if town.is_some() { expected.len() } else { 1 };
        for round in 0..visits {
            if let Some(stop) = town {
                let hour = round * TRAVELLER.len() + stop;
                game.set_event_clock(Some(hour as u64 * 3_600_000));
                now += 2_000;
                game.tick(&character, now).unwrap();
            }
            let window = open_stock(&mut game, *npc_id, name, &character, shop.id as u32, now);
            let items = stock_ids(&window);
            assert_eq!(items.len(), window.entries.len(), "duplicate stock at {name}");
            let fresh: Vec<_> = items.difference(&advertised).copied().collect();
            for row in &window.entries {
                let id = row.item_id as i32;
                let p = inventory.presentation(id).unwrap();
                assert_eq!((row.name_id, row.description_id, row.icon_id, row.tint_value),
                    (p.name_id as u32, p.description_id as u32, p.icon_id as u32, p.icon_tint as u32),
                    "{name} item {id}: window and bag disagree");
                assert_ne!(row.icon_id, 0, "{name} item {id}: no icon");
                assert_eq!(row.members_only, matches!(id, 7885 | 10387 | 17554), "{name} item {id}");
                // The item table itself assigns apple art to several unrelated ingredients.
                if matches!(id, 2871..=2874 | 2891 | 2892 | 2901 | 2903 | 2905 | 2907) {
                    assert!(!matches!(row.icon_id, 195 | 196), "{name} item {id}: apple art");
                }
                assert!(!matches!(id, 2591..=2593), "{name} advertises a Marketplace potion");
            }
            for member in [false, true] {
                // Keep each buyer below the normal bag and pet limits even at large shops.
                for batch in fresh.chunks(32) {
                    let mut buyer = game.clone();
                    buyer.set_game_rules(GameRuleSet::new(MembershipState::new(member, None), RulePolicy::default()));
                    buyer.handle_in_world(&[165, 0, 8, 0], &character, now).unwrap();
                    for &item in batch {
                        let row = prices[&item];
                        // Gloria's three Pet Pals are sold exclusively to members.
                        if !member && matches!(item, 7885 | 10387 | 17554) {
                            let before = buyer.inventory_state().clone();
                            let pets = buyer.pets_document();
                            let packet = coin_buy_packet(*npc_id, window.fields[0], item, 1);
                            let denied = buyer.handle_in_world(&packet, &character, now + 1).unwrap();
                            assert_eq!(completions(&denied.replies)[0].result, osfr_tools::coin_shop::RESULT_NOT_A_MEMBER);
                            assert_eq!(buyer.inventory_state(), &before);
                            assert_eq!(buyer.pets_document(), pets);
                            continue;
                        }
                        let price = row["member_price_coins"].as_u64().filter(|_| member)
                            .unwrap_or_else(|| row["purchase_price_coins"].as_u64().unwrap()) as u32;
                        check_sale(&mut buyer, &character, &window, item, price, row["category_id"] == 200, now);
                        purchases += 1;
                    }
                }
            }
            if town.is_some() {
                let display: BTreeSet<_> = expected.iter().copied().cycle().skip(round).take(5).collect();
                assert_eq!(items, display, "wrong stock at {name} {npc_id}, visit {round}");
            }
            advertised.extend(items);
        }
        assert_eq!(advertised, expected, "NPC {npc_id} ({name}) missing eligible stock");
        shops.insert(*npc_id);
    }
    assert_eq!(shops, declared, "every eligible shop must open on its own NPC");
    println!("{} shops, {purchases} verified regular and member purchases", shops.len());
    let pinned: BTreeSet<_> = NO_SHOP.iter().copied().chain(TICKET_ONLY)
        .chain([THERIN, CALLAHAN, SMITTY, LAVARIUS, BULLSEYE]).collect();
    assert_eq!(no_shop, pinned, "the set of vendors without sellable stock changed");
}

fn check_sale(
    buyer: &mut Gameplay,
    character: &CharacterState,
    window: &MerchantGroupV2,
    item: i32,
    price: u32,
    pet: bool,
    now: u64,
) {
    let merchant = u64::from(window.fields[3]) | (u64::from(window.fields[4]) << 32);
    let old = buyer.inventory_state();
    let coins = old.coins;
    let count = count_definition(old, item);
    let adoptions = |game: &Gameplay| {
        game.pets_document().iter().flat_map(|r| r["pets"].as_array()).flatten()
            .filter(|p| p["adoption_item_definition_id"] == item).count()
    };
    let pets = pet.then(|| adoptions(buyer));
    let packet = coin_buy_packet(merchant, window.fields[0], item, 1);
    let sale = buyer.handle_in_world(&packet, character, now + 1).unwrap();
    let receipts = completions(&sale.replies);
    assert_eq!(receipts.len(), 1, "{merchant} item {item}");
    let receipt = &receipts[0];
    assert_eq!((receipt.result, receipt.kind, receipt.definition, receipt.quantity, receipt.price),
        (1, 1, item, 1, price), "{merchant} item {item}");
    let after = buyer.inventory_state();
    assert!(sale.changed);
    assert_eq!(after.coins, coins - price, "{merchant} item {item}: wrong debit");
    if let Some(before) = pets {
        assert_eq!(adoptions(buyer), before + 1, "{merchant}: adoption {item}");
        assert_eq!(count_definition(after, item), count, "unconsumed adoption {item}");
    } else {
        assert_eq!(count_definition(after, item), count + 1, "{merchant} item {item}: delivery");
    }
}

/// A rich player who qualifies for every purchase. vendor_sell checks rejection below the
/// required rank and acceptance at the threshold on the same job.
fn qualified(source: &std::path::Path) -> osfr_tools::gameplay::GameplayState {
    let mut state = Gameplay::load(source, None).unwrap().state();
    let jobs = state.profiles.as_mut().unwrap();
    let profiles = osfr_tools::profiles::Profiles::load(source, None).unwrap();
    for row in read_json(&source.join("profiles.json"))["profiles"].as_array().unwrap() {
        let job = i32::try_from(row["id"].as_i64().unwrap()).unwrap();
        jobs.unlocked.insert(job);
        jobs.experience.insert(job, profiles.curve(job).xp_for(20));
    }
    state.inventory.coins = 2_000_000;
    state
}

fn open_stock(
    game: &mut Gameplay,
    npc_id: u64,
    name: &str,
    character: &CharacterState,
    choice: u32,
    now: u64,
) -> MerchantGroupV2 {
    game.handle_in_world(&interact(npc_id), character, now)
        .unwrap_or_else(|error| panic!("NPC {npc_id} ({name}) 26/8 through gameplay: {error}"));
    let outcome = game
        .handle_in_world(&select(npc_id, choice), character, now)
        .unwrap_or_else(|error| panic!("NPC {npc_id} ({name}) 26/10 through gameplay: {error}"));
    let packet = outcome.replies.iter()
        .find(|packet| packet.starts_with(&[165, 0, 10, 0]))
        .unwrap_or_else(|| panic!("NPC {npc_id} ({name}) answered no 165/10 window"));
    let group = decode_coin_merchant_list_165_10(packet)
        .unwrap_or_else(|error| panic!("NPC {npc_id} ({name}) 165/10 layout: {error:?}"));
    assert!(!group.entries.is_empty(), "NPC {npc_id} ({name}) opened an empty 165/10 window");
    assert_eq!(u64::from(group.fields[3]) | (u64::from(group.fields[4]) << 32), npc_id);
    for entry in &group.entries {
        assert!(entry.can_buy && entry.name_id != 0,
            "NPC {npc_id} ({name}) row {}: can buy {}, name {}", entry.item_id, entry.can_buy, entry.name_id);
    }
    group
}

fn stock_ids(group: &MerchantGroupV2) -> BTreeSet<i32> {
    group.entries.iter().map(|e| i32::try_from(e.item_id).unwrap()).collect()
}

#[test]
fn callahan_sells_the_diploma_only_while_the_debt_is_unpaid() {
    use npc_quest_chain as q;
    use osfr_tools::quest_engine::QuestStatus;
    const DEBT: u32 = 3_090_033;
    const SHOP: u32 = 30_139;
    let fixture = q::Fixture::new().with_bulk_quests();
    let mut state = fixture.game(None).state();
    q::seed_active_profile(&mut state, 11, &[1]);
    state.profiles.as_mut().unwrap().experience.insert(11, 1900);
    for id in [3_090_027, 3_090_029, 3_090_030, 3_090_031, 3_090_032] {
        q::seed_quest(&mut state, id, QuestStatus::Completed, &[]);
    }
    state.inventory.coins = 200;
    let mut game = fixture.game(Some(state));
    let member = GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default());
    game.set_game_rules(member.clone());
    let player = q::character_at(0, q::content_position("seaside.json", CALLAHAN));
    assert_eq!(q::find_menu_option(&q::interact(&mut game, &player, CALLAHAN, NOW), SHOP), None);
    q::offer(&mut game, &player, CALLAHAN, DEBT, NOW + 10);
    q::accept(&mut game, &player, DEBT, NOW + 20);
    let menu = q::interact(&mut game, &player, CALLAHAN, NOW + 30);
    let window = open_stock(&mut game, CALLAHAN, "Doctor Callahan", &player,
        q::menu_option(&menu, SHOP) as u32, NOW + 31);
    assert_eq!(stock_ids(&window), BTreeSet::from([DIPLOMA]));
    let order = coin_buy_packet(CALLAHAN, window.fields[0], DIPLOMA, 1);
    let mut stale = game.clone();
    q::send(&mut stale, &player, &q::quest_abandon(DEBT), NOW + 33);
    q::send(&mut stale, &player, &order, NOW + 34);
    assert_eq!(stale.inventory_state(), game.inventory_state());

    check_sale(&mut game, &player, &window, DIPLOMA, 100, false, NOW + 40);
    assert_eq!(q::counts(&game, DEBT), [1, 0]);
    // There is enough money for another copy; only the journal gate rejects this.
    q::send(&mut game, &player, &order, NOW + 42);
    assert_eq!(game.inventory_state().coins, 100);
    assert_eq!(count_definition(game.inventory_state(), DIPLOMA), 1);
    let mut game = fixture.reload_serialized(&game);
    game.set_game_rules(member);
    assert_eq!(q::find_menu_option(&q::interact(&mut game, &player, CALLAHAN, NOW + 50), SHOP), None);
    // An already-paid student must not pay again after dropping the quest.
    q::send(&mut game, &player, &q::quest_abandon(DEBT), NOW + 51);
    q::offer(&mut game, &player, CALLAHAN, DEBT, NOW + 52);
    q::accept(&mut game, &player, DEBT, NOW + 54);
    assert_eq!(q::counts(&game, DEBT), [1, 0]);
    let cutters = count_definition(game.inventory_state(), 48_323);
    q::talk(&mut game, &player, CALLAHAN, NOW + 60);
    q::release_end_screen(&mut game, &player, DEBT, CALLAHAN, 76_267, NOW + 62);
    q::send(&mut game, &player, &q::quest_end_reply(DEBT), NOW + 63);
    assert_eq!(q::quest_status(&game, DEBT), QuestStatus::Completed);
    assert_eq!(count_definition(game.inventory_state(), DIPLOMA), 1);
    assert_eq!(count_definition(game.inventory_state(), 48_323), cutters + 1);
}

#[test]
fn smitty_sells_one_polished_handle_only_after_the_brawler_briefing() {
    use npc_quest_chain as q;
    use osfr_tools::quest_engine::QuestStatus;
    const DUES: u32 = 3_030_043;
    const SHOP: u32 = 30_139;
    const HANDLE: i32 = 48_327;
    let fixture = q::Fixture::new().with_bulk_quests();
    let mut state = fixture.game(None).state();
    q::seed_active_profile(&mut state, 43, &[1]);
    state.profiles.as_mut().unwrap().experience.insert(43, 1900);
    q::seed_quest(&mut state, 3_030_041, QuestStatus::Completed, &[1, 1, 1]);
    q::seed_quest(&mut state, DUES, QuestStatus::Active, &[10, 10, 0, 0, 0]);
    state.inventory.coins = 24_000;
    let mut game = fixture.game(Some(state));
    game.set_game_rules(GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default()));
    let player = q::character_at(0, q::content_position("snowhill.json", SMITTY));
    assert_eq!(q::find_menu_option(&q::interact(&mut game, &player, SMITTY, NOW), SHOP), None);
    let briefing = q::talk(&mut game, &player, SMITTY, NOW + 10);
    assert_eq!(q::dialogue_body(&briefing), 130_867);
    q::send(&mut game, &player, &q::dialogue_choice(1), NOW + 12);
    assert_eq!(q::counts(&game, DUES), [10, 10, 1, 0, 0]);
    let menu = q::interact(&mut game, &player, SMITTY, NOW + 20);
    let window = open_stock(&mut game, SMITTY, "Smitty", &player,
        q::menu_option(&menu, SHOP) as u32, NOW + 21);
    assert_eq!(stock_ids(&window), BTreeSet::from([HANDLE]));
    let order = coin_buy_packet(SMITTY, window.fields[0], HANDLE, 1);
    let mut abandoned = game.clone();
    q::send(&mut abandoned, &player, &q::quest_abandon(DUES), NOW + 23);
    q::send(&mut abandoned, &player, &order, NOW + 24);
    assert_eq!(abandoned.inventory_state(), game.inventory_state());

    check_sale(&mut game, &player, &window, HANDLE, 12_000, false, NOW + 30);
    assert_eq!(q::counts(&game, DUES), [10, 10, 1, 1, 0]);
    q::send(&mut game, &player, &order, NOW + 32);
    assert_eq!(game.inventory_state().coins, 12_000);
    assert_eq!(count_definition(game.inventory_state(), HANDLE), 1);
    assert_eq!(q::find_menu_option(&q::interact(&mut game, &player, SMITTY, NOW + 40), SHOP), None);
}

fn quote(packets: &[Vec<u8>], id: i32) -> piece_096::ItemDefinition {
    use piece_096::{InitMessage, TypedWriter, decode_payload};
    packets.iter().filter(|p| p.starts_with(&[35, 0, 37, 0])).find_map(|p| {
        let InitMessage::ItemDefinitions(batch) = decode_payload(TypedWriter::ItemDefinitions.slot(), p).unwrap()
            else { panic!("wrong 35/37 layout") };
        batch.items.into_iter().find(|row| row.id == id)
    }).unwrap()
}

fn check_dynamic_stock(game: &mut Gameplay, player: &CharacterState, now: u64, ids: &[i32], wanted: &[i32]) {
    let out = npc_quest_chain::send(game, player, &[165, 0, 8, 0], now);
    let update = out.replies.iter().find(|p| p.starts_with(&[165, 0, 9, 0])).unwrap();
    for &id in ids {
        let row = update[8..].chunks_exact(19).find(|r| r[..4] == id.to_le_bytes()).unwrap();
        assert_eq!(row[16], u8::from(!wanted.contains(&id)), "BuyDisabled {id}");
        assert_eq!(row[18], 1, "the gamedock must never offer {id}");
    }
}

#[test]
fn lavarius_sells_one_orb_after_osgoods_briefing_and_osgood_exchanges_it_once() {
    use npc_quest_chain as q;
    use osfr_tools::{
        coin_shop::{RESULT_INSUFFICIENT_COINS, RESULT_SERVICE_UNAVAILABLE, RESULT_SUCCESS},
        quest_engine::QuestStatus,
        startup_snapshot::StartupSnapshot,
    };

    const PARTS: u32 = 3_160_034;
    const KARIN: u64 = 9_000_000_126;
    const OSGOOD: u64 = 9_000_000_164;
    const WAND: i32 = 48_319;
    const SHOP: u32 = 30_139;
    let fixture = q::Fixture::new().with_bulk_quests();
    let mut state = fixture.game(None).state();
    q::seed_active_profile(&mut state, 12, &[1]);
    state.profiles.as_mut().unwrap().experience.insert(12, 1900);
    for id in [3_160_017, 3_160_019, 3_160_024, 3_160_026, 3_160_029, 3_160_030, 3_160_032, 3_160_033] {
        q::seed_quest(&mut state, id, QuestStatus::Completed, &[]);
    }
    state.inventory.coins = 24_000; // A duplicate would be affordable.
    let mut game = fixture.game(Some(state));
    let member = GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default());
    game.set_game_rules(member.clone());
    let mut lists = StartupSnapshot::load(&content_dir().join("startup/snapshot.json"))
        .unwrap().catalogues.coin_store;
    game.adopt_coin_store_lists(&mut lists);
    let at = |npc| q::character_at(0, q::content_position("sanctuary.json", npc));
    let (karin, osgood, player) = (at(KARIN), at(OSGOOD), at(LAVARIUS));
    let shop_option = |game: &mut Gameplay, now| {
        q::find_menu_option(&q::interact(game, &player, LAVARIUS, now), SHOP)
    };
    let brief = |game: &mut Gameplay, now: u64| {
        q::offer(game, &karin, KARIN, PARTS, now);
        q::accept(game, &karin, PARTS, now + 3);
        assert_eq!(q::counts(game, PARTS), [0, 0, 0]);
        assert_eq!(shop_option(game, now + 4), None);
        let page = q::talk(game, &osgood, OSGOOD, now + 5);
        assert_eq!(q::dialogue_body(&page), 116_591);
        assert_eq!(q::counts(game, PARTS), [0, 0, 0]);
        q::send(game, &osgood, &q::dialogue_choice(1), now + 7);
    };
    check_dynamic_stock(&mut game, &player, NOW, &[ORB], &[]);
    brief(&mut game, NOW + 1);
    assert_eq!(q::counts(&game, PARTS), [1, 0, 0]);
    let choice = shop_option(&mut game, NOW + 10).unwrap();
    let open = q::send(&mut game, &player, &q::npc_select(LAVARIUS, choice), NOW + 11);
    let list = open.replies.iter().find(|p| p.starts_with(&[165, 0, 10, 0])).unwrap();
    let window = decode_coin_merchant_list_165_10(list).unwrap();
    assert_eq!(stock_ids(&window), BTreeSet::from([ORB]));
    assert!(window.entries[0].can_buy);
    let price = quote(&open.replies, ORB);
    assert_eq!((price.name_id, price.description_id, price.cost, price.member_discount),
        (384_721, 384_722, 12_000, 0));
    assert!(price.no_sale && price.no_trade);
    check_dynamic_stock(&mut game, &player, NOW + 12, &[ORB], &[ORB]);

    let context = window.fields[0];
    let buy = coin_buy_packet(LAVARIUS, context, ORB, 1);
    let before = game.inventory_state().clone();
    for packet in [
        coin_buy_packet(0, u32::MAX, ORB, 1),
        coin_buy_packet(OSGOOD, context, ORB, 1),
        coin_buy_packet(LAVARIUS, context, ORB, 2),
        coin_buy_packet(LAVARIUS, context, WAND, 1),
    ] {
        let denied = q::send(&mut game, &player, &packet, NOW + 13);
        assert_ne!(completions(&denied.replies)[0].result, RESULT_SUCCESS);
        assert_eq!(game.inventory_state(), &before);
    }
    for expired in [true, false] {
        let mut stale = game.clone();
        if expired {
            stale.set_game_rules(GameRuleSet::new(MembershipState::new(true, Some(0)), RulePolicy::default()));
        } else {
            q::send(&mut stale, &player, &q::quest_abandon(PARTS), NOW + 14);
        }
        let denied = q::send(&mut stale, &player, &buy, NOW + 15);
        assert_ne!(completions(&denied.replies)[0].result, RESULT_SUCCESS);
        assert_eq!(stale.inventory_state(), &before);
        assert_eq!(shop_option(&mut stale, NOW + 16), None);
    }
    for (coins, result) in [(11_999, RESULT_INSUFFICIENT_COINS), (12_000, RESULT_SERVICE_UNAVAILABLE)] {
        let mut blocked = game.state();
        blocked.inventory.coins = coins;
        if coins == 12_000 {
            q::fill_bag(&mut blocked);
        }
        let mut blocked = fixture.game(Some(blocked));
        blocked.set_game_rules(member.clone());
        let window = open_stock(&mut blocked, LAVARIUS, "Lavarius", &player, choice as u32, NOW + 17);
        let bag = blocked.inventory_state().clone();
        let order = coin_buy_packet(LAVARIUS, window.fields[0], ORB, 1);
        let denied = q::send(&mut blocked, &player, &order, NOW + 18);
        assert_eq!(completions(&denied.replies)[0].result, result);
        assert_eq!(blocked.inventory_state(), &bag);
        assert_eq!(q::counts(&blocked, PARTS), [1, 0, 0]);
    }

    let mut exact = game.state();
    exact.inventory.coins = 12_000;
    let mut exact = fixture.game(Some(exact));
    exact.set_game_rules(member.clone());
    open_stock(&mut exact, LAVARIUS, "Lavarius", &player, choice as u32, NOW + 19);
    let alternate = gateway_vendor::vendor_buy_packet(123, ORB, 1);
    q::send(&mut exact, &player, &alternate, NOW + 20);
    assert_eq!(exact.inventory_state().coins, 0);
    assert_eq!(count_definition(exact.inventory_state(), ORB), 1);
    assert_eq!(q::counts(&exact, PARTS), [1, 1, 0]);
    // An old journal counter cannot stand in for a missing orb after reconnect.
    let mut missing = exact.state();
    missing.inventory.items.retain(|item| item.definition_id != ORB);
    let mut missing = fixture.game(Some(missing));
    missing.set_game_rules(member.clone());
    assert_eq!(q::counts(&missing, PARTS), [1, 0, 0]);
    q::talk(&mut missing, &osgood, OSGOOD, NOW + 21);
    assert_eq!(q::pending_turnin(&missing), None);
    q::send(&mut missing, &osgood, &q::quest_end_reply(PARTS), NOW + 23);
    assert_eq!(q::quest_status(&missing, PARTS), QuestStatus::Active);
    assert_eq!(count_definition(missing.inventory_state(), WAND), count_definition(&before, WAND));

    check_sale(&mut game, &player, &window, ORB, 12_000, false, NOW + 21);
    assert_eq!(q::counts(&game, PARTS), [1, 1, 0]);
    let paid = game.inventory_state().clone();
    let orb = paid.items.iter().find(|i| i.definition_id == ORB).unwrap();
    for packet in [buy, alternate, gateway_vendor::sell_packet(LAVARIUS, orb.id, 1)] {
        q::send(&mut game, &player, &packet, NOW + 23);
        assert_eq!(game.inventory_state(), &paid);
    }
    check_dynamic_stock(&mut game, &player, NOW + 24, &[ORB], &[]);
    let mut game = fixture.reload_serialized(&game);
    game.set_game_rules(member);
    assert_eq!(q::counts(&game, PARTS), [1, 1, 0]);
    assert_eq!(shop_option(&mut game, NOW + 25), None);
    // A retained orb satisfies only the collection objective, not a fresh briefing.
    q::send(&mut game, &player, &q::quest_abandon(PARTS), NOW + 26);
    brief(&mut game, NOW + 27);
    assert_eq!(q::counts(&game, PARTS), [1, 1, 0]);
    assert_eq!(shop_option(&mut game, NOW + 35), None);
    assert_eq!(game.inventory_state(), &paid);

    q::talk(&mut game, &osgood, OSGOOD, NOW + 36);
    q::release_end_screen(&mut game, &osgood, PARTS, OSGOOD, 103_658, NOW + 38);
    assert_eq!(game.inventory_state(), &paid);
    q::send(&mut game, &osgood, &q::quest_end_reply(PARTS), NOW + 39);
    assert_eq!(q::quest_status(&game, PARTS), QuestStatus::Completed);
    let done = game.inventory_state().clone();
    assert_eq!(done.coins, 12_000);
    assert_eq!(count_definition(&done, ORB), 0);
    assert_eq!(count_definition(&done, WAND), count_definition(&before, WAND) + 1);
    q::send(&mut game, &osgood, &q::quest_end_reply(PARTS), NOW + 40);
    assert_eq!(game.inventory_state(), &done);
}

#[test]
fn therin_sells_only_the_missing_crystals_and_fastvi_takes_both_once() {
    use npc_quest_chain as q;
    use osfr_tools::{
        coin_shop::{RESULT_INSUFFICIENT_COINS, RESULT_SUCCESS},
        inventory_v2_fixes::encode_definition_batch_v2,
        quest_engine::QuestStatus,
        startup_snapshot::StartupSnapshot,
    };

    const HERO: u32 = 3_150_021;
    const FASTVI: u64 = 9_000_000_085;
    const SHOP: u32 = 30_139;
    let fixture = q::Fixture::new();
    let mut state = fixture.game(None).state();
    q::seed_active_profile(&mut state, 32, &[1]);
    state.profiles.as_mut().unwrap().experience.insert(32, 1400);
    for id in [3_150_016, 3_150_019, 3_150_020] {
        q::seed_quest(&mut state, id, QuestStatus::Completed, &[]);
    }
    state.inventory.coins = 12_000;
    let mut game = fixture.game(Some(state));
    let member = GameRuleSet::new(MembershipState::new(true, None), RulePolicy::default());
    game.set_game_rules(member.clone());
    let mut lists = StartupSnapshot::load(&content_dir().join("startup/snapshot.json"))
        .unwrap().catalogues.coin_store;
    game.adopt_coin_store_lists(&mut lists);
    let player = q::character_at(0, q::content_position("snowhill.json", THERIN));
    let fastvi = q::character_at(0, q::content_position("snowhill.json", FASTVI));
    let dynamic = |game: &mut Gameplay, now, wanted: &[i32]| {
        check_dynamic_stock(game, &player, now, &[BLUE, RED], wanted);
    };
    dynamic(&mut game, NOW, &[]);
    assert_eq!(q::find_menu_option(&q::interact(&mut game, &player, THERIN, NOW), SHOP), None);
    q::offer(&mut game, &fastvi, FASTVI, HERO, NOW + 10);
    q::accept(&mut game, &fastvi, HERO, NOW + 20);
    let menu = q::interact(&mut game, &player, THERIN, NOW + 30);
    let open = q::send(&mut game, &player, &q::npc_select(THERIN, q::menu_option(&menu, SHOP)), NOW + 31);
    let list = open.replies.iter().find(|p| p.starts_with(&[165, 0, 10, 0])).unwrap();
    let window = decode_coin_merchant_list_165_10(list).unwrap();
    assert_eq!(stock_ids(&window), BTreeSet::from([BLUE, RED]));
    assert!(window.entries.iter().all(|e| e.can_buy));
    dynamic(&mut game, NOW + 32, &[BLUE, RED]);

    // Check the actual definition layout, including unchanged adjacent fields,
    // rather than inspecting the same byte offset as the writer.
    let mut request = vec![165, 0, 2, 0, 2, 0, 0, 0];
    request.extend(BLUE.to_le_bytes());
    request.extend(RED.to_le_bytes());
    let refresh = q::send(&mut game, &player, &request, NOW + 33);
    let inventory = Inventory::load(fixture.path(), None).unwrap();
    for id in [BLUE, RED] {
        let original = inventory.definition_record(id).unwrap().to_vec();
        let mut expected = quote(&[encode_definition_batch_v2(&[original], &[]).unwrap()], id);
        assert_eq!((expected.cost, expected.member_discount, expected.max_stack_size), (6000, 10, 1));
        assert!(expected.no_sale && expected.no_trade);
        expected.member_discount = 0;
        assert_eq!(quote(&open.replies, id), expected);
        assert_eq!(quote(&refresh.replies, id), expected);
    }

    let context = window.fields[0];
    let buy = |id| coin_buy_packet(THERIN, context, id, 1);
    let before = game.inventory_state().clone();
    for packet in [
        coin_buy_packet(0, u32::MAX, BLUE, 1),
        coin_buy_packet(FASTVI, context, RED, 1),
        coin_buy_packet(THERIN, context, RED, 2),
        buy(37_001), buy(37_002),
    ] {
        let out = q::send(&mut game, &player, &packet, NOW + 34);
        assert_ne!(completions(&out.replies)[0].result, RESULT_SUCCESS);
        assert_eq!(game.inventory_state(), &before);
    }
    let mut short = game.state();
    short.inventory.coins = 5_999;
    let mut poor = fixture.game(Some(short));
    poor.set_game_rules(member.clone());
    let window = open_stock(&mut poor, THERIN, "Therin", &player, q::menu_option(&menu, SHOP) as u32, NOW + 35);
    let order = coin_buy_packet(THERIN, window.fields[0], RED, 1);
    let denied = q::send(&mut poor, &player, &order, NOW + 36);
    assert_eq!(completions(&denied.replies)[0].result, RESULT_INSUFFICIENT_COINS);
    assert_eq!(poor.inventory_state().coins, 5_999);
    assert_eq!(count_definition(poor.inventory_state(), RED), 0);
    assert_eq!(q::counts(&poor, HERO), [0, 0, 0]);

    let mut stale = game.clone();
    q::send(&mut stale, &player, &q::quest_abandon(HERO), NOW + 35);
    let denied = q::send(&mut stale, &player, &buy(BLUE), NOW + 36);
    assert_ne!(completions(&denied.replies)[0].result, RESULT_SUCCESS);
    assert_eq!(stale.inventory_state(), &before);

    // The second objective can be bought first. A duplicate has enough cash
    // to succeed and so must fail on the live quest gate, not the wallet.
    let red = q::send(&mut game, &player, &buy(RED), NOW + 40);
    let sale = &completions(&red.replies)[0];
    assert_eq!((sale.result, sale.price, sale.quantity), (RESULT_SUCCESS, 6000, 1));
    assert_eq!(quote(&red.replies, RED), quote(&open.replies, RED));
    assert_eq!(game.inventory_state().coins, 6000);
    assert_eq!(q::counts(&game, HERO), [0, 1, 0]);
    let duplicate = q::send(&mut game, &player, &gateway_vendor::vendor_buy_packet(123, RED, 1), NOW + 41);
    let reply = duplicate.replies.iter().find(|p| p.starts_with(&[66, 0, 44, 0])).unwrap();
    assert_eq!(gateway_vendor::merchant_status(reply), 0);
    assert_eq!(game.inventory_state().coins, 6000);
    dynamic(&mut game, NOW + 42, &[BLUE]);

    let mut game = fixture.reload_serialized(&game);
    game.set_game_rules(member);
    assert_eq!(q::counts(&game, HERO), [0, 1, 0]);
    let menu = q::interact(&mut game, &player, THERIN, NOW + 50);
    let window = open_stock(&mut game, THERIN, "Therin", &player, q::menu_option(&menu, SHOP) as u32, NOW + 51);
    assert_eq!(stock_ids(&window), BTreeSet::from([BLUE]));
    let blue = q::send(&mut game, &player, &gateway_vendor::vendor_buy_packet(124, BLUE, 1), NOW + 52);
    let reply = blue.replies.iter().find(|p| p.starts_with(&[66, 0, 44, 0])).unwrap();
    assert_eq!(gateway_vendor::merchant_status(reply), 1);
    assert_eq!(game.inventory_state().coins, 0);
    assert_eq!(q::counts(&game, HERO), [1, 1, 0]);
    assert_eq!(q::find_menu_option(&q::interact(&mut game, &player, THERIN, NOW + 53), SHOP), None);

    q::talk(&mut game, &fastvi, FASTVI, NOW + 60);
    q::release_end_screen(&mut game, &fastvi, HERO, FASTVI, 71_506, NOW + 62);
    for id in [BLUE, RED] {
        assert_eq!(count_definition(game.inventory_state(), id), 1);
    }
    let xp = q::profile_xp(&game, 32);
    q::send(&mut game, &fastvi, &q::quest_end_reply(HERO), NOW + 63);
    assert_eq!(q::quest_status(&game, HERO), QuestStatus::Completed);
    assert_eq!(q::profile_xp(&game, 32), xp + 360);
    for id in [BLUE, RED] {
        assert_eq!(count_definition(game.inventory_state(), id), 0);
    }
    let paid = game.inventory_state().clone();
    assert_eq!(count_definition(&paid, 46_493), count_definition(&before, 46_493) + 1);
    q::send(&mut game, &fastvi, &q::quest_end_reply(HERO), NOW + 64);
    assert_eq!(game.inventory_state(), &paid);
}

#[test]
fn a_visit_expires_at_midnight_even_before_the_next_poll() {
    let source = round70_content::with_released_items();
    let mut game = Gameplay::load(&source, Some(qualified(&source))).unwrap();
    let mut service = service();
    let id = TRAVELLER[5];
    let (zone, position) = service.location(id).unwrap();
    let player = npc_greetings::character_at(position);
    let choice = service.interact(id, zone, position, None).unwrap().options
        .into_iter().find(|o| o.action == NpcAction::Shop).unwrap().id as u32;
    let midnight = 86_400_000;
    game.set_event_clock(Some(midnight - 1));
    game.tick(&player, NOW).unwrap();
    let window = open_stock(&mut game, id, "midnight", &player, choice, NOW);
    let item = *stock_ids(&window).first().unwrap();
    let buy = coin_buy_packet(id, window.fields[0], item, 1);
    let before = game.inventory_state().clone();
    let mut control = game.clone();
    let paid = control.handle_in_world(&buy, &player, NOW).unwrap();
    assert_eq!(completions(&paid.replies)[0].result, osfr_tools::coin_shop::RESULT_SUCCESS);
    assert!(control.inventory_state().coins < before.coins);

    // Even a whole circuit later the same town does not revive the old window.
    for clock in [midnight, midnight + 1, midnight + 5 * 3_600_000] {
        game.set_event_clock(Some(clock));
        let mut legacy = game.clone();
        let stale = gateway_vendor::vendor_buy_packet(950, item, 1);
        let denied = legacy.handle_in_world(&stale, &player, NOW + 1).unwrap();
        assert_eq!(gateway_vendor::merchant_status(&denied.replies[0]), 0);
        assert_eq!(legacy.inventory_state(), &before);
        let mut coin = game.clone();
        let denied = coin.handle_in_world(&buy, &player, NOW + 1).unwrap();
        assert_eq!(completions(&denied.replies)[0].result, osfr_tools::coin_shop::RESULT_INVALID_MERCHANT);
        assert_eq!(coin.inventory_state(), &before);
        let tick = coin.tick(&player, NOW + 2_000).unwrap();
        assert!(tick.replies.iter().any(|p| p.starts_with(&[165, 0, 9, 0])));
    }
}

/// The window asks for a complete replacement list. A departed merchant must not
/// keep Buy enabled, even after another 165/8 or a reconnect in the same hour.
#[test]
fn a_visit_ends_for_both_players_without_retiring_an_ordinary_shop() {
    let mut service = service();
    let source = round70_content::with_released_items();
    let mut first = Gameplay::load(&source, Some(qualified(&source))).unwrap();
    let mut second = first.clone();
    let mut now = NOW;
    let dynamic = |game: &mut Gameplay, player: &CharacterState, time| {
        game.handle_in_world(&[165, 0, 8, 0], player, time).unwrap().replies
            .into_iter().find(|p| p.starts_with(&[165, 0, 9, 0])).unwrap()
    };
    for (hour, id) in TRAVELLER.into_iter().chain([9_000_000_028]).enumerate() {
        if hour == 3 {
            second = Gameplay::load(&source, Some(second.state())).unwrap();
        }
        let (zone, position) = service.location(id).unwrap();
        let choice = service.interact(id, zone, position, None).unwrap().options
            .into_iter().find(|o| o.action == NpcAction::Shop).unwrap().id as u32;
        let mut player = npc_greetings::character_at(position);
        let mut shared = None;
        for (index, game) in [&mut first, &mut second].into_iter().enumerate() {
            player.guid = 101 + index as u64;
            game.set_event_clock(Some(hour as u64 * 3_600_000));
            now += 2_000;
            game.tick(&player, now).unwrap();
            game.update_npc_visibility(&player).unwrap();
            let visible = game.npc_table().unwrap().visible();
            assert!(visible.contains(&id), "current vendor {id} missing");
            let idle = dynamic(game, &player, now);
            let window = open_stock(game, id, "visit", &player, choice, now);
            let items = stock_ids(&window);
            let item = *items.first().unwrap();
            if let Some(other) = &shared {
                assert_eq!(other, &items);
            } else {
                shared = Some(items);
            }
            let open = dynamic(game, &player, now);
            assert_ne!(open, idle, "vendor stock did not enable Buy");
            now += 2_000;
            game.set_event_clock(Some((hour as u64 + 1) * 3_600_000));
            let tick = game.tick(&player, now).unwrap();
            let refresh = tick.replies.iter().find(|p| p.starts_with(&[165, 0, 9, 0]));
            if hour == TRAVELLER.len() {
                assert!(refresh.is_none());
                assert_eq!(dynamic(game, &player, now), open);
                continue;
            }
            assert_eq!(refresh, Some(&idle), "expiry must restore non-merchant rows");
            assert_eq!(dynamic(game, &player, now), idle);
            assert!(!game.npc_table().unwrap().visible().contains(&id));
            let before = game.inventory_state().clone();
            let buy = coin_buy_packet(id, window.fields[0], item, 2);
            let denied = game.handle_in_world(&buy, &player, now).unwrap();
            let receipts = completions(&denied.replies);
            assert_eq!(receipts.len(), 1);
            let receipt = &receipts[0];
            assert_eq!(receipt.result, osfr_tools::coin_shop::RESULT_INVALID_MERCHANT);
            assert_eq!((receipt.kind, receipt.merchant, receipt.transaction), (1, id, window.fields[0]));
            assert_eq!((receipt.definition, receipt.quantity, receipt.price), (item, 2, 0));
            assert!(!denied.changed);
            assert_eq!(game.inventory_state(), &before);
            let stale = gateway_vendor::vendor_buy_packet(800 + hour as u32, item, 1);
            let reply = game.handle_in_world(&stale, &player, now).unwrap();
            assert_eq!(gateway_vendor::merchant_status(&reply.replies[0]), 0);
            assert!(!reply.changed);
        }
    }
}

/// Mr. Twinkle through the real gateway: no Shop choice (he has no recovered
/// stock), a choice the menu does not offer is refused without consuming the
/// menu, and Talk still opens his dialogue.
#[test]
fn the_gateway_offers_mr_twinkle_no_empty_shop_and_keeps_his_dialogue() {
    let content = content_dir();
    let reference = round70_content::reference();
    let gameplay = round70_content::with_released_items();
    let position = npc_position(&npc_record(MR_TWINKLE_FILE, MR_TWINKLE), MR_TWINKLE);
    let state = Gameplay::load(&gameplay, None)
        .expect("the prepared gameplay content loads")
        .state()
        .clone();
    let mut gateway = connect_with(
        &reference,
        reference_character_at(position),
        &gameplay,
        state,
    );

    let menu = send(&mut gateway, &interact(MR_TWINKLE));
    assert!(
        menu.iter().any(|packet| packet.starts_with(&[26, 0, 9, 0])),
        "Mr. Twinkle answered no 26/9 menu"
    );
    assert!(
        !menu
            .iter()
            .any(|packet| packet.starts_with(&[165, 0, 10, 0])),
        "Mr. Twinkle advertised a merchant window on interact"
    );

    // Shop used to be choice 2 (Talk is 1); it no longer exists, so the gateway
    // rejects the choice and the open menu survives for the Talk that follows.
    let before = gateway.snapshot();
    let refused = send(&mut gateway, &select(MR_TWINKLE, 2));
    assert!(
        refused.is_empty(),
        "a choice the menu does not offer sent a reply"
    );
    assert_eq!(
        gateway.snapshot(),
        before,
        "a refused menu choice changed the saved state"
    );

    let talk = send(&mut gateway, &select(MR_TWINKLE, 1));
    assert!(
        talk.iter().any(|packet| packet.starts_with(&[26, 0, 3, 0])),
        "Talk no longer opens Mr. Twinkle's dialogue after the refusal"
    );
    assert!(
        !talk
            .iter()
            .any(|packet| packet.starts_with(&[165, 0, 10, 0])),
        "Talk answered with a merchant window"
    );
}
