//! The weapon of a job whose own weapon waits in the save: one of a mod that is off, or of a newer
//! release that another device of the player has, or one that this version made for another job. The
//! save keeps it in the hand, so it is back where it is known, unless the player has taken another
//! since. Meanwhile the plainest owned one is used.

use super::{Inventory, InventoryOutcome, InventoryState, WEAPON_SLOT, invalid, worn_packets};
use std::io;

impl Inventory {
    /// The instance that `profile` fights or works with; 0 for none. Unlike
    /// `InventoryState::equipped_weapon_item`, never one that waits.
    pub(crate) fn weapon_in_hand(&self, state: &InventoryState, profile: i32) -> i32 {
        let saved = state.equipped_weapon_item(profile);
        if self.waits_in_hand(state, profile) {
            return self.instead(state, profile, WEAPON_SLOT).unwrap_or(0);
        }
        saved
    }

    /// Whether the saved weapon of `profile` cannot be shown here (`client_visible_state`).
    pub(crate) fn weapon_waits(&self, profile: i32) -> bool {
        self.waits_in_hand(&self.state, profile)
    }

    fn waits_in_hand(&self, state: &InventoryState, profile: i32) -> bool {
        let saved = state.equipped_weapon_item(profile);
        let Some(item) = state.items.iter().find(|item| item.id == saved) else {
            return false;
        };
        match self.content.definitions.get(&item.definition_id) {
            Some(definition) => {
                let job = self.content.profiles.get(&profile);
                !job.is_some_and(|job| job.fits(definition, WEAPON_SLOT))
            }
            None => !self.of_the_start(item),
        }
    }

    /// For a job whose weapon waits and that owns no other: a new `definition` to use meanwhile. It
    /// is put in the hand on the screen only, so the save still holds the one that waits.
    pub(crate) fn stand_in_weapon(&mut self, definition: i32, profile: i32) -> io::Result<InventoryOutcome> {
        let fits = (self.content.definitions.get(&definition)).is_some_and(|row| {
            (self.content.profiles.get(&profile)).is_some_and(|job| job.fits(row, WEAPON_SLOT))
        });
        if !fits || !self.weapon_waits(profile) || self.weapon_in_hand(&self.state, profile) != 0 {
            return Ok(InventoryOutcome::default());
        }
        let mut given = self.grant(0, definition, 1)?;
        let id = self.weapon_in_hand(&self.state, profile);
        let item = self.state.items.iter().find(|item| item.id == id);
        let item = item.ok_or_else(|| invalid("no weapon to use meanwhile"))?;
        let definition = self.sent(item.definition_id).ok_or_else(|| invalid("no weapon to use meanwhile"))?;
        given.replies.extend(worn_packets(self.content.player_guid, item, definition, profile));
        Ok(given)
    }
}
