//! Knocked out: the player lies until they are brought back, and can always do something about it.
use crate::{
    feature::{Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    input::Mode,
    ui::{FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    Event,
    wire::{
        Op,
        combat::{self, News},
        items::Items,
    },
};
use glam::Vec2;

const DOWN: &str = "down";
/// (R) Without the server's word on how to get up, the player is asked after this long.
const ALONE_S: f32 = 3.0;
/// (R) Ask again when nothing came of it.
const AGAIN_S: f32 = 4.0;

#[derive(Default)]
pub struct Knockout {
    /// How long the player has been lying.
    down: Option<f32>,
    /// The seconds until they get up, and what getting up at once costs; 0 where that is not for sale.
    window: Option<(f32, i32)>,
    /// How often they were knocked out in this battle, and how often they may be.
    lives: Option<(i32, i32)>,
    items: Items,
    /// When getting up was asked for.
    asked: Option<f32>,
}

impl Knockout {
    fn up(&mut self, game: &mut Game) {
        if self.down.take().is_some() {
            (self.window, self.asked) = (None, None);
            game.close(DOWN);
            game.leave();
        }
    }

    fn lie(&mut self, game: &mut Game) {
        if self.down.is_none() {
            self.down = Some(0.0);
            // The body stays where it fell.
            game.take(Mode::Board);
        }
    }

    fn ask(&mut self, game: &Game, paid: bool) {
        self.asked = Some(game.time);
        game.send(&combat::revive(paid));
    }
}

impl Feature for Knockout {
    fn name(&self) -> &'static str {
        "knockout"
    }

    fn wants(&self) -> &'static [Op] {
        const OWN: [Op; 4] = [Op::Kind(38, 1), Op::Kind(35, 18), combat::DOWN[0], combat::DOWN[1]];
        const ALL: [Op; OWN.len() + Items::WANTS.len()] = {
            let mut all = [OWN[0]; OWN.len() + Items::WANTS.len()];
            let mut i = 0;
            while i < all.len() {
                all[i] = if i < OWN.len() { OWN[i] } else { Items::WANTS[i - OWN.len()] };
                i += 1;
            }
            all
        };
        &ALL
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        self.items.read(packet);
        if let Some((ms, cost)) = combat::down(packet) {
            self.lie(game);
            let left = (ms.max(0) as f32 / 1000.0).min(120.0);
            (self.window, self.asked) = (Some((left, cost)), None);
            game.open_beside(DOWN);
        } else if combat::DOWN[1].matches(packet) {
            self.up(game);
        }
        match combat::read(packet) {
            Some(News::Health { now, .. }) if now > 0 => self.up(game),
            Some(News::Health { .. }) => self.lie(game),
            Some(News::Lives { guid, used, allowed }) if guid == game.me() => self.lives = Some((used, allowed)),
            _ => {}
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        if let Event::Zone(_) = event {
            self.lives = None;
            // The new place has taken the screen and the mode away; the server says it again there.
            if self.down.take().is_some() {
                self.lie(game);
            }
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        let Some(down) = &mut self.down else { return };
        *down += game.dt;
        let long = *down;
        if self.asked.is_some_and(|at| game.time - at > AGAIN_S) {
            self.asked = None;
        }
        match &mut self.window {
            Some((left, _)) => {
                *left -= game.dt;
                // The time is up: the original client asks by itself as well.
                if *left <= 0.0 && self.asked.is_none() {
                    self.ask(game, false);
                }
            }
            None if long > ALONE_S => self.window = Some((30.0, 0)),
            None => return,
        }
        // Not over a window, such as the result of a battle that is lost with this knockout.
        match (game.desk.screens.window().is_some(), game.is_open(DOWN)) {
            (true, true) => game.close(DOWN),
            (false, false) => game.open_beside(DOWN),
            _ => {}
        }
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        let Some((left, cost)) = self.window else { return };
        // In a battle the server names the price 0 and brings the player back where they fell.
        let world = cost > 0;
        let safe = ui.safe();
        let mut rest = safe;
        rest.top(safe.size().y * 0.42);
        let frame = Rect::around(rest.center(), Vec2::new(safe.size().x.min(430.0), 150.0));
        ui.panel(frame);
        let mut body = frame.shrink(14.0);
        ui.line(body.top(28.0), Face::Title, 22.0, GOLD, "You are knocked out", 0.5);
        let line = format!("You get up in {} s.", left.max(0.0).ceil());
        ui.line(body.top(22.0), Face::Body, 15.0, WHITE, &line, 0.5);
        if let Some((used, allowed)) = self.lives.filter(|_| !world) {
            let line = format!("Knocked out {used} of {allowed} times.");
            ui.line(body.top(20.0), Face::Body, 13.0, FAINT, &line, 0.5);
        }
        let mut buttons = body.bottom(ROW);
        if self.asked.is_some() {
            return ui.line(buttons, Face::Body, 15.0, FAINT, "Getting up...", 0.5);
        }
        if world {
            let half = (buttons.size().x - GAP) * 0.5;
            if ui.button(buttons.left(half), "Safe place") {
                self.ask(game, false);
            }
            buttons.left(GAP);
            let rich = i64::from(self.items.coins) >= i64::from(cost);
            if ui.button_if(rich, buttons, &format!("Here: {cost} coins")) {
                self.ask(game, true);
            }
        } else if ui.button_if(self.down.is_some_and(|down| down > ALONE_S), buttons, "Get up") {
            self.ask(game, false);
        }
    }
}
