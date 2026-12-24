//! Exercise the recipe window and the dish's movie reports, not a direct craft credit.
use super::*;
use gateway_vendor::{coin_buy_packet, count_definition};
use npc_quest_chain::{coins, counts};
use osfr_tools::{cooking, npc_interaction::decode_coin_merchant_list_165_10};
use serde_json::Value;

const BORDON: u64 = 9_000_000_028;
const ELDEN: u64 = 9_500_000_425;
const STILLWATER: u32 = 3_050_015;
const ROAST: u32 = 3_050_022;
const BROTH: i32 = 2899;

pub(super) fn order(q: &RawQuest) -> bool {
    matches!(q.id, STILLWATER | 3050019 | ROAST | 3050025 | 3050027 | 3050030 | 3050032 | 3050033
        | 3951809 | 3951987 | 3953323 | 3955364 | 3957935)
}

pub(super) fn gumbo_choices() -> [[u32; 5]; 3] {
    [quest_dialogue_choice(389675), osfr_tools::npc_interaction::dialogue_choice_row(302, 389680), goodbye_dialogue_choice()]
}

#[test]
fn snack_harvest_exchanges_three_crops_then_feeds_aedon() {
    check_records(gathering::fixture(), "Cella harvest", |q| q.id == 3953324);
}

#[test]
fn snack_direct_dialogue_offers_one_route_and_rejects_stale_responses() {
    let fixture = gathering::fixture().with_bulk_quests();
    let s = shipped();
    let (at, actor) = s.giver(CHARACTER, 9_500_000_659).unwrap();
    let (state, _) = s.eligible(&fixture.game(None).state(), &[3953323]);
    let mut game = fixture.game(Some(state));
    game.open_quests_directly();
    for (response, quest) in [(301, 3953323), (302, 3953324)] {
        let mut c = Client::new(game.clone(), at.clone());
        let (rows, reply) = c.talk(actor, response).unwrap();
        assert_eq!(rows, gumbo_choices());
        assert!(reply.changed);
        assert_eq!(pending_offer(&c.game), Some(quest));
        assert!(!c.send(dialogue_choice(302)).unwrap().changed);
        assert!(c.send(quest_reply(quest, true)).unwrap().changed);
        npc_quest_chain::talk(&mut c.game, &c.at, actor, c.now + 10);
        assert_eq!(pending_offer(&c.game), None, "cannot take both alternatives");
    }
}

#[test]
fn snack_missing_ingredients_or_a_missing_dish_cannot_advance() {
    let fixture = gathering::fixture().with_bulk_quests();
    let s = shipped();
    let base = fixture.game(None).state();
    for (step, npc, supplies) in [
        (3, 9_500_000_659, [6, 6, 5]),
        (3, 9_500_000_659, [7, 7, 7]), // no stack frees a slot for the bowl
        (4, 9_500_002_037, [0, 0, 0]),
    ] {
        let (mut state, _) = s.eligible(&base, &[3953324]);
        let mut progress = [6, 6, 6, 0, 0, 0];
        if step == 4 { progress[3] = 1; }
        npc_quest_chain::seed_quest(&mut state, 3953324, QuestStatus::Active, &progress);
        for (item, amount) in [2875, 2881, 2890].into_iter().zip(supplies) {
            if amount > 0 { quest_loadout::give_item(&mut state, item, amount); }
        }
        if supplies == [7, 7, 7] {
            let bag = &mut state.inventory;
            let filler = bag.items.last().unwrap().clone();
            let spare = osfr_tools::inventory::MAX_ITEMS - bag.items.len();
            bag.items.extend((1..=spare as i32).map(|n| {
                let mut item = filler.clone();
                item.id += n;
                item
            }));
        }
        state.inventory.next_instance_id = state.inventory.items.iter().map(|i| i64::from(i.id) + 1).max();
        let mut game = fixture.game(Some(state));
        let (at, actor) = s.giver(CHARACTER, npc).unwrap();
        let before = game.inventory_state().clone();
        npc_quest_chain::talk(&mut game, &at, actor, 1000);
        assert_eq!(game.inventory_state(), &before);
        assert_eq!(counts(&game, 3953324), progress);
    }
}

