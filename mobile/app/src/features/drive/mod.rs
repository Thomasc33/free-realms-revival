//! Kart races and demolition derbies: the player's car, everybody else's, the touch controls and the
//! windows before and after.
mod driver;
mod feel;
mod garage;
mod map;
mod vehicle;

use crate::{
    feature::{Entry, Feature, Game},
    features::movie::lifecycle::leaving,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    input::{Disc, Mode, STICK_RADIUS},
    library::guarded,
    stage::{On, Shape},
    ui::{Edge, FAINT, GAP, ROW, Ui},
};
use fr_driving::{
    car::{Car, Controls, Event as Happened},
    derby::{self, Derby},
    pilot::{Pilot, Ram},
    race::{self, Race, Thing},
    world::World,
};
use freerealms_net::{
    Event, text,
    wire::{Op, derby as derby_wire, garage as garage_wire, items::Items, kart, portal, server::derby::PickupKind},
};
use glam::{Vec2, Vec3};
use std::{
    collections::HashMap,
    f32::consts::FRAC_PI_2,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use driver::{Driver, Felt};
use feel::Feel;
use garage::Garage;
use vehicle::{Body, Chase};

/// What can be played: the row of the Games window (`activity_catalogue.json` of the server), its
/// name and its picture. A list until the Games window lists what the server offers.
const PLACES: [(u32, i32, i32); 8] = [
    (62, 17958, 9870),
    (63, 37933, 9872),
    (64, 37934, 9868),
    (228, 3606, 9870),
    (231, 401623, 20991),
    (65, 37938, 9869),
    (67, 31328, 9871),
    (68, 37940, 9867),
];
/// (R) Seconds in which the server opens a race, or refuses without a word.
const OPENS: f32 = 10.0;
/// (R) Seconds until the end of a derby that the player left is asked for again.
const CLOSES: f32 = 3.0;
/// Seconds after which the server counts no checkpoint any more (`max_race_ms` of all tracks).
const LONGEST_RACE: f32 = 600.0;
/// (R) How fast a held key turns the wheel, as the original's ramp.
const KEY_TURN: f32 = 4.0;

/// The window in place of a track that cannot be loaded.
const BROKEN: &str = "broken";

enum Match {
    Race(Box<Race>),
    Derby(Box<Derby>),
}

impl Match {
    fn car(&self) -> Option<&Car> {
        match self {
            Self::Race(race) => race.car.as_ref(),
            Self::Derby(derby) => derby.car.as_ref(),
        }
    }

    fn over(&self) -> bool {
        match self {
            Self::Race(race) => race.stage == race::Stage::Done,
            Self::Derby(derby) => derby.stage == derby::Stage::Done,
        }
    }

    fn waiting_for_start(&self) -> bool {
        match self {
            Self::Race(race) => race.waiting_for_start(),
            Self::Derby(derby) => derby.waiting_for_start(),
        }
    }

    fn update(&mut self, dt: f32, controls: &Controls, world: Option<&World>, send: &mut Vec<Vec<u8>>) {
        match self {
            Self::Race(race) => race.update(dt, controls, world, send),
            Self::Derby(derby) => derby.update(dt, controls, world, send),
        }
    }
}

/// The track of the present zone, or how its loading goes.
#[derive(Default)]
enum Ground {
    #[default]
    None,
    Loading(Receiver<Option<World>>),
    Here(World),
    /// Reading its files stopped with a panic, or there is nothing to drive on.
    Broken,
}

impl Ground {
    fn load(read: impl FnOnce() -> World + Send + 'static) -> Self {
        let (done, loaded) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(guarded(|| Ok(read())).ok());
        });
        Self::Loading(loaded)
    }

    /// Whether the loading has just come to its end, one way or the other.
    fn arrives(&mut self) -> bool {
        let Self::Loading(loaded) = self else { return false };
        *self = match loaded.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(Some(world)) if world.triangles() > 0 => Self::Here(world),
            Ok(_) | Err(TryRecvError::Disconnected) => Self::Broken,
        };
        true
    }
}

pub struct Drive {
    game: Option<Match>,
    ground: Ground,
    /// The offer of a derby can come before its arena.
    offered: Option<i32>,
    /// Asked for a race, this many seconds ago.
    asked: Option<f32>,
    bodies: HashMap<u64, Body>,
    /// Who sits in the cars; the player is 0, as among the bodies.
    drivers: HashMap<u64, Driver>,
    /// The player's own body, a row of `Models.txt`.
    model: i32,
    names: HashMap<u64, String>,
    chase: Chase,
    feel: Feel,
    garage: Garage,
    /// What the touch buttons said in the last frame.
    gas: bool,
    brake: bool,
    boost: bool,
    wheel: f32,
    /// Drive without the gas button.
    automatic: bool,
    /// Steer by tilting the device, when no thumb steers.
    tilt: bool,
    shown: Vec<String>,
    /// Words in the middle of the screen, and the seconds they still show.
    big: Option<(String, f32)>,
    left: bool,
    /// Seconds until a derby that was left is closed again, see [`Drive::close_left`].
    closes: f32,
    /// A finger is on the button for the item.
    item_down: bool,
    /// Drives by itself, in a test only: the way from the grid, the lap, and into others.
    pilot: Option<Robot>,
}

