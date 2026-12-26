//! Riding: the list of the player's rides, getting on and off, the speed the server gives, and the
//! rider drawn on the ride's saddle.
//!
//! The app walks the player on a ride as on foot; this adds what the ride is faster (or slower). The
//! ride's actor is the server's. The player's own body cannot be drawn sitting, so a copy of it, an
//! actor of this feature alone, sits on the saddle instead. Rides stay upright on slopes, as in
//! the original client, which turns them only about the vertical (see `mounts.rs` of the server).
use crate::{
    actor::{WALK_SPEED, stand},
    feature::{Entry, Feature, Game},
    ground,
    hud::WHITE,
    icons::Icon,
    library::Library,
    ui::{Edge, ROW, Ui},
};
use fr_assets::{Error, Result, adr, dme, gr2, xml};
use freerealms_net::{
    Actor, ActorKind, Event, text,
    wire::{
        Op,
        mounts::{self, Ride},
    },
};
use glam::{Mat4, Quat, Vec2, Vec3};
use std::{
    collections::HashMap,
    f32::consts::FRAC_PI_2,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
};

const LIST: &str = "list";
/// The copy of the player that sits on the ride.
const RIDER: u64 = u64::MAX - 1;
/// What the app walks with, `actor.rs`; the server's speed on foot.
const ON_FOOT: f32 = 8.0;
/// The server ignores a second call within a second (`mounts.rs`, `SPAWN_DEBOUNCE_MS`).
const AGAIN_S: f32 = 1.1;
/// (R) The solo server answers within a frame or two.
const ANSWER_S: f32 = 5.0;
/// (R) A rider is seen from farther away.
const CAMERA_M: f32 = 9.0;

/// What a ride and its rider do; each has clips of its own for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Gait {
    Stand,
    Walk,
    Run,
    Jump,
    Fall,
}

impl Gait {
    const ALL: [Self; 5] = [Self::Stand, Self::Walk, Self::Run, Self::Jump, Self::Fall];

    fn word(self) -> &'static str {
        match self {
            Self::Stand => "stand",
            Self::Walk => "walk",
            Self::Run => "run",
            Self::Jump => "jump",
            Self::Fall => "fall",
        }
    }

    fn slot(self, who: &str) -> String {
        format!("{who}_loc_{}", self.word())
    }

    /// `rise` is the vertical speed off the ground, `speed` the one over it.
    fn of(standing: bool, rise: f32, speed: f32) -> Self {
        match () {
            _ if !standing && rise > 0.0 => Self::Jump,
            _ if !standing => Self::Fall,
            _ if speed > WALK_SPEED => Self::Run,
            _ if speed > 0.05 => Self::Walk,
            _ => Self::Stand,
        }
    }
}

/// A clip's movement of the joints from the root to the seat.
struct Sway {
    duration: f32,
    /// `None` where the joint stays as it is built.
    tracks: Vec<Option<gr2::Track>>,
}

/// Where a body's seat is while it moves: the joints from the root to it at rest, and the clips.
#[derive(Default)]
struct Chain {
    joints: Vec<(Vec3, Quat)>,
    sways: HashMap<Gait, Sway>,
}

/// What the files say about sitting on a ride. Both bodies have a joint for the seat, and the rider is
/// put so that the two are one.
#[derive(Default)]
struct Saddle {
    /// Animation ids of the ride and of its rider.
    clips: HashMap<Gait, (i32, i32)>,
    ride: Chain,
    rider: Chain,
}

/// Section 20 of a ride's `.adr`: the first part of its slots' names, the joint to sit on and the
/// first part of the rider's.
#[derive(Debug, PartialEq)]
struct Seat {
    ride: String,
    joint: String,
    rider: String,
}

/// The records of an `.adr`, see `fr_assets::adr`, which does not read this section. What is
/// cut short is left out.
fn records(mut bytes: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    while let Some((&kind, rest)) = bytes.split_first() {
        let (length, head) = match *rest {
            [0xff, a, b, c, d, ..] => (u32::from_be_bytes([a, b, c, d]) as usize, 5),
            [high @ 0x80..=0xfe, low, ..] => (usize::from(high & 0x7f) << 8 | usize::from(low), 2),
            [short @ 0..=0x7f, ..] => (short.into(), 1),
            _ => break,
        };
        let Some(value) = rest.get(head..).and_then(|rest| rest.get(..length)) else { break };
        out.push((kind, value));
        bytes = &rest[head + length..];
    }
    out
}