pub(super) fn recipe_id(step: &Value) -> Option<u32> {
    if step["kind"] == "finish_minigame" {
        return match step["minigame_id"].as_u64()? {
            198 => Some(58), // Briarmelon Surprise
            180 => Some(40), // Mystery Pot Roast
            188 => Some(48), // Rainleaf Wrapped Dumplings
            185 => Some(45), // Fried Starnut Stick
            _ => None,
        };
    }
    step["recipe_id"].as_u64().map(|id| id as u32)
}

fn grade(step: &Value) -> bool {
    step.get("min_movie_score").is_some() || step["perfect_smash"] == true
}

fn servings(step: &Value) -> u32 {
    // Exercise one below-threshold roast followed by a qualifying one.
    if step["minigame_id"] == 180 { 2 } else { step["quantity"].as_u64().unwrap_or(1) as u32 }
}

pub(super) fn prepare<'a>(
    state: &mut GameplayState,
    quests: impl Iterator<Item = &'a RawQuest>,
    fixture: &Fixture,
) {
    let mut supply = BTreeMap::<i32, u32>::new();
    let mut rank = 0;
    for q in quests.filter(|q| order(q)) {
        let days = if shipped().engine.repeat_hours(q.id).is_some() { 2 } else { 1 };
        rank = rank.max(q.min_level.unwrap_or(1));
        for step in q.objectives.iter().filter(|step| !grade(step)) {
            let Some(id) = recipe_id(step) else { continue };
            let r = forge::recipe(id);
            rank = rank.max(u32::from(r.required_job_rank.unwrap_or(1)));
            // Helena supplies the whole lesson. Jarvie teaches the roast; only the
            // fruit from Cloo's preceding harvest should be in the bag.
            if q.id == STILLWATER {
                continue;
            }
            if let Some(card) = r.recipe_item_definition_id
                && q.id != ROAST && !matches!(card, 844 | 845 | 848 | 852)
            {
                supply.insert(card, 1);
            }
            for part in &r.ingredients {
                if !matches!((q.id, part.definition_id), (3050019, BROTH) | (ROAST, 2859 | 2900)) {
                    *supply.entry(part.definition_id).or_default() += days * servings(step) * part.count;
                }
            }
        }
    }
    if rank == 0 {
        return;
    }
    seed_active_profile(state, 45, &[]);
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    let xp = state.profiles.as_mut().unwrap().experience.entry(45).or_default();
    *xp = (*xp).max(curves[&45].xp_for(rank));
    state.inventory.coins = 2_000;
    for (item, amount) in supply {
        let instance = quest_loadout::give_item(state, item, amount);
        state.inventory.next_instance_id = Some(i64::from(instance) + 1);
    }
}

#[test]
fn chef_orders_require_the_dishes_and_pay_once() {
    let fixture = gathering::fixture();
    fixture.copy_content("recipes.json");
    check_records(fixture, "Chef", order);
}

impl Client {
    pub(super) fn buy_supply(&mut self, vendor: u64, item: i32, amount: u32, price: u32) {
        let actor;
        (self.at, actor) = shipped().giver(CHARACTER, vendor).unwrap();
        let menu = self.send(npc_interact(actor)).unwrap();
        let shop = menu_option(&menu, 30_139);
        let opened = self.send(npc_select(actor, shop)).unwrap();
        let packet = opened.replies.iter().find(|p| p.starts_with(&[165, 0, 10, 0])).unwrap();
        let window = decode_coin_merchant_list_165_10(packet).unwrap();
        assert!(window.entries.iter().any(|e| e.item_id as i32 == item));
        let old = count_definition(self.game.inventory_state(), item);
        let wallet = coins(&self.game);
        self.send(coin_buy_packet(actor, window.fields[0], item, amount)).unwrap();
        assert_eq!(count_definition(self.game.inventory_state(), item), old + amount);
        assert_eq!(coins(&self.game), wallet - amount * price);
    }

