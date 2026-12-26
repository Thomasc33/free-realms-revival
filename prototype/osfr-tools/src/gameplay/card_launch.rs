//! T765: Trading Card Game launch glue for `Gameplay`; the run and ticket rules live in
//! `crate::card_game::Launches`. Play on an admitted card row offers a type-16 run (39/16, naming
//! the card asset list); once the client has loaded its card assets its card manager asks for the
//! launch ticket (39/37) and gets it in 39/0x28, which enables the Start button; the click
//! (39/5) is answered with 39/17 (T795: the client's order). Leaving the card window (39/6, then
//! its 39/7 ack) ends the run, and the generic 26/42 Close sent just before is not the run's
//! (T782). The run and ticket are session-only; only a win's rewards mark a save. L935: the card window plays its games itself
//! and reports them (`card_single_player`): a bounded win credits the launched row and pays the
//! duel purse, once.
use super::*;

impl Gameplay {
    /// Play on an admitted Trading Card Game row: offer its run. `admit` already refused busy
    /// players and rows without a launch block.
    pub(super) fn begin_card_game(&mut self, activity: u32, out: &mut Outcome) -> io::Result<()> {
        let Some(cards) = self.activities.cards().cloned() else {
            return Ok(());
        };
        // `admit` let a Treasure War row through, so its own table is open.
        if cards.row(activity).is_some_and(|row| row.category == crate::card_game::TREASURE_WAR_CATEGORY) {
            let begun = self.begin_treasure_war()?;
            out.changed |= begun.changed;
            out.replies.extend(begun.replies);
            return Ok(());
        }
        let (Some(row), Some(launches)) = (cards.row(activity), self.card_launches.as_mut()) else {
            return Ok(());
        };
        out.replies.extend(launches.begin(row)?.replies);
        Ok(())
    }

