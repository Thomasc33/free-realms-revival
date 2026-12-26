//! What is known of a battle, and how it goes on between two messages of the server.
use super::{
    BOARD, CAVE,
    helm::{self, Order},
};
use crate::{feature::Game, features::{MOST, challenge::way_round, room}, hud::WHITE, input::Key, stage::On};
use freerealms_net::{
    text,
    wire::ships::{self, Arena, Course, Flag, Line, Model, News, Ship, flag, ready, state},
};
use glam::{Vec2, Vec3};
use std::{collections::HashMap, f32::consts::FRAC_PI_2};

/// (R) The server hears where the ship is this often, and a word it waits for again this often.
const REPORT_S: f32 = 1.0 / 15.0;
const REMIND_S: f32 = 1.0;
/// `speed` times `flight_seconds` of the guns in `ship_combat.json`.
const REACH: f32 = 70.0;
pub(super) const SPLASH_S: f32 = 0.7;

/// Show an effect of the game's own, if there is one.
fn effect(game: &mut Game, id: i32, at: Vec3) -> bool {
    if id > 0 {
        game.cast.effects.play(id, On::Place(at));
    }
    id > 0
}

/// A ship as it is shown.
pub(super) struct Afloat {
    pub ship: Ship,
    /// What its captain last said, moved on since.
    pub at: Vec3,
    velocity: Vec3,
    heading: f32,
    /// Drawn here, on the way to the above.
    pub shown: (Vec3, f32),
    pub health: i32,
    pub flags: u32,
    pub hold: u32,
    pub sinking: f32,
}

#[derive(Clone)]
pub(super) struct Captain {
    pub name: String,
    pub color: [f32; 4],
    pub gold: u32,
    pub score: u32,
    pub kills: u32,
    flag: String,
}

pub(super) struct Ball {
    pub model: i32,
    pub at: Vec3,
    pub velocity: Vec3,
    gravity: f32,
}

pub(super) struct Splash {
    pub at: Vec3,
    pub age: f32,
}

pub(super) struct Pickup {
    pub model: i32,
    pub texture: String,
    pub at: Vec3,
}

/// One battle, from the server's word that it opens to the next place.
pub(super) struct Battle {
    pub arena: Arena,
    pub state: u32,
    /// How long the state has gone on.
    pub since: f32,
    pub course: Course,
    pub held: bool,
    pub ships: HashMap<u64, Afloat>,
    pub captains: HashMap<u64, Captain>,
    pub pickups: HashMap<u32, Pickup>,
    pub balls: HashMap<u32, Ball>,
    pub splashes: Vec<Splash>,
    /// Loaded, on the left and on the right.
    pub guns: (u32, u32),
    /// What there is to choose from in the cave, and the flag chosen there.
    pub choice: (Vec<Model>, Vec<Flag>),
    pub flag: String,
    reported: f32,
    reminded: f32,
    read: bool,
    /// The files of `Models.txt`.
    pub models: HashMap<i32, String>,
    /// The marks that are up.
    pub marks: Vec<String>,
}

impl Battle {
    pub fn new(game: &Game, arena: Arena) -> Self {
        let table = game.cast.library.read_loose("Resources/Models.txt").unwrap_or_default();
        let table = String::from_utf8_lossy(&table);
        let row = |line: &str| {
            let mut cells = line.split('^');
            Some((cells.next()?.parse().ok()?, cells.next()?.to_lowercase()))
        };
        Self {
            arena,
            state: 0,
            since: 0.0,
            course: Course::default(),
            held: false,
            ships: HashMap::new(),
            captains: HashMap::new(),
            pickups: HashMap::new(),
            balls: HashMap::new(),
            splashes: Vec::new(),
            guns: (0, 0),
            choice: Default::default(),
            flag: String::new(),
            reported: 0.0,
            reminded: 0.0,
            read: false,
            models: table.lines().filter_map(row).collect(),
            marks: Vec::new(),
        }
    }