    pub(super) fn buy_broth(&mut self, q: &RawQuest, index: usize) {
        assert_eq!(q.objectives[index]["item_id"], BROTH);
        self.buy_supply(BORDON, BROTH, 2, 12);
        assert_eq!(counts(&self.game, q.id)[index], 2);
        self.buy_supply(BORDON, BROTH, 1, 12);
        assert_eq!(counts(&self.game, q.id)[index], 3);
    }

    pub(super) fn open_quest_kitchen(&mut self, q: &RawQuest, index: usize) {
        let target = q.objectives[index]["actor_guid"].as_u64().unwrap();
        let position = self.game.npc_table().unwrap().actor_position(target).unwrap();
        let distance = self.at.position.iter().zip(position).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        assert!(distance < 15.0_f32.powi(2), "quest {}: no table near the giver", q.id);
        // The giver fixture uses the regional label; station pins use the shared overworld.
        self.at.zone_id = 0;
        let select = [&[47, 0, 12][..], &q.id.to_le_bytes()].concat();
        let tracked = self.send(select).unwrap();
        let pin = osfr_tools::quest_journal::Pin::encode(Some(&osfr_tools::quest_journal::Pin {
            quest_id: q.id,
            objective_id: q.objectives[index]["id"].as_u64().unwrap() as u32,
            guid: target,
            zone_id: self.at.zone_id,
            position,
        }));
        assert!(tracked.replies.contains(&pin), "quest {}: station pin", q.id);
        // A different Chef station in reach cannot authorize a remote click.
        self.at = character_at_for(CHARACTER, 0, [-1244.241, -14.34194, 405.1309]);
        let remote = self.send(npc_interact(target)).unwrap();
        assert!(!remote.replies.iter().any(|p| p.starts_with(&[26, 0, 25, 0])));
        assert_eq!(counts(&self.game, q.id)[index], 0);
        self.at = character_at_for(CHARACTER, 0, position);
        let open = self.send(npc_interact(target)).unwrap();
        assert!(open.replies.iter().any(|p| p.starts_with(&[26, 0, 25, 0, 10])));
        assert_eq!(counts(&self.game, q.id)[index], 1);
        assert!(open.replies.iter().any(|p| p == &[47, 0, 14, 0]), "clear the table pin");
    }

