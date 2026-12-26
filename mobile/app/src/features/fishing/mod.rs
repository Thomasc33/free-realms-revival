//! Fishing: throw the line at a school, tug when the fish has a question mark, and
//! reel it in without snapping the line. The start, Quit and the end are the common ones
//! (`movie::lifecycle`), and the holes are in the Games list.
//!
//! The server decides which fish bites and what the catch pays. The fight on the line ([`reel`]) is
//! the phone's own (R): the server only hears one "reel in", as from the original client.
use super::MOST;
use crate::{
    actor::turn_between,
    feature::{Feature, Game},
    features::finger::Finger,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    input::{Disc, Key, Mode},
    stage::{On, Shape, Shot},
    ui::{Edge, FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    Actor, ActorKind, Event, text,
    wire::{
        Op,
        fishing::{self, Catch, Fish, News, School},
        minigame,
    },
};
use glam::{Vec2, Vec3};
use reel::{Pull, Reel};

pub mod clips;
mod reel;

const FINDER: &str = "finder";
/// `open fishing.auto` lets a test catch fish with a finger of its own.
const AUTO: &str = "auto";
const BOBBER: &str = "fishing_bobber_bbe.adr";
/// `Models.txt` 1670 to 1672, the shapes the server holds up.
const SHAPES: [(i32, &str); 3] =
    [(1670, "fishing_thin_fish_bbe.adr"), (1671, "fishing_medium_fish_bbe.adr"), (1672, "fishing_fat_fish_bbe.adr")];
const SIZES: [&str; 4] = ["Small", "Medium", "Large", "Huge"];

/// Clips of `AnimationTypes.xml`, type Fishing.
const IDLE: &str = "fish_idle_01";
const THROW: &str = "fish_cast_overhead_long";
const WAIT: &str = "fish_reel_idle";
const REEL: &str = "fish_reel_loop";
/// (R) The clips made for these two, `fish_reel_end` and `fish_reel_linebreak`, are in no pack.
const HOLD_UP: &str = "fish_idle_02";
const BREAK: &str = "fish_angry";
const HOOK: &str = "fish_sethook";
const CLIPS: [&str; 7] = [IDLE, THROW, WAIT, REEL, HOLD_UP, BREAK, HOOK];

/// (R) The schools lie this deep under the water.
const DEEP: f32 = 0.19;
/// (R) A school answers to a finger this far from its middle; it is 3 m wide for the server.
const SCHOOL_REACH: f32 = 5.0;
const THROW_S: f32 = 0.9;
/// (R) A cast that the server does not answer was refused.
const ANSWER_S: f32 = 4.0;
/// Farther from where they threw, the player pulls the line in.
const LEASH: f32 = 3.0;

/// Made-up guids for the fish that swim here; the server's own begin far lower or at the very top.
const SCHOOLS: u64 = 0xF15 << 48;

/// What is on the line. The numbers are seconds since then.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Phase {
    #[default]
    Ready,
    /// Thrown; the server has not answered.
    Thrown(f32),
    Waiting,
    /// The question mark: tug now.
    Bite(f32),
    Reeling(Reel),
    /// The server knows; the fish comes up.
    Landing(f32),
    /// Snapped or let go: nothing to do until the server says that the fish is gone.
    Over(f32),
}

struct Swarm {
    school: School,
    at: Vec3,
}

/// The line in the water: where the player stood, where it lies, and how long ago it flew.
#[derive(Clone, Copy)]
struct Line {
    stood: Vec3,
    to: Vec3,
    age: f32,
}

/// One round at a hole.
struct Trip {
    key: i32,
    /// How near and far a cast may go; `None` until the server has registered the player.
    reach: Option<(f32, f32)>,
    fish: Vec<Fish>,
    schools: Vec<Swarm>,
    /// The school chosen in the Fish Finder.
    chosen: Option<u32>,
    phase: Phase,
    /// The size of what is at the hook.
    size: u32,
    line: Option<Line>,
    catches: Vec<Catch>,
    /// The last catch is held up, for so long already.
    shown: Option<f32>,
    /// The player's clip and its age.
    clip: (&'static str, f32),
}

impl Trip {
    fn new(key: i32) -> Self {
        Self {
            key,
            reach: None,
            fish: Vec::new(),
            schools: Vec::new(),
            chosen: None,
            phase: Phase::Ready,
            size: 1,
            line: None,
            catches: Vec::new(),
            shown: None,
            clip: (IDLE, 0.0),
        }
    }