fn seat(bytes: &[u8]) -> Option<Seat> {
    const MOUNTABLE: u8 = 20;
    let field = |of: &[(u8, &[u8])], kind: u8| {
        let value = of.iter().find(|(one, _)| *one == kind)?.1;
        let word = String::from_utf8_lossy(value.split(|b| *b == 0).next()?).into_owned();
        (!word.is_empty()).then_some(word)
    };
    let mountable = records(records(bytes).iter().find(|(kind, _)| *kind == MOUNTABLE)?.1);
    let ride = field(&mountable, 9)?.to_lowercase();
    let place = records(mountable.iter().find(|(kind, _)| *kind == 1)?.1);
    let rider = field(&place, 4).and_then(|slot| Some(slot.to_lowercase().split_once("_loc_")?.0.to_owned()));
    Some(Seat { joint: field(&place, 3)?, rider: rider.unwrap_or_else(|| ride.clone()), ride })
}

impl Chain {
    fn load(library: &Library, body: &adr::Actor, seat: &str, slots: &str) -> Result<Self> {
        let skeleton = body.skeleton.as_deref().ok_or(Error::Invalid("ride without joints"))?;
        let joints = dme::parse_skeleton(&library.read(skeleton)?)?;
        let mut at = joints.iter().position(|joint| joint.name.eq_ignore_ascii_case(seat));
        let mut chain = Vec::new();
        // Parents come before their children, so this ends.
        while let Some(joint) = at.map(|at| &joints[at]) {
            chain.push(joint);
            at = joint.parent;
        }
        chain.reverse();
        let mut sways = HashMap::new();
        for gait in Gait::ALL {
            let slot = gait.slot(slots);
            let Some(clip) = body.animations.iter().find(|one| one.slot.eq_ignore_ascii_case(&slot)) else { continue };
            let clip = library.read(&clip.file).and_then(|bytes| gr2::parse_clip(&bytes));
            let Ok(clip) = clip.inspect_err(|error| library.failed(&slot, error)) else { continue };
            let track = |joint: &&dme::Joint| {
                clip.tracks.iter().find(|track| track.bone.eq_ignore_ascii_case(&joint.name)).cloned()
            };
            let tracks = chain.iter().map(track).collect();
            sways.insert(gait, Sway { duration: clip.duration, tracks });
        }
        Ok(Self { joints: chain.into_iter().map(rest).collect(), sways })
    }

    /// The seat in the body's own space.
    fn seat(&self, gait: Gait, time: f32) -> Vec3 {
        let sway = self.sways.get(&gait);
        let time = sway.map_or(0.0, |sway| time % sway.duration.max(1e-3));
        let place = self.joints.iter().enumerate().fold(Mat4::IDENTITY, |parent, (i, rest)| {
            let track = sway.and_then(|sway| sway.tracks.get(i)?.as_ref());
            let (position, rotation) = track.map_or(*rest, |track| {
                let position = track.position.sample::<3>(time).map_or(Vec3::ZERO, Vec3::from);
                let rotation = track.rotation.sample::<4>(time).map_or(Quat::IDENTITY, Quat::from_array);
                (position, rotation.normalize())
            });
            parent * Mat4::from_rotation_translation(rotation, position)
        });
        place.w_axis.truncate()
    }
}

impl Saddle {
    /// For a ride's and a rider's row of `Models.txt`. Slow: for a thread.
    fn load(library: &Library, ride: i32, rider: i32) -> Result<Self> {
        let table = library.read_loose("Resources/Models.txt")?;
        let table = String::from_utf8_lossy(&table);
        let read = |model: i32| {
            let mut rows = table.lines().map(|line| line.split('^'));
            let file = rows.find_map(|mut row| (row.next()?.parse() == Ok(model)).then(|| row.next())?);
            library.read(file.ok_or(Error::Invalid("ride model"))?)
        };
        let bytes = read(ride)?;
        let seat = seat(&bytes).ok_or(Error::Invalid("ride without a seat"))?;

        let names = library.read_loose("Resources/AnimationTypes.xml")?;
        let names = String::from_utf8_lossy(&names);
        let ids: HashMap<String, i32> = xml::tags(&names)
            .filter(|tag| tag.name == "AnimationSlot")
            .filter_map(|tag| Some((tag.get("name")?.to_lowercase(), tag.get("id")?.trim().parse().ok()?)))
            .collect();
        let clips = Gait::ALL.iter().filter_map(|gait| {
            Some((*gait, (*ids.get(&gait.slot(&seat.ride))?, *ids.get(&gait.slot(&seat.rider))?)))
        });
        Ok(Self {
            clips: clips.collect(),
            ride: Chain::load(library, &adr::parse_actor(&bytes)?, &seat.joint, &seat.ride)?,
            rider: Chain::load(library, &adr::parse_actor(&read(rider)?)?, "SEAT", &seat.rider)?,
        })
    }