    pub(super) fn cook_order(&mut self, q: &RawQuest, index: usize, id: u32) {
        // The following serving step drives both counters on the same order.
        if grade(&q.objectives[index]) {
            assert_eq!(counts(&self.game, q.id)[index], 0);
            return;
        }
        let threshold = match id {
            40 if q.id == 3955364 => Some(18_000),
            48 => Some(20_000),
            _ => None,
        };
        let r = forge::recipe(id);
        let units = |c: &Self, item| count_definition(c.game.inventory_state(), item);
        if let Some(card @ (844 | 845 | 848 | 852)) = r.recipe_item_definition_id
            && !self.game.state().learned_recipes.contains(&id)
        {
            self.buy_supply(BORDON, card, 1, 540);
        }
        if matches!(q.id, STILLWATER | ROAST) {
            assert!(self.game.state().learned_recipes.contains(&id), "taught before opening the book");
        }
        let guid = if q.id == ROAST {
            self.buy_supply(ELDEN, 2859, 9, 12);
            self.buy_supply(ELDEN, 2900, 12, 12);
            100_000_002_216
        } else {
            q.objectives[0]["actor_guid"].as_u64().unwrap_or(100_000_002_417)
        };
        let position = self.game.npc_table().unwrap().actor_position(guid).unwrap();
        self.at = character_at_for(CHARACTER, 0, position);
        let table = self.send(npc_interact(guid)).unwrap();
        assert!(table.replies.iter().any(|p| p.starts_with(&[26, 0, 25, 0, 10])));
        assert!(self.game.state().learned_recipes.contains(&id), "quest {} recipe {id}", q.id);
        let total = servings(&q.objectives[index]);
        if matches!(q.id, 3951809 | 3951987) {
            assert_eq!(total, 3);
        }
        for serving in 1..=total {
            let stock: Vec<_> = r.ingredients.iter().map(|p| units(self, p.definition_id)).collect();
            let old = units(self, r.output.definition_id);
            let offer = self.send([&[26, 0, 24, 0][..], &id.to_le_bytes()].concat()).unwrap();
            let instance = self.game.state().cooking.unwrap().active
                .unwrap_or_else(|| panic!("quest {} recipe {id}: {:?}", q.id, offer.replies)).instance_id;
            self.send(mining_quest_chain::type8_frame(5, instance)).unwrap();
            let text = |msg: &str| {
                let mut packet = cooking::payload_packet(instance, msg).unwrap();
                packet[11..15].copy_from_slice(&(-1i32).to_le_bytes());
                packet
            };
            let data = self.send(text("FRServer_ReadyForGameData")).unwrap();
            // Good and weak fruit hits, plus perfect hits in every other round,
            // must not pass Lucca's goal. One perfect fruit hit suffices on #2.
            let miss = id == 45 && serving != 2;
            let mut rounds = 0u32;
            for packet in &data.replies {
                let row = osfr_tools::minigame::movie_text(packet).unwrap();
                if !row.starts_with("OnPhaseDataMsg\t") {
                    continue;
                }
                let stage: i32 = row.split('^').nth(7).unwrap().parse().unwrap();
                rounds += 1;
                for kind in 0..4 {
                    let n = u32::from(!(miss && stage == 3 && kind == 2));
                    self.send(text(&format!("FRServer_StatUpdate\t{stage}\t{kind}\t{n})"))).unwrap();
                }
            }
            for kind in 4..8 {
                let n = rounds - u32::from(miss && kind == 7);
                self.send(text(&format!("FRServer_StatUpdate\t-1\t{kind}\t{n})"))).unwrap();
            }
            if id == 45 {
                assert_eq!(counts(&self.game, q.id)[index - 1], u32::from(serving > 2));
            }
            let score = if let Some(minimum) = threshold {
                self.send(text("FRServer_ScoreSet\t99999")).unwrap();
                assert_eq!(counts(&self.game, q.id)[index - 1], u32::from(serving > 2));
                if serving == 2 { minimum } else { minimum - 1 }
            } else {
                16_653
            };
            let quantity = |n: u32| if q.id == 3955364 { n.min(1) } else { n };
            assert_eq!(counts(&self.game, q.id)[index], quantity(serving - 1));
            let win = text(&format!("FRServer_GameWon\t{score}\t0"));
            self.send(win.clone()).unwrap();
            self.send(win).unwrap();
            self.send(vec![26, 0, 42, 0]).unwrap();
            let progress = counts(&self.game, q.id);
            assert_eq!(progress[index], quantity(serving), "quest {} recipe {id}", q.id);
            if threshold.is_some() || id == 45 {
                assert_eq!(progress[index - 1], u32::from(serving >= 2), "quest {} serving {serving}", q.id);
                assert_eq!(progress[index + 1], 0, "no advance into the next step");
            }
            assert_eq!(units(self, r.output.definition_id), old + 1);
            for (part, before) in r.ingredients.iter().zip(stock) {
                assert_eq!(units(self, part.definition_id) + part.count, before);
            }
            println!("quest {}: {} {serving}/{total}", q.id, r.name);
        }
    }
}
