//! Knockout and revive: the respawn window, the client's resume request and
//! the reconstructed revive rules (moved out of `encounter.rs` by T402).
//!
//! Client facts (`FreeRealms.exe`): 41/125 `EncounterShowRespawnWindowPacket`
//! and 41/126 `RespawnWindow:Hide` (below). 41/122
//! `EncounterParticipantResumePacket` is built by `008a3250` over the family
//! constructor `008a2fd0`, which zeroes both header ids, and carries one bool
//! at +0x14: 1 from the paid sender `0093be30` (Lua `Ui.OnPaidRevive(b)`), 0
//! from the free sender `0093bd80` (`Ui.RevivePlayer()`). Neither sender writes
//! a place or a price. `ScriptsBase.lua` `RespawnWindow:DisplayRespawn(timer,
//! isOverworld, reviveCost)` offers "Revive here: %1 coins" only in the
//! overworld and hides the window on either click (`OnUserEvent`).
//!
//! (R) Everything else: holding the knockout, the safe location, the grace,
//! the server fallback, the price and the paid revive in place.
use super::*;

/// (R) The retail spot-revive price, 1,000 coins (the window's own default
/// `setReviveCost_lua(1000)` in `UI/revive_window.gfx`; the wiki's Sunstone
/// Valley page says 1,000). The shipped value lives in `field_enemies.json`
/// `paid_revive`; this is only the price of a package without that block.
pub(super) const RETAIL_REVIVE_COST: u32 = 1_000;
/// (R) Sanity ceiling for the data price (it also keeps the wire `i32`
/// positive), not a tuning pin.
const MAX_REVIVE_COST: u32 = 1_000_000;

/// `field_enemies.json` `paid_revive`: the "Revive here" price of an overworld
/// knockout and its provenance. The client greys the paid button while the
/// wallet is below it and enables it at or above (`showTwoButtons_lua`); it
/// never hides the button, so 0 makes the spot revive free.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PaidRevive {
    cost: u32,
    source: Vec<crate::content::SourceTag>,
}

impl PaidRevive {
    /// The price, or a load refusal for nonsense: above the ceiling, no
    /// provenance, or a reconstructed tag without its `(R)`.
    pub(super) fn cost(&self) -> io::Result<u32> {
        if self.cost > MAX_REVIVE_COST || field_rewards::validate_source(&self.source).is_err() {
            return Err(invalid("invalid paid revive content"));
        }
        Ok(self.cost)
    }
}

impl EncounterEngine {
    /// 41/122 ParticipantResume: header, then a bool, 1 for the paid revive
    /// (`0093be30`, Lua `OnPaidRevive`) and 0 for the free one (`0093bd80`,
    /// `RevivePlayer`, and the safe-location button). Only the session's own
    /// knocked-out state is revived; the client sends no place or price (R).
    pub(super) fn resume(&mut self, inner: &[u8], now_ms: u64) -> io::Result<EncounterOutcome> {
        if inner.len() != 13 || inner[12] > 1 {
            return Err(invalid("malformed encounter resume"));
        }
        if inner[12] == 1 {
            // The wallet lives in Gameplay, which answers a well-formed paid
            // request with `paid_revive` before this handler sees it. A caller
            // without a wallet has no coins to pay with.
            return Ok(self.paid_revive(0, now_ms).0);
        }
        if self.state.player_health != 0 {
            return Ok(EncounterOutcome::default());
        }
        if let Some(a) = &self.state.active {
            // Native requests use zeroes. An explicit different run is a
            // replay, whether the knockout is recoverable or ends the run.
            let (Some(encounter), Some(instance)) =
                (crate::le::i32(inner, 4), crate::le::i32(inner, 8))
            else {
                return Err(invalid("malformed encounter resume"));
            };
            if (encounter != 0 && encounter != a.encounter_id as i32)
                || (instance != 0 && instance != a.instance_id)
            {
                return Ok(EncounterOutcome::default());
            }
            if a.phase == EncounterPhase::Lost {
                return self.exit();
            }
            // Stand up in place only if the fight still allows recovery.
            let mut out = EncounterOutcome::default();
            self.stand_up(now_ms, &mut out);
            return Ok(out);
        }
        Ok(self.revive_at_safe_location(now_ms))
    }

