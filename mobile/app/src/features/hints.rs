//! How to walk, look around and zoom, shown once at the very first start.
use crate::{
    feature::{Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    input::{Disc, Mode},
    ui::{GAP, ROW, TEXT, Ui},
    worlds,
};
use glam::Vec2;
use std::path::PathBuf;

/// Beside the save while the hints have been read.
const FILE: &str = "hints.seen";
const HINTS: [(&str, &str); 3] = [
    ("Walk", "left thumb on the round stick"),
    ("Look around", "drag anywhere else"),
    ("Zoom", "two fingers apart or together"),
];
const LINE: f32 = 22.0;
const PAD: f32 = 12.0;

#[derive(Default)]
pub struct Hints {
    /// Whether they are still to be read; `None` before anybody looked.
    due: Option<bool>,
}

fn file() -> Option<PathBuf> {
    worlds::folder().map(|folder| folder.join(FILE))
}

impl Feature for Hints {
    fn name(&self) -> &'static str {
        "hints"
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        let fingers = game.input.touched || cfg!(any(target_os = "ios", target_os = "android"));
        // A test's pictures are not about them.
        if !fingers || game.desk.testing || game.desk.mode() != Mode::Walk || game.desk.goals || game.desk.screens.beside() {
            return;
        }
        if !*self.due.get_or_insert_with(|| file().is_some_and(|file| !file.exists())) {
            return;
        }
        let around = |disc: Disc| Rect::around(disc.center, Vec2::splat(2.4 * disc.radius));
        let controls = [ui.screen.stick_rest(), ui.screen.jump(), ui.screen.act()].map(around);
        let size = Vec2::new(330.0f32.min(ui.safe().size().x), HINTS.len() as f32 * LINE + GAP + ROW + 2.0 * PAD);
        let Some(room) = ui.free_room(&controls, size) else { return };
        let frame = Rect::around(room.center(), size);
        ui.panel(frame);
        let mut body = frame.shrink(PAD);
        for (what, how) in HINTS {
            let mut row = body.top(LINE);
            ui.line(row.left(104.0), Face::Bold, TEXT, GOLD, what, 0.0);
            ui.line(row, Face::Body, TEXT, WHITE, how, 0.0);
        }
        body.top(GAP);
        // The button says what a tap does; anywhere on the panel does it.
        let pressed = ui.button(body, "Got it");
        if ui.tapped(frame) || pressed {
            self.due = Some(false);
            if let Some(Err(error)) = file().map(|file| std::fs::write(file, "")) {
                log::warn!("the hints will show again: {error}");
            }
        }
    }
}
