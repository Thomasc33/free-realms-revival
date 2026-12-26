//! The car as the original drives it (`AppPhysics::WheeledBtVehicle`): a rigid body on four springs
//! without grip, and a fifth wheel, a probe under the middle, that carries the engine, the brakes
//! and all of the tyres' grip. Functions of `FreeRealms.exe` are named at the parts taken from them;
//! (R) marks what is a guess.
use crate::{
    spec::{GEARS, Grip, Hit, Spec, Tier, WHEELS},
    world::{Contact, Hold, World},
};
use glam::{Mat3, Quat, Vec3};
use std::{collections::VecDeque, sync::Arc};

/// The original's world runs in steps of a sixtieth (00fdc12a), whatever the frame rate.
pub const STEP: f32 = 1.0 / 60.0;
/// (R) A phone that stalled longer than this drops the time instead of racing to catch up.
const MOST_STEPS: u32 = 30;
const KMH: f32 = 3.6;
/// No spring pushes harder, newtons (0187c80c).
const MOST_SPRING: f32 = 18_000.0;
const FULL: f32 = 100.0;
/// (R) How much of a scrape along a wall turns into friction.
const WALL_FRICTION: f32 = 0.15;
/// (R) Seconds from leaving the course to standing on it again.
const PUT_BACK: f32 = 1.0;
/// Seconds between two hits of the same pair of cars.
const HIT_AGAIN: f32 = 0.5;
/// (R) N·s; a weaker one is a touch.
const HARD: f32 = 2000.0;
/// (R) Seconds of driving a put-back undoes, so that the car does not stand at the very edge.
const UNDONE: f32 = 1.0;
const REMEMBER: f32 = 0.25;
/// (R) Seconds over nothing at all until the car counts as fallen off the course.
const FALLS: f32 = 0.5;
/// How far down nothing must be.
const DEEP: f32 = 400.0;
/// (R) Metres that a car gets on in `WEDGED` seconds of gas or brake, or it is stuck.
const GETS_ON: f32 = 4.0;
const WEDGED: f32 = 4.0;
/// (R) A stuck car is put back at least this far, metres, and twice as far each time that it gets stuck
/// there again.
const BACK_OFF: f32 = 12.0;
const MOST_BACK: f32 = 100.0;

/// What the driver wants. The rest of the car's behaviour is its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    /// 0 to 1.
    pub gas: f32,
    /// 0 to 1: brakes, then drives backwards.
    pub brake: f32,
    /// -1 is left and 1 is right, as the driver sees it.
    pub steer: f32,
    /// Derby cars boost while it is held; karts boost from an item (`Car::boost`).
    pub boost: bool,
}

/// Where a car is. The rows of `basis` are the car's right (seen as left on the screen, the world is
/// right-handed), up and forward: the original's order, and the wire's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub basis: [Vec3; 3],
}

impl Pose {
    pub fn new(position: Vec3, heading: f32) -> Self {
        let turned = Quat::from_rotation_y(heading);
        Self::turned(position, turned)
    }

    pub(crate) fn turned(position: Vec3, q: Quat) -> Self {
        let m = Mat3::from_quat(q);
        Self { position, basis: [m.x_axis, m.y_axis, m.z_axis] }
    }

    pub fn forward(&self) -> Vec3 {
        self.basis[2]
    }

    /// About the up axis; 0 looks along +z.
    pub fn heading(&self) -> f32 {
        self.basis[2].x.atan2(self.basis[2].z)
    }

    /// `None` for anything that is not a rotation, such as a damaged packet.
    pub fn rotation(&self) -> Option<Quat> {
        let [x, y, z] = self.basis;
        let sound = self.position.is_finite()
            && self.basis.iter().all(|a| (a.length() - 1.0).abs() < 0.05)
            && x.cross(y).dot(z) > 0.9;
        sound.then(|| Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize())
    }
}

/// Another car, where it is now.
#[derive(Clone, Copy, Debug)]
pub struct Other {
    pub id: u64,
    pub pose: Pose,
    pub velocity: Vec3,
    pub half: Vec3,
}

impl Other {
    /// Its numbers come from the network: a damaged pose is nobody, and no car is faster than any
    /// car can be.
    fn sound(&self, most: f32) -> Option<Self> {
        self.pose.rotation()?;
        let fits = self.velocity.is_finite() && self.half.min_element() > 0.0 && self.half.max_element() < 100.0;
        // By axis first: the square of a huge number is infinite, and the clamp then makes it 0.
        let velocity = self.velocity.clamp(Vec3::splat(-most), Vec3::splat(most)).clamp_length_max(most);
        fits.then_some(Self { velocity, ..*self })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Drove through a checkpoint of the world: which, and where.
    Gate { gate: usize, at: Vec3 },
    /// Left the course; `PutBack` follows.
    Out,
    /// Did not get on for a while, whatever the driver did; `PutBack` follows.
    Stuck,
    PutBack,
    /// Ran into another car, or it into this one, this hard: closing speed times mass, N·s, the unit
    /// of the original's thresholds (+a10) and of the server's damage.
    Hit { other: u64, impact: f32 },
    /// Ran into a wall, m/s.
    Wall(f32),
    /// All wheels on the ground again after a jump, m/s downwards.
    Landed(f32),
}

#[derive(Clone, Copy, Debug)]
struct State {
    /// Of the centre of mass.
    position: Vec3,
    rotation: Quat,
    velocity: Vec3,
    /// In world axes.
    spin: Vec3,
}

/// What the screens show; nothing in here drives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// How far each spring is out, metres below its connection.
    pub springs: [f32; WHEELS],
    pub on_ground: [bool; WHEELS],
    /// Radians the front wheels are turned.
    pub front: f32,
    /// Radians a wheel has rolled.
    pub rolled: f32,
}