    /// (R) Paid revive (41/122 with the flag set): the free revive's health,
    /// grace and packets where the player fell, without zoning. `wallet` is the
    /// live coin balance; the second value is the price the caller charges in
    /// the same commit (`Gameplay::handle_paid_revive`). A refusal changes
    /// nothing, charges 0 and says why in one line; below the price the window
    /// comes back, because the click hid it.
    pub fn paid_revive(&mut self, wallet: u32, now_ms: u64) -> (EncounterOutcome, u32) {
        let refuse = |text: String, replies: Vec<Vec<u8>>| {
            let out = EncounterOutcome {
                replies,
                feedback: Some(text),
                ..Default::default()
            };
            (out, 0)
        };
        if self.state.player_health != 0 {
            return refuse("You are not knocked out.".into(), Vec::new());
        }
        if self.state.active.is_some() {
            // The client offers the paid button only in the overworld.
            return refuse(
                "Paying to revive is not available. Choose the free revive.".into(),
                Vec::new(),
            );
        }
        let cost = self.paid_revive_cost;
        if wallet < cost {
            return refuse(
                format!("You need {cost} coins to revive here."),
                self.respawn_window(),
            );
        }
        let mut out = self.revive(now_ms);
        out.feedback = Some("You revive where you fell.".into());
        (out, cost)
    }

    /// (R) Safe location: the world checkpoint the opening already uses.
    /// A lost run whose results card is never closed still returns the player to the world
    /// (owner 2026-11-13: "running out of knockouts doesn't send you back to the over world").
    /// The first tick that sees it starts the clock; a later one ends the wait.
    pub(super) fn lost_run_exit(&mut self, now_ms: u64) -> Option<io::Result<EncounterOutcome>> {
        let lost = (self.state.active.as_ref()).is_some_and(|a| a.phase == EncounterPhase::Lost);
        if !lost || !self.results_presented || self.rules.revive.lost_exit_ms == 0 {
            return None;
        }
        match self.fight_state.lost_since {
            None => self.fight_state.lost_since = Some(now_ms),
            Some(at) if now_ms >= at.saturating_add(self.rules.revive.lost_exit_ms) => {
                // 41/121 too: nobody closed the card, so the client still holds the battle and
                // would refuse the group's next one ("You must exit your mini-game").
                return Some(self.exit_to_world(true));
            }
            Some(_) => {}
        }
        None
    }

    pub(super) fn revive_at_safe_location(&mut self, now_ms: u64) -> EncounterOutcome {
        EncounterOutcome {
            zoning: Some(self.content.world.clone()),
            feedback: Some("You revive at the safe location.".into()),
            ..self.revive(now_ms)
        }
    }

    /// Both revives: full health, field grace, the knockout cleared and the
    /// window hidden.
    fn revive(&mut self, now_ms: u64) -> EncounterOutcome {
        self.state.player_health = self.max_health;
        self.field_grace_until = now_ms.saturating_add(self.rules.revive.field_grace_ms);
        self.knocked_out_at = None;
        EncounterOutcome {
            changed: true,
            replies: vec![
                player_hp(self.max_health, self.max_health),
                respawn_hide(),
                self.knockout_state(false),
            ],
            ..Default::default()
        }
    }

    /// The knockout as the client sees it: the knocked-out state (L1236), then the window
    /// (41/125) with this engine's timer and price.
    pub(super) fn respawn_window(&self) -> Vec<Vec<u8>> {
        let window = wire::respawn_window(self.rules.revive.timer_ms, self.paid_revive_cost);
        vec![self.knockout_state(true), window]
    }
}
