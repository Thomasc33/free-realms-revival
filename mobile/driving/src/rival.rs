//! The other cars. The server sends where they are twenty times a second; between two messages they
//! go on as they went.
use crate::{
    car::{Other, Pose},
    spec::Spec,
};
use glam::{Quat, Vec3};
use std::sync::Arc;

/// (R) Seconds in which a car has mostly slid from where it was shown to where it is.
const CATCH_UP: f32 = 0.1;
/// Without news a car goes on for this long, then stands.
const LONGEST: f32 = 0.5;
/// Farther than this off, a car is put there at once.
const JUMP: f32 = 12.0;

/// (R) Radians a second with the wheel all the way round.
const FULL_TURN: f32 = 1.5;

pub struct Rival {
    pub guid: u64,
    pub spec: Arc<Spec>,
    pub boosting: bool,
    said: (Vec3, Quat),
    velocity: Vec3,
    age: f32,
    shown: (Vec3, Quat),
    /// Radians the wheels have rolled.
    pub rolled: f32,
    /// (R) How far the wheel is turned, 1 = right, from how fast the car turns: nobody sends it.
    pub steer: f32,
}

impl Rival {
    pub fn new(guid: u64, spec: Arc<Spec>, pose: &Pose) -> Option<Self> {
        let at = (pose.position, pose.rotation()?);
        Some(Self { guid, spec, boosting: false, said: at, velocity: Vec3::ZERO, age: 0.0, shown: at, rolled: 0.0, steer: 0.0 })
    }

    /// Hear where it is. A damaged pose changes nothing.
    pub fn hear(&mut self, pose: &Pose, velocity: Vec3, boosting: bool) {
        let Some(rotation) = pose.rotation().filter(|_| velocity.is_finite()) else { return };
        let heading = |rotation: Quat| rotation * Vec3::Z;
        let (old, new) = (heading(self.said.1), heading(rotation));
        // Two messages can come in one frame.
        let turned = old.cross(new).y.atan2(old.dot(new)) / self.age.max(0.05);
        self.steer = (-turned / FULL_TURN).clamp(-1.0, 1.0);
        self.said = (pose.position, rotation);
        self.velocity = velocity.clamp_length_max(self.spec.absolute_top);
        (self.age, self.boosting) = (0.0, boosting);
        if self.shown.0.distance(pose.position) > JUMP {
            self.shown = self.said;
        }
    }

    pub fn update(&mut self, dt: f32) {
        self.age += dt;
        if self.age > LONGEST {
            (self.velocity, self.steer) = (Vec3::ZERO, 0.0);
        }
        self.said.0 += self.velocity * dt;
        self.shown.0 += self.velocity * dt;
        let share = 1.0 - (-dt / CATCH_UP).exp();
        self.shown.0 = self.shown.0.lerp(self.said.0, share);
        self.shown.1 = self.shown.1.slerp(self.said.1, share);
        let ahead = self.velocity.dot(self.shown.1 * Vec3::Z);
        self.rolled = (self.rolled + ahead * dt / self.spec.front_radius) % std::f32::consts::TAU;
    }

    pub fn pose(&self) -> Pose {
        Pose::turned(self.shown.0, self.shown.1)
    }

    pub fn velocity(&self) -> Vec3 {
        self.velocity
    }

    pub fn other(&self) -> Other {
        Other { id: self.guid, pose: self.pose(), velocity: self.velocity, half: self.spec.half }
    }
}