pub struct Car {
    spec: Arc<Spec>,
    now: State,
    before: State,
    /// Time not yet simulated.
    left_over: f32,
    /// Inverse inertia about the car's own axes.
    lightness: Vec3,
    /// Spheres that stand for the body against walls: places from the centre of mass, and radius.
    hull: Vec<(Vec3, f32)>,
    gear: usize,
    /// km/h along the nose.
    speed: f32,
    /// What the springs and the engine may reach now, km/h.
    top: f32,
    /// A kart's meter until the next boost, or a derby car's store of it.
    meter: f32,
    /// What is left of a kart's boost item.
    boost_left: f32,
    boosting: bool,
    sliding: bool,
    drafting: bool,
    airborne: bool,
    fall: f32,
    gripping: bool,
    /// Metres behind the leader.
    behind: f32,
    tier: usize,
    tier_age: f32,
    still: f32,
    hit: Option<Hit>,
    out: Option<f32>,
    /// Seconds over nothing.
    void: f32,
    /// Where the car was when it last got on, and how long the driver has tried since.
    held: (Vec3, f32),
    /// Where the car was stuck last, and how far back it was put.
    stuck: (Vec3, f32),
    safe: VecDeque<(f32, State)>,
    clock: f32,
    /// Which cars it ran into: how long until they count again, and how hard it was.
    recent: Vec<(u64, f32, f32)>,
    look: Look,
    touched: Vec<Contact>,
}

impl Car {
    pub fn new(spec: Arc<Spec>, at: Pose) -> Self {
        let rotation = at.rotation().unwrap_or_default();
        let position = if at.position.is_finite() { at.position } else { Vec3::ZERO };
        let now = State {
            position: position - rotation * spec.origin,
            rotation,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
        };
        let h = spec.half;
        // A box's inertia, as Bullet gives a convex body.
        let inertia = Vec3::new(h.y * h.y + h.z * h.z, h.x * h.x + h.z * h.z, h.x * h.x + h.y * h.y) * (spec.mass / 3.0);
        Self {
            hull: hull(&spec),
            lightness: inertia.recip(),
            now,
            before: now,
            left_over: 0.0,
            gear: 1,
            speed: 0.0,
            top: spec.top_speed,
            meter: if spec.collects_boost { 0.0 } else { FULL },
            boost_left: 0.0,
            boosting: false,
            sliding: false,
            drafting: false,
            airborne: false,
            fall: 0.0,
            gripping: false,
            behind: 0.0,
            tier: 0,
            tier_age: 0.0,
            still: 0.0,
            hit: None,
            out: None,
            void: 0.0,
            held: (now.position, 0.0),
            stuck: (now.position, 0.0),
            safe: VecDeque::from([(0.0, now)]),
            clock: 0.0,
            recent: Vec::new(),
            look: Look::default(),
            touched: Vec::new(),
            spec,
        }
    }

    pub fn spec(&self) -> &Arc<Spec> {
        &self.spec
    }

    /// Where the last step left the car: what the server is told.
    pub fn pose(&self) -> Pose {
        self.posed(&self.now)
    }

    /// Between the last two steps, so that any frame rate looks smooth.
    pub fn drawn(&self) -> Pose {
        let part = (self.left_over / STEP).clamp(0.0, 1.0);
        self.posed(&State {
            position: self.before.position.lerp(self.now.position, part),
            rotation: self.before.rotation.slerp(self.now.rotation, part),
            ..self.now
        })
    }

    fn posed(&self, state: &State) -> Pose {
        Pose::turned(state.position + state.rotation * self.spec.origin, state.rotation)
    }

    pub fn velocity(&self) -> Vec3 {
        self.now.velocity
    }
    pub fn spin(&self) -> Vec3 {
        self.now.spin
    }
    /// km/h along the nose, negative backwards.
    pub fn speed(&self) -> f32 {
        self.speed
    }
    /// 0 to 1.
    pub fn meter(&self) -> f32 {
        self.meter / FULL
    }
    pub fn boosting(&self) -> bool {
        self.boosting
    }
    pub fn sliding(&self) -> bool {
        self.sliding
    }
    pub fn drafting(&self) -> bool {
        self.drafting
    }
    pub fn airborne(&self) -> bool {
        self.airborne
    }
    /// Off the course and about to be put back.
    pub fn is_out(&self) -> bool {
        self.out.is_some()
    }
    pub fn look(&self) -> &Look {
        &self.look
    }

    /// The server made a boost item of a kart's full meter (33/23).
    pub fn empty_meter(&mut self) {
        self.meter = 0.0;
    }
    /// A derby pick-up fills the store (34/15 kind 2), out of 100. The number is what is in it then, not what
    /// is added: 009f39b0 writes it over the old one.
    pub fn fill_meter(&mut self, to: f32) {
        if to.is_finite() {
            self.meter = to.clamp(0.0, FULL);
        }
    }
    /// A boost item was used (33/20).
    pub fn boost(&mut self) {
        self.boost_left = FULL;
    }
    /// A missile or a mine went off at the car (00fe3c50, 00fe3d30).
    pub fn strike(&mut self, hit: Hit) {
        self.hit = Some(hit);
    }
    /// The gap to the leader from the last standings, metres.
    pub fn set_behind(&mut self, metres: f32) {
        if metres.is_finite() {
            self.behind = metres.max(0.0);
        }
    }

    /// Stand still somewhere else: the grid, or the server's own reset (34/18).
    pub fn place(&mut self, at: Pose) {
        let Some(rotation) = at.rotation() else { return };
        let position = at.position - rotation * self.spec.origin;
        self.set_down(State { position, rotation, velocity: Vec3::ZERO, spin: Vec3::ZERO });
        self.safe.clear();
        self.safe.push_back((self.clock, self.now));
    }

