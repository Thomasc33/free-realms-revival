//! What the server answered to a press in a window, shown in that window: what is said to the player
//! otherwise waits until no window is open.
use crate::{
    feature::{Desk, Game},
    hud::{GOLD, Rect},
    ui::{GAP, Ui},
};

/// (R) Lines that come later than this belong to something else.
const ANSWER_S: f32 = 3.0;
/// (R) A refusal and its reason come one after the other.
const REST_S: f32 = 0.5;
const SHOWN_S: f32 = 8.0;
const MOST: usize = 2;

#[derive(Default)]
pub struct Note {
    /// So many seconds a line of the server is still the answer.
    asked: f32,
    /// The answer, and the seconds it still shows.
    lines: Vec<String>,
    left: f32,
}

impl Note {
    /// Something was asked for in the window.
    pub fn ask(&mut self) {
        *self = Self { asked: ANSWER_S, ..Self::default() };
    }

    /// The answer is there; only what belongs to it is still to come.
    pub fn answered(&mut self) {
        self.asked = self.asked.min(REST_S);
    }

    /// A line of the server, which counts when it is an answer.
    pub fn hear(&mut self, line: String) {
        if self.asked > 0.0 {
            self.tell(line);
        }
    }

    pub fn tell(&mut self, line: String) {
        if self.lines.len() < MOST && !self.lines.contains(&line) {
            self.lines.push(line);
        }
        self.left = SHOWN_S;
    }

    pub fn update(&mut self, dt: f32) {
        self.asked = (self.asked - dt).max(0.0);
        self.left = (self.left - dt).max(0.0);
    }

    /// What to show now. It need not be said again when the window is closed.
    fn read(&self, desk: &mut Desk) -> Option<String> {
        if self.left <= 0.0 {
            return None;
        }
        desk.lines.retain(|(line, _)| !self.lines.contains(line));
        Some(self.lines.join("\n"))
    }

    /// At the foot of the window, which gives the room for it.
    pub fn draw(&self, game: &mut Game, ui: &mut Ui, body: &mut Rect) {
        let Some(all) = self.read(game.desk) else { return };
        let high = ui.measure(body.size().x, &all);
        ui.paragraph(body.bottom(high), GOLD, &all);
        body.bottom(GAP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_shows_in_the_window_and_only_there() {
        let mut desk = Desk::new(crate::feature::Follow { yaw: 0.0, pitch: 0.0, distance: 5.0 });
        let mut note = Note::default();
        let why = "Finish what you are doing before you claim a gift.";
        let said = |note: &mut Note, desk: &mut Desk, line: &str| {
            desk.say(line);
            note.hear(line.into());
        };
        said(&mut note, &mut desk, "Welcome.");
        assert_eq!((note.read(&mut desk), desk.lines.len()), (None, 1));
        note.ask();
        said(&mut note, &mut desk, why);
        note.answered();
        assert_eq!((note.read(&mut desk).as_deref(), desk.lines.len()), (Some(why), 1));
        note.update(REST_S);
        said(&mut note, &mut desk, "Somebody came.");
        assert_eq!((note.read(&mut desk).as_deref(), desk.lines.len()), (Some(why), 2));
        note.update(SHOWN_S);
        assert_eq!(note.read(&mut desk), None);
    }
}
