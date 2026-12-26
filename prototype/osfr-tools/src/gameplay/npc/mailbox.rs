//! Mail's gameplay side (gm-panel G2). The gateway answers mail itself (`crate::mail::chat`);
//! it needs three things only gameplay has: the reward grant a claim pays through, the item
//! tables a staff letter's attachments are checked against, and the busy rule. A postbox's
//! "Mail Sorting" row comes here as an ordinary 26/6 and starts the town's game through the
//! Games window's own gates (`begin_portal_game`: idle, Postman unlocked, rank floor, payout
//! fitting the bag), so mail sorting keeps exactly one way of starting.
use super::*;
use crate::{activity_portal::Kind, harvest_nodes::Gather};

impl Gameplay {
    /// A claim's grant: coins to the wallet and items through `grant_reward`, the path quests and
    /// redeem codes pay through (bag space, stacking, catalogue), then pets settled as a redeem
    /// settles them. An error grants nothing.
    pub(crate) fn mail_grant(
        &mut self,
        coins: u32,
        items: &[(i32, u32)],
        now_ms: u64,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        self.grant_reward(coins, items, &mut out)?;
        self.settle_granted_pets(now_ms, &mut out)?;
        Ok(out)
    }

    /// Every attachment row is a catalogue item whose count fits one stack.
    pub(crate) fn mail_items_known(&self, items: &[(i32, u32)]) -> bool {
        items
            .iter()
            .all(|&(item, count)| self.inventory.accepts_reward(item, count))
    }

    /// In an activity (a minigame, a fight, a ride's game): no claim and no dialog then.
    /// Being at home is none of these.
    pub(crate) fn mail_busy(&self) -> bool {
        self.busy_outside_housing()
    }

    /// (R) Postman.md:24: a mailbox can point a new player to Felipe.
    /// Use the bound Jobs row and its real giver, not a second referral or unlock.
    pub(crate) fn postman_referral(&self) -> Option<(u32, u32)> {
        let engine = self.npc_quests.as_ref()?;
        let id = engine.job_referral(crate::mail_sorting::POSTMAN_PROFILE_ID)?;
        let giver = *self.breadcrumb_quests.get(&id)?;
        if !engine.can_offer(id, giver) {
            return None;
        }
        Some((id, engine.title_string_id(id)?))
    }

