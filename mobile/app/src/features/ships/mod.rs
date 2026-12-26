//! Pirate's Plunder: gather the gold that floats about, bring it to the own dock, and sink the others
//! for theirs. The left thumb points where to sail, the right one fires a side's guns.
//!
//! The way there is a row of the Games list; the start, Quit and the result with the prize wheel are the
//! common windows of `movie`. This app sails the player's own ship (`helm`); everything else comes from
//! the server (`wire::ships`), is kept in `battle` and drawn by `view`.
use crate::{
    feature::{Feature, Game},
    hud::WHITE,
    input::Mode,
    ui::{Edge, GAP, ROW, Ui},
};
use freerealms_net::{
    Event,
    wire::{
        Op,
        ships::{self, News},
    },
};
use glam::{Vec2, Vec3};

mod battle;
mod helm;
mod view;

use battle::Battle;

const BOARD: &str = "board";
const CAVE: &str = "cave";
/// `open ships.auto` lets a test gather gold and fire by itself, with the keys of the player.
const AUTO: &str = "auto";
/// The same into the own cave, where ships are chosen.
const AUTO_CAVE: &str = "auto-cave";
/// How the names of all arenas in `ship_combat.json` begin.
const ARENAS: &str = "ss_pir";

#[derive(Default)]
pub struct Ships {
    /// The request in the line, and the seconds waited.
    waiting: Option<(u64, f32)>,
    battle: Option<Battle>,
    /// In an arena: where the player waits for the battle to open. It need not have a floor.
    berth: Option<(Vec3, f32)>,
    auto: bool,
    to_cave: bool,
}

impl Ships {
    fn stop_waiting(&mut self, game: &Game) {
        if let Some((request, _)) = self.waiting.take() {
            game.send(&ships::leave_line(request));
        }
    }
}

impl Feature for Ships {
    fn name(&self) -> &'static str {
        "ships"
    }

    fn wants(&self) -> &'static [Op] {
        &[ships::ALL, ships::IN_LINE, ships::OUT_OF_LINE]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if let Some(request) = ships::in_line(packet) {
            self.waiting = ships::IN_LINE.matches(packet).then_some((request, 0.0));
            return;
        }
        match (ships::news(packet), &mut self.battle) {
            (Some(News::Arena(arena)), battle) => {
                *battle = Some(Battle::new(game, arena));
            }
            (Some(news), Some(battle)) => battle.hear(game, news),
            _ => {}
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        // Into the arena and home again: what was before is over, and the app has put it away.
        if let Event::Zone(zone) = event {
            *self = Self { auto: self.auto, ..Self::default() };
            // At sea nobody walks, not even before the server opens the battle.
            if zone.name.to_lowercase().starts_with(ARENAS) {
                self.berth = Some((game.player.feet, game.player.yaw));
                game.take(Mode::Drive);
                game.desk.show_me = false;
            }
        }
        if let (Event::SelfMoved { .. }, Some(berth)) = (event, &mut self.berth) {
            *berth = (game.player.feet, game.player.yaw);
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        if let Some((_, waited)) = &mut self.waiting {
            *waited += game.dt;
        }
        if let Some(battle) = &mut self.battle {
            if self.auto {
                battle.play_alone(game, self.to_cave);
            }
            battle.update(game);
        } else if let Some((feet, yaw)) = self.berth {
            game.player.put(feet, yaw);
        }
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        if let Some(battle) = &mut self.battle {
            return battle.hud(game, ui);
        }
        let Some((_, waited)) = self.waiting else { return };
        let mut place = ui.slot(Edge::Top, Vec2::new(300.0, ROW));
        ui.hud.rounded(place, 8.0, [0.04, 0.08, 0.15, 0.6]);
        if ui.button(place.right(80.0), "Stop") {
            self.stop_waiting(game);
        }
        place.left(GAP);
        ui.text(place, WHITE, &format!("Waiting for a ship battle: {waited:.0} s"));
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        match (screen, &mut self.battle) {
            (BOARD, Some(battle)) => battle.board(game, ui),
            (CAVE, Some(battle)) => battle.cave(game, ui),
            _ => {
                self.auto |= matches!(screen, AUTO | AUTO_CAVE) && game.desk.testing;
                self.to_cave = screen == AUTO_CAVE;
                game.close(screen);
            }
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if let (BOARD, Some(battle)) = (screen, &mut self.battle)
            && !game.is_open(BOARD)
        {
            battle.board_read();
        }
    }
}
