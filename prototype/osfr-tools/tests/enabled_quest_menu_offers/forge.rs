//! Play orders from trained saves with raw materials, never finished weapons or quest credit.
use super::*;
use gateway_vendor::count_definition;
use npc_quest_chain::counts;
use osfr_tools::{forging, recipes::{Recipe, RecipeCatalog}};
use std::sync::LazyLock;

static BOOK: LazyLock<RecipeCatalog> =
    LazyLock::new(|| RecipeCatalog::load_runtime(&content_dir()).unwrap());

pub(super) fn order(q: &RawQuest) -> bool {
    matches!(q.id, 3020004 | 3020006 | 3020010 | 3020013 | 3020015..=3020018
        | 3020021 | 3020023 | 3020030 | 3020034 | 3020036 | 3020038 | 3020040 | 3020041 | 3958509 | 3958710)
}

pub(super) fn recipe(id: u32) -> &'static Recipe {
    BOOK.records.iter().find(|r| r.recipe_id == Some(id)).unwrap()
}

pub(super) fn prepare<'a>(
    state: &mut GameplayState,
    quests: impl Iterator<Item = &'a RawQuest>,
    fixture: &Fixture,
) {
    let mut supply = BTreeMap::<i32, u32>::new();
    let mut rank = 0;
    for q in quests.filter(|q| order(q)) {
        let runs = if shipped().engine.repeat_hours(q.id).is_some() { 2 } else { 1 };
        let smelted = q.objectives.iter().find_map(gathering::smelt_recipe)
            .map(|id| recipe(id).output.definition_id);
        for goal in q.objectives.iter().filter(|o| o["kind"] == "craft_recipe") {
            if gathering::smelt_recipe(goal).is_some() {
                continue;
            }
            let id = goal["recipe_id"].as_u64().unwrap() as u32;
            let r = recipe(id);
            rank = rank.max(u32::from(r.required_job_rank.unwrap_or(1)));
            // A held card is learned at the anvil. Cardless orders must be taught by the quest.
            if let Some(card) = r.recipe_item_definition_id {
                supply.insert(card, 1);
            }
            let copies = runs * goal["quantity"].as_u64().unwrap() as u32;
            for part in &r.ingredients {
                if Some(part.definition_id) != smelted {
                    *supply.entry(part.definition_id).or_default() += copies * part.count;
                }
            }
        }
    }
    if rank == 0 {
        return;
    }
    let curves = osfr_tools::profiles::load_curves(fixture.path()).unwrap();
    let xp = state.profiles.as_mut().unwrap().experience.entry(16).or_default();
    *xp = (*xp).max(curves[&16].xp_for(rank));
    for (item, amount) in supply {
        let instance = quest_loadout::give_item(state, item, amount);
        state.inventory.next_instance_id = Some(i64::from(instance) + 1);
    }
}

#[test]
fn forge_orders_take_the_actual_weapons_and_pay_once() {
    let fixture = gathering::fixture();
    fixture.copy_content("recipes.json");
    fixture.copy_content("consumables.json");
    fixture.copy_content("minigame_rewards.json");
    check_records(fixture, "forge order", order);
}