struct Robot {
    approach: Option<Pilot>,
    lap: Pilot,
    ram: Ram,
}

impl Robot {
    /// For a script: `FR_DRIVE_LINE` names a file with the places of a lap, `x y z` in each line, after the
    /// way there from the grid and an empty line.
    fn new() -> Option<Self> {
        let file = std::fs::read_to_string(std::env::var_os("FR_DRIVE_LINE")?).ok()?;
        let place = |line: &str| {
            let v: Vec<f32> = line.split_whitespace().filter_map(|n| n.parse().ok()).collect();
            Some(Vec3::from(<[f32; 3]>::try_from(v).ok()?))
        };
        let (approach, lap) = file.split_once("\n\n")?;
        let [approach, lap] = [approach, lap].map(|part| part.lines().filter_map(place).collect::<Vec<_>>());
        (lap.len() > 2).then(|| Self {
            approach: (approach.len() > 1).then(|| Pilot::new(&approach, false, 20.0)),
            lap: Pilot::new(&lap, true, 20.0),
            ram: Ram::default(),
        })
    }

    fn drive(&mut self, playing: &Match, world: &World, dt: f32) -> Option<Controls> {
        let car = playing.car()?;
        let here = car.pose().position;
        if let Match::Derby(derby) = playing {
            let places = derby.rivals.values().map(|rival| rival.pose().position);
            let near = places.min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))?;
            return Some(self.ram.drive(car, near, dt));
        }
        if self.approach.as_ref().is_some_and(Pilot::finished) {
            self.approach = None;
            self.lap.start_near(here);
        }
        Some(self.approach.as_mut().unwrap_or(&mut self.lap).drive(car, world, dt))
    }
}

impl Default for Drive {
    fn default() -> Self {
        Self {
            game: None,
            ground: Ground::None,
            offered: None,
            asked: None,
            bodies: HashMap::new(),
            drivers: HashMap::new(),
            model: 0,
            names: HashMap::new(),
            chase: Chase::default(),
            feel: Feel::default(),
            garage: Garage::default(),
            gas: false,
            brake: false,
            boost: false,
            wheel: 0.0,
            automatic: true,
            tilt: false,
            shown: Vec::new(),
            big: None,
            item_down: false,
            left: false,
            closes: 0.0,
            pilot: None,
        }
    }
}

fn send(game: &Game, messages: Vec<Vec<u8>>) {
    messages.iter().for_each(|message| game.send(message));
}

/// (R) How far the wheel is turned when the device is held like this: down towards its right edge
/// steers right, however far the device leans back.
fn tilted(down: Vec3) -> f32 {
    /// Degrees that do nothing, and those of the whole wheel.
    const STILL: f32 = 2.5;
    const FULL: f32 = 28.0;
    let angle = down.x.atan2(down.y.hypot(down.z)).to_degrees();
    angle.signum() * ((angle.abs() - STILL) / (FULL - STILL)).clamp(0.0, 1.0)
}

fn clock(seconds: Option<f32>) -> String {
    seconds.map_or("-".into(), |s| format!("{}:{:04.1}", (s / 60.0) as u32, s % 60.0))
}

fn ordinal(place: u32) -> String {
    let end = match place {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    };
    format!("{place}{end}")
}

impl Drive {
    /// Take the place over when it is a track or an arena.
    fn enter(&mut self, game: &mut Game, zone: &str) {
        self.feel.only(game, &[]);
        let garage = std::mem::take(&mut self.garage);
        *self = Self {
            automatic: self.automatic,
            tilt: self.tilt,
            model: self.model,
            offered: self.offered.take(),
            garage,
            ..Self::default()
        };
        self.garage.enter(game, zone);
        let me = game.me();
        if zone.contains("_kt_track") {
            self.game = Some(Match::Race(Box::new(Race::new(me))));
        } else if zone.contains("_dm_arena") {
            self.game = self.offered.map(|instance| Match::Derby(Box::new(Derby::new(me, instance))));
        } else {
            self.offered = None;
            return;
        }
        self.load(game, zone);
        self.pilot = game.desk.testing.then(Robot::new).flatten();
        game.take(Mode::Drive);
        game.desk.show_me = false;
    }

    fn load(&mut self, game: &Game, zone: &str) {
        let (library, zone) = (game.cast.library.clone(), zone.to_owned());
        self.ground = Ground::load(move || {
            let (world, failures) = World::load(&library.packs, &zone);
            failures.iter().for_each(|(what, error)| library.failed(what, error));
            world
        });
    }

