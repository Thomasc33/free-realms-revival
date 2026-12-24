//! T786 (R): a Talk step that hands items to an NPC.
//!
//! The hand-over is one transaction: the bag gives up `quantity` units of the step's item
//! and any companion crops, and the step is credited, or neither happens. The client never
//! names an item, a quantity or an NPC: `pending_delivery` reads all three from the active
//! ordered step of content the engine already validated, and the Talk's runtime actor only
//! chooses which NPC is being talked to.
use super::*;
use crate::quest_engine::{QuestEngine, QuestEvent, QuestOutcome};

// 389663–70: six each of Gummyfruit, Honeytwig and Tumtumnip, in one hand-in.
const CELLA_ORDER: (u64, i32, u32) = (9_500_000_659, 2875, 6);
const OTHER_CROPS: [i32; 2] = [2881, 2890];
const GUMBO: i32 = 21809;

// (R) Prevention First, Global.Text 90294: one return with all three kinds of feed.
// Rainleaf keys the delivery event; the other bundles leave the bag on that same Talk.
const PREVENTION_FIRST: u32 = 3_010_023;
const MILES_ORDER: (u64, i32, u32) = (9_000_000_156, 2884, 3);

/// The transaction behind one hand-over: consume on staged copies of the bag and the engine,
/// send the delivery event on the staged engine, and commit both only when every step
/// succeeded. `Err` leaves both values exactly as they were.
fn deliver_staged(
    inventory: &mut Inventory,
    engine: &mut QuestEngine,
    npc_id: u64,
    item_id: i32,
    quantity: u32,
    companion_crops: &[i32],
) -> io::Result<Option<(crate::inventory::InventoryOutcome, QuestOutcome)>> {
    let mut staged_inventory = inventory.clone();
    let mut changes = staged_inventory.consume_definition(item_id, quantity)?;
    for &crop in companion_crops {
        changes.replies.extend(staged_inventory.consume_definition(crop, quantity)?.replies);
    }
    if (npc_id, item_id, quantity) == CELLA_ORDER {
        // Make room with the crops first. If no bowl fits, keep all three stacks.
        let Ok(bowl) = staged_inventory.grant(0, GUMBO, 1) else {
            return Ok(None);
        };
        changes.replies.extend(bowl.replies);
        changes.granted.extend(bowl.granted);
    }
    let mut staged_engine = engine.clone();
    let quest = staged_engine.on_event(QuestEvent::DeliverItem {
        npc_id,
        item_id,
        quantity,
    })?;
    // A valid event that credits no open step must not take the items either: the bag and the
    // progress move together or not at all.
    if !quest.changed {
        return Err(invalid("the delivery event credited no open step"));
    }
    *inventory = staged_inventory;
    *engine = staged_engine;
    Ok(Some((changes, quest)))
}

