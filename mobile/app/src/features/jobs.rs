//! The player's jobs: which there are, how far each has come, and changing between them. A
//! trainer teaches new ones, from the menu that a click on them opens.
use super::bag::{row, side_window, with};
use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::WHITE,
    icons::Icon,
    ui::{FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    text,
    wire::{
        Op,
        items::{self, Items, Teachable},
    },
};

const MAIN: &str = "main";
const WANTS: [Op; Items::WANTS.len() + 1] = with([items::TEACHABLE]);

#[derive(Default)]
pub struct Jobs {
    items: Items,
    /// Those that trainers teach.
    teachable: Vec<Teachable>,
    tab: usize,
    chosen: Option<i32>,
}

impl Feature for Jobs {
    fn name(&self) -> &'static str {
        "jobs"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, _: &mut Game, packet: &[u8]) {
        match items::teachable(packet) {
            Some(jobs) => self.teachable = jobs,
            None => {
                self.items.read(packet);
            }
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn menu(&self) -> Option<Entry> {
        // `icon_ui_gamedock_profile`.
        Some(Entry { label: "Jobs", icon: Icon::Image(399), screen: MAIN })
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        let (mut body, _, back) = side_window(ui, "Jobs", self.items.coins);
        if back {
            game.close(MAIN);
        }
        let tab = self.tab;
        ui.tabs(body.top(ROW), &["My jobs", "To learn"], &mut self.tab);
        if tab != self.tab {
            self.chosen = None;
        }
        body.top(GAP);
        let name = |id: i32| text(id).unwrap_or_default();
        if self.tab == 1 {
            let new = self.teachable.iter().filter(|job| !self.items.jobs.contains_key(&job.job));
            let rows: Vec<&Teachable> = new.collect();
            if rows.is_empty() {
                return ui.text(body.top(ROW), FAINT, "You have learned every job.");
            }
            if let Some(job) = rows.iter().find(|job| Some(job.job) == self.chosen) {
                let mut side = body.right(body.size().x * 0.5);
                body.right(GAP);
                ui.line(side.top(26.0), Face::Bold, 16.0, WHITE, &name(job.title), 0.0);
                ui.paragraph(side, FAINT, &name(job.description));
            }
            return ui.list("jobs.new", body, rows.len(), ROW, |ui, i, place| {
                if row(ui, place, Some(&Icon::Image(rows[i].icon)), &name(rows[i].title), "") {
                    self.chosen = Some(rows[i].job);
                }
            });
        }
        let present = self.items.job;
        let chosen = self.chosen.unwrap_or(present);
        if let Some(job) = self.items.jobs.get(&chosen) {
            let mut side = body.right(body.size().x * 0.5);
            body.right(GAP);
            let mut head = side.top(48.0);
            ui.icon(head.left(48.0), &Icon::Image(job.icon));
            head.left(GAP);
            ui.line(head.top(26.0), Face::Bold, 16.0, WHITE, &name(job.name), 0.0);
            ui.text(head, FAINT, &format!("Rank {}", job.rank));
            side.top(GAP);
            ui.bar(side.top(20.0), job.percent as f32 / 100.0, [0.9, 0.7, 0.2, 1.0], &format!("{}% to the next rank", job.percent));
            side.top(GAP);
            let label = if chosen == present { "Your job now" } else { "Change to this job" };
            if ui.button_if(chosen != present, side.bottom(ROW), label) {
                game.send(&items::change_job(chosen));
            }
            side.bottom(GAP);
            // Of most jobs the game has only "Chef description".
            let words = text(job.description).filter(|words| !words.to_lowercase().ends_with(" description"));
            let words = words.unwrap_or_default();
            let high = ui.measure(side.size().x - 8.0, &words);
            ui.scroll("jobs.words", side, high, |ui, body| {
                ui.paragraph(body, FAINT, &words);
            });
        }
        let rows: Vec<_> = self.items.jobs.values().collect();
        ui.list("jobs.mine", body, rows.len(), ROW, |ui, i, place| {
            let job = rows[i];
            let right = if job.id == present { format!("now, {}", job.rank) } else { job.rank.to_string() };
            if row(ui, place, Some(&Icon::Image(job.icon)), &name(job.name), &right) {
                self.chosen = Some(job.id);
            }
        });
    }
}