    fn controls(&mut self, game: &Game) -> Controls {
        if !game.mine() || self.left {
            (self.gas, self.brake, self.boost, self.wheel) = (false, false, false, 0.0);
            return Controls::default();
        }
        let walk = game.input.walk();
        let steer = if let Some((_, thumb)) = game.input.stick() {
            // The middle of the stick is soft, so that a thumb can hold a line.
            let push = (thumb.x / STICK_RADIUS).clamp(-1.0, 1.0);
            self.wheel = push * push.abs().sqrt();
            self.wheel
        } else if let (true, Some(down), 0.0) = (self.tilt, game.input.tilt.down, walk.x) {
            self.wheel = tilted(down);
            self.wheel
        } else {
            let wanted = if walk.x == 0.0 { 0.0 } else { walk.x.signum() };
            let most = KEY_TURN * game.dt;
            // Letting go is quicker than turning, as in the original.
            self.wheel = if wanted == 0.0 { 0.0 } else { self.wheel + (wanted - self.wheel).clamp(-most, most) };
            self.wheel
        };
        let keys = game.input.stick().is_none();
        let brake = self.brake || keys && walk.y < 0.0;
        let gas = self.gas || keys && walk.y > 0.0 || self.automatic && !brake;
        Controls { gas: f32::from(u8::from(gas)), brake: f32::from(u8::from(brake)), steer, boost: self.boost }
    }

    /// Everything of the match that stands in the world.
    fn draw(&mut self, game: &mut Game) {
        let mut things = Vec::new();
        let (car, rivals): (_, Vec<_>) = match &self.game {
            Some(Match::Race(race)) => {
                for ((thing, id), at) in &race.things {
                    let model = match thing {
                        Thing::Box => BOX,
                        Thing::Missile => MISSILE,
                        Thing::Mine => MINE,
                        // Its effect shows it.
                        Thing::Explosion => continue,
                    };
                    let turn = if *thing == Thing::Box { game.time * 1.5 } else { 0.0 };
                    let name = format!("{thing:?}{id}");
                    let shape = Shape::Model { file: model.into(), yaw: turn, scale: 1.0 };
                    things.push((name, *at, shape));
                }
                (race.car.as_ref(), race.rivals.values().collect())
            }
            Some(Match::Derby(derby)) => {
                for (id, at) in &derby.power_ups {
                    let shape = Shape::Model { file: BOX.into(), yaw: game.time * 1.5, scale: 1.0 };
                    things.push((format!("Power{id}"), *at, shape));
                }
                (derby.car.as_ref(), derby.rivals.values().collect())
            }
            None => return,
        };
        if let Some(car) = car {
            let body = self.bodies.entry(0).or_insert_with(|| Body::new("me".into(), car.spec()));
            body.put_own(game, car);
            if let Ground::Here(world) = &self.ground {
                self.chase.shoot(game, car, world);
            }
            let feet = car.drawn().position;
            game.player.put(feet, FRAC_PI_2 - car.pose().heading());
            let shield = [PickupKind::Shield];
            let (power_ups, health): (&[_], _) = match &self.game {
                Some(Match::Derby(derby)) => (&derby.active, Some(derby.own_score().health)),
                Some(Match::Race(race)) if race.shield => (&shield, None),
                _ => (&[], None),
            };
            self.feel.own(game, car, power_ups, health);
            // The front wheels turn the other way round.
            let steer = -car.look().front / car.spec().wheel_angle.max(1e-3);
            let felt = Felt { velocity: car.velocity(), steer, boosting: car.boosting(), out: health == Some(0) };
            let fairy = (game.cast.is_fairy(self.model), 1.0);
            self.drivers.entry(0).or_default().ride(game, On::Me, fairy, car.spec(), &car.drawn(), &felt);
            game.desk.show_me = true;
        }
        let there: Vec<_> = rivals.iter().map(|rival| rival.guid).chain([game.me()]).collect();
        self.feel.only(game, &there);
        for rival in &rivals {
            let health = match &self.game {
                Some(Match::Derby(derby)) => derby.scores.get(&rival.guid).map(|score| score.health),
                _ => None,
            };
            self.feel.rival(game, rival, health);
            let new = || Body::new(format!("car{:x}", rival.guid), &rival.spec);
            self.bodies.entry(rival.guid).or_insert_with(new).put_rival(game, rival);
            // The server sends the drivers as actors that stand on the grid.
            let Some(actor) = game.person(rival.guid).map(|person| &person.actor) else { continue };
            let body = (game.cast.is_fairy(actor.model), actor.scale);
            if !actor.name.is_empty() && !self.names.contains_key(&rival.guid) {
                self.names.insert(rival.guid, actor.shown());
            }
            let felt = Felt { velocity: rival.velocity(), steer: rival.steer, boosting: rival.boosting, out: health == Some(0) };
            let driver = self.drivers.entry(rival.guid).or_default();
            driver.ride(game, On::Actor(rival.guid), body, &rival.spec, &rival.pose(), &felt);
        }
        self.bodies.retain(|guid, body| {
            let there = *guid == 0 || rivals.iter().any(|rival| rival.guid == *guid);
            if !there {
                body.remove(game);
                // Without a car they would stand on the track.
                game.cast.remove(*guid);
                self.drivers.remove(guid);
            }
            there
        });
        let names: Vec<_> = things.iter().map(|(name, ..)| name.clone()).collect();
        for gone in self.shown.iter().filter(|name| !names.contains(name)) {
            game.unmark(gone.clone());
        }
        self.shown = names;
        for (name, at, shape) in things {
            game.mark(name, On::Place(at), shape);
        }
    }

