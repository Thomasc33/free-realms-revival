//! The host's rules (`server_rules`) inside one character's game: the few cheats a player may use
//! on themselves, the mark a cheat leaves on the character, the start of a new character, and the
//! coin and XP rates.
use super::*;
use crate::consumable_effects::Boost;
use crate::server_rules::{ServerRules, is_own_cheat};

/// (R) A player's `goto` stays near the largest zones; staff are not held to it.
const FAR: f32 = 16_384.0;

/// What the shop's own "Add Station Cash" button sends (`COMMAND` in the launcher's `client_fixes`).
const SHOP_BUTTON: &str = "sc 5000";
/// The shop promises the cash, so the button says why it gives none.
pub(super) const SHOP_BUTTON_REFUSED: &str = "On this server the host decides about Station Cash.";

/// Whether a chat line is the shop's button.
pub(super) fn is_shop_button(line: &str) -> bool {
    line.trim().to_ascii_lowercase().strip_prefix("realm ").is_some_and(|command| command.trim() == SHOP_BUTTON)
}

impl Gameplay {
    /// Open to this character only because the host turned cheats on.
    pub(super) fn may_cheat(&self, command: &str) -> bool {
        self.game_rules.policy.cheats && is_own_cheat(command)
    }

    /// Why a player's own cheat waits: it may not lift them out of a fight, a match or a
    /// knockout, fill the bag past its limit, or leave the world.
    pub(super) fn own_cheat_block(&self, command: &str, character: &CharacterState) -> Option<String> {
        if let Some(reason) = self.staff_move_block(character) {
            return Some(format!("Cannot do that: {reason}."));
        }
        let mut words = command.split_whitespace();
        match words.next() {
            Some("give") if self.inventory.state().items.len() >= self.inventory.state().bag_capacity() => {
                Some("Your bag is full. Make room first.".into())
            }
            Some("goto") => words
                .flat_map(|word| word.split(','))
                .filter_map(|word| word.parse::<f32>().ok())
                .any(|n| !(-FAR..=FAR).contains(&n))
                .then(|| "That is outside the world.".into()),
            _ => None,
        }
    }

    /// A cheat that did something stays with the character, whoever may use it. The shop's button is
    /// no cheat: Station Cash is free here.
    pub(super) fn mark_cheat(&mut self, command: &str, out: &mut Outcome) {
        if command.trim() == SHOP_BUTTON {
            return;
        }
        let first = command.split_whitespace().next().unwrap_or_default();
        let did = out.changed || out.relocation.is_some() || first == "god";
        if did && matches!(first, "level" | "coins" | "give" | "sc" | "goto" | "god" | "win") && !self.cheats_used {
            self.cheats_used = true;
            out.changed = true;
        }
    }

    pub fn cheats_used(&self) -> bool {
        self.cheats_used
    }

    /// What the host gives a new character. The caller asks once, for a save that never held any
    /// game progress, and saves before the character plays.
    pub fn start_with(&mut self, rules: &ServerRules) -> io::Result<()> {
        if let Some(coins) = rules.starting_coins.filter(|n| *n > 0) {
            self.inventory.grant_bundle(coins, &[])?;
        }
        if let (Some(amount), Some(shop)) = (rules.starting_station_cash, self.npc_coin_shop.as_mut()) {
            let mut wallet = shop.sc_wallet().clone();
            wallet.balance = amount.min(shop.sc_catalogue().config().max_balance);
            // The host's amount takes the place of the content's own welcome.
            wallet.welcomed = true;
            shop.set_sc_wallet(wallet);
        }
        Ok(())
    }

    /// The live boosters at this server's rates; every coin and XP payout asks here.
    pub(super) fn payout_boost(&self) -> Boost {
        let policy = &self.game_rules.policy;
        self.consumable_effects.boost().at_rates(policy.xp_rate, policy.coin_rate)
    }

    /// `grant_reward` for coins a player earned by playing: crafts, gathering, the opening. Trades,
    /// sales, refunds, codes and gifts call `grant_reward` itself.
    /// (R) A coin booster counts here too. Its text only says "earning extra money"; no source
    /// shows whether the original game raised the coins of a craft or a gathering game.
    pub(super) fn grant_earned(&mut self, coins: u32, items: &[(i32, u32)], out: &mut Outcome) -> io::Result<()> {
        let coins = self.payout_boost().coins(coins);
        self.grant_reward(coins, items, out)?;
        self.inventory.note_earned_coins(coins);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consumable_effects::{Boosted, Kind, Spec};

    #[test]
    fn rates_multiply_payouts_on_top_of_boosters_and_not_cheats() {
        let half_more = Boost { stars: 50, coins: 0 };
        assert_eq!(half_more.at_rates(100, 100), half_more);
        let doubled = half_more.at_rates(200, 300);
        assert_eq!((doubled.stars(100), doubled.coins(100)), (300, 300));
        let huge = Boost { stars: u32::MAX, coins: u32::MAX }.at_rates(1000, 1000);
        assert_eq!(huge.coins(u32::MAX), u32::MAX);

        let paid = |rate: &str, booster: u32| {
            let mut rules = ServerRules::default();
            rules.set("coin_rate", rate).unwrap();
            rules.set("xp_rate", rate).unwrap();
            let mut game = super::super::t013_objective_events::game();
            game.set_game_rules(GameRuleSet::new(Default::default(), rules.policy()));
            let kind = Kind::Boost { raises: Boosted::Coins, percent: booster };
            let spec = Spec { kind, duration_ms: 60_000, icon_id: 1157, name_id: 2440 };
            if booster > 0 {
                game.consumable_effects.apply(77, [0.0; 3], spec, 0).unwrap();
            }
            let mut out = Outcome::default();
            let quest = QuestOutcome {
                rewards: vec![crate::quests::QuestReward { quest_id: 0, coins: 100, items: Vec::new() }],
                ..Default::default()
            };
            game.apply_quest(quest, &mut out).unwrap();
            // Mining, harvesting, mail and hunts pay their coins through here.
            let win = crate::minigame::WinPayout { coins: 100, ..Default::default() };
            let won = crate::mining::Type8Outcome { completed: true, payout: Some(win), ..Default::default() };
            game.apply_type8(super::super::Gather::Artifact, won, &mut out).unwrap();
            let cook = crate::recipes::CraftingJob::Chef;
            game.profiles_mut().unwrap().unlock(cook.profile_id()).unwrap();
            game.profiles_mut().unwrap().activate(cook.profile_id()).unwrap();
            game.games_window_craft = true;
            let craft = crate::recipe_book::CraftOutcome {
                transaction: Some(crate::recipe_book::CraftTransaction {
                    consumes: Vec::new(),
                    grants: vec![(2862, 1)],
                    experience_points: 0,
                }),
                completed: true,
                changed: true,
                payout: Some(crate::minigame::WinPayout { coins: 100, ..Default::default() }),
                ..Default::default()
            };
            let at = CharacterState { guid: 77, zone_id: 0, position: [0.; 3], rotation: [0., 0., 1.] };
            game.apply_craft(cook, craft, &at, &mut out).unwrap();
            let earned = game.inventory.state().coins;
            game.grant_reward(10, &[], &mut out).unwrap();
            assert_eq!(game.inventory.take_earned_coins(), earned, "each pay counts once, a gift never");
            (earned, game.inventory.state().coins - earned)
        };
        assert_eq!(paid("100", 0), (300, 10));
        assert_eq!(paid("250", 0), (750, 10));
        assert_eq!(paid("100", 50), (450, 10));
    }
}
