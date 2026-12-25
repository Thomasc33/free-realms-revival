//! Encounter payout application: one reward at a time, with the live wallet
//! and active job deciding whether the pair can be represented.
//!
//! The developer `realm win`, `realm exit` and `realm retry` routes also need
//! the encounter engine; a content set without one gets one bounded line back
//! instead of an `unwrap` that would disconnect the session.
//!
//! A field kill or battle win is already a server-authoritative fact when its
//! payout is applied. A pair the wallet or the active job cannot take (the wire
//! coin field is `i32`, experience is `u32`) is therefore refused whole, logged
//! and answered with one system line instead of faulting the shared-field tick
//! for every other player. The refusal says the reward, any prize item and any
//! chance drop it carried were not granted, so a capped player knows where the
//! item went.
use super::*;

/// (R) Local copy: no recovered client locale row exists for this refusal.
const REWARD_UNREPRESENTABLE: &str = "This reward, any prize item and any chance drop it carried were not granted: your coin balance or active job is at its limit.";

/// (R) The same for a developer route that needs an encounter engine and has none.
const NO_ACTIVE_ENCOUNTER: &str = "No encounter is active.";

/// (R) The same refusal for a finished derby's flat completion payout (`derby_session.rs`). No
/// recovered client locale row names it either, so it uses one bounded local line.
pub(super) const DERBY_PAYOUT_REFUSED: &str = "Your demolition derby completion reward was not granted: your coin balance or Demo Derby Driver progress is at its limit.";

impl Gameplay {
    /// The active encounter engine, or one bounded refusal. Every developer
    /// route that needs the engine goes through here instead of an `unwrap`.
    fn active_encounter(&mut self, out: &mut Outcome) -> Option<&mut EncounterEngine> {
        if self.encounter.is_none() {
            out.replies.push(chat::system(NO_ACTIVE_ENCOUNTER));
        }
        self.encounter.as_mut()
    }

    /// A40: coins this session picked up from enemies' coin piles (random, so a check of what a
    /// fight or quest pays subtracts them).
    pub fn pile_coins(&self) -> u32 {
        self.encounter.as_ref().map_or(0, EncounterEngine::pile_coins)
    }

    /// Apply the developer `realm win` route to the active encounter. A content
    /// set without an encounter engine refuses with feedback, never a panic.
    pub(super) fn developer_win(&mut self, now_ms: u64, out: &mut Outcome) -> io::Result<()> {
        let Some(encounter) = self.active_encounter(out) else {
            return Ok(());
        };
        let result = encounter.debug_win(now_ms)?;
        self.apply_encounter(result, out)
    }

    /// Apply the developer `realm exit` route to the active encounter. A content
    /// set without an encounter engine refuses with feedback, never a panic.
    pub(super) fn developer_exit(&mut self, out: &mut Outcome) -> io::Result<()> {
        let Some(encounter) = self.active_encounter(out) else {
            return Ok(());
        };
        let result = encounter.exit()?;
        self.apply_encounter(result, out)
    }

    /// Apply the developer `realm retry` route to a lost encounter. The engine
    /// ignores the job id today; pass the real active job if one is loaded.
    pub(super) fn developer_retry(&mut self, now_ms: u64, out: &mut Outcome) -> io::Result<()> {
        let active = self
            .profiles
            .as_ref()
            .map_or(0, |profiles| profiles.active());
        let Some(encounter) = self.active_encounter(out) else {
            return Ok(());
        };
        let result = encounter.retry(active, now_ms)?;
        self.apply_encounter(result, out)
    }

