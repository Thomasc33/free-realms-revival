//! T222: the held combat power-up's use request and its own key slot.
//!
//! The client sends 36/10 bar 1 slot 2 (`power_ups::SLOT`) for `ActionBarSlot3`
//! (default key `3`); see `notes/Research/Power-up Use Key.md`. The encounter
//! engine owns the held kind and its effect; this module is the one seam that
//! turns the request into a result, sends the bar with or without the kind, and
//! keeps the job-ability fall-through when nothing is held.

use super::*;
use crate::opening_abilities::{JobAbility, TRAINING_SLOT};
use crate::quest_engine::{ObjectiveKind, QuestMessage};

impl Gameplay {
    /// The held combat power-up (session state: never saved, never traded).
    pub fn held_power_up(&self) -> Option<&str> {
        self.encounter.as_ref()?.held_power_up()
    }

    pub(super) fn training_quest(&self, fight: u32) -> Option<u32> {
        match (self.profiles.as_ref()?.active(), fight) {
            (11, 13003) => Some(3_090_002),
            (12, 14013) => Some(3_160_012),
            (32, 14027) => Some(3_150_020),
            (11, crate::encounter::kits::PADDLES_LESSON) => Some(3_090_023),
            _ => None,
        }
    }

    pub(super) fn active_lesson(&self) -> Option<u32> {
        use crate::encounter::EncounterPhase::{Fighting, Loading};
        let run = self.encounter.as_ref()?.state().active.as_ref()?;
        if !matches!(run.phase, Loading | Fighting) || self.in_rehearsal() {
            return None;
        }
        self.training_quest(run.encounter_id)
    }

    // (R) A weapon pair can omit a named move and row upgrades can hide one.
    // Offer just the current learned move, from the same goal for display and dispatch.
    fn training_skill(&self, profile: i32) -> Option<(&JobAbility, Option<u32>)> {
        let quest = self.active_lesson()?;
        let quests = self.npc_quests.as_ref()?;
        if self.profiles.as_ref()?.active() != profile || !quests.is_enabled(quest) {
            return None;
        }
        let goals = quests.current_objectives(quest);
        let (ability_id, kind) = match &goals.first()?.kind {
            ObjectiveKind::UseAbility { ability_id, target_actor_kind_id: Some(kind) } => (*ability_id, Some(*kind)),
            ObjectiveKind::CollectNode { node_type, .. } if node_type == quest_pickups::INJURED_BIXIE =>
                (quest_pickups::FIRST_AID, None),
            ObjectiveKind::CollectNode { node_type, .. } if node_type == quest_pickups::YAREN_ICE =>
                (quest_pickups::FIREBALL, None),
            _ => return None,
        };
        let skill = self.abilities.as_ref()?.learned_skill(profile, self.job_level(profile), ability_id)?;
        Some((skill, kind))
    }

    pub(super) fn job_cast_slot(&self, profile: i32, slot: i32) -> Option<(&JobAbility, Option<u32>)> {
        if slot == TRAINING_SLOT && let Some(lesson) = self.training_skill(profile) {
            return Some(lesson);
        }
        let skill = self.abilities.as_ref()?.job_slot(profile, slot, self.job_level(profile))?;
        Some((skill, None))
    }

    pub(super) fn refresh_training_goal(&self, message: &QuestMessage, out: &mut Outcome) -> io::Result<()> {
        if let QuestMessage::ObjectiveActivated { quest_id, .. } | QuestMessage::QuestAbandoned { quest_id } = message
            // The last cast can put the run on its results screen before the
            // quest event arrives. Resend the regular bar in that phase too.
            && let Some(run) = self.encounter.as_ref().and_then(|e| e.state().active.as_ref())
            && self.training_quest(run.encounter_id) == Some(*quest_id)
            && !self.in_rehearsal()
        {
            out.replies.extend(self.ability_activation_for(self.profiles()?.active())?);
        }
        Ok(())
    }

    // An early exit or failed run can leave the journal on the very same step.
    pub(super) fn clear_training_bar(&self, quest: u32, out: &mut Outcome) -> io::Result<()> {
        if self.npc_quests.as_ref().is_some_and(|q| q.current_objectives(quest)
            .iter().any(|g| matches!(g.kind, ObjectiveKind::UseAbility { .. })
                || matches!(&g.kind, ObjectiveKind::CollectNode { node_type, .. }
                    if matches!(node_type.as_str(), quest_pickups::YAREN_ICE | quest_pickups::INJURED_BIXIE))))
        {
            out.replies.extend(self.ability_activation_for(self.profiles()?.active())?);
        }
        Ok(())
    }

    /// The toolbar (36/13 definitions, then 36/5) with the held power-up on its
    /// own key slot. Every path that sends a job toolbar goes through here, so
    /// a held kind cannot be lost by a job switch, level-up, derby return or
    /// reload and cannot linger after it is used.
    pub(crate) fn ability_activation_for(&self, profile: i32) -> io::Result<Vec<Vec<u8>>> {
        let abilities = self
            .abilities
            .as_ref()
            .ok_or_else(|| invalid("ability content is not loaded"))?;
        let power_up = self.encounter.as_ref().and_then(|e| e.held_power_up_slot());
        let weapon = abilities.weapon_label(profile, &self.inventory);
        let facts = abilities.weapon_facts(profile, &self.inventory);
        let mut bar = abilities.activation_equipped(
            profile,
            self.job_level(profile),
            power_up.as_ref(),
            weapon,
            facts.as_ref(),
            self.training_skill(profile).map(|(skill, _)| skill),
        )?;
        // L1249 (A61): the equipped weapon's own ability ids (its row's list) as the slots they
        // stand for, after the bar: the weapon tab draws at once from the client's cache and
        // does not redraw when a 36/12 answer arrives, so it showed "-1" on its first open.
        let warm: Vec<_> = (self.inventory.equipped_weapon_abilities(profile).into_iter())
            .filter_map(|(slot, id)| crate::abilities::slot_definition_as(&bar, slot, id))
            .collect();
        bar.extend(warm);
        Ok(bar)
    }