    fn set_down(&mut self, state: State) {
        (self.now, self.before) = (state, state);
        (self.gear, self.speed, self.out, self.hit) = (1, 0.0, None, None);
        (self.boost_left, self.still, self.fall, self.void) = (0.0, 0.0, 0.0, 0.0);
        self.held = (state.position, 0.0);
        self.top = self.spec.top_speed;
    }

    /// Put the car back where it last stood well on the course.
    pub fn put_back(&mut self) {
        while self.safe.len() > 1 && self.safe.back().is_some_and(|(at, _)| self.clock - at < UNDONE) {
            self.safe.pop_back();
        }
        let (stuck, away) = self.stuck;
        while self.safe.len() > 1 && self.safe.back().is_some_and(|(_, state)| state.position.distance(stuck) < away) {
            self.safe.pop_back();
        }
        let Some((_, state)) = self.safe.back().copied() else { return };
        // Level, in case it stood on a bank.
        let ahead = state.rotation * Vec3::Z;
        let rotation = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
        let position = state.position + Vec3::Y * 0.2;
        self.set_down(State { position, rotation, velocity: Vec3::ZERO, spin: Vec3::ZERO });
    }

    /// Simulate `seconds` more. The steps are the same at any frame rate; what is left over counts
    /// for the next call.
    pub fn advance(&mut self, seconds: f32, controls: &Controls, world: &World, others: &[Other], events: &mut Vec<Event>) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let most = self.spec.absolute_top / KMH;
        let others: Vec<Other> = others.iter().filter_map(|other| other.sound(most)).collect();
        self.left_over += seconds;
        let mut steps = 0;
        while self.left_over >= STEP {
            self.left_over -= STEP;
            steps += 1;
            if steps > MOST_STEPS {
                self.left_over = 0.0;
                break;
            }
            self.step(controls, world, &others, events);
        }
    }

    fn step(&mut self, controls: &Controls, world: &World, others: &[Other], events: &mut Vec<Event>) {
        let spec = Arc::clone(&self.spec);
        let clean = |v: f32, least: f32| if v.is_finite() { v.clamp(least, 1.0) } else { 0.0 };
        let mut wish = Controls {
            gas: clean(controls.gas, 0.0),
            brake: clean(controls.brake, 0.0),
            steer: clean(controls.steer, -1.0),
            boost: controls.boost,
        };
        self.before = self.now;
        self.clock += STEP;
        if let Some(since) = &mut self.out {
            wish = Controls::default();
            *since += STEP;
            if *since >= PUT_BACK {
                self.put_back();
                events.push(Event::PutBack);
            }
        }
        let axes = Mat3::from_quat(self.now.rotation);
        let (right, up, ahead) = (axes.x_axis, axes.y_axis, axes.z_axis);

        // The gear and the engine: 00feaa7f, 00fe8160.
        if self.gear + 1 < GEARS && self.speed > spec.gears[self.gear].up_at {
            self.gear += 1;
        } else if self.gear > 0 && self.speed < spec.gears[self.gear - 1].up_at {
            self.gear -= 1;
        }
        let engine = wish.gas * spec.gears[self.gear].drive - wish.brake * spec.gears[self.gear].brake;

        self.pick_tier(&spec);
        let tier = spec.tiers.get(self.tier).copied().unwrap_or_default();
        self.drafting = others.iter().any(|other| self.drafts(&spec, other));
        self.feed_meter(&spec, &tier, wish.boost);
        let mut force = Vec3::ZERO;
        if self.boosting && !self.airborne && self.gripping {
            force += ahead * spec.boost_force;
        }
        self.limit_top(&spec, &tier);

        let spin_from_hit = self.hit.take().map(|hit| {
            let v = &mut self.now.velocity;
            *v = Vec3::new(v.x * (1.0 - hit.slowed), hit.up / KMH, v.z * (1.0 - hit.slowed));
            up * hit.spin
        });

        // From here on 00ffca80. The springs and the probe look straight down from the car.
        let mut feet: [Option<Contact>; WHEELS] = [None; WHEELS];
        let down = -up;
        for (i, foot) in feet.iter_mut().enumerate() {
            let radius = if i < 2 { spec.front_radius } else { spec.rear_radius };
            let from = self.now.position + self.now.rotation * (spec.wheels[i] + spec.origin);
            *foot = world.ray(from, down, spec.rest + radius);
        }
        let probe_from = self.now.position + self.now.rotation * (spec.probe + spec.origin);
        const PROBE_RADIUS: f32 = 0.1;
        let probe = world.ray(probe_from, down, spec.probe_rest + PROBE_RADIUS);
        let pair = |a: usize| feet[a].is_some() && feet[a + 1].is_some();
        let was_airborne = std::mem::replace(&mut self.airborne, !pair(0) && !pair(2));
        self.fall = if self.airborne { self.fall.max(-self.now.velocity.y) } else { self.fall };
        if was_airborne && !self.airborne {
            events.push(Event::Landed(std::mem::take(&mut self.fall)));
        }
        self.gripping = feet.iter().flatten().any(|c| c.surface.grip != 0 && c.surface.hold == Hold::None);

        let held = probe.filter(|c| match c.surface.hold {
            Hold::None => false,
            Hold::Moving => self.speed > 0.0,
            Hold::Always => true,
        });
        let stuck = held.is_some_and(|c| c.surface.hold == Hold::Always);
        self.now.velocity -= held.map_or(Vec3::Y, |c| c.normal) * spec.gravity * STEP;
        self.right_itself(&spec, stuck, up, ahead);
        self.turn(&spec, stuck, &wish, axes, right, ahead);
        if let Some(spin) = spin_from_hit {
            self.now.spin += spin;
        }

        let load = |contact: &Contact, radius: f32, rest: f32, travel: f32, velocity: Vec3| {
            // 00ffb510 and 00ffbda0. On ground nearly along the ray the spring pushes ten times over.
            let slope = contact.normal.dot(down);
            let length = (contact.distance - radius).clamp(rest - travel, rest + travel);
            let (scale, closing) = if slope >= -0.1 { (10.0, 0.0) } else { (-1.0 / slope, -contact.normal.dot(velocity) / slope) };
            let damping = if closing < 0.0 { spec.compress } else { spec.relax };
            (((rest - length) * scale * spec.stiffness - damping * closing) * spec.mass).max(0.0)
        };
        let start = self.now;
        for (i, foot) in feet.iter().enumerate() {
            let radius = if i < 2 { spec.front_radius } else { spec.rear_radius };
            self.look.on_ground[i] = foot.is_some();
            self.look.springs[i] = foot.map_or(spec.rest, |c| (c.distance - radius).clamp(spec.rest - spec.travel, spec.rest + spec.travel));
            let Some(contact) = foot else { continue };
            let at = contact.point - start.position;
            let push = load(contact, radius, spec.rest, spec.travel, start.velocity + start.spin.cross(at));
            self.push(contact.normal * push.min(MOST_SPRING) * STEP, at);
        }

        self.sliding = false;
        if let Some(contact) = &probe {
            // The probe's own travel is Bullet's default, five metres: it never clamps.
            let at = contact.point - self.now.position;
            let moving = start.velocity + start.spin.cross(at);
            let weight = load(contact, PROBE_RADIUS, spec.probe_rest, 5.0, moving);
            if !self.airborne {
                let grip = spec.grips.get(&u32::from(contact.surface.grip)).copied().unwrap_or_default();
                self.drive(&spec, contact, right, engine, weight, &grip);
            }
        }
        if self.airborne && engine < 0.0 && self.speed > 0.0 {
            // Braking in the air slows the car along the ground (00fff0e6).
            let flat = Vec3::new(ahead.x, 0.0, ahead.z).normalize_or_zero();
            self.now.velocity += flat * engine * STEP / spec.mass;
        }
        self.now.velocity += force * STEP / spec.mass;
        self.hold_speed(&spec, up);

        // A checkpoint also counts when another car pushes this one through it.
        let from = self.now.position;
        self.meet(&spec, others, events);
        self.travel(&spec, world, from, events);
        self.look_for_trouble(world, wish.gas > 0.5 || wish.brake > 0.5, events);

        let ahead = self.now.rotation * Vec3::Z;
        self.speed = self.now.velocity.dot(ahead) * KMH;
        self.look.front = -wish.steer * spec.wheel_angle;
        self.look.rolled = (self.look.rolled + self.speed / KMH * STEP / spec.front_radius) % std::f32::consts::TAU;
        self.remember(&feet);
    }

    /// 00fed4c0: which help the gap to the leader earns, held for a while against flutter.
    fn pick_tier(&mut self, spec: &Spec) {
        let mut wanted = self.tier.min(spec.tiers.len().saturating_sub(1));
        while wanted + 1 < spec.tiers.len() && self.behind > spec.tiers[wanted].to {
            wanted += 1;
        }
        while wanted > 0 && self.behind < spec.tiers[wanted].from {
            wanted -= 1;
        }
        if wanted == self.tier {
            self.tier_age = 0.0;
        } else {
            self.tier_age += STEP;
            if self.tier_age > spec.tier_time {
                (self.tier, self.tier_age) = (wanted, 0.0);
            }
        }
    }

    /// 00feac96: close behind a car that drives fast the same way.
    fn drafts(&self, spec: &Spec, other: &Other) -> bool {
        let between = other.pose.position - self.now.position;
        let (own, its) = (self.now.velocity.normalize_or_zero(), other.velocity.normalize_or_zero());
        other.velocity.dot(other.pose.forward()) * KMH > spec.draft_min_speed
            && between.length() < spec.draft_reach
            && own.dot(its) > spec.draft_angle.cos()
            && its.dot(between) > 0.0
    }

    /// 00fec5a7: a kart collects by sliding and drafting and boosts from items; a derby car's store
    /// refills by itself and is spent while the button is held.
    fn feed_meter(&mut self, spec: &Spec, tier: &Tier, held: bool) {
        let mut gain = spec.boost_gain;
        if self.sliding {
            gain += spec.slide_gain + tier.slide_gain;
        }
        if self.drafting {
            gain += spec.draft_gain + tier.draft_gain;
        }
        if spec.collects_boost {
            self.meter = (self.meter + gain * STEP).min(FULL);
            self.boosting = self.boost_left > 0.0;
            self.boost_left = (self.boost_left - spec.boost_drain * STEP).max(0.0);
        } else if held && self.meter > 0.0 {
            self.meter = (self.meter - spec.boost_drain * STEP).max(0.0);
            self.boosting = true;
        } else {
            self.boosting = false;
            if !held {
                self.meter = (self.meter + gain * STEP).min(FULL);
            }
        }
    }

    /// 00fecf03 to 00fed061: a boost lifts the limit at once; it sinks back slowly, and at half the
    /// pace while a boost still runs.
    fn limit_top(&mut self, spec: &Spec, tier: &Tier) {
        let (allowed, fade) = if self.boosting {
            (spec.boost_top + tier.boost_top, spec.boost_fade * 0.5)
        } else {
            (spec.top_speed, spec.boost_fade)
        };
        self.top = if self.top > allowed { (self.top + fade.min(0.0) * STEP).max(allowed) } else { allowed };
        if fade >= 0.0 {
            // Most derby cars carry a rising number here; the original's limit then stays where the
            // boost left it. (R) They lose it at once instead.
            self.top = allowed;
        }
    }

    /// 00ffcbbc: in the air the car turns its wheels towards the ground. A derby car does so only
    /// once it lies on its back (+aa4, +aa8).
    fn right_itself(&mut self, spec: &Spec, stuck: bool, up: Vec3, ahead: Vec3) {
        if spec.rights_when_still {
            let lies = up.y < 0.0 && self.speed.abs() < spec.still_speed;
            self.still = if lies || (self.still > spec.still_time && self.airborne) { self.still + STEP } else { 0.0 };
            if self.still <= spec.still_time {
                return;
            }
        }
        if !self.airborne || stuck || up.y > 0.999 {
            return;
        }
        let spin = if up.y < -0.999 {
            ahead * spec.righting
        } else {
            up.cross(Vec3::Y).normalize_or_zero() * (1.0 - up.y) * 0.5 * spec.righting
        };
        // Karts keep their turning about the vertical.
        self.now.spin = Vec3::new(spin.x, self.now.spin.y, spin.z);
    }

    /// 00ffd058 to 00ffd259 and 00fe8299: the turning rate follows the wheel within a few steps, at
    /// any speed; there is no friction to it.
    fn turn(&mut self, spec: &Spec, stuck: bool, wish: &Controls, axes: Mat3, right: Vec3, ahead: Vec3) {
        let speed = self.speed.abs();
        let span = spec.fast_turn_to - spec.fast_turn_from;
        let extra = if speed > spec.fast_turn_from && speed < spec.fast_turn_to && span > 0.0 {
            (speed - spec.fast_turn_from) * spec.fast_turn / span
        } else {
            0.0
        };
        let limit = extra + if self.gripping { spec.turn } else { spec.air_turn };
        let mut local = axes.transpose() * self.now.spin;
        local.y = if stuck {
            // On a wall the car turns into the way it goes instead.
            let way = self.now.velocity.normalize_or_zero();
            let off = way.dot(ahead).clamp(-1.0, 1.0).acos();
            let side = way.dot(right);
            limit * if side > 0.0 { off } else if side < 0.0 { -off } else { 0.0 }
        } else {
            // Turning to the driver's right is a negative turn about the up axis.
            (3.0 * local.y - wish.steer * limit) * 0.25
        };
        self.now.spin = axes * local;
    }

    /// 00ffe600, the part for the fifth wheel. Its two impulses act on the centre of mass.
    fn drive(&mut self, spec: &Spec, contact: &Contact, right: Vec3, engine: f32, weight: f32, grip: &Grip) {
        let n = contact.normal;
        let axle = (right - n * right.dot(n)).normalize_or_zero();
        let along = axle.cross(n).normalize_or_zero();
        let at = contact.point - self.now.position;
        let moving = self.now.velocity + self.now.spin.cross(at);
        // Bullet takes a fifth of the sideways speed away in each step (01184831).
        let mut side = -0.2 * moving.dot(axle) * spec.mass;
        let mut forward = if engine != 0.0 {
            engine * STEP
        } else {
            (-moving.dot(along) * spec.mass).clamp(-spec.coasting, spec.coasting)
        };
        let weight = weight * STEP;
        let (most_side, most_forward) = (grip.side * weight, grip.forward * weight);
        let half = 0.5 * forward;
        const LEAST: f32 = 0.0006;
        let slides = most_side < LEAST
            || most_forward < LEAST
            || (side / most_side).powi(2) + (half / most_forward).powi(2) >= 1.0;
        if slides {
            self.sliding = true;
            let pull = side.hypot(half).max(1e-6);
            side *= (grip.side_sliding * weight / pull).min(1.0);
            forward *= (grip.forward_sliding * weight / pull).min(1.0);
        }
        self.now.velocity += (along * forward + axle * side) / spec.mass;
    }

    /// 00ffd880 on: the whole speed is held under the limit, and the speed along the car's up axis
    /// under the original's own (+84).
    fn hold_speed(&mut self, spec: &Spec, up: Vec3) {
        let v = &mut self.now.velocity;
        let speed = v.length() * KMH;
        let most = self.top.min(spec.absolute_top);
        // In the air only the absolute limit holds, or every long jump would hang. (R)
        let most = if self.airborne { spec.absolute_top } else { most };
        if speed > most {
            *v *= most / speed;
        }
        let rise = v.dot(up);
        let least = spec.absolute_top / KMH;
        *v += up * (rise.clamp(-least, least) - rise);
        self.now.spin = self.now.spin.clamp_length_max(20.0);
    }

    fn push(&mut self, impulse: Vec3, at: Vec3) {
        self.now.velocity += impulse / self.spec.mass;
        self.now.spin += self.lighten(at.cross(impulse));
    }

    /// World inverse inertia times a vector.
    fn lighten(&self, v: Vec3) -> Vec3 {
        self.now.rotation * ((self.now.rotation.inverse() * v) * self.lightness)
    }

    /// (R) Cars are upright boxes to each other. The original moves only its own car, and tells the
    /// server how hard the hit was; so does this one.
    fn meet(&mut self, spec: &Spec, others: &[Other], events: &mut Vec<Event>) {
        for (_, wait, _) in &mut self.recent {
            *wait -= STEP;
        }
        self.recent.retain(|(_, wait, _)| *wait > 0.0);
        // Together they push it less than half a wall sphere, or `travel` finds it behind the wall.
        let mut room = self.hull.iter().map(|h| h.1).fold(0.5, f32::min) * 0.5;
        for other in others {
            let own = self.posed(&self.now);
            let Some((away, depth)) = overlap(&own, spec.half, &other.pose, other.half) else { continue };
            let closing = (other.velocity - self.now.velocity).dot(away);
            let shift = (depth.min(0.5) * 0.5).min(room);
            room -= shift;
            self.now.position += away * shift;
            if closing > 0.0 {
                // As two cars of the same weight that do not bounce.
                self.now.velocity += away * closing * 0.5;
            }
            let impact = closing.max(0.0) * spec.mass;
            // A soft touch does not hide a hard hit right behind it.
            match self.recent.iter_mut().find(|(id, ..)| *id == other.id) {
                Some((.., hard)) if impact <= *hard * 2.0 || impact < HARD => continue,
                Some(hit) => *hit = (other.id, HIT_AGAIN, impact),
                None => self.recent.push((other.id, HIT_AGAIN, impact)),
            }
            let step = spec.knock_at.iter().take_while(|&&at| at > 0.0 && impact >= at).count();
            let lift = if step > 0 { spec.knock_up.get(step - 1).copied().unwrap_or(0.0) } else { 0.0 };
            self.now.velocity += (away * spec.car_push + Vec3::Y * lift) * STEP / spec.mass;
            events.push(Event::Hit { other: other.id, impact });
        }
    }

    /// Move, in pieces short enough that no wall is skipped, and stop at what is in the way.
    /// `from` is where the step began.
    fn travel(&mut self, spec: &Spec, world: &World, mut from: Vec3, events: &mut Vec<Event>) {
        let smallest = self.hull.iter().map(|h| h.1).fold(f32::MAX, f32::min);
        let pieces = (self.now.velocity.length() * STEP / (smallest * 0.5)).ceil().clamp(1.0, 8.0);
        let dt = STEP / pieces;
        let mut hardest = 0.0f32;
        for _ in 0..pieces as usize {
            self.now.position += self.now.velocity * dt;
            let spin = self.now.spin * dt;
            self.now.rotation = (Quat::from_scaled_axis(spin) * self.now.rotation).normalize();
            let mut touched = std::mem::take(&mut self.touched);
            for i in 0..self.hull.len() {
                let (place, radius) = self.hull[i];
                touched.clear();
                world.touching(self.now.position + self.now.rotation * place, radius, &mut touched);
                // The deepest first; it often solves the others.
                touched.sort_by(|a, b| a.distance.total_cmp(&b.distance));
                for contact in &touched {
                    let center = self.now.position + self.now.rotation * place;
                    let depth = radius - (center - contact.point).dot(contact.normal);
                    if depth <= 0.0 {
                        continue;
                    }
                    self.now.position += contact.normal * depth;
                    let at = contact.point - self.now.position;
                    let speed = self.now.velocity + self.now.spin.cross(at);
                    let closing = -speed.dot(contact.normal);
                    if closing <= 0.0 {
                        continue;
                    }
                    let lever = at.cross(contact.normal);
                    let ease = 1.0 / spec.mass + lever.dot(self.lighten(lever));
                    let impulse = closing / ease;
                    let along = speed + contact.normal * closing;
                    let drag = along.normalize_or_zero() * (WALL_FRICTION * impulse).min(along.length() * spec.mass);
                    self.push(contact.normal * impulse - drag, at);
                    if contact.normal.y < 0.6 {
                        hardest = hardest.max(closing);
                    }
                }
            }
            self.touched = touched;
            let to = self.now.position;
            if let Some(gate) = world.gate_between(from, to) {
                events.push(Event::Gate { gate, at: self.posed(&self.now).position });
            }
            from = to;
        }
        if hardest > 1.0 {
            events.push(Event::Wall(hardest));
        }
        // Nothing real leads here; a car that is nowhere must not stay there.
        let s = &self.now;
        if !(s.position.is_finite() && s.velocity.is_finite() && s.spin.is_finite() && s.rotation.is_finite()) {
            self.now = self.before;
            self.put_back();
            events.push(Event::PutBack);
        }
    }

    /// Fallen off the course, or wedged somewhere in it: a second later the car is put back.
    fn look_for_trouble(&mut self, world: &World, tries: bool, events: &mut Vec<Event>) {
        if self.out.is_some() {
            return;
        }
        let at = self.now.position;
        let below = || world.ray(at + Vec3::Y, Vec3::NEG_Y, DEEP).is_some();
        self.void = if !self.airborne || below() { 0.0 } else { self.void + STEP };
        if at.distance(self.held.0) > GETS_ON {
            self.held = (at, 0.0);
        } else if tries {
            self.held.1 += STEP;
        }
        let event = if self.void > FALLS || world.is_under(at) {
            Event::Out
        } else if self.held.1 > WEDGED {
            let (last, away) = self.stuck;
            let again = away > 0.0 && last.distance(at) < BACK_OFF;
            self.stuck = (at, if again { (away * 2.0).min(MOST_BACK) } else { BACK_OFF });
            Event::Stuck
        } else {
            return;
        };
        self.out = Some(0.0);
        events.push(event);
    }

    fn remember(&mut self, feet: &[Option<Contact>; WHEELS]) {
        let due = self.safe.back().is_none_or(|(at, _)| self.clock - at >= REMEMBER);
        let stands = feet.iter().flatten().filter(|c| c.surface.grip != 0).count() == WHEELS;
        let level = (self.now.rotation * Vec3::Y).y > 0.8;
        if due && stands && level && self.out.is_none() && self.speed > 10.0 {
            self.safe.push_back((self.clock, self.now));
            if self.safe.len() > 40 {
                self.safe.pop_front();
            }
        }
    }
}