    /// The rider's place from the ride's, turned with it but upright.
    fn seat(&self, gait: Gait, time: f32, scale: f32) -> Vec3 {
        self.ride.seat(gait, time) * scale - self.rider.seat(gait, time)
    }
}

fn rest(joint: &dme::Joint) -> (Vec3, Quat) {
    let [x, y, z, t] = joint.local.map(Vec3::from);
    let place = Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), t.extend(1.0));
    let (_, rotation, position) = place.to_scale_rotation_translation();
    (position, rotation)
}

/// (R) Saddles that load at once. A player gets on one ride at a time; a server could say more.
const LOADS: usize = 4;
/// Seconds until a saddle that found no room is tried again.
const RETRY_S: f32 = 1.0;

/// Sitting on a ride.
struct Riding {
    ride: u64,
    /// The models that `saddle` is for: the ride's and the rider's.
    models: (i32, i32),
    scale: f32,
    saddle: Option<Saddle>,
    /// `None` while there was no room to load it.
    loading: Option<Receiver<Result<Saddle>>>,
    /// Seconds until the next try.
    again: f32,
    gait: Gait,
    time: f32,
    /// The rider's place on the ride, following the clip's softly when the clip changes.
    seat: Option<Vec3>,
    /// The feet of the last frame.
    before: Vec3,
    /// The camera's distance on foot.
    camera: f32,
}

struct Called {
    id: i32,
    /// Seconds since it was sent; `None` before.
    sent: Option<f32>,
}

/// Load the saddle for these models in a thread of its own. `None` when too many are loading already
/// or the system has no thread: to be tried again.
fn load(loads: &Arc<()>, game: &Game, models: (i32, i32)) -> Option<Receiver<Result<Saddle>>> {
    let load = loads.clone();
    if Arc::strong_count(&load) > LOADS + 1 {
        return None;
    }
    let (done, loading) = mpsc::channel();
    let library = game.cast.library.clone();
    let run = move || {
        let _ = done.send(Saddle::load(&library, models.0, models.1));
        drop(load);
    };
    let thread = std::thread::Builder::new().name("saddle".into()).spawn(run);
    thread.inspect_err(|error| log::warn!("the saddle: {error}")).ok().map(|_| loading)
}

#[derive(Default)]
pub struct Mounts {
    rides: Vec<Ride>,
    own: Option<Box<Actor>>,
    /// What the server allows; `None` until it says something.
    speed: Option<f32>,
    called: Option<Called>,
    /// Since the last call was sent.
    since: f32,
    last: Option<i32>,
    riding: Option<Riding>,
    /// One more owner for each saddle that is still loading.
    loads: Arc<()>,
    /// Where the player was before the app's step of this frame.
    before: Vec3,
}

impl Mounts {
    fn call(&mut self, id: i32) {
        (self.called, self.last) = (Some(Called { id, sent: None }), Some(id));
    }

    fn sit(&mut self, game: &mut Game, ride: u64) {
        let Some((model, scale)) = game.person(ride).map(|p| (p.actor.model, p.actor.scale)) else { return };
        let Some(rider) = self.rider() else { return };
        let models = (model, rider.model);
        // Said again, as for every change of its record.
        if let Some(riding) = self.riding.as_mut().filter(|riding| riding.ride == ride && riding.models == models) {
            (riding.scale, self.called) = (scale, None);
            return;
        }
        let loading = load(&self.loads, game, models);
        if self.riding.is_none() {
            game.cast.add(rider);
        }
        let camera = self.riding.as_ref().map_or(game.desk.follow.distance, |riding| riding.camera);
        game.desk.follow.distance = game.desk.follow.distance.max(CAMERA_M);
        let before = game.player.feet;
        self.riding =
            Some(Riding { ride, models, scale, saddle: None, loading, again: RETRY_S, gait: Gait::Stand, time: 0.0, seat: None, before, camera });
        self.called = None;
    }