    fn water(&self) -> Option<f32> {
        self.schools.first().map(|swarm| swarm.school.position[1] + DEEP)
    }

    fn play(&mut self, clip: &'static str) {
        if self.clip.0 != clip {
            self.clip = (clip, 0.0);
        }
    }

    /// Nothing of the line stays in the world.
    fn drop_line(&mut self, game: &mut Game) {
        self.line = None;
        game.unmark("bobber");
        game.unmark("bite");
        game.leave();
    }

    fn wind_up(&mut self, game: &mut Game) {
        self.drop_line(game);
        self.phase = Phase::Ready;
        self.play(IDLE);
    }

    fn put_away(&mut self, game: &mut Game) {
        self.shown = None;
        self.play(IDLE);
        game.unmark("catch");
    }
}

#[derive(Default)]
pub struct Fishing {
    /// The key of the offer that waits for Go.
    offered: Option<i32>,
    trip: Option<Trip>,
    /// A thumb is on REEL.
    pull: bool,
    tab: usize,
    clips: clips::Clips,
    auto: Option<Finger>,
}

fn name(id: i32) -> String {
    text(id).unwrap_or_else(|| "A fish".into())
}

fn about(fish: &Catch) -> String {
    format!("{}, {:.1} kg", SIZES[fish.grade.clamp(1, 4) as usize - 1], fish.weight)
}

/// Where the line leaves the rod. (R) The rod has no joint to ask; this is where its tip is while the
/// player waits, taken from a picture.
fn rod_tip(game: &Game) -> Vec3 {
    let (sin, cos) = game.player.yaw.sin_cos();
    let (ahead, right) = (Vec3::new(cos, 0.0, sin), Vec3::new(-sin, 0.0, cos));
    game.player.feet + ahead * 0.95 + right * 0.35 + Vec3::Y * 3.05
}

/// Open water, and not the bank or something in the way. The water itself is a floor, too. (R) Its
/// height is not exactly the one the server gives.
fn is_water(game: &Game, at: Vec3) -> bool {
    game.floor(at, 2.5).is_none_or(|floor| floor < at.y + 0.3)
}

/// Where a throw goes without a tap: a school ahead, else the water that needs the least turning.
fn aim(game: &Game, trip: &Trip, water: f32, (near, far): (f32, f32)) -> Option<Vec3> {
    let feet = game.player.feet;
    let ahead = Vec2::from_angle(game.player.yaw);
    let fits = |at: Vec3| {
        let away = at.distance(feet);
        (away > near + 0.3 && away < far - 0.3 && is_water(game, at)).then_some(at)
    };
    let schools = trip.schools.iter().filter_map(|swarm| {
        let at = fits(Vec3::new(swarm.at.x, water, swarm.at.z))?;
        let off = Vec2::new(at.x - feet.x, at.z - feet.z).angle_to(ahead).abs();
        let chosen = trip.chosen == Some(swarm.school.id);
        (chosen || off < 0.9).then_some((if chosen { -1.0 } else { off }, at))
    });
    let school = schools.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, at)| at);
    let turned = |turn: f32| {
        let way = Vec2::from_angle(turn).rotate(ahead);
        let straight = |away: f32| fits(Vec3::new(feet.x + way.x * away, water, feet.z + way.y * away));
        [9.0, 12.0, 15.0, 18.0, 6.0].into_iter().find_map(straight)
    };
    let turns = (0..=6u8).map(|i| f32::from(i) * 0.5).flat_map(|turn| [turn, -turn]);
    school.or_else(|| turns.into_iter().find_map(turned))
}

/// Turn the player to a place, and the camera too when it would not show it.
fn face(game: &mut Game, to: Vec3) {
    let way = to - game.player.feet;
    game.player.yaw = way.z.atan2(way.x);
    if turn_between(game.desk.follow.yaw, game.player.yaw).abs() > 0.6 {
        game.desk.follow.yaw = game.player.yaw;
    }
}

