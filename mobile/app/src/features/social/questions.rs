//! What other players ask: be my friend, join my group or guild, trade with me. A question keeps its
//! place while it stands, and an answer counts only for the question the finger came down on and that
//! was there long enough to be read: whoever asks twice, or whose question runs out, must not put
//! another one under a finger that is on its way.
use crate::{
    feature::Game,
    fonts::Face,
    hud::{Rect, WHITE},
    ui::{GAP, ROW, TEXT, Ui},
};

/// (R) The server forgets an invitation after a minute (`DEFAULT_GROUP_INVITE_TTL_MS`).
const ANSWER_S: f32 = 55.0;
/// (R) The most questions that wait at once. One player has at most one of each kind, so nobody can
/// take all the places alone.
const MOST: usize = 8;
/// (R) Nobody reads a question and answers it faster.
const READ_S: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Friend,
    Group,
    /// With the guild's number: two of them can have the same name on the screen.
    Guild(u64),
    Trade,
}

/// Another player asks something. No answer is an answer too.
struct Question {
    /// Its own number, never used again.
    id: u64,
    asker: u64,
    kind: Kind,
    text: String,
    yes: Vec<u8>,
    no: Vec<u8>,
    left: f32,
    /// Seconds it has been on the screen in one place, and whether it was in this frame.
    seen: f32,
    drawn: bool,
}

#[derive(Default)]
pub struct Questions {
    all: Vec<Question>,
    last: u64,
    /// The question a finger came down on, and whether it is still there.
    finger: Option<u64>,
    held: bool,
}

impl Questions {
    pub fn ask(&mut self, asker: u64, kind: Kind, text: String, yes: Vec<u8>, no: Vec<u8>) {
        self.last += 1;
        let new = Question { id: self.last, asker, kind, text, yes, no, left: ANSWER_S, seen: 0.0, drawn: false };
        let same = |one: &&mut Question| {
            one.asker == asker && std::mem::discriminant(&one.kind) == std::mem::discriminant(&kind)
        };
        let room = self.all.len() < MOST;
        match self.all.iter_mut().find(same) {
            // Asked again. The newer request is the one that counts, and the words were read already.
            Some(old) if old.kind == kind && old.text == new.text => {
                (old.yes, old.no, old.left) = (new.yes, new.no, new.left);
            }
            Some(old) => *old = new,
            None if room => self.all.push(new),
            None => {}
        }
    }

    /// The player does not want to hear of somebody any more.
    pub fn forget(&mut self, asker: u64) {
        self.keep(|one| one.asker != asker);
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn update(&mut self, dt: f32) {
        for one in &mut self.all {
            one.left -= dt;
            one.seen = if std::mem::take(&mut one.drawn) { one.seen + dt } else { 0.0 };
        }
        if !std::mem::take(&mut self.held) {
            self.finger = None;
        }
        self.keep(|one| one.left > 0.0);
    }

    /// Drop some. Those behind them move to another place, where nobody has read them yet.
    fn keep(&mut self, stays: impl Fn(&Question) -> bool) {
        let first = self.all.iter().position(|one| !stays(one)).unwrap_or(self.all.len());
        self.all.retain(stays);
        for one in self.all.iter_mut().skip(first) {
            one.seen = 0.0;
        }
    }

    /// The first question, over the game.
    pub fn over_world(&mut self, game: &Game, ui: &mut Ui, place: Rect) {
        let Some(question) = self.all.first() else { return };
        ui.panel(place);
        ui.cover(place);
        let mut inside = place.shrink(GAP);
        ui.line(inside.top(ROW * 0.8), Face::Bold, TEXT, WHITE, &question.text, 0.5);
        inside.top(GAP * 0.5);
        let mut row = inside;
        let half = (row.size().x - GAP) * 0.5;
        let no = row.left(half);
        row.left(GAP);
        self.answer(game, ui, 0, no, row);
    }

    /// All of them, with room for `high` points each.
    pub fn list(&mut self, game: &Game, ui: &mut Ui, place: Rect) {
        // An answer takes a question out while the rows are drawn; the rest waits for the next frame.
        let rows = self.all.len();
        ui.list("social.questions", place, rows, ROW + GAP, |ui, i, mut row| {
            let Some(question) = self.all.get(i).filter(|_| self.all.len() == rows) else { return };
            row.bottom(GAP);
            let no = row.right(70.0);
            row.right(GAP);
            let yes = row.right(70.0);
            row.right(GAP);
            ui.text(row, WHITE, &question.text);
            self.answer(game, ui, i, no, yes);
        });
    }

    fn answer(&mut self, game: &Game, ui: &mut Ui, i: usize, no: Rect, yes: Rect) {
        let held = ui.held(no) || ui.held(yes);
        let (no, yes) = (ui.button(no, "No"), ui.button(yes, "Yes"));
        if let Some(request) = self.touch(i, held, (yes || no).then_some(yes)) {
            game.send(&request);
        }
    }

    /// A question was drawn, with a finger on its buttons or lifted from one. Gives what to send.
    fn touch(&mut self, i: usize, held: bool, lifted: Option<bool>) -> Option<Vec<u8>> {
        let one = self.all.get_mut(i)?;
        one.drawn = true;
        if held {
            self.held = true;
            self.finger.get_or_insert(one.id);
        }
        let yes = lifted?;
        let meant = self.finger.is_none_or(|finger| finger == one.id) && one.seen >= READ_S;
        if !meant {
            return None;
        }
        let id = one.id;
        let request = std::mem::take(if yes { &mut one.yes } else { &mut one.no });
        self.keep(|one| one.id != id);
        Some(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three questions that were read: 7 wants to be friends, 8 invites to a guild, 9 to a group.
    fn read() -> Questions {
        let mut all = Questions::default();
        for (asker, kind) in [(7, Kind::Friend), (8, Kind::Guild(1)), (9, Kind::Group)] {
            all.ask(asker, kind, format!("{asker} asks"), vec![asker as u8], vec![0]);
        }
        frame(&mut all, READ_S);
        all
    }

    fn frame(all: &mut Questions, dt: f32) {
        (0..all.len()).for_each(|i| assert_eq!(all.touch(i, false, None), None));
        all.update(dt);
    }

    #[test]
    fn a_yes_reaches_only_the_question_that_was_read() {
        // Asked again under the finger: the same question in the same place, with the newer request.
        let mut all = read();
        all.ask(7, Kind::Friend, "7 asks".into(), vec![70], vec![0]);
        assert_eq!(all.touch(0, false, Some(true)), Some(vec![70]));
        // The next one stands there now. It gets neither a second tap nor a finger that was down before.
        assert_eq!(all.touch(0, false, Some(true)), None);
        frame(&mut all, READ_S);
        all.touch(0, true, None);
        all.forget(8);
        all.update(READ_S);
        for _ in 0..3 {
            all.touch(0, true, None);
            all.update(READ_S);
        }
        assert_eq!(all.touch(0, false, Some(true)), None, "the finger came down on 8");
        frame(&mut all, READ_S);
        assert_eq!(all.touch(0, false, Some(true)), Some(vec![9]));
        // Another guild behind the same words is another question.
        let mut all = read();
        all.ask(8, Kind::Guild(2), "8 asks".into(), vec![80], vec![0]);
        assert_eq!(all.touch(1, false, Some(true)), None);
        assert_eq!(all.len(), 3, "one of each kind from one player");
    }
}
