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
/// How near the exit door its click must come from, as before the win (`actor_talked`).
const DOOR_CLICK_M: f32 = 12.0;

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

    /// A finished run whose results card is never closed still returns the player to the world:
    /// a lost one after `lost_exit_ms` (owner 2026-11-13: "running out of knockouts doesn't send
    /// you back to the over world"), a won one after `won_exit_ms`, long enough for the card and
    /// its prize wheel. The win was paid when it happened, so nothing is paid or lost here.
    /// The first tick that sees the card up starts the clock; a later one ends the wait.
    pub(super) fn unclosed_results_exit(&mut self, now_ms: u64) -> Option<io::Result<EncounterOutcome>> {
        let wait = match self.state.active.as_ref()?.phase {
            EncounterPhase::Lost => self.rules.revive.lost_exit_ms,
            EncounterPhase::Won => self.rules.revive.won_exit_ms,
            _ => return None,
        };
        if !self.results_presented {
            return None;
        }
        let since = *self.fight_state.over_since.get_or_insert(now_ms);
        // 41/121 too: nobody closed the card, so the client still holds the battle and
        // would refuse the group's next one ("You must exit your mini-game").
        (wait > 0 && now_ms.saturating_sub(since) >= wait).then(|| self.leave_results())
    }

    /// Home from a finished run nobody closed. 41/121 takes away the row the results card
    /// reads: a card still open would stay over the world with a dead prize wheel
    /// (`ScoreScreen.lua:616`) and no close button. The client's own close comes first:
    /// `ExitScreen` unloads the card and brings the world's bars back (`Hide` is empty).
    fn leave_results(&mut self) -> io::Result<EncounterOutcome> {
        let close = crate::base_ui::execute_script("ScoreScreen.ExitScreen", &[])?;
        let mut home = self.exit_to_world(true)?;
        home.replies.insert(0, close);
        Ok(home)
    }

    /// The player asks to go home from a won run whose results were sent: a client that never
    /// showed its card (or lost it) has no close button, so any way out must do. `None` while
    /// the run is still played.
    pub(crate) fn leave_won_run(&mut self) -> Option<io::Result<EncounterOutcome>> {
        let won = (self.state.active.as_ref()).is_some_and(|a| a.phase == EncounterPhase::Won);
        (won && self.results_presented).then(|| self.leave_results())
    }

    /// The exit door clicked again after the win. The click that won the run can come twice
    /// (a double click), so the door waits `won_door_ms` for the card to open first.
    pub(super) fn won_door_exit(
        &mut self,
        guid: u64,
        position: [f32; 3],
        now_ms: u64,
    ) -> Option<io::Result<EncounterOutcome>> {
        let shown = self.fight_state.over_since?;
        let def = self.fight_run()?.definition();
        let at_door = guid == def.guid(None)
            && distance(position, self.ground().snapped(def.exit_spot())) <= DOOR_CLICK_M;
        if !at_door || now_ms.saturating_sub(shown) < self.rules.revive.won_door_ms {
            return None;
        }
        self.leave_won_run()
    }

    /// (R) Safe location: the world checkpoint the opening already uses.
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
                respawn_hide(self.battle_ids()),
                self.knockout_state(false),
            ],
            ..Default::default()
        }
    }

    /// (encounter, instance) of the run the player is in, zeros in the overworld: the header
    /// of a knockout packet.
    pub(super) fn battle_ids(&self) -> (u32, i32) {
        (self.state.active.as_ref()).map_or((0, 0), |a| (a.encounter_id, a.instance_id))
    }

    /// The knockout as the client sees it: the knocked-out state (L1236), then the window
    /// (41/125) with this engine's timer and price.
    pub(super) fn respawn_window(&self) -> Vec<Vec<u8>> {
        let window = wire::respawn_window(
            self.battle_ids(),
            self.rules.revive.timer_ms,
            self.paid_revive_cost,
        );
        vec![self.knockout_state(true), window]
    }
}
