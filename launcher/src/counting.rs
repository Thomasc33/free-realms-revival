//! The player's say in the player count (`osfr_launcher::player_count`): told once before the first PLAY,
//! and a switch in Settings. Nobody is counted before the window was closed.
use super::*;
use osfr_launcher::player_count;
use serde_json::Value;

/// The field in launcher.json: `true`, `false`, or `null` for a player who was not told yet.
pub(crate) const FIELD: &str = "count_me";
const TITLE: &str = "Counting players";
const SWITCH: &str = "Count me as a player";
const WHY: &str = "We would like to know how many people play Free Realms Revival.";
const WHAT: &str = "On a day you play, the launcher downloads one tiny file from GitHub, and we see only how often \
    each file was downloaded: no name, no ID, nothing about you.";
const WHO: &str = "GitHub sees your internet address, as it already does when the launcher looks for updates.";
const OK: &str = "OK";

pub(crate) struct Counting {
    available: bool,
    told: bool,
    on: Arc<AtomicBool>,
}

impl Default for Counting {
    fn default() -> Self {
        // The release workflow runs this program's tests with a release's settings.
        let available = player_count::BASE.is_some() && !cfg!(test);
        Self { available, told: false, on: Arc::new(AtomicBool::new(true)) }
    }
}

impl Counting {
    fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn saved(&self) -> Option<bool> {
        self.told.then(|| self.on())
    }

    /// Settings copied from another folder later do not replace an answer given here.
    pub fn load(&mut self, saved: &Value) {
        if let (false, Some(on)) = (self.told, saved.as_bool()) {
            self.told = true;
            self.on.store(on, Ordering::Relaxed);
        }
    }

    /// The game has started.
    pub fn played(&self) {
        if self.available && self.told && self.on() {
            player_count::played(self.on.clone());
        }
    }
}

impl Launcher {
    /// Once, when the game is ready to play.
    pub(crate) fn count_window(&mut self, ctx: &egui::Context) {
        if !self.counting.available || self.counting.told || self.screenshot.is_some() || self.child.is_some() || self.needs_client() {
            return;
        }
        let mut on = self.counting.on();
        let pressed = self.dialog(ctx, "rd-count", Vec2::new(620.0, 400.0), TITLE, &[(OK, 150.0, true)], |ui| {
            let say = |ui: &mut egui::Ui, text: &str| {
                ui.label(RichText::new(text).color(Color32::WHITE));
                ui.add_space(6.0);
            };
            // The switch comes before the details, so that it is in sight in a small window too.
            say(ui, WHY);
            ui.checkbox(&mut on, SWITCH);
            ui.add_space(6.0);
            [WHAT, WHO, "You can change this in Settings at any time."].iter().for_each(|text| say(ui, text));
        });
        self.counting.on.store(on, Ordering::Relaxed);
        if pressed.is_some() || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.counting.told = true;
        }
    }

    pub(crate) fn count_settings(&mut self, ui: &mut egui::Ui, gap: f32) {
        if !self.counting.available {
            return;
        }
        let mut on = self.counting.on();
        let switch = ui.checkbox(&mut on, SWITCH);
        theme::focus_outline(ui, &switch);
        let why = ui.small(format!("{WHAT} {WHO}"));
        if switch.gained_focus() {
            ui.scroll_to_rect(switch.rect.union(why.rect), None); // below the fold for a keyboard player
        }
        if switch.changed() {
            self.counting.told = true;
            self.counting.on.store(on, Ordering::Relaxed);
            player_count::switched(self.counting.on.clone());
        }
        ui.add_space(gap);
    }
}