    /// The player's own look, as somebody without a name.
    fn rider(&self) -> Option<Actor> {
        let own = self.own.as_deref()?.clone();
        Some(Actor { guid: RIDER, kind: ActorKind::Npc, name: String::new(), scale: 1.0, interactable: false, ..own })
    }

    fn get_off(&mut self, game: &mut Game) {
        if let Some(riding) = self.riding.take() {
            game.desk.follow.distance = riding.camera;
            game.desk.show_me = true;
        }
        game.cast.remove(RIDER);
    }

    /// Go the rest of the way that the server's speed allows beyond (or short of) the app's.
    fn stride(&self, game: &mut Game) {
        let speed = self.speed.unwrap_or(ON_FOOT);
        let wish = game.input.walk();
        if speed == ON_FOOT || wish == Vec2::ZERO || !game.input.buttons() && !game.desk.screens.beside() {
            return;
        }
        let feet = game.player.feet;
        if speed < ON_FOOT {
            let done = feet - self.before;
            let to = self.before + Vec3::new(done.x, 0.0, done.z) * (speed / ON_FOOT) + Vec3::Y * done.y;
            game.player.feet = game.floor(to, ground::STEP).filter(|_| game.player.standing()).map_or(to, |y| to.with_y(y));
            return;
        }
        let (sin, cos) = game.desk.follow.yaw.sin_cos();
        let way = Vec2::new(cos, sin) * wish.y + Vec2::new(-sin, cos) * wish.x;
        let far = way.clamp_length_max(1.0) * (speed - ON_FOOT) * game.dt.min(0.25);
        let Some(world) = game.world else { return };
        let grounds = || world.regions().map(|region| &region.ground);
        // As in `Player::step`: shorter than a body is wide, or it would go through walls.
        let steps = (far.length() / (ground::PLAYER_RADIUS * 0.5)).ceil().max(1.0);
        let by = far.extend(0.0) / steps;
        for _ in 0..steps as u32 {
            let from = game.player.feet;
            let mut to = ground::push_out(grounds(), from + Vec3::new(by.x, 0.0, by.y));
            // The land ends like a wall, as in `Player::step`.
            if !grounds().any(|ground| ground.covers(to)) {
                return;
            }
            let Some(floor) = ground::floor(grounds(), to, ground::STEP) else { return };
            if ground::slope(grounds(), to, Some(floor)).is_some_and(|(y, _)| y > to.y) {
                return;
            }
            if game.player.standing() && from.y - floor <= ground::STEP {
                to.y = floor;
            } else {
                to.y = to.y.max(floor);
            }
            game.player.feet = to;
        }
    }

    /// Put the ride where the player is and the rider on it.
    fn place(&mut self, game: &mut Game) {
        let Some(riding) = &mut self.riding else { return };
        let (feet, yaw) = (game.player.feet, game.player.yaw);
        let seat = riding.saddle.as_ref().map(|saddle| saddle.seat(riding.gait, riding.time, riding.scale));
        if let Some(seat) = seat {
            /// (R) As long as the bodies take from one clip to the next, `actor.rs`.
            const BLEND_S: f32 = 0.15;
            let share = if riding.time < BLEND_S { (game.dt / BLEND_S).min(1.0) } else { 1.0 };
            riding.seat = Some(riding.seat.map_or(seat, |old| old.lerp(seat, share)));
        }
        let up = riding.seat.map_or(feet, |seat| stand(feet, yaw, 1.0).transform_point3(seat));
        for (guid, at) in [(riding.ride, feet), (RIDER, up)] {
            // A far step is a jump, which puts an actor there at once instead of gliding.
            game.cast.moved(guid, (at + Vec3::Y * 1000.0).to_array(), FRAC_PI_2 - yaw);
            game.cast.moved(guid, at.to_array(), FRAC_PI_2 - yaw);
        }
        game.desk.show_me = false;
    }