impl Fishing {
    fn throw(&mut self, game: &mut Game, at: Option<Vec3>) {
        let Some(trip) = &mut self.trip else { return };
        let (Some(reach), Some(water)) = (trip.reach, trip.water()) else { return };
        if trip.phase != Phase::Ready || !game.player.standing() {
            return;
        }
        let Some(to) = at.or_else(|| aim(game, trip, water, reach)) else {
            return game.say("There is no water to throw at. Turn to the water or walk closer.");
        };
        let stood = game.player.feet;
        let away = to.distance(stood);
        if away <= reach.0 || away >= reach.1 {
            return game.say(if away <= reach.0 { "That is too close." } else { "That is too far to throw." });
        }
        face(game, to);
        for request in fishing::cast(game.me(), away, to.to_array()) {
            game.send(&request);
        }
        trip.put_away(game);
        trip.phase = Phase::Thrown(0.0);
        trip.line = Some(Line { stood, to, age: 0.0 });
        trip.clip = (THROW, 0.0);
    }

    /// The button of the line.
    fn tug(&mut self, game: &mut Game) {
        let Some(trip) = &mut self.trip else { return };
        match trip.phase {
            Phase::Ready => self.throw(game, None),
            Phase::Waiting => {
                // Before the bite the fish is scared away, and the line comes back.
                game.send(&fishing::reel_in(game.me()));
                trip.phase = Phase::Over(0.0);
            }
            Phase::Bite(since) => {
                trip.phase = Phase::Reeling(Reel::new(trip.size, since));
                trip.clip = (HOOK, 0.0);
                game.unmark("bite");
                // Both thumbs are for the line now.
                game.take(Mode::Board);
            }
            _ => {}
        }
    }

    fn hear(&mut self, game: &mut Game, news: News) {
        let Some(trip) = &mut self.trip else { return };
        match news {
            News::Ready { near, far, fish } => (trip.reach, trip.fish) = (Some((near, far)), fish),
            News::Fish(fish) => trip.fish = fish,
            News::School(school) => {
                trip.schools.retain(|swarm| swarm.school.id != school.id);
                if trip.schools.len() >= MOST {
                    return;
                }
                game.cast.add(swimmer(&school));
                trip.schools.push(Swarm { at: school.position.into(), school });
                // They come all at once at the start: look at the nearest one.
                let feet = game.player.feet;
                let away = |swarm: &&Swarm| swarm.at.distance(feet);
                if trip.catches.is_empty()
                    && let Some(near) = trip.schools.iter().min_by(|a, b| away(a).total_cmp(&away(b)))
                {
                    face(game, near.at);
                }
            }
            News::SchoolMoved { id, position } => {
                if let Some(swarm) = trip.schools.iter_mut().find(|swarm| swarm.school.id == id) {
                    let way = Vec3::from(position) - swarm.at;
                    swarm.at = position.into();
                    if way.length() > 0.02 {
                        swarm.school.heading = way.x.atan2(way.z);
                    }
                    game.cast.moved(SCHOOLS | u64::from(id), position, swarm.school.heading);
                }
            }
            News::SchoolGone(id) => {
                trip.schools.retain(|swarm| swarm.school.id != id);
                game.cast.remove(SCHOOLS | u64::from(id));
            }
            News::Bobber(at) => {
                if let (Phase::Thrown(_), Some(line)) = (trip.phase, &mut trip.line) {
                    line.to = at.into();
                    trip.phase = Phase::Waiting;
                }
            }
            News::Run { size } => trip.size = size,
            News::Interest | News::Hooked => match &mut trip.phase {
                Phase::Waiting => trip.phase = Phase::Bite(0.0),
                // The server's window begins with the hook.
                Phase::Bite(since) if news == News::Hooked => *since = 0.0,
                _ => {}
            },
            News::Loose => {}
            News::Escaped => {
                if !matches!(trip.phase, Phase::Over(_) | Phase::Ready) {
                    game.say("The fish got away.");
                }
                trip.wind_up(game);
            }
            News::PulledUp => trip.clip = (HOLD_UP, 0.0),
            News::Caught(fish) => {
                trip.wind_up(game);
                if trip.catches.len() >= MOST {
                    trip.catches.remove(0);
                }
                trip.catches.push(fish);
                trip.shown = Some(0.0);
                trip.clip = (HOLD_UP, 0.0);
            }
        }
    }