    fn name(&self, guid: u64) -> &str {
        self.captains.get(&guid).map_or("A captain", |captain| &captain.name)
    }

    /// The captains, the richest first.
    pub fn standings(&self) -> Vec<(u64, &Captain)> {
        let mut all: Vec<_> = self.captains.iter().map(|(guid, captain)| (*guid, captain)).collect();
        all.sort_by_key(|(guid, captain)| (std::cmp::Reverse((captain.gold, captain.score)), *guid));
        all
    }

    /// Where the player's gold goes.
    pub fn home(&self, me: u64) -> Option<Vec3> {
        let slot = self.ships.get(&me)?.ship.slot;
        self.arena.docks.get(slot as usize).map(|dock| dock.bank.into())
    }

    pub fn board_read(&mut self) {
        (self.read, self.reminded) = (true, REMIND_S);
    }

    /// The word the server waits for in this state.
    fn word(&self) -> Option<u32> {
        use ready::*;
        match self.state {
            state::WAITING_FOR_CLIENTS => Some(CLIENTS),
            state::WAITING_FOR_ASSETS => Some(CLIENTS | ASSETS),
            state::WAITING_FOR_PHYSICS => Some(CLIENTS | ASSETS | PHYSICS),
            state::GAME_OVER if self.read => Some(CLIENTS | ASSETS | PHYSICS | BOARD_READ),
            _ => None,
        }
    }

    pub fn hear(&mut self, game: &mut Game, news: News) {
        let me = game.me();
        match news {
            News::Arena(_) | News::Hit { .. } | News::Board => {}
            News::State(now) => {
                (self.state, self.since, self.reminded) = (now, 0.0, REMIND_S);
                match now {
                    state::PLAYING => game.say("Gather gold and bring it to your dock!"),
                    state::GAME_OVER => {
                        game.close(CAVE);
                        game.open(BOARD);
                    }
                    state::EXITING => {
                        game.close(CAVE);
                        game.close(BOARD);
                    }
                    _ => {}
                }
            }
            News::Ship(ship) => {
                let (at, heading, health) = (Vec3::from(ship.at), ship.heading, ship.health);
                if ship.guid == me {
                    self.course = Course { at: ship.at, heading, ..Course::default() };
                    self.held = false;
                }
                let (velocity, shown) = (Vec3::ZERO, (at, heading));
                let afloat = Afloat { ship: *ship, at, velocity, heading, shown, health, flags: 0, hold: 0, sinking: 0.0 };
                if room(&self.ships, &afloat.ship.guid) {
                    self.ships.insert(afloat.ship.guid, afloat);
                }
            }
            News::Gone(guid) => _ = self.ships.remove(&guid),
            News::Placed { guid, at, heading } => {
                if guid == me {
                    self.course = Course { at, heading, ..Course::default() };
                    self.held = true;
                }
                if let Some(ship) = self.ships.get_mut(&guid) {
                    (ship.at, ship.heading, ship.velocity) = (at.into(), heading, Vec3::ZERO);
                    ship.shown = (at.into(), heading);
                }
            }
            // The own ship is where this app sailed it.
            News::Sailed { guid, at, heading, velocity } => {
                if let Some(ship) = self.ships.get_mut(&guid).filter(|_| guid != me) {
                    (ship.at, ship.heading, ship.velocity) = (at.into(), heading, velocity.into());
                }
            }
            News::Condition { guid, flags, health, hold } => {
                if guid == me {
                    self.held = flags & (flag::HELD | flag::SINKING) != 0;
                }
                if let Some(ship) = self.ships.get_mut(&guid) {
                    let sinks = flags & !ship.flags & flag::SINKING != 0;
                    (ship.flags, ship.health, ship.hold) = (flags, health, hold);
                    let at = ship.shown.0;
                    if sinks {
                        effect(game, self.arena.sinks, at);
                    }
                }
            }
            News::Player(told) => self.introduce(told),
            News::Pickup { id, at, model, texture } => {
                if room(&self.pickups, &id) {
                    self.pickups.insert(id, Pickup { model, texture, at: at.into() });
                }
            }
            News::PickupGone { id } => _ = self.pickups.remove(&id),
            News::Shot { id, model, at, velocity, gravity } => {
                if room(&self.balls, &id) {
                    effect(game, self.arena.fires, at.into());
                    self.balls.insert(id, Ball { model, at: at.into(), velocity: velocity.into(), gravity });
                }
            }
            News::ShotGone { id, effect: hit, at } => {
                self.balls.remove(&id);
                // The ring is only for a hit without an effect of its own.
                if !effect(game, hit, at.into()) && self.splashes.len() < MOST {
                    self.splashes.push(Splash { at: at.into(), age: 0.0 });
                }
            }
            News::Guns { left, right } => self.guns = (left, right),
            News::Says { line, first, second } => {
                let (first, other) = (self.name(first), self.name(second));
                let line = match line {
                    Line::Sunk(streak) if streak > 1 => format!("{first} has sunk {other}, {streak} in a row!"),
                    Line::Sunk(_) => format!("{first} has sunk {other}!"),
                    Line::Collected(gold) => format!("{first} has collected {gold} gold."),
                    Line::Scored(gold) => format!("{first} has brought home {gold} gold!"),
                    Line::Fast => "Fair wind: your ship is faster!".into(),
                    Line::RapidFire => "Your guns load faster!".into(),
                    Line::ChooseShip => {
                        self.flag = self.captains.get(&me).map(|captain| captain.flag.clone()).unwrap_or_default();
                        return game.open_beside(CAVE);
                    }
                };
                game.say(line);
            }
        }
    }

