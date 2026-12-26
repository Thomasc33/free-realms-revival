//! The daily wheel. The server draws and pays the prize; what turns here stops where it says, and says
//! the lines that the client's movie (`game_wheel.gfx`) said.
use crate::{
    feature::Game,
    fonts::Face,
    hud::{Color, GOLD, Rect, WHITE},
    icons::Icon,
    input::Disc,
    ui::{FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{text, wire::portal};
use glam::Vec2;
use std::f32::consts::TAU;

/// (R) How long a turn takes, and how often it goes round before it stops.
const TURN_S: f32 = 4.5;
const ROUNDS: f32 = 5.0;
/// (R) The answer to a start comes within a frame or two.
const START_S: f32 = 5.0;
const MOST: usize = 24;

#[derive(Debug, Clone, Default, PartialEq)]
struct Dial {
    id: i32,
    name: i32,
    about: i32,
    /// The picture of each wedge, as a frame of the movie's sprite.
    wedges: Vec<i32>,
    spins: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum State {
    #[default]
    Ready,
    /// The spin was asked for.
    Asked,
    /// It turns to this wedge, for so many seconds now.
    Turning(usize, f32),
    /// It stands there; the prize is to come.
    Stopped(usize),
}

#[derive(Debug, Clone, PartialEq)]
struct Prize {
    icon: i32,
    count: i32,
    name: i32,
    about: i32,
}

#[derive(Default)]
pub struct Wheel {
    /// Spins left today on all wheels, for the list.
    pub spins: i32,
    run: Option<i32>,
    faces: Vec<Dial>,
    shown: usize,
    state: State,
    prize: Option<Prize>,
    /// Turned so far, in turns.
    angle: f32,
    waited: f32,
    ended: bool,
}

/// (R) What the frames of the movie's wedge sprite show, from a video of the original.
fn wedge(frame: i32) -> (&'static str, Color) {
    const PURPLE: Color = [0.42, 0.25, 0.62, 1.0];
    const GREEN: Color = [0.20, 0.50, 0.32, 1.0];
    const BLUE: Color = [0.16, 0.36, 0.62, 1.0];
    const ORANGE: Color = [0.78, 0.42, 0.14, 1.0];
    match frame {
        1 => ("Ring", PURPLE),
        2 => ("Clothes", BLUE),
        3 => ("Potion", GREEN),
        4 => ("Spin", ORANGE),
        5 => ("Cards", PURPLE),
        6 => ("Grab bag", BLUE),
        7 => ("Sports", GREEN),
        8 => ("Scroll", ORANGE),
        10 => ("Weapon", GREEN),
        13 => ("House", PURPLE),
        15 => ("2 coins", GREEN),
        16 => ("5 coins", BLUE),
        17 => ("10 coins", PURPLE),
        18 => ("20 coins", ORANGE),
        19 => ("30 coins", ORANGE),
        20 => ("40 coins", ORANGE),
        21 => ("50 coins", ORANGE),
        _ => ("Surprise", PURPLE),
    }
}

/// How far the wheel has turned after this share of its time: fast, then slower and slower.
fn eased(share: f32) -> f32 {
    1.0 - (1.0 - share.clamp(0.0, 1.0)).powi(3)
}

impl Wheel {
    /// A message of the wheel's run. True when its window is to be opened.
    pub fn hear(&mut self, game: &Game, packet: &[u8]) -> bool {
        if let Some((spins, _)) = portal::spins(packet) {
            self.spins = spins;
            return false;
        }
        let Some((run, row)) = portal::run(packet) else { return false };
        if portal::OFFERED.matches(packet) && row == portal::WHEEL {
            *self = Self { spins: self.spins, run: Some(run), ..Self::default() };
            game.send(&portal::begin(run));
            game.send(&portal::say(run, "OnConnectMsg"));
            return true;
        }
        if self.run == Some(run) {
            if portal::OVER.matches(packet) {
                (self.run, self.ended) = (None, true);
            } else if let Some(line) = portal::line(packet) {
                self.line(line);
            }
        }
        false
    }

    fn line(&mut self, line: &str) {
        let mut cells = line.split('\t');
        let name = cells.next().unwrap_or_default();
        let cells: Vec<_> = cells.collect();
        let number = |at: usize| cells.get(at).and_then(|cell| cell.parse::<i32>().ok()).unwrap_or(0);
        match name {
            "OnWheelDataMsg" if self.faces.len() < MOST => {
                let frames = cells.get(2).copied().unwrap_or_default().split(' ');
                let wedges = frames.filter_map(|frame| frame.parse().ok()).take(MOST).collect();
                self.faces.push(Dial { id: number(0), name: number(3), about: number(4), wedges, spins: 0 });
            }
            "OnWheelUpdateMsg" => {
                if let Some(face) = self.faces.iter_mut().find(|face| face.id == number(0)) {
                    face.spins = number(1);
                }
            }
            "OnSpinInfoMsg" => {
                let wedges = self.faces.get(self.shown).map_or(1, |face| face.wedges.len()).max(1);
                self.state = State::Turning(usize::try_from(number(0)).unwrap_or(0) % wedges, 0.0);
            }
            "OnRewardInfoMsg" => {
                self.prize = Some(Prize { icon: number(0), count: number(2), name: number(3), about: number(4) });
            }
            _ => {}
        }
    }

    pub fn update(&mut self, game: &Game) {
        self.waited = if self.faces.is_empty() && self.run.is_some() { self.waited + game.dt } else { 0.0 };
        if self.waited > START_S {
            self.leave(game);
            self.ended = true;
        }
        let State::Turning(wedge, since) = self.state else { return };
        let since = since + game.dt;
        let Some(face) = self.faces.get(self.shown) else { return };
        // The wedge comes to stand under the needle, at the top.
        let stop = 1.0 - wedge as f32 / face.wedges.len().max(1) as f32;
        self.angle = eased(since / TURN_S) * (ROUNDS + stop);
        self.state = State::Turning(wedge, since);
        if since >= TURN_S {
            self.state = State::Stopped(wedge);
            if let Some(run) = self.run {
                game.send(&portal::say(run, &format!("OnWheelStopMsg\t{}", face.id)));
            }
        }
    }

    /// Whether the run ended and the window can go; once. A prize is looked at first.
    pub fn over(&mut self) -> bool {
        self.prize.is_none() && std::mem::take(&mut self.ended)
    }

    /// The window is closed. A spin that was paid stays paid.
    pub fn leave(&mut self, game: &Game) {
        if let Some(run) = self.run.take() {
            game.send(&portal::say(run, "FRServer_GameClose"));
        }
        *self = Self { spins: self.spins, ..Self::default() };
    }

    pub fn draw(&mut self, game: &Game, ui: &mut Ui) {
        let name = |id: i32| text(id).unwrap_or_default();
        let title = self.faces.get(self.shown).map(|face| name(face.name)).filter(|name| !name.is_empty());
        let mut body = ui.window(title.as_deref().unwrap_or("Daily Wheel"), Vec2::new(760.0, 520.0));
        let Some(face) = self.faces.get(self.shown).cloned() else {
            return ui.line(body, Face::Body, TEXT, FAINT, "The wheel is coming...", 0.5);
        };
        let round = body.left(body.size().y.min(body.size().x * 0.6));
        body.left(GAP * 2.0);
        self.disc(ui, round, &face);

        let busy = matches!(self.state, State::Asked | State::Turning(..));
        if let Some(prize) = self.prize.clone() {
            ui.line(body.top(30.0), Face::Title, 20.0, GOLD, "You won", 0.0);
            ui.icon(body.top(90.0), &Icon::Set(prize.icon));
            let what = if prize.count > 1 { format!("{} x {}", prize.count, name(prize.name)) } else { name(prize.name) };
            ui.line(body.top(28.0), Face::Bold, 17.0, WHITE, &what, 0.5);
            if ui.button(body.bottom(ROW), "Hooray!") {
                (self.prize, self.state) = (None, State::Ready);
            }
            ui.paragraph(body, FAINT, &name(prize.about));
            return;
        }
        let left = match face.spins {
            1 => "1 spin left".into(),
            more => format!("{more} spins left"),
        };
        ui.line(body.top(28.0), Face::Bold, 17.0, GOLD, &left, 0.0);
        let spin = body.bottom(ROW * 1.3);
        body.bottom(GAP);
        if self.faces.len() > 1 {
            let other = (self.shown + 1) % self.faces.len();
            if ui.button_if(!busy, body.bottom(ROW), &name(self.faces[other].name)) {
                (self.shown, self.state, self.angle) = (other, State::Ready, 0.0);
                if let Some(run) = self.run {
                    game.send(&portal::say(run, &format!("OnChangeWheelRequestMsg\t{}", self.faces[other].id)));
                }
            }
            body.bottom(GAP);
        }
        ui.paragraph(body, WHITE, &name(face.about));
        let ready = self.state == State::Ready && face.spins > 0;
        if ui.button_if(ready, spin, if busy { "..." } else { "Spin!" })
            && let Some(run) = self.run
        {
            self.state = State::Asked;
            game.send(&portal::say(run, &format!("OnWheelSpinRequestMsg\t{}", face.id)));
        }
    }

    fn disc(&self, ui: &mut Ui, place: Rect, face: &Dial) {
        let (middle, radius) = (place.center(), place.size().min_element() * 0.5 - 6.0);
        ui.hud.disc(Disc { center: middle, radius }, [0.95, 0.75, 0.25, 1.0], 0.0);
        ui.hud.disc(Disc { center: middle, radius: radius - 5.0 }, [0.10, 0.08, 0.20, 1.0], 0.0);
        let count = face.wedges.len().max(1) as f32;
        let small = (radius * (TAU / count * 0.5).sin() * 0.72).min(radius * 0.26);
        for (frame, i) in face.wedges.iter().zip(0u16..) {
            let (word, color) = wedge(*frame);
            let turn = (f32::from(i) / count + self.angle) * TAU;
            let at = middle + Vec2::new(turn.sin(), -turn.cos()) * (radius - small - 10.0);
            let won = matches!(self.state, State::Stopped(wedge) if wedge == usize::from(i));
            ui.hud.disc(Disc { center: at, radius: small + 2.0 }, if won { GOLD } else { [1.0, 1.0, 1.0, 0.35] }, 0.0);
            ui.hud.disc(Disc { center: at, radius: small }, color, 0.0);
            let wide = ui.hud.width(Face::Bold, 1.0, word).max(0.1);
            ui.hud.label(at, Face::Bold, (small * 1.8 / wide).min(14.0), WHITE, word);
        }
        ui.hud.disc(Disc { center: middle, radius: radius * 0.2 }, [0.95, 0.75, 0.25, 1.0], 0.0);
        // The needle.
        for i in 0..6u8 {
            let down = f32::from(i) * 3.0;
            ui.hud.disc(Disc { center: Vec2::new(middle.x, middle.y - radius - 4.0 + down), radius: 8.0 - down * 0.45 }, WHITE, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_stops_where_the_server_says() {
        let mut wheel = Wheel { run: Some(1), ..Wheel::default() };
        for line in ["OnWheelDataMsg\t1\t1\t1 2 3 4\t50\t51", "OnWheelUpdateMsg\t1\t2\t0\t0", "OnServerReadyMsg", "OnSpinInfoMsg\t3"] {
            wheel.line(line);
        }
        assert_eq!(wheel.faces, [Dial { id: 1, name: 50, about: 51, wedges: vec![1, 2, 3, 4], spins: 2 }]);
        assert_eq!(wheel.state, State::Turning(3, 0.0));
        wheel.line("OnRewardInfoMsg\t9\t0\t5\t7\t8\t0");
        assert_eq!(wheel.prize, Some(Prize { icon: 9, count: 5, name: 7, about: 8 }));
        // Nonsense stays inside the wheel.
        wheel.line("OnSpinInfoMsg\t-7");
        assert_eq!(wheel.state, State::Turning(0, 0.0));
        wheel.line("OnSpinInfoMsg");
        wheel.line("");
        assert_eq!((eased(0.0), eased(2.0)), (0.0, 1.0));
    }
}
