//! Every part of the interface kit on one screen, to look at while testing (`open gallery.main`).
use crate::{
    feature::{Entry, Feature, Game},
    icons::Icon,
    library::Look,
    stage::{On, Shape},
    ui::{FAINT, GAP, ROW, Ui},
};
use glam::{EulerRot, Mat4, Quat, Vec2, Vec3};

#[derive(Default)]
pub struct Gallery {
    tab: usize,
    chosen: usize,
    name: String,
    marked: bool,
}

impl Feature for Gallery {
    fn name(&self) -> &'static str {
        "gallery"
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Test gallery", icon: Icon::Image(1), screen: "main" })
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        let mut body = ui.window("Test gallery", Vec2::new(620.0, 420.0));
        ui.tabs(body.top(ROW), &["Grid", "List", "Rest"], &mut self.tab);
        body.top(GAP);
        // Clothes in the colours of the client's table, then its first pictures, whatever they are.
        let icon = |i: usize| match i as i32 {
            // A plain one, five dyes, and one that the client does not have.
            0 => Icon::Set(3510),
            i @ 1..6 => Icon::item(3510, 0, 120 + i),
            6 => Icon::Set(1252),
            i => Icon::Image(i + 1),
        };
        match self.tab {
            0 => ui.grid("gallery.grid", body, 200, Vec2::splat(64.0), |ui, i, cell| {
                if ui.tile(cell.shrink(3.0), Some(&icon(i)), i as u32, i == self.chosen, &format!("Tile {i}")) {
                    self.chosen = i;
                }
            }),
            1 => ui.list("gallery.list", body, 60, ROW, |ui, i, row| {
                let name = if i % 2 == 0 { format!("Row {i}") } else { format!("Row {i} of a list whose names are much too long to fit beside a price") };
                if ui.item(row, Some(&icon(i)), &name, if i == self.chosen { "chosen" } else { "Buy back for 1,250 coins" }) {
                    self.chosen = i;
                }
            }),
            _ => {
                ui.field("gallery.name", body.top(ROW), &mut self.name, "Your name", 20);
                body.top(GAP);
                ui.bar(body.top(20.0), 0.65, [0.8, 0.2, 0.2, 1.0], "650 / 1000");
                body.top(GAP);
                let words = "A longer text goes over several lines when it does not fit on one, as in the talks and quests.";
                let high = ui.paragraph(body, FAINT, words);
                body.top(high + GAP);
                let mut row = body.top(ROW);
                if ui.button(row.left(160.0), if self.marked { "Unmark me" } else { "Mark me" }) {
                    self.marked = !self.marked;
                    if self.marked {
                        game.mark("ring", On::Me, Shape::Ring(1.2, [1.0, 0.8, 0.2, 0.9]));
                        game.mark("icon", On::Me, Shape::Icon(Icon::Image(1), 36.0));
                        game.mark("beam", On::Place(game.player.feet), Shape::Beam(12.0, [0.4, 0.8, 1.0, 0.35]));
                        // Karts before the player: painted, on a slope with their side up, and stretched.
                        let (ahead, feet) = (Quat::from_rotation_y(-game.player.yaw), game.player.feet);
                        let karts = [
                            ("painted", [0.2, 0.5, 1.0], Vec3::ONE, Quat::IDENTITY),
                            ("tilted", [1.0, 0.3, 0.2], Vec3::ONE, Quat::from_euler(EulerRot::XYZ, 0.9, 0.0, 0.4)),
                            ("stretched", [0.4, 1.0, 0.3], Vec3::new(1.0, 2.5, 1.0), Quat::IDENTITY),
                        ];
                        for (i, (name, color, scale, turn)) in karts.into_iter().enumerate() {
                            let at = feet + ahead * Vec3::new(5.0, 0.8, (i as f32 - 1.0) * 3.0);
                            let look = Look { actor: "kt_kart08_body_bbe.adr".into(), color: Some(color), ..Look::default() };
                            let place = Mat4::from_scale_rotation_translation(scale, ahead * turn, at);
                            game.mark(name, On::Me, Shape::Body { look, place });
                        }
                    } else {
                        for name in ["ring", "icon", "beam", "painted", "tilted", "stretched"] {
                            game.unmark(name);
                        }
                    }
                }
                row.left(GAP);
                ui.button_if(false, row.left(120.0), "Not now");
                row.left(GAP);
                if ui.button(row.left(120.0), "Warn me") {
                    let words = "This is a test: a warning that stays, as when the progress cannot be saved.";
                    game.desk.warning = if game.desk.warning.is_none() { Some(words.into()) } else { None };
                }
            }
        }
    }
}