    fn end(&mut self, game: &mut Game) {
        if let Some(mut trip) = self.trip.take() {
            for swarm in &trip.schools {
                game.cast.remove(SCHOOLS | u64::from(swarm.school.id));
            }
            trip.drop_line(game);
            trip.put_away(game);
            game.unshoot();
            game.close(FINDER);
        }
    }

    /// The time goes on, for the line and for the fight.
    fn go_on(&mut self, game: &mut Game) {
        let pull = std::mem::take(&mut self.pull);
        let Some(trip) = &mut self.trip else { return };
        let dt = game.dt;
        trip.clip.1 += dt;
        match &mut trip.phase {
            Phase::Ready => {}
            Phase::Thrown(since) => {
                *since += dt;
                if *since > ANSWER_S {
                    trip.wind_up(game);
                    game.say("The line did not go out. Fishing needs a fishing rod in your hand.");
                }
            }
            Phase::Waiting => {
                if trip.line.is_none_or(|line| line.age > THROW_S + 0.4) {
                    trip.play(WAIT);
                }
            }
            Phase::Bite(since) => {
                *since += dt;
                if *since > Reel::TIME {
                    trip.phase = Phase::Over(0.0);
                    game.unmark("bite");
                    game.say("The fish got away.");
                }
            }
            Phase::Reeling(reel) => {
                let end = reel.step(pull, dt);
                if pull || trip.clip.0 != HOOK || trip.clip.1 > 0.6 {
                    trip.play(if pull { REEL } else { WAIT });
                }
                match end {
                    Pull::On => {}
                    Pull::Landed => {
                        game.send(&fishing::reel_in(game.me()));
                        trip.phase = Phase::Landing(0.0);
                    }
                    Pull::Snapped | Pull::Lost => {
                        // An older server does not know this; it lets the fish go when its time is over.
                        game.send(&fishing::lose(game.me()));
                        game.say(if end == Pull::Snapped { "The line snapped!" } else { "The fish got away." });
                        trip.phase = Phase::Over(0.0);
                        trip.clip = (BREAK, 0.0);
                        trip.drop_line(game);
                    }
                }
            }
            Phase::Landing(since) | Phase::Over(since) => {
                /// Longer than the server's own window.
                const LATE_S: f32 = 14.0;
                *since += dt;
                if *since > LATE_S {
                    trip.wind_up(game);
                }
            }
        }
        // Walking away pulls the line in.
        if let (Phase::Waiting | Phase::Bite(_), Some(line)) = (trip.phase, trip.line)
            && line.stood.distance(game.player.feet) > LEASH
        {
            game.send(&fishing::reel_in(game.me()));
            trip.phase = Phase::Over(0.0);
            trip.drop_line(game);
        }
        if let Some(since) = &mut trip.shown {
            const SHOWN_S: f32 = 6.0;
            *since += dt;
            if *since > SHOWN_S {
                trip.put_away(game);
            }
        }
    }

