//! The bank: a banker or a Storage Vault opens it, and things go in and out of it.
use super::bag::{describe, icon, note, side_window, with, words};
use crate::{
    feature::{Feature, Game},
    ui::{FAINT, GAP, ROW, Ui},
};
use freerealms_net::wire::{
    Op,
    items::{self, Items, Stack},
};
use glam::Vec2;

const MAIN: &str = "main";
const WANTS: [Op; Items::WANTS.len() + 1] = with([items::BANK_OPENS]);

#[derive(Default)]
pub struct Bank {
    items: Items,
    /// 0 the bag, 1 the bank.
    tab: usize,
    chosen: Option<i32>,
    count: u32,
}

impl Bank {
    fn here(&self, stack: &Stack) -> u32 {
        if self.tab == 0 { stack.at_hand() } else { stack.banked.min(stack.count) }
    }
}

impl Feature for Bank {
    fn name(&self) -> &'static str {
        "bank"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if items::BANK_OPENS.matches(packet) {
            (self.tab, self.chosen) = (0, None);
            game.open(MAIN);
        } else {
            self.items.read(packet);
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        let (mut body, _, back) = side_window(ui, "Bank", self.items.coins);
        if back {
            game.close(MAIN);
        }
        let tab = self.tab;
        ui.tabs(body.top(ROW), &["Put in", "Take out"], &mut self.tab);
        if self.tab != tab {
            self.chosen = None;
        }
        body.top(GAP);
        if let Some((used, places)) = self.items.bank {
            ui.bar(body.bottom(20.0), used as f32 / places.max(1) as f32, [0.3, 0.6, 0.9, 1.0], &format!("{used} of {places} places used"));
            body.bottom(GAP);
        }
        let chosen = self.chosen.and_then(|id| self.items.stacks.get(&id)).copied();
        if let Some(stack) = chosen.filter(|stack| self.here(stack) > 0) {
            let mut side = body.right(body.size().x * 0.5);
            body.right(GAP);
            let most = self.here(&stack).min(i32::MAX as u32);
            self.count = self.count.clamp(1, most);
            let label = if self.tab == 0 { "Put in the bank" } else { "Take out" };
            if ui.button_if(stack.rented_until.is_none(), side.bottom(ROW), label) {
                let count = self.count as i32;
                game.send(&items::bank(game.me(), stack.id, if self.tab == 0 { count } else { -count }));
            }
            side.bottom(GAP);
            if most > 1 {
                let mut row = side.bottom(ROW);
                side.bottom(GAP);
                for (label, count) in [("-", self.count - 1), ("+", self.count + 1), ("All", most)] {
                    if ui.button(row.left(ROW), label) {
                        self.count = count.clamp(1, most);
                    }
                    row.left(4.0);
                }
                ui.text(row, FAINT, &format!("{} of {most}", self.count));
            }
            if stack.rented_until.is_some() {
                note(ui, &mut side, FAINT, "Rented things stay in the bag.");
            }
            if let Some(what) = self.items.definitions.get(&stack.item) {
                describe(ui, &mut side, &self.items, what, stack.tint);
                words(ui, "bank.words", side, what);
            }
        }
        let here = self.items.stacks.values().rev().filter(|stack| self.here(stack) > 0);
        let shown: Vec<Stack> = here.copied().collect();
        if shown.is_empty() {
            let words = if self.tab == 0 { "Your bag is empty." } else { "Your bank is empty." };
            return ui.text(body.top(ROW), FAINT, words);
        }
        ui.grid(&format!("bank.{}", self.tab), body, shown.len(), Vec2::splat(62.0), |ui, i, cell| {
            let stack = shown[i];
            let chosen = self.chosen == Some(stack.id);
            let name = self.items.name(stack.item);
            if ui.tile(cell.shrink(3.0), Some(&icon(&self.items, stack.item, stack.tint)), self.here(&stack), chosen, &name) {
                (self.chosen, self.count) = (Some(stack.id), 1);
            }
        });
    }
}
