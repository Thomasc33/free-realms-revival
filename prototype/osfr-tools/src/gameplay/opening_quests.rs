//! Opening quest commands and payout into inventory and the NPC journal.

use super::*;

impl Gameplay {
    pub(super) fn quest_command(&mut self, command: &str, now_ms: u64, out: &mut Outcome) -> io::Result<()> {
        let mut staged = self.quests.clone();
        match staged.handle_command(command, now_ms) {
            Ok(quest) => {
                self.quests = staged;
                self.apply_quest(quest, out)?;
            }
            Err(error) => out
                .replies
                .push(chat::system(&format!("Cannot do that yet: {error}"))),
        }
        Ok(())
    }

    pub(super) fn apply_quest(&mut self, quest: QuestOutcome, out: &mut Outcome) -> io::Result<()> {
        out.changed |= quest.changed;
        out.replies.extend(quest.replies);
        out.replies
            .extend(quest.messages.iter().map(|message| chat::system(message)));
        for reward in quest.rewards {
            let mut inventory = self.inventory.clone();
            let mut quests = self.quests.clone();
            let coins = self.payout_boost().coins(reward.coins);
            // A boys' or girls' reward piece goes only to that wearer.
            let mut items = reward.items.clone();
            items.retain(|&(id, _)| inventory.reward_fits_gender(id, self.gender));
            match inventory.grant_bundle(coins, &items) {
                Ok(result) => {
                    if reward.quest_id != 0 {
                        quests.acknowledge_reward(reward.quest_id)?;
                    }
                    self.inventory = inventory;
                    self.inventory.note_earned_coins(coins);
                    self.quests = quests;
                    out.changed |= result.changed;
                    out.replies.extend(result.replies);
                    for (item_id, quantity) in items.iter().copied().filter(|(_, n)| *n > 0) {
                        self.npc_quest_event(
                            crate::quest_engine::QuestEvent::CollectItem {
                                item_id,
                                quantity: quantity.min(1_000_000),
                            },
                            out,
                        )?;
                    }
                }
                Err(error) => out.replies.push(chat::system(&format!(
                    "Cannot collect this reward yet: {error}. Quest reward remains pending."
                ))),
            }
        }
        Ok(())
    }
}
