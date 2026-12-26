//! The minigames that are Flash movies, and the windows that all games share ([`lifecycle`]).
//!
//! The server owns every one of these games. It says when the movie begins (26/12), and from then on
//! the two say lines of text to each other (39/14). Here the original movie of that game ([`files`]) is
//! played from the player's packs, and [`host`] does for it what the client did.
use crate::{
    feature::{Feature, Game},
    input::{Mode, Phase, Screen},
    ui::Ui,
};
use freerealms_net::{
    Event,
    wire::{
        Op,
        minigame::{self, News},
        portal,
    },
};
use glam::Vec2;

mod arcade;
mod files;
mod hands;
mod host;
pub mod lifecycle;
mod three;

use host::{Host, Wish};
use lifecycle::{LEAVE, Lifecycle};

const BOARD: &str = "board";
const HELP: &str = "help";
const NOTICE: &str = "notice";
/// `open movie.play-400` in a test script plays that activity.
const PLAY: &str = "play-";
/// `open movie.craft-44` makes that recipe, beside a station of its kind.
const CRAFT: &str = "craft-";
/// `open movie.auto` lets a test play the game on the screen with a finger of its own, or stops it.
const AUTO: &str = "auto";
const FINGER: u64 = 1 << 41;

#[derive(Default)]
pub struct Movie {
    life: Lifecycle,
    host: Option<Host>,
    /// The run that the movie plays.
    key: Option<i32>,
    /// The movie's file.
    name: &'static str,
    auto: Option<Auto>,
    known: host::Known,
}

/// A test's finger: where it goes next, from the last to the first.
#[derive(Default)]
struct Auto {
    way: Vec<Vec2>,
    down: Option<Vec2>,
    holds: bool,
    rest: f32,
}

impl Auto {
    /// (R) A move of the finger takes this long, and so does the look at the board before the next.
    const STEP_S: f32 = 0.05;
    const LOOK_S: f32 = 0.2;

    fn play(&mut self, game: &mut Game, screen: &Screen, movie: &str, host: &mut Host) {
        self.rest -= game.dt;
        if self.rest > 0.0 {
            return;
        }
        self.rest = Self::STEP_S;
        let mut step = self.way.pop();
        if step.is_none() && (self.holds || self.down.is_none()) {
            let next = hands::next(movie, host.film());
            self.holds = matches!(next, Some(hands::Do::Hold(_)));
            match next {
                Some(hands::Do::Hold(at)) => step = Some(at),
                Some(hands::Do::Way(mut way)) if self.down.is_none() => {
                    way.reverse();
                    (self.way, self.rest) = (way, Self::LOOK_S);
                    return;
                }
                _ => {}
            }
        }
        let (phase, at) = match (self.down, step) {
            (None, None) => {
                self.rest = Self::LOOK_S;
                return;
            }
            (None, Some(at)) => (Phase::Down, at),
            (Some(_), Some(at)) => (Phase::Move, at),
            (Some(at), None) => (Phase::Up, at),
        };
        self.down = (phase != Phase::Up).then_some(at);
        game.input.touch(screen, FINGER, phase, at);
    }
}

impl Movie {
    /// The movie of the game that was started.
    fn open(&mut self, game: &mut Game) {
        // A battle and a race are played in the world, whatever movie the server names for them.
        let Some(number) = self.life.game() else { return };
        // The server may name it twice; the round that is going on stays.
        if self.host.is_some() && self.key == self.life.playing() {
            return;
        }
        self.close_board(game);
        let Some(name) = files::movie(number) else {
            return self.fail(game, &format!("game {number} has no movie"));
        };
        let player = game.person(game.me()).map_or_else(String::new, |person| person.actor.name.clone());
        match Host::open(&game.cast.library, name, self.life.title(), &player) {
            Ok(host) => {
                (self.host, self.key, self.name) = (Some(host), self.life.playing(), name);
                game.take(Mode::Board);
                game.open(BOARD);
            }
            Err(error) => self.fail(game, &error),
        }
    }

    /// The movie cannot go on: tell the player, and leave the game as its Quit button does.
    fn fail(&mut self, game: &mut Game, why: &str) {
        log::warn!("{}: {why}", self.life.title());
        game.say("Sorry, this game cannot go on. You are back in the world.");
        self.life.give_up(game);
        self.close_board(game);
    }

    fn obey(&mut self, game: &mut Game, wishes: Vec<Wish>) {
        for wish in wishes {
            match wish {
                Wish::Say(line) => {
                    if let Some(key) = self.life.playing() {
                        game.send(&minigame::say(key, &line));
                    }
                }
                Wish::Leave => game.open(LEAVE),
                Wish::Help => game.open(HELP),
                Wish::Notice => game.open(NOTICE),
                Wish::Close => {
                    game.close(HELP);
                    game.close(NOTICE);
                }
            }
        }
    }