impl Gameplay {
    /// (R) T786: take this Talk step's items from the bag and credit the step together.
    /// A step that is not a delivery reads and changes nothing. A shortfall consumes nothing,
    /// sends no event, leaves one chat line and lets the Talk proceed as it does today.
    pub(super) fn take_delivery(&mut self, npc_id: u64, out: &mut Outcome) -> io::Result<Option<u32>> {
        let Some(engine) = self.npc_quests.as_ref() else {
            return Ok(None);
        };
        let Some((item_id, quantity)) = engine.pending_delivery(npc_id) else {
            return Ok(None);
        };
        let order = (npc_id, item_id, quantity) == CELLA_ORDER;
        let miles = (npc_id, item_id, quantity) == MILES_ORDER
            && engine.is_enabled(PREVENTION_FIRST)
            && engine.current_objectives(PREVENTION_FIRST).iter().any(|step| {
                step.id == 4 && step.kind == (crate::quest_engine::ObjectiveKind::DeliverItem {
                    npc_id,
                    item_id,
                    quantity,
                })
            });
        let companion_crops: &[i32] = if order {
            &OTHER_CROPS
        } else if miles {
            &[2882, 2880]
        } else {
            &[]
        };
        let feeding = (npc_id, item_id) == (9_500_002_037, GUMBO);
        let short = |item| self.material_count(item) < u64::from(quantity);
        if short(item_id) || companion_crops.iter().copied().any(short) {
            out.replies.push(chat::system("You do not have the items this step needs."));
            return Ok(if miles { Some(78413) } else { order.then_some(390011) });
        }
        let Self {
            inventory,
            npc_quests,
            ..
        } = self;
        let Some(engine) = npc_quests.as_mut() else {
            return Ok(None);
        };
        let Some((changes, quest)) =
            deliver_staged(inventory, engine, npc_id, item_id, quantity, companion_crops)?
        else {
            out.replies.push(chat::system("Make room for the Gummyfruit Gumbo first."));
            return Ok(Some(390011));
        };
        out.replies.extend(changes.replies);
        out.granted_items.extend(changes.granted);
        self.append_npc_quest_outcome_synced(quest, out)?;
        out.changed = true;
        Ok(match (npc_id, item_id) {
            _ if order => Some(390026),
            _ if miles => Some(90280),
            _ if feeding => Some(390036),
            (9_000_000_181, 68074) => Some(409352), // Reed extracted the ink.
            (9_500_005_645, 68003) => Some(410532), // Ernest sends the player to blast the ice.
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quest_engine::{
        CharacterEligibility, ObjectiveKind, QuestDefinition, QuestObjective, QuestProgress,
        QuestRequirements, QuestState, QuestStatus,
    };

    fn delivery_quest(id: u32, npc_id: u64, item_id: i32, quantity: u32) -> QuestDefinition {
        QuestDefinition {
            id,
            title: "Delivery".into(),
            description: String::new(),
            giver_npc_id: npc_id,
            turnin_npc_id: npc_id,
            prerequisite_quest_ids: Vec::new(),
            requirements: QuestRequirements::default(),
            ordered: true,
            objectives: vec![QuestObjective {
                id: 1,
                required: 1,
                description: "Objective 1".into(),
                kind: ObjectiveKind::DeliverItem { npc_id, item_id, quantity },
            }],
            reward: crate::rewards::RewardGrant {
                coins: 0,
                items: Vec::new(),
                job_xp: std::collections::BTreeMap::new(),
                sc: 0,
                display: crate::rewards::RewardDisplay {
                    source_guid: npc_id,
                    player_guid: 7,
                    reward_kind: 0,
                    icon_id: 0,
                    name_id: 0,
                    rows: Vec::new(),
                },
            },
        }
    }

    fn opening_game() -> Gameplay {
        let content = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../lab/references/opening-anvil-placement-v1/content");
        Gameplay::load(&content, None).expect("the opening content loads")
    }

    fn active_delivery(quest: QuestDefinition) -> QuestEngine {
        let (id, giver) = (quest.id, quest.giver_npc_id);
        let eligibility = CharacterEligibility {
            nonmember_quest_limit: 1,
            ..Default::default()
        };
        let mut engine = QuestEngine::new(7, vec![quest], eligibility, None).unwrap();
        assert!(engine.offer(id, giver).changed);
        assert!(engine.accept(id).changed);
        engine
    }

    /// A real inventory from the opening reference content, the definition of its first
    /// non-rental stack (one unit), and an engine with one active quest per entry of
    /// `quantities`, each waiting on a hand-over of that many units to the same NPC.
    fn game_with_deliveries(quantities: &[u32]) -> (Gameplay, QuestEngine, i32) {
        let game = opening_game();
        let state = game.state();
        let item_id = state
            .inventory
            .items
            .iter()
            .find(|item| item.rental.is_none())
            .expect("the opening bag holds a stack")
            .definition_id;
        let definitions = quantities
            .iter()
            .zip(10..)
            .map(|(&quantity, id)| delivery_quest(id, 7, item_id, quantity));
        let engine = QuestEngine::new(
            7,
            definitions.collect(),
            CharacterEligibility::default(),
            Some(QuestState {
                version: 1,
                character_id: 7,
                quests: (10..)
                    .zip(quantities)
                    .map(|(id, _)| {
                        (
                            id,
                            QuestProgress {
                                status: QuestStatus::Active,
                                counts: vec![0],
                            },
                        )
                    })
                    .collect(),
                pending_offer: None,
                pending_turnin: None,
                pending_turnin_actor: None,
                selected_quest_id: None,
                auto_switch_selected: false,
                repeats: Default::default(),
                rescues: Vec::new(),
                provisioned: Default::default(),
                treats: None,
                aside: Default::default(),
                aside_selected: None,
            }),
        )
        .expect("the delivery quest definition loads");
        (game, engine, item_id)
    }

    /// T786 edge 2: the event is sent after the staged consume, so an event that is refused or
    /// credits nothing must leave the bag and the progress exactly as they were. The client
    /// cannot produce either event (the content loader bounds every field, and the engine builds
    /// the event from the open step), so the production transaction is called with the two events
    /// it defends against.
    #[test]
    fn failed_event_after_staged_consume_leaves_items_and_progress() {
        let (game, mut engine, item_id) = game_with_deliveries(&[1]);
        let mut inventory = game.inventory.clone();
        let before_items = inventory.state().clone();
        let before_quests = engine.state().clone();
        for (label, npc_id, quantity) in [
            ("an invalid event", 7, 0),
            ("a valid event for a step that is not open", 8, 1),
        ] {
            deliver_staged(&mut inventory, &mut engine, npc_id, item_id, quantity, &[])
                .expect_err("the hand-over must not commit without a credit");
            assert_eq!(
                inventory.state(),
                &before_items,
                "{label}: the staged consume must not survive"
            );
            assert_eq!(
                engine.state(),
                &before_quests,
                "{label}: the event moved quest progress"
            );
        }
    }

    /// Review of attempt 2, finding 3: two open steps for the same NPC and item that differ in
    /// units. The Talk takes the first step's units and credits only the step with those units;
    /// the larger step stays open and becomes the next pending delivery.
    #[test]
    fn delivery_credits_only_the_step_with_the_units_taken() {
        let (game, mut engine, item_id) = game_with_deliveries(&[1, 2]);
        let mut inventory = game.inventory.clone();
        let before = inventory.state().items.iter().map(|i| i.count).sum::<u32>();
        assert_eq!(engine.pending_delivery(7), Some((item_id, 1)));

        deliver_staged(&mut inventory, &mut engine, 7, item_id, 1, &[]).unwrap().expect("the 1-unit hand-over");

        let after = inventory.state().items.iter().map(|i| i.count).sum::<u32>();
        assert_eq!(before - after, 1, "only the first step's unit left the bag");
        assert_eq!(
            engine.state().quests[&10].counts,
            [1],
            "the 1-unit step is credited"
        );
        assert_eq!(
            engine.state().quests[&11].counts,
            [0],
            "the 2-unit step is not"
        );
        assert_eq!(engine.pending_delivery(7), Some((item_id, 2)));
    }

    #[test]
    fn miles_needs_every_spendable_bundle_and_takes_them_only_once() {
        let mut game = opening_game();
        let (miles, rainleaf, quantity) = MILES_ORDER;
        let mut quest = delivery_quest(PREVENTION_FIRST, miles, rainleaf, quantity);
        quest.turnin_npc_id = 9_000_000_029;
        quest.objectives[0].id = 4;
        quest.objectives.push(QuestObjective {
            id: 5,
            required: 1,
            description: "Return to Bilter".into(),
            kind: ObjectiveKind::TalkToNpc { npc_id: quest.turnin_npc_id },
        });
        let engine = active_delivery(quest);
        let before = engine.state().clone();
        game.npc_quests = Some(engine);

        let crops = [rainleaf, 2882, 2880];
        for item in crops {
            game.inventory.grant(0, item, 6).unwrap();
        }
        let stock = game.inventory.state().clone();
        for item in crops {
            let mut short = stock.clone();
            short.items.iter_mut().find(|i| i.definition_id == item).unwrap().stored_count = 4;
            game.inventory.adopt_state(short.clone()).unwrap();
            let mut out = Outcome::default();
            assert_eq!(game.take_delivery(miles, &mut out).unwrap(), Some(78413));
            assert!(!out.changed && out.granted_items.is_empty());
            assert_eq!(game.inventory.state(), &short);
            assert_eq!(game.npc_quests.as_ref().unwrap().state(), &before);
        }

        game.inventory.adopt_state(stock).unwrap();
        let mut out = Outcome::default();
        assert_eq!(game.take_delivery(miles, &mut out).unwrap(), Some(90280));
        assert!(out.changed && out.granted_items.is_empty());
        assert_eq!(crops.map(|id| game.material_count(id)), [3, 3, 3]);
        let after = game.npc_quests.as_ref().unwrap().state().clone();
        assert_eq!(after.quests[&PREVENTION_FIRST].counts, [1, 0]);
        assert_eq!(after.pending_turnin, None);

        let mut retry = Outcome::default();
        assert_eq!(game.take_delivery(miles, &mut retry).unwrap(), None);
        assert!(!retry.changed && retry.replies.is_empty() && retry.granted_items.is_empty());
        assert_eq!(crops.map(|id| game.material_count(id)), [3, 3, 3]);
        assert_eq!(game.npc_quests.as_ref().unwrap().state(), &after);
    }

    #[test]
    fn another_rainleaf_delivery_to_miles_does_not_take_companion_crops() {
        let mut game = opening_game();
        let (npc_id, item_id, quantity) = MILES_ORDER;
        game.npc_quests = Some(active_delivery(delivery_quest(10, npc_id, item_id, quantity)));
        game.inventory.grant(0, item_id, quantity).unwrap();
        let mut out = Outcome::default();
        assert_eq!(game.take_delivery(npc_id, &mut out).unwrap(), None);
        assert!(out.changed);
        assert_eq!(game.material_count(item_id), 0);
    }
}