    /// Choose the clips for what the ride did since the last frame.
    fn animate(&mut self, game: &mut Game) {
        let Some(riding) = &mut self.riding else { return };
        if riding.saddle.is_none() {
            match riding.loading.as_ref().map(Receiver::try_recv) {
                Some(Ok(Ok(saddle))) => riding.saddle = Some(saddle),
                Some(Ok(Err(error))) => {
                    game.cast.library.failed("the saddle", &error);
                    riding.saddle = Some(Saddle::default());
                }
                Some(Err(TryRecvError::Disconnected)) => riding.saddle = Some(Saddle::default()),
                Some(Err(TryRecvError::Empty)) => {}
                None => {
                    riding.again -= game.dt;
                    if riding.again <= 0.0 {
                        (riding.loading, riding.again) = (load(&self.loads, game, riding.models), RETRY_S);
                    }
                }
            }
        }
        riding.time += game.dt;
        let way = game.player.feet - std::mem::replace(&mut riding.before, game.player.feet);
        if game.dt <= 0.0 {
            return;
        }
        let speed = game.input.walk().length() * self.speed.unwrap_or(ON_FOOT);
        let gait = Gait::of(game.player.standing(), way.y / game.dt, speed);
        if gait != riding.gait {
            (riding.gait, riding.time) = (gait, 0.0);
        }
        let Some(saddle) = &riding.saddle else { return };
        let clips = saddle.clips.get(&gait).or_else(|| saddle.clips.get(&Gait::Stand));
        if let Some((ride, rider)) = clips {
            game.cast.animated(riding.ride, *ride, true);
            game.cast.animated(RIDER, *rider, true);
        }
    }

    fn ride_or_choose(&mut self, game: &mut Game) {
        let last = self.last.filter(|id| self.rides.iter().any(|ride| ride.id == *id));
        match (last, self.rides.as_slice()) {
            (Some(id), _) => self.call(id),
            (None, [only]) => self.call(only.id),
            _ => game.open(LIST),
        }
    }
}

fn name(ride: &Ride) -> String {
    text(ride.name).unwrap_or_else(|| "A ride".into())
}

