//! Clothes whose model file the game never had for one of the four bodies: not in the client's packs
//! and not on the asset host (asked 2026-12-24). (R) The client closes at the login when a file of its
//! own figure is missing, so whoever wore such a piece could not enter the world again. That body is
//! never sent the piece, cannot put it on and is not sold it. The bag and the save keep it.

use super::Inventory;

/// `(item, player model)`, the model as in the client's `Models.txt`: 1 a human boy, 2 a pixie boy,
/// 60 a human girl, 61 a pixie girl.
const MISSING: [(i32, i32); 1] = [
    (22928, 2), // Oversized Ears: freestyle_fairy_m_head_giantears.dme
];

/// What a player reads who tries to wear or buy such a piece.
pub(crate) const MESSAGE: &str = "That item does not fit your character.";

impl Inventory {
    /// The player model that wears these clothes; until it is known (0) everything fits.
    pub fn set_body(&mut self, model: i32) {
        self.body = model;
    }

    /// Whether the game has no model of `definition_id` for this player's body.
    pub(crate) fn lacks_model(&self, definition_id: i32) -> bool {
        MISSING.contains(&(definition_id, self.body))
    }
}