    fn introduce(&mut self, told: ships::Player) {
        if !room(&self.captains, &told.guid) {
            return;
        }
        let captain = self.captains.entry(told.guid).or_insert_with(|| Captain {
            name: "A captain".into(),
            color: WHITE,
            gold: 0,
            score: 0,
            kills: 0,
            flag: String::new(),
        });
        if let Some((gold, score)) = told.gold {
            (captain.gold, captain.score) = (gold, score);
        }
        captain.kills = told.kills.unwrap_or(captain.kills);
        if let Some(flag) = told.flag {
            captain.flag = flag;
        }
        if let Some((name, id, color)) = told.name {
            let name = if name.is_empty() { text(id) } else { Some(name) };
            captain.name = name.unwrap_or_else(|| "A captain".into());
            let [_, r, g, b] = color.to_be_bytes().map(|byte| f32::from(byte) / 255.0);
            captain.color = [r, g, b, 1.0];
        }
        if let Some(choice) = told.choice {
            self.choice = choice;
        }
    }

    /// Sail the own ship and tell the server.
    fn sail(&mut self, game: &mut Game) {
        let me = game.me();
        let Some(own) = self.ships.get(&me) else { return };
        let playing = self.state == state::PLAYING;
        if playing && !self.held {
            let stick = game.input.walk();
            let (sin, cos) = game.desk.follow.yaw.sin_cos();
            let way = Vec2::new(cos, sin) * stick.y + Vec2::new(-sin, cos) * stick.x;
            let steered = game.mine() && stick.length() > 0.01;
            let order = steered.then(|| Order { heading: way.x.atan2(way.y), sail: stick.length() });
            // Just over the water, from the middle of the ship to its bow.
            let from = Vec3::from(self.course.at) + Vec3::Y;
            let free = |way: f32, reach: f32| game.free(from, Vec3::new(way.sin(), 0.0, way.cos()), reach);
            // A long stall is not sailed through: the server would think it too fast.
            helm::sail(&mut self.course, order, &own.ship, own.flags & flag::FAST != 0, game.dt.min(0.1), free);
        } else {
            (self.course.speed, self.course.turning, self.course.throttle) = (0.0, 0.0, 0.0);
        }
        self.reported += game.dt;
        // The server lets the ship go when it first hears of it in the battle.
        if playing && self.reported >= REPORT_S {
            self.reported = 0.0;
            game.send(&ships::sailed(me, (game.time * 1000.0) as u64, &self.course));
        }
        // The land around is loaded where the player is. Put there anew each time, as the app lets
        // the player walk, and so fall, while a window is open.
        game.player.put(self.course.at.into(), FRAC_PI_2 - self.course.heading);
    }

