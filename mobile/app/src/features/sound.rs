//! What is heard: the place, everyone in it, and the two volumes the player sets.
use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::WHITE,
    icons::Icon,
    input::Mode,
    ui::{GAP, ROW, Ui},
};
use glam::Vec2;

const SCREEN: &str = "volumes";
/// (R) What always sounds, such as a fire, is asked about up to here. Few carry farther.
const EARSHOT: f32 = 60.0;

#[derive(Default)]
pub struct Sound {
    /// What was heard last, for the log.
    said: String,
    wait: f32,
}

impl Feature for Sound {
    fn name(&self) -> &'static str {
        "sound"
    }

    /// Last of all features: what they played in this frame begins with it.
    fn update(&mut self, game: &mut Game) {
        let (me, ears) = (game.me(), game.player.feet);
        let regions = game.world.into_iter().flat_map(|world| world.regions());
        for (key, place, sounds) in regions.flat_map(|region| &region.sounds) {
            if place.distance(ears) < EARSHOT {
                game.cast.sound.thing(*key, *place, sounds);
            }
        }
        game.cast.make_sounds(me, ears, game.desk.show_me);
        let fight = game.desk.modes.now().1 == Mode::Fight;
        game.cast.sound.update(game.dt, ears, game.desk.follow.yaw, fight);
        self.wait -= game.dt;
        if self.wait <= 0.0 {
            self.wait = 1.0;
            let now = game.cast.sound.summary();
            if now != self.said {
                log::debug!("{now}");
                self.said = now;
            }
        }
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Sound", icon: Icon::file("icon_minigame_music_conducting_128.dds"), screen: SCREEN })
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        let mut body = ui.window("Sound", Vec2::new(420.0, 240.0));
        let Some(mut volumes) = game.cast.sound.volumes() else {
            ui.paragraph(body, crate::ui::FAINT, "There is no sound here.");
            return;
        };
        if game.cast.sound.is_pulled() {
            let mut row = body.top(ROW);
            body.top(GAP);
            if ui.button(row.right(130.0), "Turn on") {
                game.cast.sound.aloud();
            }
            ui.text(row, WHITE, "Silent since the headphones are out.");
        }
        let before = volumes;
        for (label, volume) in [("Music", &mut volumes.music), ("Sounds", &mut volumes.effects)] {
            let mut row = body.top(ROW);
            body.top(GAP);
            ui.text(row.left(80.0), WHITE, label);
            for (place, sign, step) in [(row.left(ROW), "-", -0.1), (row.right(ROW), "+", 0.1)] {
                if ui.tile(place, None, 0, false, &format!("{label} {sign}")) {
                    *volume += step;
                }
                ui.line(place, Face::Bold, 22.0, WHITE, sign, 0.5);
            }
            let bar = row.shrink(GAP);
            if let Some(drag) = ui.drag(bar) {
                *volume = (drag.at.x - bar.min.x) / bar.size().x.max(1.0);
            }
            // Whole steps of five, so that 0 and 100 are easy to hit.
            *volume = ((*volume * 20.0).round() / 20.0).clamp(0.0, 1.0);
            ui.bar(bar, *volume, [0.25, 0.6, 0.9, 1.0], &format!("{:.0}%", *volume * 100.0));
        }
        if volumes != before {
            game.cast.sound.set_volumes(volumes);
            game.cast.sound.aloud();
        }
    }

    fn closed(&mut self, game: &mut Game, _: &'static str) {
        game.cast.sound.save_volumes();
    }
}