impl Feature for Mounts {
    fn name(&self) -> &'static str {
        "mounts"
    }

    fn wants(&self) -> &'static [Op] {
        &[mounts::LIST, mounts::ON, mounts::OFF, mounts::STATS]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        let me = game.me();
        if let Some(rides) = mounts::list(packet) {
            // The list without the ride that was called is a refusal; the server says why.
            let refused = |called: &Called| {
                called.sent.is_some() && !rides.iter().any(|ride| ride.out && ride.id == called.id)
            };
            self.called = self.called.take().filter(|called| !refused(called));
            self.rides = rides;
        } else if let Some((rider, ride)) = mounts::on(packet) {
            if rider == me && ride != RIDER {
                self.sit(game, ride);
            }
        } else if mounts::off(packet) == Some(me) {
            self.get_off(game);
        } else if let Some((guid, speed)) = mounts::speed(packet)
            && guid == me
        {
            /// (R) No ride is faster than 20; a larger number would outrun the ground.
            const MOST: f32 = 40.0;
            self.speed = Some(speed.min(MOST));
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            // The server puts rides away on the way, and every actor is gone.
            Event::Zone(_) => {
                self.get_off(game);
                self.called = None;
            }
            Event::Own(actor) => {
                self.own = Some(actor.clone());
                if self.riding.is_some()
                    && let Some(rider) = self.rider()
                {
                    game.cast.add(rider);
                }
            }
            Event::Added(actor) if actor.guid == mounts::actor(game.me()) => {
                // Without a name, or it would hang over the rider and take taps.
                game.cast.add(Actor { name: String::new(), interactable: false, ..(**actor).clone() });
                if self.called.is_some() {
                    game.send(&mounts::mount(actor.guid));
                }
            }
            Event::Removed { guid } if self.riding.as_ref().is_some_and(|riding| riding.ride == *guid) => {
                self.get_off(game);
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        let (last, own, loads) = (self.last, self.own.take(), self.loads.clone());
        // The next world begins with a new cast and a new desk; see `Event::Zone`.
        *self = Self { last, own, loads, riding: self.riding.take(), ..Self::default() };
    }

    fn update(&mut self, game: &mut Game) {
        self.since += game.dt;
        self.before = game.player.feet;
        if let Some(called) = &mut self.called {
            match &mut called.sent {
                None if self.since >= AGAIN_S => {
                    (called.sent, self.since) = (Some(0.0), 0.0);
                    game.send(&mounts::call(called.id));
                }
                None => {}
                Some(waited) => {
                    *waited += game.dt;
                    if *waited > ANSWER_S {
                        self.called = None;
                        game.say("The ride did not come.");
                    }
                }
            }
        }
        self.animate(game);
        self.place(game);
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        // The app has walked now: this is the last word on where the player is in this frame.
        self.stride(game);
        self.place(game);
        if self.riding.is_some() {
            let place = ui.slot(Edge::TopRight, Vec2::new(84.0, ROW));
            if ui.button(place, "Get off") {
                game.send(&mounts::dismount());
            }
        } else if !self.rides.is_empty() && !game.desk.goals {
            // Not in a battle: the server refuses it there, and the enemy's bar needs the room.
            let place = ui.slot(Edge::TopRight, Vec2::new(72.0, ROW));
            if ui.button_if(self.called.is_none(), place, "Ride") {
                self.ride_or_choose(game);
            }
        }
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        const HIGH: f32 = 56.0;
        let body = ui.window("Rides", Vec2::new(520.0, 380.0));
        if self.rides.is_empty() {
            ui.paragraph(body, WHITE, "You do not have a ride yet. Rides are sold in shops and found in some chests.");
            return;
        }
        let mut chosen = None;
        ui.list("mounts", body, self.rides.len(), HIGH, |ui, i, row| {
            let ride = &self.rides[i];
            let icon = Icon::Set(ride.icon);
            if ui.item(row, Some(&icon), &name(ride), if ride.out { "Get off" } else { "Ride" }) {
                chosen = Some((ride.id, ride.out));
            }
        });
        let Some((id, out)) = chosen else { return };
        if out {
            game.send(&mounts::dismount());
        } else {
            self.call(id);
        }
        game.close(LIST);
    }

    fn menu(&self) -> Option<Entry> {
        let icon = self.rides.first().map_or_else(|| Icon::file("icon_category_mounts_128.dds"), |ride| Icon::Set(ride.icon));
        Some(Entry { label: "Rides", icon, screen: LIST })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saddle_is_read_from_the_file_and_a_damaged_one_is_not() {
        let word = |kind: u8, word: &str| [&[kind, word.len() as u8 + 1], word.as_bytes(), &[0]].concat();
        let record = |kind: u8, inside: &[u8]| [&[kind, 0x80, inside.len() as u8], inside].concat();
        let place = [word(3, "SEAT0"), word(4, "saddleground_Loc_Stand")].concat();
        let file = [record(9, &[]), record(20, &[record(1, &place), word(9, "SaddleAir")].concat())].concat();
        let found = Seat { ride: "saddleair".into(), joint: "SEAT0".into(), rider: "saddleground".into() };
        assert_eq!(seat(&file), Some(found));
        for end in 0..file.len() {
            assert_eq!(seat(&file[..end]), None);
        }
        assert_eq!(records(&[1, 0xff, 0xff, 0xff, 0xff, 0xff]), []);
    }

    #[test]
    fn a_ride_runs_jumps_and_falls() {
        let gaits = [(true, 0.0, 0.0), (true, 2.0, 2.0), (true, 0.0, 12.5), (false, 3.0, 9.0), (false, -3.0, 0.0)];
        assert_eq!(gaits.map(|(on, rise, speed)| Gait::of(on, rise, speed)), Gait::ALL);
    }

    #[test]
    fn the_seat_follows_its_joints() {
        let quarter = Quat::from_rotation_y(FRAC_PI_2);
        let chain = |up| Chain { joints: vec![(up, quarter), (Vec3::Z, Quat::IDENTITY)], sways: HashMap::new() };
        assert!(chain(Vec3::Y).seat(Gait::Run, 0.3).distance(Vec3::new(1.0, 1.0, 0.0)) < 1e-5);
        // A ride of double size, for a rider whose clip is made for a lower one.
        let saddle = Saddle { ride: chain(Vec3::Y * 2.0), rider: chain(Vec3::Y), ..Saddle::default() };
        assert!(saddle.seat(Gait::Run, 0.3, 2.0).distance(Vec3::new(1.0, 3.0, 0.0)) < 1e-5);
    }
}