    /// L1249 (A61): a weapon's own ability id (its definition row's list, which the weapon tab
    /// and item tooltips read) answers with the toolbar slot it stands for, as the bar that weapon
    /// gives its job at the player's level, sent under the asked id. `None` when no row names it.
    pub(crate) fn weapon_ability_definition(&self, profile: i32, id: i32) -> io::Result<Option<Vec<u8>>> {
        let (Some(abilities), Some((weapon, slot))) = (self.abilities.as_ref(), self.inventory.weapon_ability(profile, id)) else {
            return Ok(None);
        };
        let Some(job) = abilities.job_of_weapon(&self.inventory, weapon) else {
            return Ok(None);
        };
        let facts = self.inventory.weapon_facts(weapon);
        let bar = abilities.activation_equipped(
            job,
            self.job_level(job),
            None,
            crate::opening_abilities::WeaponLabel::Starter,
            Some(&facts),
            None,
        )?;
        Ok(crate::abilities::slot_definition_as(&bar, slot, id))
    }

    /// T521: after an inventory request commits, resend the job toolbar once
    /// when the active combat job's slot-7 weapon changed. A no-op replay,
    /// another slot, a noncombat job or another profile's outfit leaves the
    /// bar alone. The comparison runs only on the inventory branch, never per
    /// tick.
    pub(crate) fn resend_bar_after_weapon_change(
        &self,
        before: &InventoryState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let Some(profile) = self.profiles.as_ref().map(Profiles::active) else {
            return Ok(());
        };
        let Some(abilities) = self.abilities.as_ref() else {
            return Ok(());
        };
        if !abilities.supports_basic(profile)
            || self.inventory.weapon_in_hand(before, profile)
                == self.inventory.weapon_in_hand(self.inventory.state(), profile)
        {
            return Ok(());
        }
        out.replies.extend(self.ability_activation_for(profile)?);
        Ok(())
    }

    /// Tell the encounter engine which weapon the active job holds (`equip_weapon`). Called at
    /// every job sync and after an inventory request; cheap enough to run unconditionally.
    /// Combat uses the same weapon identity as the bar, without looking up the art.
    pub(crate) fn sync_weapon(&mut self) {
        let Some(profile) = self.profiles.as_ref().map(Profiles::active) else {
            return;
        };
        let state = self.inventory.state();
        let instance = self.inventory.weapon_in_hand(state, profile);
        let item_id = state
            .items
            .iter()
            .find(|item| item.id == instance && item.count > 0)
            .map_or(0, |item| item.definition_id);
        if let Some(encounter) = self.encounter.as_mut() {
            encounter.equip_weapon(profile, self.inventory.weapon_identity(item_id));
        }
    }

    /// After a world tick, resend the toolbar only when a pickup or a
    /// stale-table clear changed the held kind (the client shows the kind
    /// only as a bar slot).
    pub(crate) fn refresh_power_up_slot(
        &self,
        held_before: Option<&str>,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if self.held_power_up() == held_before {
            return Ok(());
        }
        let profile = self.profiles.as_ref().unwrap().active();
        out.replies.extend(self.ability_activation_for(profile)?);
        Ok(())
    }

    /// Handle a job-bar slot request for the held power-up. `None` means no
    /// power-up is held (or this is another slot), so the caller keeps its
    /// normal job-ability handling. A noncombat job cannot use a combat kind.
    /// `field` swaps the shared field in for the caller that owns it.
    pub(crate) fn use_power_up_request(
        &mut self,
        slot: i32,
        character: &CharacterState,
        now_ms: u64,
        field: Option<&mut crate::encounter::SharedFieldState>,
    ) -> io::Result<Option<Outcome>> {
        if slot != crate::power_ups::SLOT {
            return Ok(None);
        }
        let Some(profile) = self
            .profiles
            .as_ref()
            .map(crate::profiles::Profiles::active)
        else {
            return Ok(None);
        };
        if self.held_power_up().is_none() {
            return Ok(None);
        }
        if !self
            .abilities
            .as_ref()
            .is_some_and(|a| a.supports_basic(profile))
        {
            return Ok(Some(Outcome {
                replies: vec![crate::abilities::unsupported_cast_failure()],
                ..Default::default()
            }));
        }
        // The shared-field caller also serves this action only for the field
        // zone and a non-instance fight, exactly like the job ability route.
        if field.is_some() {
            let Some(engine) = self.encounter.as_ref() else {
                return Ok(None);
            };
            if engine.active() || character.zone_id != engine.world().zone_id {
                return Ok(None);
            }
        }
        let held_before = self.held_power_up().map(str::to_owned);
        let Some(engine) = self.encounter.as_mut() else {
            return Ok(None);
        };
        let result = match field {
            Some(field) => engine.with_shared_fields(field, character.guid, |engine| {
                engine.use_power_up(character.position, profile, now_ms)
            })?,
            None => engine.use_power_up(character.position, profile, now_ms)?,
        };
        let Some(result) = result else {
            return Ok(None);
        };
        let mut out = Outcome::default();
        self.apply_encounter(result, &mut out)?;
        // Only a changed hold needs the bar: a refusal keeps the same slot.
        if self.held_power_up().map(str::to_owned) != held_before {
            out.replies.extend(self.ability_activation_for(profile)?);
        }
        Ok(Some(out))
    }
}