    /// Return settled coins and stars, after boosts. An unrepresentable reward is
    /// refused whole for this player and leaves the rest of the outcome alone;
    /// inventory/item refusals keep the existing atomic `grant_bundle` rule.
    pub(super) fn apply_encounter_reward(
        &mut self,
        reward: crate::encounter::EncounterReward,
        out: &mut Outcome,
    ) -> io::Result<Option<(u32, u32)>> {
        // L087: a live coin booster raises the coins here; `award_job_xp` raises the stars.
        let boost = self.payout_boost();
        let coins = boost.coins(reward.coins);
        // L927: a field kill pays the active job's per-kill `activity_xp` in place of its row's
        // XP; a row that pays none still pays none.
        let job_xp = match self.profiles.as_ref() {
            Some(profiles) if reward.kill_xp > 0 => {
                profiles
                    .kill_xp(profiles.active())
                    .map_or(reward.job_xp, |rate| {
                        reward
                            .job_xp
                            .saturating_sub(reward.kill_xp)
                            .saturating_add(rate)
                    })
            }
            _ => reward.job_xp,
        };
        let stars = boost.stars(job_xp);
        let coins_fit = self.inventory.can_grant_coins(coins);
        let xp_fit = job_xp == 0
            || self
                .profiles
                .as_ref()
                .is_some_and(|profiles| profiles.can_add_experience(stars));
        if !coins_fit || !xp_fit {
            eprintln!(
                "encounter reward refused: coins={} job_xp={}",
                reward.coins, job_xp
            );
            out.replies.push(chat::system(REWARD_UNREPRESENTABLE));
            return Ok(None);
        }
        self.grant_reward(coins, &reward.items, out)?;
        self.inventory.note_earned_coins(coins);
        if let Some((pile, collector)) = reward.coin_pickup {
            if let Some(engine) = self.encounter.as_mut() {
                engine.record_paid_coins(coins, 0);
            }
            out.replies.push(crate::kart_rewards::reward_bundle_toast(pile, collector, coins, 0)?);
        }
        if job_xp > 0 {
            self.award_job_xp(job_xp, out)?;
        }

        // A wheel prize and a power-up drop can both be immediate gifts. Only a
        // successful grant should trigger the bag scan, once for the whole payout.
        let mut gifted = self.mystery_chests.as_ref().is_some_and(|table| {
            reward.items.iter().any(|&(item, _)| table.is_gift(item))
        });
        // A chance drop lands only if the bag takes it whole; a full bag loses
        // the drop, never the win's coins, prize or XP (T658).
        for &drop in &reward.bonus_items {
            if self.inventory.accepts_reward_bundle(&[drop]) {
                self.grant_reward(0, &[drop], out)?;
                gifted |= self.mystery_chests.as_ref().is_some_and(|table| table.is_gift(drop.0));
            }
        }
        if gifted && let Some(engine) = &self.encounter {
            self.open_gifts(engine.me(), out);
        }
        Ok(Some((coins, stars)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encounter::EncounterReward;

    #[test]
    fn wheel_and_power_up_packs_open_for_the_acting_player_only_on_grant() {
        let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/release");
        let mut game = Gameplay::load(&release, None).unwrap();
        let mut engine = EncounterEngine::load(&crate::content::bundled_content(), None).unwrap();
        engine.set_player_guid(77);
        game.encounter = Some(engine);
        let pack = (10_482, 1);
        for reward in [
            EncounterReward { items: vec![pack], ..Default::default() },
            EncounterReward { bonus_items: vec![pack], ..Default::default() },
        ] {
            let mut out = Outcome::default();
            game.apply_encounter_reward(reward, &mut out).unwrap();
            let mut toasts = out.replies.iter().filter(|p| p.starts_with(&[50, 0, 1]));
            let toast = toasts.next().expect("one gift opening");
            assert_eq!(crate::le::u64(toast, 48), Some(77));
            assert_eq!(crate::le::i32(toast, 85), Some(3));
            assert!(toasts.next().is_none());
        }

        // A gift left in the bag must not get a new roll on an unrelated drop.
        game.inventory.grant(0, pack.0, 1).unwrap();
        let mut out = Outcome::default();
        let other = EncounterReward { bonus_items: vec![(11_002, 1)], ..Default::default() };
        game.apply_encounter_reward(other, &mut out).unwrap();
        assert!(!out.replies.iter().any(|p| p.starts_with(&[50, 0, 1])));
    }
}