    fn news(&mut self, game: &mut Game) {
        let here = self.game.as_ref().and_then(Match::car).map(|car| (car.pose().position, car.spec().clone()));
        let mut big = |words: String, seconds: f32| self.big = Some((words, seconds));
        let count = |count: u32| if count == 0 { "GO!".to_owned() } else { count.to_string() };
        match &mut self.game {
            Some(Match::Race(race)) => {
                let laps = race.own_standing().laps;
                for news in race.news.drain(..) {
                    if news == race::News::NotOut {
                        self.left = false;
                        game.say("Nobody answers yet. If you are not back in a moment, press Quit again.");
                    }
                    match news {
                        race::News::Count(n) => feel::count(game, n),
                        race::News::Got(_) => feel::say(game, "Vehicle_Pickup_Hit"),
                        race::News::Used(item) => feel::used(game, item),
                        race::News::Blast { mine, at } => feel::blast(game, mine, at),
                        race::News::Lap(done) if done >= laps => feel::say(game, "Vehicle_Finish_Place"),
                        race::News::Lap(done) if done + 1 == laps => feel::say(game, "Vehicle_Last_Lap"),
                        race::News::Lap(_) => feel::say(game, "Vehicle_Lap_Complete"),
                        race::News::Car(event) => feel::car(game, here.as_ref(), event),
                        race::News::Struck | race::News::NotOut => {}
                    }
                    match news {
                        race::News::Count(n) => big(count(n), 1.2),
                        race::News::Lap(done) if done >= laps => big("FINISH!".into(), 3.0),
                        race::News::Lap(done) if done + 1 == laps => big("LAST LAP".into(), 2.0),
                        race::News::Lap(done) => big(format!("LAP {}", done + 1), 2.0),
                        race::News::Struck => big("HIT!".into(), 1.0),
                        race::News::Car(Happened::Out) => big("OFF THE TRACK".into(), 1.5),
                        race::News::Car(Happened::Stuck) => big("STUCK? BACK YOU GO".into(), 1.5),
                        _ => {}
                    }
                }
            }
            Some(Match::Derby(derby)) => {
                for news in derby.news.drain(..) {
                    match news {
                        derby::News::Count(n) => feel::count(game, n),
                        derby::News::Got(kind) => feel::power_up(game, kind),
                        derby::News::KnockedOut(who) => feel::glow_once(game, who, feel::DEATH, "Vehicle_Despawn"),
                        derby::News::Reset(who) => feel::glow_once(game, who, feel::SPAWN, "Vehicle_Spawn"),
                        derby::News::Car(event) => feel::car(game, here.as_ref(), event),
                    }
                    match news {
                        derby::News::Count(n) => big(count(n), 1.2),
                        derby::News::KnockedOut(who) if who == game.me() => big("KNOCKED OUT!".into(), 3.0),
                        derby::News::Got(kind) => big(power(kind).into(), 1.5),
                        derby::News::Car(Happened::Stuck) => big("STUCK? BACK YOU GO".into(), 1.5),
                        _ => {}
                    }
                }
            }
            None => {}
        }
        if let Some((_, left)) = &mut self.big {
            *left -= game.dt;
            if *left <= 0.0 {
                self.big = None;
            }
        }
    }

    fn use_item(&self, game: &Game) {
        if let Some(Match::Race(race)) = &self.game {
            let mut out = Vec::new();
            race.use_item(&mut out);
            send(game, out);
        }
    }

    fn leave(&mut self, game: &mut Game) {
        let mut out = Vec::new();
        match &mut self.game {
            Some(Match::Race(race)) => race.leave(&mut out),
            Some(Match::Derby(derby)) => derby.leave(&mut out),
            None => {}
        }
        self.left = true;
        send(game, out);
    }

