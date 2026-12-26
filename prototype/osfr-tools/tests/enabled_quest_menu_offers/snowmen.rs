//! Snow Days: the invaders in Snowhill, pelted with the snowballs of the pile by the tree.
use super::*;
use npc_quest_chain::counts;

pub(super) const COAL: i32 = 70454;
pub(super) const SNOWMAN: u32 = 1_402_802;
const PILE: u64 = 100_000_095_450;
const INVADER: u64 = 100_000_031_443;

#[test]
fn snowman_quests_reach_their_own_end_screen_and_pay_once() {
    check_records(battles::battle_fixture(), "snowman", |q| matches!(q.id, 3_954_720 | 3_958_717));
}

impl Client {
    pub(super) fn pelt_snowmen(&mut self, quest: &RawQuest, i: usize) {
        let goal = &quest.objectives[i];
        let needed = goal["quantity"].as_u64().or(goal["count"].as_u64()).unwrap() as u32;
        self.at = character_at_for(CHARACTER, 0, [225.0, 23.4, 397.0]);
        self.game.update_npc_visibility(&self.at).unwrap();
        let mut hits = 0;
        while counts(&self.game, quest.id)[i] < needed {
            let before = counts(&self.game, quest.id)[i];
            self.send(npc_interact(PILE)).unwrap();
            self.send(npc_interact(INVADER)).unwrap();
            hits += 1;
            assert!(counts(&self.game, quest.id)[i] > before, "quest {}: hit {hits}", quest.id);
            // The invader topples, hides and stands again.
            for wait in [800, 4_200] {
                self.now += wait;
                self.game.tick(&self.at, self.now).unwrap();
            }
        }
        println!("quest {}: {needed} from {hits} snowballs", quest.id);
    }
}