    fn close_board(&mut self, game: &mut Game) {
        if let Some(mut host) = self.host.take() {
            host.end(&mut game.cast.sound);
            for screen in [HELP, NOTICE, BOARD] {
                game.close(screen);
            }
            game.leave();
        }
    }
}

impl Feature for Movie {
    fn name(&self) -> &'static str {
        "movie"
    }

    fn wants(&self) -> &'static [Op] {
        use minigame::*;
        &[RUNS, GOALS, MOVIE, BATTLE_CARD, BATTLE_STARTED, BATTLE_ENDED]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        let Some(news) = minigame::news(packet) else { return };
        match news {
            News::Movie(_) => self.open(game),
            News::Say(key, line) => {
                if self.life.playing() == Some(key)
                    && let Some(host) = &mut self.host
                {
                    host.hear(&line);
                }
            }
            news => self.life.hear(game, news),
        }
        if self.life.playing().is_none() {
            self.close_board(game);
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        if let Event::Zone(_) = event {
            // A movie never took the player to another place, so its run is over.
            if self.host.is_some() {
                self.life.give_up(game);
                self.close_board(game);
            }
            self.life.moved(game);
        }
    }

    fn reset(&mut self) {
        *self = Self { known: std::mem::take(&mut self.known), ..Self::default() };
    }

    /// A movie's clock is the clock on the wall, so it stands still until the player is back and says so.
    fn hidden(&mut self, game: &mut Game) {
        if let Some(host) = &mut self.host
            && ![LEAVE, HELP, NOTICE].iter().any(|screen| game.is_open(screen))
        {
            host.pause(true);
            game.open(LEAVE);
        }
    }

    fn update(&mut self, game: &mut Game) {
        self.life.update(game);
        game.desk.goals = self.life.has_goals();
        if self.life.playing().is_none() {
            return self.close_board(game);
        }
        // A test's finger reads no lessons; some games show one before each part.
        if self.auto.is_some() && game.is_open(HELP) {
            game.close(HELP);
        }
        if let Some(host) = &mut self.host {
            let library = game.cast.library.clone();
            let wishes = host.update(game.dt, &library, &mut game.cast.sound, &mut self.known);
            let stopped = host.film().stopped();
            self.obey(game, wishes);
            if let Some(why) = stopped {
                self.fail(game, &format!("the movie stopped, {why:?}"));
            }
        }
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        if self.host.is_none() {
            self.life.hud(game, ui);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if matches!(screen, BOARD | HELP | NOTICE) {
            let Some(host) = &mut self.host else { return game.close(screen) };
            let library = game.cast.library.clone();
            if screen == BOARD {
                let (leave, wishes) = host.draw(ui, &library, |ui, side| self.life.goals(ui, side));
                // Chains add time to a harvest, so a finger that never rests would never see its end.
                if let Some(auto) = &mut self.auto
                    && (auto.down.is_some() || !self.life.met())
                {
                    auto.play(game, &ui.screen, self.name, host);
                }
                if leave {
                    host.pause(true);
                    game.open(LEAVE);
                }
                self.obey(game, wishes);
            } else if if screen == HELP { host.draw_help(ui) } else { host.draw_notice(ui) } {
                game.close(screen);
            }
        } else if screen == AUTO {
            self.auto = (game.desk.testing && self.auto.is_none()).then(Auto::default);
            game.close(screen);
        } else if let Some(row) = screen.strip_prefix(PLAY) {
            if let Some(row) = row.parse().ok().filter(|_| game.desk.testing) {
                game.send(&portal::play(row));
            }
            game.close(screen);
        } else if let Some(recipe) = screen.strip_prefix(CRAFT) {
            if let Some(recipe) = recipe.parse().ok().filter(|_| game.desk.testing) {
                game.send(&minigame::craft(recipe));
            }
            game.close(screen);
        } else {
            self.life.screen(game, screen, ui);
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        let Some(host) = self.host.as_mut().filter(|_| !game.is_open(screen)) else {
            return self.life.closed(game, screen);
        };
        match screen {
            HELP => host.help_closed(),
            NOTICE => host.notice_closed(),
            LEAVE => host.pause(false),
            // Going back from a game asks first; the board stays under the question.
            BOARD => {
                host.pause(true);
                game.open(BOARD);
                game.open(LEAVE);
            }
            _ => self.life.closed(game, screen),
        }
    }
}