    /// The schools' rings, the line and what is at its end.
    fn paint(&mut self, game: &mut Game) {
        const SILVER: [f32; 4] = [0.85, 0.95, 1.0, 0.55];
        const LINE: [f32; 4] = [1.0, 1.0, 1.0, 0.8];
        let Some(trip) = &mut self.trip else { return };
        let Some(water) = trip.water() else { return };
        let (eye, time, tip) = (game.view.eye, game.time, rod_tip(game));
        for swarm in &trip.schools {
            let at = Vec3::new(swarm.at.x, water + 0.05, swarm.at.z);
            let [r, g, b, a] = if trip.chosen == Some(swarm.school.id) { GOLD } else { SILVER };
            let wave = (time * 0.4 + (swarm.school.id % 7) as f32 * 0.3).fract();
            game.paint().ring(at, 3.0, 0.1, [r, g, b, a]);
            game.paint().ring(at, 3.0 * wave, 0.08, [r, g, b, a * (1.0 - wave)]);
        }
        if let Some(Line { to, age, .. }) = &mut trip.line {
            *age += game.dt;
            let fly = ((*age - 0.35) / (THROW_S - 0.35)).clamp(0.0, 1.0);
            let mut at = tip.lerp(*to, fly) + Vec3::Y * (fly * (1.0 - fly) * 5.0);
            let mut sag = 0.6;
            match trip.phase {
                Phase::Bite(_) => at.y -= 0.12 + 0.1 * (time * 14.0).sin(),
                Phase::Reeling(reel) => {
                    let near = to.lerp(Vec3::new(tip.x, to.y, tip.z), 0.75);
                    let side = (*to - tip).cross(Vec3::Y).normalize_or_zero();
                    at = near.lerp(*to, reel.out) + side * (time * 2.4).sin() * 0.8 * reel.out;
                    at.y -= 0.12;
                    sag = 0.6 * (1.0 - reel.strain);
                }
                Phase::Landing(_) => (at, sag) = (tip - Vec3::Y * 0.8, 0.0),
                _ => at.y += 0.03 * (time * 2.0).sin(),
            }
            game.mark("bobber", On::Place(at), Shape::Model { file: BOBBER.into(), yaw: 0.0, scale: 1.0 });
            const PARTS: u8 = 8;
            let point = |i: u8| {
                let share = f32::from(i) / f32::from(PARTS);
                tip.lerp(at, share) - Vec3::Y * (share * (1.0 - share) * 4.0 * sag)
            };
            // (R) As thin as a real one it could not be seen on a phone.
            let wide = 0.002 * eye.distance(at).max(4.0);
            for i in 0..PARTS {
                game.paint().line(eye, point(i), point(i + 1), wide, LINE);
            }
            if let Phase::Bite(_) = trip.phase {
                game.mark("bite", On::Place(at + Vec3::Y * 0.4), Shape::Text("?".into(), GOLD));
            }
        }
        if let (Some(_), Some(fish)) = (trip.shown, trip.catches.last()) {
            let (sin, cos) = game.player.yaw.sin_cos();
            let at = game.player.feet + Vec3::new(cos * 0.6, 1.5, sin * 0.6);
            let file = SHAPES.iter().find(|(model, _)| *model == fish.model).unwrap_or(&SHAPES[0]).1;
            let scale = 0.7 + 0.2 * fish.grade.clamp(1, 4) as f32;
            let yaw = game.player.yaw + time;
            game.mark("catch", On::Place(at), Shape::Model { file: file.into(), yaw, scale });
        }
    }

    /// Over the shoulder to the bobber while the line is out, and into the face for the catch.
    fn film(&self, game: &mut Game) {
        let Some(trip) = &self.trip else { return };
        let feet = game.player.feet;
        let (sin, cos) = game.player.yaw.sin_cos();
        let (ahead, right) = (Vec3::new(cos, 0.0, sin), Vec3::new(-sin, 0.0, cos));
        let still = game.input.walk() == Vec2::ZERO;
        let shot = match trip.line {
            _ if !still => None,
            Some(line) => Some((feet - ahead * 2.6 + right * 1.3 + Vec3::Y * 2.9, feet.lerp(line.to, 0.55))),
            None if trip.shown.is_some() => {
                Some((feet + ahead * 3.4 + right * 0.8 + Vec3::Y * 1.8, feet + Vec3::Y * 1.2))
            }
            None => None,
        };
        let Some((eye, target)) = shot else { return game.unshoot() };
        // Not into a rock.
        let head = feet + Vec3::Y * 1.6;
        let far = eye.distance(head);
        let free = (game.free(head, eye - head, far + 0.3) - 0.3).clamp(0.3, far);
        game.shoot(Shot { eye: head + (eye - head) * (free / far), target, fov_y: 1.0, alone: None });
        // Whoever walks on walks into the picture.
        game.desk.follow.yaw = game.player.yaw;
    }

    /// The fishing clips on the player's own body, while it stands.
    fn pose(&mut self, game: &mut Game) {
        let Some(trip) = &self.trip else { return };
        self.clips.load(game, &CLIPS);
        let (clip, age) = trip.clip;
        if game.player.standing() && game.input.walk() == Vec2::ZERO {
            self.clips.show(game, clip, !matches!(clip, IDLE | WAIT | REEL), age);
        }
    }