/// (R) The body of a car against walls. A kart's own mesh (`kt_kart08_body_bbe.cdt`) starts 0.47 m
/// over the ground, or it would scrape; a derby car's bodies have none, so theirs is the box of the
/// definition, off the ground.
fn hull(spec: &Spec) -> Vec<(Vec3, f32)> {
    let radius = (spec.half.x * 0.5).min(spec.half.y);
    let (side, end) = (spec.half.x - radius, spec.half.z - radius);
    let height = radius + 0.45;
    [-end, 0.0, end]
        .into_iter()
        .flat_map(|z| [-side, side].map(|x| (Vec3::new(x, height, z) + spec.origin, radius)))
        .collect()
}

/// Two boxes that turn about the vertical only: which way is out for the first, and how far.
fn overlap(a: &Pose, half_a: Vec3, b: &Pose, half_b: Vec3) -> Option<(Vec3, f32)> {
    let between = a.position - b.position;
    if between.y.abs() > half_a.y + half_b.y || between.length_squared() > (half_a + half_b).length_squared() {
        return None;
    }
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or(Vec3::X);
    let boxes = [a, b].map(|p| (flat(p.basis[0]), flat(p.basis[2])));
    let reach = |axis: Vec3, (x, z): (Vec3, Vec3), half: Vec3| axis.dot(x).abs() * half.x + axis.dot(z).abs() * half.z;
    let mut least: Option<(Vec3, f32)> = None;
    for axis in [boxes[0].0, boxes[0].1, boxes[1].0, boxes[1].1] {
        let apart = between.dot(axis);
        let depth = reach(axis, boxes[0], half_a) + reach(axis, boxes[1], half_b) - apart.abs();
        if depth.is_nan() || depth <= 0.0 {
            return None;
        }
        if least.is_none_or(|(_, d)| depth < d) {
            least = Some((if apart < 0.0 { -axis } else { axis }, depth));
        }
    }
    least
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{spec::tests::definitions, world::Surface};

    /// A flat place, 1 km wide, with a wall across at z = 150.
    pub(crate) fn field() -> World {
        let mut world = World::default();
        let asphalt = Surface { grip: 101, hold: Hold::None };
        for i in -25..25 {
            for k in -25..25 {
                let at = |x: i32, z: i32| Vec3::new(x as f32 * 20.0, 0.0, z as f32 * 20.0);
                world.add([at(i, k), at(i + 1, k), at(i, k + 1)], asphalt);
                world.add([at(i + 1, k), at(i + 1, k + 1), at(i, k + 1)], asphalt);
            }
        }
        let wall = [[-500.0, -5.0], [500.0, -5.0], [0.0, 500.0]].map(|[x, y]| Vec3::new(x, y, 150.0));
        world.add(wall, Surface::default());
        world
    }

    fn drive(car: &mut Car, world: &World, controls: Controls, seconds: f32, frame: f32) -> Vec<Event> {
        let mut events = Vec::new();
        for _ in 0..(seconds / frame).round() as usize {
            car.advance(frame, &controls, world, &[], &mut events);
        }
        events
    }

    #[test]
    fn every_car_stands_drives_turns_and_stops_at_a_wall() {
        let world = field();
        for (name, bytes) in definitions() {
            let spec = Arc::new(Spec::read(&bytes).unwrap().0);
            // The last gear does not pull, so without a boost some cars never reach their top speed.
            let gives_up = spec.gears[1..GEARS - 1].iter().fold(0.0, |most: f32, gear| most.max(gear.up_at));
            let top = spec.top_speed.min(gives_up) / KMH;
            let mut car = Car::new(spec, Pose::new(Vec3::new(0.0, 0.5, -400.0), 0.0));
            drive(&mut car, &world, Controls::default(), 3.0, STEP);
            let rest = car.pose();
            assert!(rest.position.y.abs() < 0.3 && rest.basis[1].y > 0.999, "{name} rests at {rest:?}");
            assert!(car.velocity().length() < 0.1, "{name} creeps");

            let gas = Controls { gas: 1.0, ..Controls::default() };
            drive(&mut car, &world, gas, 9.0, STEP);
            let speed = car.velocity().length();
            assert!(speed > top * 0.9 && speed < top * 1.05, "{name}: {speed} of {top} m/s");

            // To the driver's right is towards -x when looking along +z.
            let mut turning = Car::new(car.spec().clone(), Pose::new(Vec3::new(0.0, 0.2, -400.0), 0.0));
            drive(&mut turning, &world, gas, 2.0, STEP);
            drive(&mut turning, &world, Controls { steer: 1.0, ..gas }, 0.5, STEP);
            assert!(turning.pose().position.x < -0.2 && turning.pose().heading() < -0.2, "{name}");

            let events = drive(&mut car, &world, gas, 12.0, STEP);
            assert!(events.iter().any(|e| matches!(e, Event::Wall(_))), "{name} met no wall");
            assert!(car.pose().position.z < 150.0, "{name} went through: {:?}", car.pose());
        }
    }

    #[test]
    fn the_same_steps_at_any_frame_rate() {
        let (world, spec) = (field(), Arc::new(Spec::read(&definitions()["kt_kart08"]).unwrap().0));
        let run = |frame: f32| {
            let mut car = Car::new(spec.clone(), Pose::new(Vec3::new(0.0, 0.3, -400.0), 0.0));
            drive(&mut car, &world, Controls { gas: 1.0, steer: 0.3, ..Controls::default() }, 4.0, frame);
            car.pose()
        };
        // Powers of two, so that the frames add up to the same time exactly.
        let (slow, fast) = (run(1.0 / 32.0), run(1.0 / 128.0));
        assert_eq!(slow, fast);
        assert!(slow.position.distance(Vec3::new(0.0, 0.0, -400.0)) > 20.0);
    }

    #[test]
    fn nonsense_from_the_network_moves_nobody() {
        let (world, cars) = (field(), definitions());
        let spec = Arc::new(Spec::read(&cars["kt_kart08"]).unwrap().0);
        for (travel, coasting) in [(-1.0, 25.0), (0.1, -1.0), (f32::NAN, 25.0)] {
            assert!(!Spec { travel, coasting, ..(*spec).clone() }.sound());
        }
        let start = Pose::new(Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut car = Car::new(spec.clone(), start);
        let other = |position, velocity, half| Other { id: 1, pose: Pose { position, ..start }, velocity, half };
        let near = Vec3::new(0.5, 0.1, 0.5);
        let bad = [
            other(Vec3::NAN, Vec3::ZERO, spec.half),
            other(near, Vec3::NAN, spec.half),
            other(near, Vec3::ZERO, Vec3::NAN),
            other(near, Vec3::ZERO, Vec3::INFINITY),
            Other { pose: Pose { basis: [Vec3::ZERO; 3], ..start }, ..other(near, Vec3::ZERO, spec.half) },
        ];
        let mut events = Vec::new();
        for _ in 0..60 {
            car.advance(STEP, &Controls { gas: f32::NAN, steer: f32::INFINITY, ..Controls::default() }, &world, &bad, &mut events);
        }
        assert!(events.is_empty() && car.pose().position.distance(start.position) < 0.3, "{events:?} {:?}", car.pose());

        // A real one pushes, however fast it says it is.
        let real = other(Vec3::new(0.0, 0.1, -1.9 * spec.half.z), Vec3::Z * 1e30, spec.half);
        car.advance(STEP, &Controls::default(), &world, &[real], &mut events);
        let most = spec.absolute_top / KMH * spec.mass * 1.01;
        assert!(matches!(events[..], [Event::Hit { other: 1, impact }] if impact > 1000.0 && impact < most), "{events:?}");
        assert!(car.velocity().is_finite());
    }

    #[test]
    fn other_cars_push_nobody_through_a_wall() {
        let world = field();
        for (name, abreast, wide) in [("kt_kart08", 4, 1.2), ("dm_crusher_claw", 2, 2.05)] {
            let spec = Arc::new(Spec::read(&definitions()[name]).unwrap().0);
            let half = spec.half;
            let mut car = Car::new(spec, Pose::new(Vec3::new(3.0, 0.3, 150.0 - half.z - 0.3), 0.0));
            drive(&mut car, &world, Controls::default(), 1.0, STEP);
            let gas = Controls { gas: 1.0, ..Controls::default() };
            let mut behind = 150.0 - 3.0 * half.z - 6.3;
            for _ in 0..600 {
                behind = (behind + 25.0 * STEP).min(150.0 - half.z);
                let velocity = if behind < 150.0 - half.z { Vec3::Z * 25.0 } else { Vec3::ZERO };
                let others: Vec<_> = (0..abreast)
                    .map(|i| {
                        let x = 3.0 + (i as f32 - (abreast - 1) as f32 * 0.5) * wide * half.x;
                        Other { id: i + 1, pose: Pose::new(Vec3::new(x, 0.0, behind), 0.0), velocity, half }
                    })
                    .collect();
                car.advance(STEP, &gas, &world, &others, &mut Vec::new());
                assert!(car.pose().position.z < 151.5, "{name} was pushed to {:?}", car.pose().position);
            }
        }
    }

    #[test]
    fn a_push_hides_no_checkpoint() {
        let spec = Arc::new(Spec::read(&definitions()["kt_kart08"]).unwrap().0);
        let mut world = field();
        world.add_gate([[-50.0, -5.0], [50.0, -5.0], [0.0, 90.0]].map(|[x, y]| Vec3::new(x, y, 0.0)));
        let gas = Controls { gas: 1.0, ..Controls::default() };
        for i in 0..100 {
            let mut car = Car::new(spec.clone(), Pose::new(Vec3::new(0.0, 0.1, -20.0 + i as f32 * 0.02), 0.0));
            let mut events = Vec::new();
            while car.pose().position.z < 3.0 {
                // Another one is always a little inside of its back.
                let pose = car.pose();
                let behind = Pose::new(pose.position - Vec3::Z * (2.0 * spec.half.z - 0.6), 0.0);
                let other = Other { id: 1, pose: behind, velocity: car.velocity() + Vec3::Z * 2.0, half: spec.half };
                car.advance(STEP, &gas, &world, &[other], &mut events);
            }
            let gates = events.iter().filter(|event| matches!(event, Event::Gate { .. })).count();
            assert_eq!(gates, 1, "start {i}");
        }
    }

    #[test]
    fn a_wedged_or_fallen_car_is_put_back() {
        let spec = Arc::new(Spec::read(&definitions()["kt_kart08"]).unwrap().0);
        let mut world = field();
        let gas = Controls { gas: 1.0, ..Controls::default() };
        let mut car = Car::new(spec, Pose::new(Vec3::new(0.0, 0.3, 60.0), 0.0));
        let events = drive(&mut car, &world, gas, 15.0, STEP);
        assert!(events.contains(&Event::Stuck) && events.contains(&Event::PutBack), "{events:?}");
        // Whoever only waits stays where they are.
        assert_eq!(drive(&mut car, &world, Controls::default(), 12.0, STEP).iter().filter(|e| **e == Event::Stuck).count(), 0);

        // Far under the field there is more of the world, so its lowest place does not tell.
        let deep = [[900.0, 0.0], [910.0, 0.0], [900.0, 9.0]].map(|[x, z]| Vec3::new(x, -900.0, z));
        world.add(deep, Surface::default());
        let safe = car.pose().position;
        car.now.position.y = -20.0;
        let events = drive(&mut car, &world, Controls::default(), 2.0, STEP);
        assert_eq!(events[..2], [Event::Out, Event::PutBack]);
        assert!(car.pose().position.distance(safe) < 100.0 && car.pose().position.y > -1.0);
    }
}
