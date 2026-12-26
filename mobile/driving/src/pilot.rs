//! A driver for checks: it follows a line with the same controls a player has. It proves that the
//! tracks can be driven; no opponent uses it, those are the server's.
use crate::{
    car::{Car, Controls},
    world::World,
};
use glam::{Quat, Vec3};

const APART: f32 = 2.0;

pub struct Pilot {
    line: Vec<Vec3>,
    /// The line's end leads back to its start.
    round: bool,
    at: usize,
    /// How hard it dares to corner, m/s².
    grip: f32,
    stuck: Stuck,
}

/// Notices that a car does not get on, and backs it out.
#[derive(Default)]
struct Stuck {
    slow: f32,
    back: f32,
}

impl Stuck {
    fn free(&mut self, car: &Car, steer: f32, seconds: f32) -> Option<Controls> {
        let slow = car.speed().abs() < 6.0 && !car.is_out() && self.back <= 0.0;
        self.slow = if slow { self.slow + seconds } else { 0.0 };
        if self.slow > 1.5 {
            (self.slow, self.back) = (0.0, 1.2);
        }
        self.back -= seconds;
        (self.back > 0.0).then(|| Controls { brake: 1.0, steer: -steer.signum(), ..Controls::default() })
    }
}

/// The wheel that leads to `target`.
fn steer(car: &Car, target: Vec3) -> f32 {
    let pose = car.pose();
    let way = target - pose.position;
    // To the driver's right is positive; the car's own first axis points left.
    let (left, ahead) = (way.dot(pose.basis[0]), way.dot(pose.basis[2]));
    ((-left).atan2(ahead) * 2.5).clamp(-1.0, 1.0)
}

/// `target`, or the nearest place beside it with a free way there.
fn around(car: &Car, world: &World, target: Vec3) -> Vec3 {
    const SIDE: f32 = 1.1;
    let pose = car.pose();
    let from = pose.position + pose.basis[1] * 0.8;
    let way = target + Vec3::Y * 0.8 - from;
    let length = way.length();
    if length < 1.0 {
        return target;
    }
    // Something steep only: a slope is road.
    let blocked = |way: Vec3| {
        let side = Vec3::new(way.z, 0.0, -way.x).normalize_or_zero() * SIDE;
        [side, -side].iter().any(|side| world.ray(from + *side, way / length, length).is_some_and(|c| c.normal.y.abs() < 0.5))
    };
    let turns = [0.0f32, 0.15, -0.15, 0.3, -0.3, 0.5, -0.5, 0.75, -0.75];
    let free = turns.iter().map(|&turn| Quat::from_rotation_y(turn) * way).find(|&way| !blocked(way));
    pose.position + free.unwrap_or(way) - Vec3::Y * 0.8 + pose.basis[1] * 0.8
}

/// Runs into things, for a derby.
#[derive(Default)]
pub struct Ram(Stuck);

impl Ram {
    pub fn drive(&mut self, car: &Car, target: Vec3, seconds: f32) -> Controls {
        let steer = steer(car, target);
        let free = self.0.free(car, steer, seconds);
        free.unwrap_or(Controls { gas: if steer.abs() < 0.95 { 1.0 } else { 0.5 }, brake: 0.0, steer, boost: steer.abs() < 0.2 })
    }
}

impl Pilot {
    /// Through all of `points`, in order.
    pub fn new(points: &[Vec3], round: bool, grip: f32) -> Self {
        let n = points.len() as isize;
        let point = |i: isize| if round { points[i.rem_euclid(n) as usize] } else { points[i.clamp(0, n - 1) as usize] };
        let mut line = Vec::new();
        for i in 0..if round { n } else { n - 1 } {
            let [a, b, c, d] = [point(i - 1), point(i), point(i + 1), point(i + 2)];
            let pieces = (b.distance(c) / APART).ceil().max(1.0);
            // Tangents no longer than this stretch, or a short one after a long one makes a loop.
            let limit = b.distance(c);
            let (from, to) = (((c - a) * 0.5).clamp_length_max(limit), ((d - b) * 0.5).clamp_length_max(limit));
            for k in 0..pieces as usize {
                let t = k as f32 / pieces;
                let (t2, t3) = (t * t, t * t * t);
                line.push(
                    b * (2.0 * t3 - 3.0 * t2 + 1.0) + from * (t3 - 2.0 * t2 + t) + c * (3.0 * t2 - 2.0 * t3) + to * (t3 - t2),
                );
            }
        }
        if line.is_empty() {
            line.push(point(0));
        }
        Self { line, round, at: 0, grip, stuck: Stuck::default() }
    }