    /// What to do now, or how the fight stands.
    fn gauge(&self, ui: &mut Ui) {
        const WIDE: f32 = 300.0;
        let Some(trip) = &self.trip else { return };
        let words = match trip.phase {
            Phase::Reeling(reel) => {
                let place = ui.slot(Edge::Top, Vec2::new(WIDE, 62.0));
                ui.panel(place);
                let mut rows = place.shrink(7.0);
                let color = [0.35 + 0.65 * reel.strain, 0.8 - 0.55 * reel.strain, 0.2, 1.0];
                let word = if reel.strain > 0.75 { "LET GO!" } else { "Line" };
                ui.bar(rows.top(22.0), reel.strain, color, word);
                rows.top(4.0);
                return ui.bar(rows.top(22.0), 1.0 - reel.out, [0.2, 0.55, 0.9, 1.0], "Fish");
            }
            _ if trip.reach.is_none() => "Getting the rod ready...",
            Phase::Ready if trip.shown.is_some() => return,
            Phase::Ready => "Tap a ring on the water, or press CAST",
            Phase::Thrown(_) => "There it goes...",
            Phase::Waiting => "Wait for the question mark...",
            Phase::Bite(_) => "A bite! Press TUG now",
            Phase::Landing(_) => "It is coming up!",
            Phase::Over(_) => "Winding up the line...",
        };
        let place = ui.slot(Edge::Top, Vec2::new(WIDE, 30.0));
        ui.hud.rounded(place, 8.0, [0.04, 0.08, 0.15, 0.85]);
        ui.line(place.shrink(5.0), Face::Bold, 14.0, WHITE, words, 0.5);
    }

    fn card(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(trip) = self.trip.as_mut().filter(|trip| trip.shown.is_some()) else { return };
        let Some(fish) = trip.catches.last() else { return };
        let place = ui.slot(Edge::Top, Vec2::new(320.0, 92.0));
        ui.panel(place);
        let mut body = place.shrink(9.0);
        ui.icon(body.left(74.0), &Icon::Set(fish.icon));
        body.left(GAP);
        ui.line(body.top(26.0), Face::Title, 18.0, GOLD, &name(fish.name), 0.0);
        ui.line(body.top(22.0), Face::Body, 14.0, WHITE, &about(fish), 0.0);
        ui.line(body.top(22.0), Face::Body, 14.0, FAINT, "It is in your bag.", 0.0);
        if ui.tapped(place) {
            trip.put_away(game);
        }
    }

    fn finder(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(trip) = &mut self.trip else { return game.close(FINDER) };
        let mut body = ui.window("Fish Finder", Vec2::new(560.0, 440.0));
        let caught = format!("Caught ({})", trip.catches.len());
        ui.tabs(body.top(ROW), &["Fish here", &caught], &mut self.tab);
        body.top(GAP);
        if self.tab == 1 {
            if trip.catches.is_empty() {
                ui.paragraph(body, FAINT, "Nothing yet.");
            }
            return ui.list("catches", body, trip.catches.len(), 52.0, |ui, i, row| {
                let fish = &trip.catches[trip.catches.len() - 1 - i];
                ui.item(row, Some(&Icon::Set(fish.icon)), &name(fish.name), &about(fish));
            });
        }
        let mut picked = None;
        ui.list("finder", body, trip.fish.len(), 52.0, |ui, i, row| {
            let fish = &trip.fish[i];
            let school = trip.schools.iter().find(|swarm| swarm.school.id == fish.school);
            let right = match school {
                _ if !fish.catchable => "Your level is too low".into(),
                Some(swarm) => format!("{:.0} m", swarm.at.distance(game.player.feet)),
                None => String::new(),
            };
            if ui.item(row, Some(&Icon::Set(fish.icon)), &name(fish.name), &right) && school.is_some() {
                picked = Some((fish.school, name(fish.name)));
            }
        });
        if let Some((school, name)) = picked {
            trip.chosen = Some(school);
            game.say(format!("{name}: look for the golden ring on the water."));
            game.close(FINDER);
        }
    }
}

/// A school as somebody of the world who swims there.
fn swimmer(school: &School) -> Actor {
    Actor {
        guid: SCHOOLS | u64::from(school.id),
        kind: ActorKind::Npc,
        name: String::new(),
        name_id: 0,
        model: school.model,
        scale: 1.0,
        position: school.position,
        heading: school.heading,
        texture: String::new(),
        tint: String::new(),
        tint_id: 0,
        attachments: Vec::new(),
        head: String::new(),
        hair: String::new(),
        hair_color: 0,
        eye_color: 0,
        skin_tone: String::new(),
        face_paint: String::new(),
        customization: String::new(),
        interactable: false,
        profile: 0,
    }
}

