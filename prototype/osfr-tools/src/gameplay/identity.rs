//! A character's identity entering its progression save.
use super::*;

impl Gameplay {
    pub fn apply_identity(&mut self, identity: &CharacterIdentity) -> io::Result<bool> {
        self.remember_identity_look(identity);
        self.set_character_name(identity.display_name());
        self.inventory.set_body(identity.model);
        if self.profiles.is_none() {
            return Ok(false);
        }
        identity.validate()?;
        self.gender = identity.gender;
        self.creation_clothes = identity
            .attachments
            .iter()
            .map(|attachment| (attachment.definition, attachment.tint_id))
            .collect();
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(identity).map_err(invalid)?)
        );
        if let Some(saved) = &self.identity_fingerprint {
            if saved != &fingerprint {
                return Err(invalid(
                    "character identity differs from this progression save",
                ));
            }
            return Ok(self.dress_active_job());
        }
        for attachment in &identity.attachments {
            self.inventory
                .grant_with_tint(0, attachment.definition, 1, attachment.tint_id)?;
            self.inventory
                .equip_owned_definition(attachment.definition, 1)?;
        }
        self.identity_fingerprint = Some(fingerprint);
        self.dress_active_job();
        Ok(true)
    }

    /// A save whose active job lacks Chest or Legs shows a body with holes in it (`InventoryState`
    /// unequip); such a player logs in with the job's starter outfit on. So does one whose weapon
    /// waits in the save (`Inventory::weapon_waits`) with a starter one. Never refuses a login.
    fn dress_active_job(&mut self) -> bool {
        let job = self.profiles.as_ref().map_or(0, |profiles| profiles.active());
        if job == 0 {
            return false;
        }
        let mut clothes = Outcome::default();
        let dressed = !self.inventory.has_required_profile_slots(job)
            && self.grant_starter_outfit(job, true, &mut clothes).is_ok()
            && clothes.changed;
        let mut weapon = Outcome::default();
        let armed = self.inventory.weapon_waits(job)
            && self.ensure_outfit(job, &mut weapon).and_then(|()| self.ensure_tool(job, &mut weapon)).is_ok()
            && weapon.changed;
        dressed || armed
    }
}