    /// The player quit a derby with the button that all games share. The server ends the match at once, but
    /// shows its results for ten seconds, unless it is asked to close them.
    fn close_left(&mut self, game: &Game) {
        let Some(Match::Derby(derby)) = &self.game else { return };
        if game.desk.given_up != Some(derby.instance) {
            return;
        }
        self.left = true;
        self.closes -= game.dt;
        if derby.stage >= derby::Stage::Results && self.closes <= 0.0 {
            self.closes = CLOSES;
            game.send(&derby_wire::close());
        }
    }

    fn board(&self, game: &Game) -> Vec<[String; 5]> {
        let name = |guid: u64, slot: usize| {
            if guid == game.me() {
                "You".to_owned()
            } else {
                self.names.get(&guid).cloned().unwrap_or_else(|| format!("Driver {slot}"))
            }
        };
        match &self.game {
            Some(Match::Race(race)) => {
                let slot = |guid| race.rivals.iter().find(|(_, one)| one.guid == guid).map_or(0, |(slot, _)| *slot);
                let row = |row: kart::Standing| {
                    let name = name(row.guid, slot(row.guid).into());
                    let total = if row.laps_done >= row.laps { clock(row.total) } else { "driving".into() };
                    [ordinal(row.place), name, format!("{}/{}", row.laps_done, row.laps), clock(row.best_lap), total]
                };
                race.board().into_iter().map(row).collect()
            }
            Some(Match::Derby(derby)) => {
                let slot = |guid| derby.rivals.keys().position(|one| *one == guid).map_or(0, |i| i + 1);
                let row = |(i, row): (usize, derby_wire::Score)| {
                    let name = name(row.guid, slot(row.guid));
                    let place = ordinal(i as u32 + 1);
                    [place, name, row.points.to_string(), row.knockouts.to_string(), row.knocked_out.to_string()]
                };
                derby.board().into_iter().enumerate().map(row).collect()
            }
            None => Vec::new(),
        }
    }
}

/// `Models.txt` 497, 466 and 481, which the server names for them.
const BOX: &str = "sg_icon_random_pickup_anim_bbe.adr";
const MISSILE: &str = "sg_missile_bbe.adr";
const MINE: &str = "sg_racing_mine_anim_bbe.adr";

fn power(kind: PickupKind) -> &'static str {
    match kind {
        PickupKind::Health => "REPAIRED",
        PickupKind::Boost => "BOOST",
        PickupKind::Shield => "SHIELD",
        PickupKind::AttackUp => "MORE DAMAGE",
        PickupKind::Ultimate => "ULTIMATE",
    }
}

fn item(item: kart::Item) -> &'static str {
    match item {
        kart::Item::Missile => "ROCKET",
        kart::Item::Mine => "MINE",
        kart::Item::Shield => "SHIELD",
        kart::Item::Boost => "BOOST",
    }
}

/// A round pedal that answers as long as it is held.
fn pedal(ui: &mut Ui, disc: Disc, label: &str, on: bool) -> bool {
    let rect = Rect::around(disc.center, Vec2::splat(disc.radius * 2.0));
    let held = ui.held(rect);
    let color = if held || on { [0.95, 0.65, 0.15, 0.7] } else { [0.05, 0.10, 0.18, 0.5] };
    ui.hud.disc(disc, color, 0.0);
    ui.hud.disc(disc, [1.0, 1.0, 1.0, 0.75], 2.0);
    ui.line(rect.shrink(5.0), Face::Bold, 13.0, WHITE, label, 0.5);
    held
}

const DRIVING: [Op; 11] = [
    kart::FAMILY,
    kart::ENTERED,
    kart::LEFT,
    derby_wire::FAMILY,
    derby_wire::OFFERED,
    derby_wire::STARTED,
    derby_wire::REMOVED,
    garage_wire::RECORD,
    garage_wire::OFFER,
    garage_wire::LOADOUTS,
    garage_wire::FAMILY,
];

/// [`DRIVING`], and what the garage's table of parts is made of.
const WANTS: [Op; DRIVING.len() + Items::WANTS.len()] = {
    let mut all = [kart::FAMILY; DRIVING.len() + Items::WANTS.len()];
    let mut i = 0;
    while i < all.len() {
        all[i] = if i < DRIVING.len() { DRIVING[i] } else { Items::WANTS[i - DRIVING.len()] };
        i += 1;
    }
    all
};

