//! The active job's level sets the encounter's max health, and a world reload's startup stream
//! (index 33, 38/1) reports that health instead of the captured 400/400 (T437).
use super::*;

impl Gameplay {
    /// Max health and weapon damage follow the active combat job's level
    /// (final-era scaling in the encounter engine); other jobs stay at the
    /// level-1 baseline.
    pub(crate) fn sync_player_level(&mut self, out: &mut Outcome) {
        let Some(profile) = self.profiles.as_ref().map(Profiles::active) else {
            return;
        };
        let combat = self
            .abilities
            .as_ref()
            .is_some_and(|a| a.supports_basic(profile));
        let level = self.job_level(profile);
        if let Some(encounter) = self.encounter.as_mut() {
            let worn = self.inventory.equipped_passives(profile, level);
            let tool = encounter.set_worn_job(profile, level, combat, worn, &mut out.replies);
            self.consumable_effects.sync_tool(encounter.stat_owner(), tool, &mut out.replies);
            let owner = encounter.stat_owner();
            if owner != 0 {
                use crate::encounter::wire::{StatValue, stats};
                let rows = encounter.vital_stats().map(|(id, value)| (id, StatValue::Int(value)));
                out.replies.push(stats(owner, &rows));
            }
            self.health_synced = true;
        }
        self.sync_weapon();
    }

    /// The active job's level, for a payer to read before its XP lands.
    pub(super) fn active_job_level(&self) -> u32 {
        self.profiles.as_ref().map_or(1, |profiles| profiles.rank(profiles.active()))
    }

    /// After the active job was paid XP: when that moved its level from `before`, the ability bar
    /// shows what the level opened and the fight engine takes the level over. The level packets
    /// themselves (38/18, 38/14) are the payer's. Returns whether the level moved.
    pub(super) fn settle_new_job_level(&mut self, before: u32, out: &mut Outcome) -> io::Result<bool> {
        let Some(profile) = self.profiles.as_ref().map(Profiles::active) else {
            return Ok(false);
        };
        let after = self.job_level(profile);
        if after == before {
            return Ok(false);
        }
        if self.abilities.as_ref().is_some_and(|a| a.unlocks_between(profile, before, after)) {
            out.replies.extend(self.ability_activation_for(profile)?);
        }
        self.sync_player_level(out);
        Ok(true)
    }

    /// The encounter's (current, max) health once `sync_player_level` has run. Before the first
    /// world init the engine still holds its level-1 default, so this is `None` and the gateway
    /// keeps the captured pair.
    pub fn startup_health(&self) -> Option<(u32, u32)> {
        let encounter = self.encounter.as_ref().filter(|_| self.health_synced)?;
        Some(encounter.player_health())
    }

    /// The same health and the energy as stats for the profile page, for a reload whose world
    /// entry does not sync the level (a house, a minigame). At login the sync itself sends them.
    pub(crate) fn startup_stats(&self) -> Option<[(i32, i32); 2]> {
        Some(self.encounter.as_ref().filter(|_| self.health_synced)?.vital_stats())
    }
}
