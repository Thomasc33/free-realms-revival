//! The way from the world back to the list of characters (`creator.rs`).
use crate::{
    feature::{Entry, Feature, Game},
    hud::WHITE,
    icons::Icon,
    session,
    ui::{GAP, ROW, Ui},
    worlds,
};
use glam::Vec2;

const LEAVE: &str = "leave";

#[derive(Default)]
pub struct Characters;

impl Feature for Characters {
    fn name(&self) -> &'static str {
        "characters"
    }

    fn menu(&self) -> Option<Entry> {
        // The creator's own picture of a face.
        let icon = Icon::file("icon_create_face_type_hf_caucasian_64.dds");
        // A visitor goes home first.
        (session::has_list() && worlds::visiting().is_none()).then_some(Entry { label: "Characters", icon, screen: LEAVE })
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        let mut body = ui.window("Characters", Vec2::new(420.0, 220.0));
        let mut buttons = body.bottom(ROW);
        ui.paragraph(body, WHITE, "Leave the world and choose who to play? This character is saved.");
        let half = (buttons.size().x - GAP) * 0.5;
        if ui.button(buttons.left(half), "Stay here") {
            game.close(screen);
        }
        buttons.left(GAP);
        if ui.button(buttons, "Leave") {
            game.close(screen);
            session::leave_for_the_list();
        }
    }
}