    /// Keep the line off the walls: a line through the checkpoints alone cuts the corners.
    pub fn between_walls(&mut self, world: &World) {
        const ROOM: f32 = 7.0;
        let n = self.line.len();
        let index = |i: usize, by: isize| {
            let i = i as isize + by;
            if self.round { i.rem_euclid(n as isize) as usize } else { i.clamp(0, n as isize - 1) as usize }
        };
        for _ in 0..12 {
            let old = self.line.clone();
            for i in 0..n {
                let (before, after) = (old[index(i, -1)], old[index(i, 1)]);
                let along = after - before;
                let side = Vec3::new(along.z, 0.0, -along.x).normalize_or_zero();
                if side == Vec3::ZERO {
                    continue;
                }
                let from = old[i] + Vec3::Y;
                // Something steep only: a slope is road.
                let free = |way: Vec3| {
                    world.ray(from, way, ROOM).filter(|c| c.normal.y.abs() < 0.5).map_or(ROOM, |c| c.distance)
                };
                let aside = (free(side) - free(-side)) * 0.25;
                let place = (old[i] + side * aside) * 0.6 + (before + after) * 0.2;
                // The road's height, if there is one near.
                let ground = world.ray(place + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map_or(place.y, |c| c.point.y + 0.3);
                self.line[i] = Vec3::new(place.x, ground, place.z);
            }
        }
    }

    /// The nearest place of the whole line, for a start somewhere on it.
    pub fn start_near(&mut self, position: Vec3) {
        let near = |i: &usize| self.line[*i].distance_squared(position);
        self.at = (0..self.line.len()).min_by(|a, b| near(a).total_cmp(&near(b))).unwrap_or(0);
    }

    fn ahead(&self, metres: f32) -> Vec3 {
        let i = self.at + (metres / APART) as usize;
        self.line[if self.round { i % self.line.len() } else { i.min(self.line.len() - 1) }]
    }

    /// The places it drives through, two metres apart.
    pub fn line(&self) -> &[Vec3] {
        &self.line
    }

    /// Of the line, 0 to 1.
    pub fn part(&self) -> f32 {
        self.at as f32 / self.line.len() as f32
    }

    pub fn finished(&self) -> bool {
        !self.round && self.at + 2 >= self.line.len()
    }

    pub fn drive(&mut self, car: &Car, world: &World, seconds: f32) -> Controls {
        let pose = car.pose();
        let n = self.line.len();
        let near = |i: usize| self.line[if self.round { i % n } else { i.min(n - 1) }].distance_squared(pose.position);
        self.at = (self.at..self.at + 25).min_by(|a, b| near(*a).total_cmp(&near(*b))).unwrap_or(self.at) % n;
        // Thrown off or backed far out: join the line again where it is nearest.
        if near(self.at) > 20.0 * 20.0 {
            self.start_near(pose.position);
        }
        let speed = car.velocity().length();
        let steer = steer(car, around(car, world, self.ahead(8.0 + speed * 0.35)));
        if let Some(free) = self.stuck.free(car, steer, seconds) {
            return free;
        }
        // The sharpest bend within braking distance decides the speed.
        let mut allowed = f32::MAX;
        for metres in [6.0, 14.0, 22.0, 30.0, 40.0, 50.0, 60.0f32] {
            let [a, b, c] = [metres - 6.0, metres, metres + 6.0].map(|m| {
                let p = self.ahead(m);
                Vec3::new(p.x, 0.0, p.z)
            });
            let (before, after) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
            let bend = before.angle_between(after) / 6.0;
            if bend.is_finite() {
                allowed = allowed.min((self.grip / bend.max(1e-3) + 2.0 * 12.0 * metres).sqrt());
            }
        }
        // The brake drives a car that rolls backwards on.
        let backwards = car.speed() < -1.0;
        let brake = if speed > allowed + 3.0 && !backwards { 1.0 } else { 0.0 };
        Controls { gas: if speed < allowed || backwards { 1.0 } else { 0.0 }, brake, steer, boost: steer.abs() < 0.2 }
    }
}