impl Feature for Fishing {
    fn name(&self) -> &'static str {
        "fishing"
    }

    fn wants(&self) -> &'static [Op] {
        &[fishing::FISHING, minigame::RUNS]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if fishing::FISHING.matches(packet) {
            if let Some(news) = fishing::read(packet, game.me()) {
                self.hear(game, news);
            }
        } else {
            match minigame::news(packet) {
                Some(minigame::News::Offer(offer)) => {
                    self.offered = (offer.kind == minigame::kind::FISHING).then_some(offer.key);
                }
                Some(minigame::News::Started(key)) if self.offered == Some(key) => {
                    self.offered = None;
                    self.trip = Some(Trip::new(key));
                    game.send(&fishing::register(game.me()));
                }
                Some(minigame::News::Removed(key)) if self.trip.as_ref().is_some_and(|trip| trip.key == key) => {
                    self.end(game);
                }
                _ => {}
            }
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        if let Event::Zone(_) = event {
            self.end(game);
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        if self.trip.is_none() {
            return;
        }
        if game.pressed.contains(&Key::Number(1)) {
            self.tug(game);
        }
        self.go_on(game);
        self.film(game);
        self.paint(game);
    }

    fn tap(&mut self, game: &mut Game, at: Vec2, _: Option<u64>) -> bool {
        let Some(trip) = &self.trip else { return false };
        let Some(water) = trip.water() else { return true };
        let (eye, way) = (game.view.eye, game.view.ray(at));
        let away = (water - eye.y) / way.y;
        if way.y > -0.01 || !(0.0..200.0).contains(&away) || trip.phase != Phase::Ready {
            return true;
        }
        let mut target = eye + way * away;
        if !is_water(game, target) || game.free(eye, way, away) < away - 1.0 {
            return true;
        }
        // Near a school means the school.
        let schools = trip.schools.iter().map(|swarm| Vec3::new(swarm.at.x, water, swarm.at.z));
        let near = |a: &Vec3, b: &Vec3| a.distance(target).total_cmp(&b.distance(target));
        if let Some(school) = schools.min_by(near).filter(|school| school.distance(target) < SCHOOL_REACH) {
            target = school;
        }
        self.throw(game, Some(target));
        true
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        const DARK: [f32; 4] = [0.05, 0.12, 0.22, 1.0];
        let Some(trip) = &self.trip else { return };
        // The line's button stands where JUMP is, the Fish Finder where the action is.
        let (line, finder) = (ui.screen.jump(), ui.screen.act());
        if let Phase::Bite(_) = trip.phase {
            let glow = 6.0 + 3.0 * (game.time * 10.0).sin();
            ui.hud.disc(Disc { radius: line.radius + glow, ..line }, GOLD, 0.0);
        }
        for disc in [line, finder] {
            ui.hud.disc(Disc { radius: disc.radius + 1.0, ..disc }, DARK, 0.0);
        }
        let (label, wait) = match trip.phase {
            Phase::Ready => ("CAST", 0.0),
            Phase::Waiting | Phase::Bite(_) => ("TUG", 0.0),
            Phase::Reeling(_) => ("REEL", 0.0),
            _ => ("...", 1.0),
        };
        self.pull = ui.held(Rect::around(line.center, Vec2::splat(line.radius * 2.0)));
        if let Some(finger) = &mut self.auto {
            let down = match trip.phase {
                Phase::Ready | Phase::Bite(_) => (game.time * 3.0).fract() < 0.5,
                Phase::Reeling(reel) => reel.strain < 0.75,
                _ => false,
            };
            finger.go(game, &ui.screen, line.center, down.then_some(line.center));
        }
        if ui.round(line, None, label, wait) {
            self.tug(game);
        }
        if ui.round(finder, None, "FISH", 0.0) {
            game.open(FINDER);
        }
        self.gauge(ui);
        self.card(game, ui);
        self.pose(game);
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if screen == AUTO {
            self.auto = game.desk.testing.then(|| Finger::new(0));
            return game.close(screen);
        }
        self.finder(game, ui);
    }
}