impl Client {
    pub(super) fn forge_order(&mut self, q: &RawQuest, index: usize) {
        let goal = &q.objectives[index];
        let id = goal["recipe_id"].as_u64().unwrap() as u32;
        let r = recipe(id);
        let units = |c: &Client, item| count_definition(c.game.inventory_state(), item);
        let (site, guid) = match q.id {
            3020038 => ([903.6693, -0.93243, 1975.7606], 100_000_090_116),
            3020034 | 3020036 | 3020040 => ([574.93256, 88.93266, 1978.0752], 100_000_003_853),
            _ => ([354.3665, 48.24031, 316.3203], 100_000_003_600),
        };
        self.at = character_at_for(CHARACTER, 0, site);
        let anvil = self.send(npc_interact(guid)).unwrap();
        assert!(anvil.replies.iter().any(|p| p.starts_with(&[26, 0, 25, 0, 12])));
        assert!(self.game.state().learned_recipes.contains(&id), "quest {}: recipe {id}", q.id);
        for n in 1..=goal["quantity"].as_u64().unwrap() as u32 {
            let stock: Vec<_> = r.ingredients.iter().map(|p| units(self, p.definition_id)).collect();
            let before = units(self, r.output.definition_id);
            assert_eq!(counts(&self.game, q.id)[index], n - 1);
            let cactoid = q.id == 3_020_034;
            let xp = |c: &Client| c.game.state().profiles.unwrap().experience.get(&16).copied();
            let initial_xp = cactoid.then(|| xp(self));
            if cactoid {
                let mut journal = QuestEngine::from_split_content(
                    &content_dir(), CHARACTER, CharacterEligibility::default(), self.game.state().npc_quests,
                ).unwrap();
                journal.on_event(osfr_tools::quest_engine::QuestEvent::CraftRecipe {
                    recipe_id: 171, quantity: 1,
                }).unwrap();
                assert_eq!(journal.progress(q.id).unwrap().counts, [5, 0], "Drakeling is not the device");
            }
            let start = self.send([&[26, 0, 24, 0][..], &id.to_le_bytes()].concat()).unwrap();
            if cactoid {
                let card = start.replies.iter().find(|p| p.starts_with(&[39, 0, 16])).unwrap();
                assert_eq!(card[11..15], 1047i32.to_le_bytes());
                assert_eq!(card[15..19], 1813i32.to_le_bytes());
            }
            let instance = self.game.state().forging.unwrap().active
                .unwrap_or_else(|| panic!("quest {}: recipe {id} refused: {:?}", q.id, start.replies)).instance_id;
            self.send(mining_quest_chain::type8_frame(5, instance)).unwrap();
            let shuffles = |c: &Client| c.game.state().forging.unwrap().active.map_or(0, |run| run.reshuffles);
            let send = |c: &mut Client, msg: &str| {
                let before = shuffles(c);
                let mut packet = forging::payload_packet(instance, msg).unwrap();
                packet[11..15].copy_from_slice(&(-1i32).to_le_bytes());
                c.send(packet).unwrap();
                if shuffles(c) != before {
                    // The movie takes no move while it lays out the new board.
                    c.now += 1_500;
                    c.game.tick(&c.at, c.now).unwrap();
                }
            };
            for msg in ["OnConnectMsg", "OnStartGameMsg\t0", "OnStartLevelMsg\t0"] {
                send(self, msg);
            }
            let run = |c: &Client| c.game.state().forging.unwrap().active.unwrap();
            forging_movie::drive_board(self, run, send);
            let board = run(self);
            assert!(board.chains > 0);
            assert_eq!(counts(&self.game, q.id)[index], n - 1, "before completion");
            send(self, "OnNextLevelMsg");
            send(self, "FRServer_GameOver");
            self.send(vec![26, 0, 42, 0]).unwrap();
            assert_eq!(counts(&self.game, q.id)[index], n, "quest {}: {id}", q.id);
            assert_eq!(units(self, r.output.definition_id), before + 1);
            for (part, old) in r.ingredients.iter().zip(stock) {
                assert_eq!(units(self, part.definition_id) + part.count, old);
            }
            if let Some(old_xp) = initial_xp {
                use osfr_tools::item_bar::use_wire::{ImmediateActivation, encode_immediate_activation};
                assert_eq!(xp(self), old_xp, "stars come from Red, not the forge");
                let item = self.game.inventory_state().items.iter()
                    .find(|i| i.definition_id == 38819).unwrap().id;
                let use_device = encode_immediate_activation(ImmediateActivation::Use, item);
                let check = encode_immediate_activation(ImmediateActivation::Check, item);
                let prompt = npc_quest_chain::send(&mut self.game, &self.at, &check, self.now + 1);
                assert!(prompt.replies.iter().any(|p| p.starts_with(&[38, 0, 30, 0])));
                assert_eq!(units(self, 38819), before + 1);
                npc_quest_chain::send(&mut self.game, &self.at, &use_device, self.now + 2);
                assert_eq!(units(self, 38819), before);
                assert_eq!(self.game.consumable_effects().visual().temporary_model, 1519);
                npc_quest_chain::send(&mut self.game, &self.at, &use_device, self.now + 3);
                assert_eq!(units(self, 38819), before);
            }
            println!("quest {}: forged {} #{} in {} chains", q.id, r.name, n, board.chains);
        }
    }
}