    /// Home with gold, to the nearest treasure without.
    pub fn goal(&self, me: u64) -> Option<Vec3> {
        let ship = self.ships.get(&me)?;
        if ship.hold > 0 {
            return self.home(me);
        }
        let near = |a: &Vec3, b: &Vec3| a.distance(ship.at).total_cmp(&b.distance(ship.at));
        self.pickups.values().map(|pickup| pickup.at).min_by(near)
    }

    /// A test's captain: the camera looks where the ship should go, and the stick is pushed forward.
    pub fn play_alone(&mut self, game: &mut Game, to_cave: bool) {
        const LOOKOUT: f32 = 45.0;
        let me = game.me();
        let sails = self.state == state::PLAYING;
        game.input.key(Key::Forward, sails);
        let own = self.ships.get(&me).and_then(|own| self.arena.docks.get(own.ship.slot as usize));
        let goal = if to_cave { own.map(|dock| dock.cave.into()) } else { self.goal(me) };
        let Some(goal) = goal.filter(|_| sails) else { return };
        let from = Vec3::from(self.course.at) + Vec3::Y;
        game.desk.follow.yaw = way_round(game, from, goal, LOOKOUT);
        if let Some(side) = self.target(me).filter(|_| self.guns != (0, 0)) {
            game.send(&ships::fire(side));
        }
    }

    pub fn update(&mut self, game: &mut Game) {
        self.since += game.dt;
        self.reminded += game.dt;
        if let Some(word) = self.word().filter(|_| self.reminded >= REMIND_S) {
            self.reminded = 0.0;
            game.send(&ships::report(word));
        }
        self.sail(game);
        let (dt, me) = (game.dt.min(0.25), game.me());
        for (guid, ship) in &mut self.ships {
            if *guid == me {
                (ship.at, ship.heading) = (self.course.at.into(), self.course.heading);
                ship.shown = (ship.at, ship.heading);
            } else {
                ship.at += ship.velocity * dt;
                let share = (dt * 6.0).min(1.0);
                ship.shown.0 = (ship.shown.0 + ship.velocity * dt).lerp(ship.at, share);
                ship.shown.1 += helm::turn(ship.shown.1, ship.heading) * share;
            }
            let sinks = ship.flags & flag::SINKING != 0;
            ship.sinking = if sinks { ship.sinking + dt } else { 0.0 };
        }
        for ball in self.balls.values_mut() {
            ball.velocity.y -= ball.gravity * dt;
            ball.at += ball.velocity * dt;
        }
        // The server tells where each ball ends; one it forgot falls into the sea.
        self.balls.retain(|_, ball| ball.at.y > self.arena.water - 5.0);
        self.splashes.retain_mut(|splash| {
            splash.age += dt;
            splash.age < SPLASH_S
        });
        self.look(game);
        self.show(game);
    }

    /// The side whose guns reach somebody now.
    pub fn target(&self, me: u64) -> Option<u32> {
        let others = self.ships.iter().filter(|(guid, ship)| **guid != me && ship.flags & flag::SINKING == 0);
        let reached = others.filter_map(|(_, ship)| {
            let side = helm::bears(self.course.at, self.course.heading, ship.at.to_array(), REACH)?;
            Some((ship.at.distance_squared(self.course.at.into()), side))
        });
        reached.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, side)| side)
    }
}
