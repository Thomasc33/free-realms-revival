//! Bordon Cloo's handoff to Chef Jarvie. The active journal at ukTXIyG6EKI
//! 338 s shows two harvest goals, not the six Cooking with Cloo dishes.

#[path = "support/npc_quest_chain.rs"]
mod npc_quest_chain;
#[path = "support/quest_records.rs"]
mod quest_records;

use quest_records::shipped_quest;

#[test]
fn cloo_offers_the_six_dish_cooking_quest_once() {
    assert!(shipped_quest(3_050_020).enabled);
    let harvest = shipped_quest(3_050_021);
    assert!(harvest.enabled);
    for (step, resource) in harvest.objectives.iter().zip([2875, 2887]) {
        assert_eq!(step["kind"], "gather_resource");
        assert_eq!(step["resource_id"], resource);
        assert_eq!(step["quantity"], 9);
    }
    assert_eq!(harvest.objectives[2]["npc_id"], 9_000_000_044_u64);
    let cloo = shipped_quest(3_050_033);
    assert!(cloo.enabled, "Cooking with Cloo");
    let dishes: Vec<_> = cloo.objectives.iter()
        .filter_map(|objective| objective["recipe_id"].as_u64())
        .collect();
    assert_eq!(dishes, [43, 46, 50, 51, 56, 59]);
}

/// The rows of the matched list that waited for the combat engine.
#[test]
fn the_rows_behind_the_combat_quests_are_live() {
    // Combat quests wave 2: Warrior: Knocking Some Sense In (3150012) went live over the combat
    // engine (open-world Thugawugs and the Thugamug battle 12340), and Take Care of That Ankle
    // (3150013, one talk) with it.
    for id in [3_150_012, 3_150_013] {
        assert!(shipped_quest(id).enabled, "{id} went live in combat quests wave 2");
    }
    // The chapter after it, on to Failure is Not an Option, is walked in `closed_quest_lines`.
    assert!(shipped_quest(3_000_045).enabled, "Bearer of Bad News went live in L1209");
    // The Medic entry chain now exercises Operation: Revival between the exam and House Call.
}
