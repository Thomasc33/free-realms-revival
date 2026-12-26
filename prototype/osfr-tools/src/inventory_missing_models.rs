//! Clothes whose model file the game never had for one of the four bodies: not in the client's packs
//! and not on the asset host (asked 2026-12-24). The client closes at the login when a model of its own
//! figure is missing ("Failed first profile for player", seen with the ears on a pixie boy), so whoever
//! wore such a piece could not enter the world again; put on in the world it only stays unseen. To that body
//! the piece is never sent as part of a figure; it cannot be put on, by staff either, and is not sold.
//! The bag still lists it and the save keeps it.

use super::Inventory;

/// The client's `Models.txt`.
const HUMAN_BOY: i32 = 1;
const PIXIE_BOY: i32 = 2;
const HUMAN_GIRL: i32 = 60;
const PIXIE_GIRL: i32 = 61;

/// A model as the item table writes it, in small letters, and the bodies without its files. By model,
/// so an item of a mod that uses it counts too. The number is that of the game's own item.
const MISSING: [(i32, &str, &[i32]); 3] = [
    // Oversized Ears.
    (22928, "freestyle_<race>_<gender>_head_giantears.adr", &[PIXIE_BOY]),
    // A torch, and a girls' skirt that a mod could offer to boys.
    (2927, "misc_ar_ag_weapon_torchbasic.adr", &[HUMAN_BOY, PIXIE_BOY, HUMAN_GIRL, PIXIE_GIRL]),
    (22939, "freestyle_<race>_<gender>_legs_shreddedzombie_skirt.adr", &[HUMAN_BOY, PIXIE_BOY]),
];

/// What a player reads who tries to wear or buy such a piece.
pub const MESSAGE: &str = "That item does not fit your character.";

/// Whether the game has no model of an item for this body. `model` is `None` as long as the item's row
/// is not known, as in the phone's shop: then its number decides.
pub fn lacks(item: i32, model: Option<&str>, body: i32) -> bool {
    MISSING.iter().any(|(id, missing, bodies)| {
        bodies.contains(&body) && model.map_or(item == *id, |model| model.eq_ignore_ascii_case(missing))
    })
}

/// Whether some body has no files of this model, so it can stand in for no other.
pub(crate) fn is_missing(model: &str) -> bool {
    MISSING.iter().any(|(_, missing, _)| model.eq_ignore_ascii_case(missing))
}

impl Inventory {
    /// The player model that wears these clothes; until it is known (0) everything fits.
    pub fn set_body(&mut self, model: i32) {
        self.body = model;
    }

    /// Whether the game has no model of `definition_id` for this player's body, neither of the item
    /// itself nor of what this player's client is sent for it (`stand_ins`).
    pub(crate) fn lacks_model(&self, definition_id: i32) -> bool {
        self.content.definitions.get(&definition_id).is_some_and(|item| lacks(definition_id, Some(&item.model), self.body))
            || self.sent(definition_id).is_some_and(|item| lacks(definition_id, Some(&item.model), self.body))
    }
}