impl Feature for Drive {
    fn name(&self) -> &'static str {
        "drive"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Racing", icon: Icon::Image(9870), screen: "places" })
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        self.garage.hear(game, packet);
        if let Some(instance) = derby_wire::offered(packet) {
            self.offered = Some(instance);
            self.asked = None;
            let arena = game.desk.zone.as_ref().is_some_and(|zone| zone.name.contains("_dm_arena"));
            if arena && self.game.is_none() {
                self.game = Some(Match::Derby(Box::new(Derby::new(game.me(), instance))));
            }
        }
        let mut out = Vec::new();
        match &mut self.game {
            Some(Match::Race(race)) => race.hear(packet),
            Some(Match::Derby(derby)) => derby.hear(packet, &mut out),
            None => {}
        }
        send(game, out);
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            Event::Zone(zone) => self.enter(game, &zone.name),
            Event::System(_) => self.asked = None,
            Event::Own(actor) => self.model = actor.model,
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = Self { automatic: self.automatic, tilt: self.tilt, ..Self::default() };
    }

    fn update(&mut self, game: &mut Game) {
        if let Some(waited) = &mut self.asked {
            *waited += game.dt;
            if *waited > OPENS {
                self.asked = None;
                game.say("It did not open. Try again in a moment.");
            }
        }
        if self.ground.arrives()
            && let Ground::Here(world) = &self.ground
        {
            if let Some(robot) = &mut self.pilot {
                robot.lap.between_walls(world);
                robot.approach.iter_mut().for_each(|line| line.between_walls(world));
            }
            log::info!("the track has {} triangles and {} checkpoints", world.triangles(), world.gates());
        }
        self.garage.update(game);
        game.input.tilt.wanted = self.tilt && self.game.is_some() && !self.left;
        if self.game.is_none() {
            return;
        }
        let mut controls = self.controls(game);
        if let (Some(robot), Some(playing), Ground::Here(world)) = (&mut self.pilot, &self.game, &self.ground) {
            controls = robot.drive(playing, world, game.dt).unwrap_or(controls);
        }
        if self.pilot.is_some() && game.time % 4.0 < game.dt {
            self.use_item(game);
        }
        let world = if let Ground::Here(world) = &self.ground { Some(world) } else { None };
        let mut out = Vec::new();
        if let Some(playing) = &mut self.game {
            playing.update(game.dt, &controls, world, &mut out);
        }
        send(game, out);
        self.draw(game);
        self.news(game);
        self.close_left(game);
        let broken = matches!(self.ground, Ground::Broken) && !self.left;
        if broken && !game.is_open(BROKEN) {
            game.open(BROKEN);
        } else if !broken {
            game.close(BROKEN);
        }
        if self.left {
            return;
        }
        let playing = self.game.as_ref();
        // A derby's start is the window that all games share (`movie/lifecycle.rs`).
        let ready = matches!(self.ground, Ground::Here(_))
            && matches!(playing, Some(Match::Race(race)) if race.waiting_for_start());
        if ready && !game.is_open("start") {
            game.open_beside("start");
        } else if !ready && game.is_open("start") {
            game.close("start");
        }
        if playing.is_some_and(Match::over) && !game.is_open("results") {
            game.close("quit");
            game.open("results");
        }
    }

    /// Nobody is chosen from a driving car.
    fn tap(&mut self, _: &mut Game, _: Vec2, _: Option<u64>) -> bool {
        self.game.is_some()
    }

    fn act(&mut self, game: &mut Game) -> bool {
        self.use_item(game);
        self.game.is_some()
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(playing) = &self.game else { return };
        if self.left {
            return leaving(ui);
        }
        let [_, _, right, bottom] = ui.screen.insets;
        let corner = ui.screen.size - Vec2::new(right, bottom);
        let at = |x: f32, y: f32, radius: f32| Disc { center: corner - Vec2::new(x, y), radius };
        // The shared Quit does not know a kart race.
        if matches!(playing, Match::Race(_)) {
            let place = ui.slot(Edge::TopRight, Vec2::new(64.0, ROW));
            if ui.button(place, "Quit") {
                game.open("quit");
            }
        }
        let world = matches!(self.ground, Ground::Here(_));
        if !world || playing.car().is_none() && !playing.waiting_for_start() {
            let place = ui.slot(Edge::Top, Vec2::new(260.0, 30.0));
            ui.line(place, Face::Title, 18.0, WHITE, "Getting ready...", 0.5);
        }
        let mut used = false;
        let mut held = [false; 3];
        match playing {
            Match::Race(race) => {
                let me = race.car.as_ref().map(|car| car.drawn().position);
                map::draw(ui, race.map, race.rivals.values().map(|rival| rival.pose().position), me);
                let own = race.own_standing();
                if race.stage >= race::Stage::Racing {
                    let lap = (own.laps_done + 1).min(own.laps.max(1));
                    let words = format!("{}   Lap {lap}/{}   {}", ordinal(own.place.max(1)), own.laps, clock(Some(race.time)));
                    let line = ui.slot(Edge::Top, Vec2::new(300.0, 26.0));
                    ui.line(line, Face::Title, 20.0, GOLD, &words, 0.5);
                }
                if race.stage == race::Stage::Racing && race.time > LONGEST_RACE {
                    let line = ui.slot(Edge::Top, Vec2::new(420.0, 20.0));
                    ui.line(line, Face::Bold, 13.0, WHITE, "The time for this race is up. Press Quit to go back.", 0.5);
                }
                let first = race.items.front().copied();
                let button = at(78.0, 196.0, 38.0);
                let tapped = ui.round(button, None, first.map_or("-", item), if first.is_some() { 0.0 } else { 1.0 });
                // At once, and also for a thumb that slides.
                let down = ui.held(Rect::around(button.center, Vec2::splat(button.radius * 2.0)));
                let was = std::mem::replace(&mut self.item_down, down);
                used = !was && (down || tapped);
                for (i, next) in race.items.iter().skip(1).enumerate() {
                    let spot = at(146.0 + i as f32 * 58.0, 222.0, 25.0);
                    ui.hud.disc(spot, [0.05, 0.10, 0.18, 0.5], 0.0);
                    let rect = Rect::around(spot.center, Vec2::splat(48.0));
                    ui.line(rect, Face::Bold, 9.0, WHITE, item(*next), 0.5);
                }
                if race.shield {
                    let line = ui.slot(Edge::Top, Vec2::new(300.0, 20.0));
                    ui.line(line, Face::Bold, 13.0, [0.5, 0.85, 1.0, 1.0], "SHIELD", 0.5);
                }
            }
            Match::Derby(derby) => {
                let own = derby.own_score();
                if derby.stage >= derby::Stage::Results {
                    let line = ui.slot(Edge::Top, Vec2::new(420.0, 26.0));
                    ui.line(line, Face::Title, 20.0, GOLD, "The derby is over. Counting the points...", 0.5);
                } else if derby.stage == derby::Stage::Running {
                    let left = (240.0 - derby.time).max(0.0);
                    let words = format!("{} points   {}", own.points, clock(Some(left)));
                    let line = ui.slot(Edge::Top, Vec2::new(300.0, 26.0));
                    ui.line(line, Face::Title, 20.0, GOLD, &words, 0.5);
                    let bar = ui.slot(Edge::Top, Vec2::new(220.0, 16.0));
                    ui.bar(bar, own.health as f32 / 100.0, [0.85, 0.25, 0.2, 1.0], &format!("{}", own.health));
                }
                held[2] = pedal(ui, at(78.0, 196.0, 38.0), "BOOST", false);
            }
        }
        if let Some(car) = playing.car() {
            let speed = format!("{:.0} km/h", car.speed().abs());
            let line = ui.slot(Edge::Bottom, Vec2::new(220.0, 24.0));
            ui.line(line, Face::Title, 18.0, WHITE, &speed, 0.5);
            let bar = ui.slot(Edge::Bottom, Vec2::new(220.0, 12.0));
            let color = if car.boosting() { [1.0, 0.55, 0.1, 1.0] } else { [0.2, 0.65, 1.0, 1.0] };
            ui.bar(bar, car.meter(), color, "");
        }
        if !self.automatic {
            held[0] = pedal(ui, at(70.0, 92.0, 46.0), "GAS", false);
        }
        held[1] = pedal(ui, at(if self.automatic { 70.0 } else { 166.0 }, 92.0, if self.automatic { 46.0 } else { 38.0 }), "BRAKE", false);
        [self.gas, self.brake, self.boost] = held;
        if let Some((words, _)) = &self.big {
            let middle = Vec2::new(ui.screen.size.x * 0.5, ui.screen.size.y * 0.32);
            ui.line(Rect::around(middle, Vec2::new(420.0, 60.0)), Face::Title, 46.0, GOLD, words, 0.5);
        }
        if used {
            self.use_item(game);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        match screen {
            "places" => {
                let mut body = ui.window("Racing", Vec2::new(560.0, 420.0));
                let label = if self.automatic { "Gas: automatic" } else { "Gas: by button" };
                let mut foot = body.bottom(ROW);
                let buttons = if game.input.tilt.known { 3.0 } else { 2.0 };
                let wide = (foot.size().x - GAP * (buttons - 1.0)) / buttons;
                if ui.button(foot.left(wide), label) {
                    self.automatic = !self.automatic;
                }
                foot.left(GAP);
                if game.input.tilt.known {
                    let label = if self.tilt { "Steer: tilt" } else { "Steer: thumb" };
                    if ui.button(foot.left(wide), label) {
                        self.tilt = !self.tilt;
                    }
                    foot.left(GAP);
                }
                let mut chosen = ui.button(foot, "Choose your car").then_some(garage_wire::ACTIVITY);
                body.bottom(GAP);
                ui.list("places", body, PLACES.len(), ROW + 4.0, |ui, i, row| {
                    let (id, name, icon) = PLACES[i];
                    let kind = if i < 5 { "Kart race" } else { "Demolition derby" };
                    let name = text(name).unwrap_or_else(|| format!("{kind} {id}"));
                    if ui.item(row, Some(&Icon::Image(icon)), &name, kind) {
                        chosen = Some(id);
                    }
                });
                if let Some(id) = chosen {
                    game.close("places");
                    game.send(&portal::play(id as i32));
                    self.asked = Some(0.0);
                    game.say(if id == garage_wire::ACTIVITY { "Off to the garage..." } else { "Off to the race..." });
                }
            }
            garage::SCREEN => self.garage.screen(game, ui),
            "start" => {
                let safe = ui.safe();
                let mut frame = Rect::around(safe.center(), Vec2::new(300.0, 106.0));
                ui.panel(frame);
                frame = frame.shrink(12.0);
                ui.line(frame.top(28.0), Face::Title, 20.0, GOLD, "Ready to race?", 0.5);
                frame.top(GAP);
                let start = ui.button(frame.top(ROW), "Start");
                if start {
                    let mut out = Vec::new();
                    if let Some(Match::Race(race)) = &mut self.game {
                        race.go(&mut out);
                    }
                    send(game, out);
                    game.close("start");
                }
            }
            "quit" => {
                let mut body = ui.window("Quit the race?", Vec2::new(420.0, 200.0));
                let mut row = body.bottom(ROW);
                let over = matches!(&self.game, Some(Match::Race(race)) if race.stage >= race::Stage::Finished);
                let cost = if over { "" } else { ", without a reward" };
                ui.paragraph(body, WHITE, &format!("You go back to where you were{cost}."));
                let half = (row.size().x - GAP) * 0.5;
                if ui.button(row.left(half), "Keep racing") {
                    game.close("quit");
                }
                row.left(GAP);
                if ui.button(row, "Quit now") {
                    game.close("quit");
                    self.leave(game);
                }
            }
            BROKEN => {
                let what = if matches!(self.game, Some(Match::Derby(_))) { "arena" } else { "track" };
                let mut body = ui.window(&format!("This {what} could not be loaded"), Vec2::new(420.0, 200.0));
                let mut row = body.bottom(ROW);
                ui.paragraph(body, WHITE, "Try again, or go back to where you were.");
                let half = (row.size().x - GAP) * 0.5;
                if ui.button(row.left(half), "Try again")
                    && let Some(zone) = game.desk.zone.as_ref().map(|zone| zone.name.clone())
                {
                    self.load(game, &zone);
                }
                row.left(GAP);
                if ui.button(row, "Go back") {
                    self.leave(game);
                }
            }
            "results" => {
                let race = matches!(self.game, Some(Match::Race(_)));
                let mut body = ui.window("Results", Vec2::new(560.0, 400.0));
                let done = body.bottom(ROW);
                body.bottom(GAP);
                let heads = if race { ["", "", "Laps", "Best lap", "Time"] } else { ["", "", "Points", "Knock-outs", "Lost cars"] };
                let line = |ui: &mut Ui, rect: Rect, cells: [&str; 5], color| {
                    let wide = rect.size().x;
                    let mut left = rect.min.x;
                    for (cell, share) in cells.into_iter().zip([0.12, 0.31, 0.15, 0.21, 0.21]) {
                        let place = Rect::new(Vec2::new(left, rect.min.y), Vec2::new(wide * share, rect.size().y));
                        ui.text(place, color, cell);
                        left += wide * share;
                    }
                };
                line(ui, body.top(22.0), heads, FAINT);
                let rows = self.board(game);
                ui.list("board", body, rows.len(), 26.0, |ui, i, rect| {
                    let row = &rows[i];
                    let color = if row[1] == "You" { GOLD } else { WHITE };
                    line(ui, rect, [&row[0], &row[1], &row[2], &row[3], &row[4]], color);
                });
                if ui.button(done, "Done") {
                    game.close("results");
                }
            }
            _ => {}
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        // However the results are closed, the way leads home.
        if screen == "results" && !self.left && self.game.as_ref().is_some_and(Match::over) {
            self.leave(game);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_that_cannot_be_read_says_so() {
        let end = |mut ground: Ground| {
            while !ground.arrives() {
                std::thread::yield_now();
            }
            matches!(ground, Ground::Broken)
        };
        assert!(end(Ground::load(|| panic!("a damaged file"))));
        assert!(end(Ground::load(World::default)), "nothing to drive on");
    }

    #[test]
    fn the_right_edge_down_steers_right() {
        let held = |right: f32, back: f32| {
            let (aside, leaning) = (right.to_radians(), back.to_radians());
            tilted(Vec3::new(aside.sin(), -aside.cos() * leaning.cos(), -aside.cos() * leaning.sin()))
        };
        // Upright, leaning back and nearly flat on the lap.
        for back in [0.0, 45.0, 85.0] {
            assert_eq!(held(1.0, back), 0.0);
            assert!((held(15.0, back) - 0.49).abs() < 0.01 && (held(-15.0, back) + 0.49).abs() < 0.01);
            assert_eq!((held(60.0, back), held(-60.0, back)), (1.0, -1.0));
        }
    }
}
