//! The journal: every quest of the player with what is left to do, the one to follow, and a way out.
use super::{
    goal_line,
    log::{Book, Now},
    opening, title, words,
};
use crate::{
    fonts::Face,
    hud::{GOLD, WHITE},
    ui::{FAINT, GAP, ROW, TEXT, Ui},
};
use glam::Vec2;

#[derive(Default)]
pub struct Journal {
    tab: usize,
    chosen: Option<i32>,
    /// The player pressed "Give up" and has not confirmed it.
    leaving: Option<i32>,
}

pub enum Wish {
    Track(i32),
    Drop(i32),
}

impl Journal {
    /// Come up with this quest.
    pub fn show(&mut self, quest: Option<i32>) {
        *self = Self { chosen: quest, ..Self::default() };
    }

    pub fn draw(&mut self, ui: &mut Ui, book: &Book) -> Option<Wish> {
        let mut body = ui.window("Quests", Vec2::new(760.0, 480.0));
        let wide = body.size().x * 0.4;
        let mut list = body.left(wide);
        body.left(GAP * 2.0);
        ui.tabs(list.top(ROW), &["Active", "Finished"], &mut self.tab);
        list.top(GAP);
        if self.tab == 1 {
            // The newest first: those of this visit, and what is done of the story.
            let names: Vec<_> = book.finished_names().collect();
            let rows = names.len();
            ui.list("quests.finished", list, rows, ROW, |ui, i, row| _ = ui.item(row, None, &title(names[i]), ""));
            let text = if rows == 0 { "You have not finished a quest yet." } else { "Well done!" };
            ui.line(body, Face::Body, TEXT, FAINT, text, 0.5);
            return None;
        }
        let followed = match book.now() {
            Some(Now::Quest(quest)) => Some(quest.id),
            _ => None,
        };
        let shown = self.chosen.and_then(|id| book.get(id)).or_else(|| book.get(followed?)).or(book.quests.first());
        let Some(quest) = shown else {
            let next = book.next_stage().and_then(|stage| opening::person(stage.from));
            let line = match next {
                Some((name, _)) => format!("You have no quest now. {name} has something for you."),
                None => "You have no quest now. Look for people with a sign over their head.".into(),
            };
            ui.paragraph(body, FAINT, &line);
            return None;
        };
        let mut chosen = None;
        ui.list("quests.active", list, book.quests.len(), ROW, |ui, i, row| {
            let one = &book.quests[i];
            let mark = match (one.id == quest.id, followed == Some(one.id)) {
                (_, true) => "following",
                (true, _) => ">",
                _ => "",
            };
            if ui.item(row, None, &title(one.name), mark) {
                chosen = Some(one.id);
            }
        });
        if chosen.is_some() {
            (self.chosen, self.leaving) = (chosen, None);
        }

        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        ui.line(body.top(26.0), Face::Bold, 17.0, GOLD, &title(quest.name), 0.0);
        let about = words(quest.about);
        let room = body.size().x - 8.0;
        let goals: Vec<_> = quest.goals.iter().map(|goal| (goal_line(goal), goal.done())).collect();
        let high = ui.measure(room, &about) + GAP + goals.iter().map(|(line, _)| ui.measure(room - 50.0, line) + 6.0).sum::<f32>();
        ui.scroll("quests.details", body, high, |ui, mut content| {
            let words = ui.measure(room, &about);
            ui.paragraph(content.top(words), WHITE, &about);
            content.top(GAP);
            for (line, done) in &goals {
                let words = ui.measure(room - 50.0, line);
                let mut row = content.top(words + 6.0);
                let mark = row.left(50.0).top(TEXT * 1.35);
                ui.text(mark, if *done { GOLD } else { FAINT }, if *done { "done" } else { "to do" });
                ui.paragraph(row, if *done { FAINT } else { WHITE }, line);
            }
        });

        let button = (foot.size().x - GAP) * 0.5;
        if self.leaving == Some(quest.id) {
            if ui.button(foot.left(button), "Keep it") {
                self.leaving = None;
            }
            foot.left(GAP);
            if ui.button(foot, "Really give up") {
                (self.leaving, self.chosen) = (None, None);
                return Some(Wish::Drop(quest.id));
            }
            return None;
        }
        let follow = foot.left(button);
        foot.left(GAP);
        // The opening story is everybody's: the server has no way out of it.
        if opening::stage_of(quest.id).is_none() && ui.button(foot, "Give up") {
            self.leaving = Some(quest.id);
        }
        let label = if followed == Some(quest.id) { "Following" } else { "Follow" };
        ui.button_if(followed != Some(quest.id), follow, label).then_some(Wish::Track(quest.id))
    }
}