    /// Close the dialog, then open the Jobs referral or the town's Mail Sorting game.
    pub(super) fn mailbox_choice_26_6(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        if !inner.starts_with(&[26, 0, 6, 0]) {
            return Ok(None);
        }
        use crate::mail::chat::{Action, decode_response, sorting_game, within_reach};
        let Ok(response) = npc_interaction::decode_dialogue_response_26_6(inner) else {
            return Ok(None);
        };
        if let Some((Action::Postman, town)) = decode_response(response) {
            let mut out = Outcome::default();
            if !self.mail_busy()
                && crate::mail::LIMITS.mailboxes.iter()
                    .any(|p| p.game as u32 == town && within_reach(p, character))
                && let Some((quest_id, _)) = self.postman_referral()
                && let Some(engine) = self.npc_quests.as_mut()
            {
                let offer = crate::quest_journal::handle(
                    engine,
                    crate::quest_journal::JournalRequest::Breadcrumb { quest_id },
                    &self.breadcrumb_quests,
                );
                out.replies.push(npc_interaction::encode_dialogue_close_26_4());
                self.append_npc_quest_outcome(offer, &mut out)?;
            }
            return Ok(Some(out));
        }
        let Some(game) = sorting_game(response).and_then(|game| u32::try_from(game).ok()) else {
            return Ok(None);
        };
        let gather = Kind::Gather {
            gather: Gather::Mail,
        };
        let mut out = self.begin_portal_game(game, gather, character, now_ms)?;
        out.replies
            .insert(0, npc_interaction::encode_dialogue_close_26_4());
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::chat::{Action, response};

    fn answer(action: Action, value: u32) -> Vec<u8> {
        [vec![26, 0, 6, 0], response(action, value).to_le_bytes().to_vec()].concat()
    }

    /// The postbox's Mail Sorting row is Play on the town's Games window row: the same gates and
    /// the same start, through the ordinary gameplay entry, after the dialog closes.
    #[test]
    fn a_postbox_sorting_row_starts_the_town_game_as_the_games_window_does() {
        let mut game = crate::gameplay::t013_objective_events::game();
        let content = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content");
        game.mail_sorting = Some(crate::mail_sorting::load(&content, None).unwrap());
        let character = CharacterState {
            guid: 1,
            zone_id: 0,
            position: [-1_098.0, 5.0, 225.0],
            rotation: [0.0, 0.0, 1.0],
        };
        // No Postman job: both refuse with the client's missing-job alert and start nothing.
        let row = Kind::Gather {
            gather: Gather::Mail,
        };
        let refused = game.clone().begin_portal_game(376, row, &character, 1_000).unwrap();
        let out = game.handle_in_world(&answer(Action::Sort, 376), &character, 1_000).unwrap();
        assert_eq!(out.replies[0], npc_interaction::encode_dialogue_close_26_4());
        assert_eq!(out.replies[1..], refused.replies[..]);
        assert!(!game.mail_sorting.as_ref().unwrap().active());

        game.profiles
            .as_mut()
            .unwrap()
            .unlock(crate::mail_sorting::POSTMAN_PROFILE_ID)
            .unwrap();
        // This opening-only campaign has no Postman kit. An unlock alone used
        // to allow play, then fail the session at the moment of payout.
        let before = game.state();
        let blocked = game.handle_in_world(&answer(Action::Sort, 376), &character, 1_500).unwrap();
        assert!(!blocked.changed);
        assert!(blocked.replies.contains(&chat::system("Equip your Postman outfit before starting this game.")));
        assert!(!blocked.replies.iter().any(|p| p.starts_with(&[39, 0, 16])));
        assert!(!game.mail_sorting.as_ref().unwrap().active());
        assert_eq!(game.state().profiles, before.profiles);
        game.profiles.as_mut().unwrap().activate(crate::mail_sorting::POSTMAN_PROFILE_ID).unwrap();
        let row_start = game.clone().begin_portal_game(376, row, &character, 2_000).unwrap();
        assert!(!row_start.replies.is_empty());
        let out = game.handle_in_world(&answer(Action::Sort, 376), &character, 2_000).unwrap();
        assert_eq!(out.replies[1..], row_start.replies[..]);
        assert!(game.mail_sorting.as_ref().unwrap().active(), "the Sanctuary game runs");
    }

    #[test]
    fn a_postbox_refers_to_felipe_once_in_range_until_trained() {
        let mut game = crate::gameplay::t013_objective_events::game();
        let content = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data/content");
        game.bind_npc_quest_catalogue(&content, 1).unwrap();
        let mut character = CharacterState {
            guid: 1,
            zone_id: 0,
            position: [0.0; 3],
            rotation: [0.0, 0.0, 1.0],
        };
        let postbox = &crate::mail::LIMITS.mailboxes[0];
        let select = answer(Action::Postman, postbox.game as u32);
        assert_eq!(game.postman_referral(), Some((3_130_001, 412_445)));
        assert!(!game.handle_in_world(&select, &character, 1).unwrap().changed);
        character.position = postbox.position;
        let offered = game.handle_in_world(&select, &character, 2).unwrap();
        let offers = |out: &Outcome| out.replies.iter().filter(|p| p.starts_with(&[49, 0, 1, 0])).count();
        assert_eq!(offers(&offered), 1);
        let engine = game.npc_quests.as_ref().unwrap();
        assert_eq!(engine.state().pending_offer, Some(3_130_001));
        assert_eq!(engine.giver_npc_id(3_130_001), Some(9_000_000_086));
        assert_eq!(offers(&game.handle_in_world(&select, &character, 3).unwrap()), 0);
        game.profiles.as_mut().unwrap().unlock(crate::mail_sorting::POSTMAN_PROFILE_ID).unwrap();
        game.teach_job(crate::mail_sorting::POSTMAN_PROFILE_ID, &mut Outcome::default()).unwrap();
        let stale = game.handle_in_world(&select, &character, 4).unwrap();
        assert_eq!(offers(&stale), 0);
        assert_eq!(game.postman_referral(), None);
        assert_eq!(game.npc_quests.as_ref().unwrap().state().pending_offer, None);
    }

    /// Other rows are not this hook's: a game no postbox names, or another mail action.
    #[test]
    fn only_a_postbox_game_row_is_taken() {
        let mut game = crate::gameplay::t013_objective_events::game();
        let character = CharacterState {
            guid: 1,
            zone_id: 0,
            position: [0.0; 3],
            rotation: [0.0, 0.0, 1.0],
        };
        for packet in [answer(Action::Sort, 93), answer(Action::Read, 376), vec![26, 0, 8, 0]] {
            assert!(game.mailbox_choice_26_6(&packet, &character, 1).unwrap().is_none());
        }
    }
}