    /// (R) An NPC's deck, picked from its menu: the same run as a Games-window row, refused
    /// while the player is busy with something else.
    pub(super) fn begin_npc_card_duel(&mut self, activity: u32) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if self.warp_blocker().is_some() {
            out.replies.push(chat::system(&crate::activity_portal::Refusal::Busy.message()));
            return Ok(out);
        }
        self.begin_card_game(activity, &mut out)?;
        Ok(out)
    }

    /// The lifecycle packets of the card run (live, or just ended for its 39/7 ack); `None`
    /// leaves the packet to later owners.
    pub(super) fn handle_card_game(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        let Some(launches) = self.card_launches.as_mut().filter(|l| l.owns(inner)) else {
            return Ok(None);
        };
        let run = launches.route(inner, character.guid, now_ms)?;
        Ok(run.accepted.then(|| Outcome {
            replies: run.replies,
            ..Outcome::default()
        }))
    }

    /// T798: the login's session-data packet for the card window; `None` without a launch block.
    pub fn card_session_data(&self) -> io::Result<Option<Vec<u8>>> {
        (self.card_launches.is_some())
            .then(crate::card_game::session_data_packet)
            .transpose()
    }

    /// L935: the card window's single-player record for `character` (the session's own). A win
    /// that passes `Launches::record` credits the launched row to the quest engine and pays the
    /// duel purse (coins and the Card Duelist's `activity_xp`) through the shared reward applier;
    /// everything else only moves the tracker. `Some` carries the win and what to persist and
    /// send; the card start can never pay twice (see `Launches::record`).
    pub fn card_single_player(
        &mut self,
        character: u64,
        record: &crate::card_service::SinglePlayerRecord,
        now_ms: u64,
    ) -> io::Result<Option<(crate::card_game::Win, Outcome)>> {
        let Some(win) = self
            .card_launches
            .as_mut()
            .filter(|launches| launches.window().is_some_and(|window| window.character == character))
            .and_then(|launches| launches.record(record, now_ms))
        else {
            return Ok(None);
        };
        let mut out = Outcome {
            changed: true,
            ..Outcome::default()
        };
        if record.game_type == crate::card_service::SinglePlayerRecord::TUTORIAL {
            // Practice advances Sam's quest, not duel XP, prizes or competitive win counters.
            self.npc_quest_event(
                crate::quest_engine::QuestEvent::FinishMinigame { minigame_id: win.minigame_id },
                &mut out,
            )?;
            return Ok(Some((win, out)));
        }
        // Only the server-measured time is a fact; the DLL's own score is not certified.
        let result = crate::quest_engine::MinigameResult {
            won: true,
            elapsed_seconds: Some(win.elapsed_seconds),
            score: None,
            placement: None,
            knocked_out: false,
        };
        self.credit_minigame(win.minigame_id, result, &mut out)?;
        self.pay_card_win(character, &win, &mut out)?;
        // Keep the FRX Skirmish credit, but only the launched challenge awards its cards.
        if record.game_type == crate::card_service::SinglePlayerRecord::SCENARIO {
            self.pay_deck_prize(win.minigame_id, &mut out);
        }
        Ok(Some((win, out)))
    }

    /// (R) A booster or starter deck bought from an NPC's menu: the coins go and its cards join
    /// the collection, seen at the next card login.
    pub(super) fn buy_card_pack(&mut self, item_id: i32, coins: u32) -> io::Result<Outcome> {
        let mut out = self.open_card_pack(item_id, coins)?;
        if out.changed {
            out.replies.push(chat::system(
                "Your new cards join your collection the next time you open the card game.",
            ));
        }
        Ok(out)
    }

    /// The same pack at the same price from inside a phone's card game, which shows its cards at
    /// once.
    pub fn buy_listed_card_pack(&mut self, item_id: i32) -> io::Result<Outcome> {
        let sales = self.activities.cards().map(|cards| cards.pack_sales()).unwrap_or_default();
        let listed = sales.into_iter().flat_map(|(_, rows)| rows).find(|(item, ..)| *item == item_id);
        listed.map_or_else(|| Ok(Outcome::default()), |(item, _, coins)| self.open_card_pack(item, coins))
    }

    fn open_card_pack(&mut self, item_id: i32, coins: u32) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let seed = clock.map_or(1, |now| now.as_nanos() as u64) | 1;
        let cards = self.activities.cards().and_then(|cards| cards.launch()?.packs.as_ref()?.open(item_id, seed));
        let Some(cards) = cards else {
            return Ok(out);
        };
        if !self.earned_cards.has_room_for(&cards) {
            out.replies.push(chat::system("Your card collection has no room for those."));
            return Ok(out);
        }
        let Ok(paid) = self.inventory.spend_coins(coins) else {
            out.replies.push(chat::system(&format!("You need {coins} coins for that.")));
            return Ok(out);
        };
        self.earned_cards.add(&cards);
        out.replies.extend(paid.replies);
        out.changed = true;
        Ok(out)
    }

    /// (R) A deck's cards, the first time this character beats it. The open card window keeps
    /// the collection it synced at login, so the cards appear at the next one.
    fn pay_deck_prize(&mut self, deck: u32, out: &mut Outcome) {
        let Some(prize) = self.activities.cards().and_then(|cards| cards.deck_prize(deck)) else {
            return;
        };
        if self.earned_cards.pay_prize(deck, prize) {
            out.replies.push(chat::system(
                "You won new cards! They join your collection the next time you open the card game.",
            ));
        } else if !self.earned_cards.beaten.contains(&deck) {
            out.replies.push(chat::system(
                "Your collection has no room for the prize. This deck's cards are still unclaimed.",
            ));
        }
    }

    /// The duel purse: `win.coins` and the Card Duelist's `activity_xp`, the XP only while that
    /// job is unlocked (the applier refuses an XP row for a locked job whole, and the coins
    /// should still pay). A refusal is a player-local chat line; the credit stays committed.
    fn pay_card_win(
        &mut self,
        character: u64,
        win: &crate::card_game::Win,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let profile = crate::card_game::CARD_DUELIST_PROFILE;
        let xp = self
            .profiles
            .as_ref()
            .filter(|profiles| profiles.state().unlocked.contains(&profile))
            .and_then(|profiles| profiles.activity_xp(profile))
            .filter(|xp| *xp > 0);
        if win.coins == 0 && xp.is_none() {
            return Ok(());
        }
        let grant = crate::rewards::RewardGrant {
            coins: win.coins,
            items: Vec::new(),
            job_xp: xp.map(|xp| (profile, xp)).into_iter().collect(),
            sc: 0,
            display: crate::rewards::RewardDisplay {
                source_guid: character,
                player_guid: character,
                reward_kind: 0,
                icon_id: 0,
                name_id: 0,
                rows: Vec::new(),
            },
        };
        let key = format!("card-duel-{}", win.started);
        match crate::rewards::apply_grant(&self.reward_snapshot(), &grant, &key) {
            Ok((next, replies)) => {
                out.replies.extend(replies);
                self.adopt_reward_state(next, out)
            }
            Err(error) => {
                eprintln!("card duel payout {key} refused: {error}");
                out.replies
                    .push(chat::system("The duel prize could not be paid right now."));
                Ok(())
            }
        }
    }

    /// T766's card listener: redeem a card login's launch ticket in the session that minted it
    /// (a character id the 411 carries, if any, must name the owner). `Ok(character)` once, never
    /// again for that ticket; `None` when this session holds no such ticket, so the listener
    /// moves on to the next live session. A session without a launch block holds no ticket.
    pub fn redeem_card_ticket(
        &mut self,
        ticket: &str,
        character: &str,
        now_ms: u64,
    ) -> Option<Result<u64, &'static str>> {
        self.card_launches
            .as_mut()?
            .redeem(ticket, character, now_ms)
    }

    /// Only the window that redeemed this run's ticket may submit results or edit decks.
    pub fn card_window(&self) -> Option<crate::card_service::CardWindow> {
        self.card_launches.as_ref()?.window()
    }

    /// The client scenario of the card row in play, for the card login's challenge.
    pub fn card_scenario(&self) -> Option<i32> {
        self.card_launches.as_ref()?.scenario()
    }

    /// The decks this character built, offered beside the starter for a deck row's fight.
    pub fn built_decks(&self) -> Vec<crate::card_game::BuiltDeck> {
        self.earned_cards.decks.clone()
    }

    /// Whether this character can keep `deck`.
    pub fn can_keep_deck(&self, deck: &crate::card_game::BuiltDeck) -> bool {
        self.earned_cards.has_room_for_deck(deck)
    }

    /// Applies a deck the card window saved or removed; true when something changed.
    pub fn change_built_deck(&mut self, change: crate::card_game::DeckChange) -> bool {
        self.earned_cards.change_deck(change)
    }

    /// The cards this character has earned, for the card login's collection sync.
    pub fn earned_cards(&self) -> Vec<crate::card_game::StarterCard> {
        self.earned_cards.rows()
    }
}
