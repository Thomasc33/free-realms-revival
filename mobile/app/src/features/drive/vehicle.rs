//! A car on the screen: its body, engine and tyres as the definition names them, and the camera
//! behind the player's own.
use crate::{
    feature::Game,
    library::Look,
    stage::{On, Shape, Shot},
};
use fr_driving::{
    car::{Car, Pose},
    rival::Rival,
    spec::{Spec, WHEELS},
    world::World,
};
use glam::{Mat3, Mat4, Quat, Vec3};

/// The parts of one car, to put on and take off the stage under `name`.
pub struct Body {
    name: String,
    parts: Vec<(Look, Vec3)>,
    tyres: Vec<Look>,
}

impl Body {
    pub fn new(name: String, spec: &Spec) -> Self {
        let paint = &spec.looks.paint;
        let look = |actor: &String| Look {
            actor: actor.clone(),
            textures: paint.clone(),
            tint: paint.first().cloned().unwrap_or_default(),
            color: None,
        };
        Self {
            name,
            parts: spec.looks.parts.iter().map(|part| (look(&part.model), part.at)).collect(),
            tyres: spec.looks.tyres.iter().take(WHEELS).map(look).collect(),
        }
    }

    fn put(&self, game: &mut Game, spec: &Spec, pose: &Pose, front: f32, rolled: f32, springs: [f32; WHEELS]) {
        let car = placement(pose);
        for (i, (look, at)) in self.parts.iter().enumerate() {
            let place = car * Mat4::from_translation(*at);
            game.mark(format!("{}.{i}", self.name), On::Me, Shape::Body { look: look.clone(), place });
        }
        for (i, look) in self.tyres.iter().enumerate() {
            let turn = Quat::from_rotation_y(if i < 2 { front } else { 0.0 }) * Quat::from_rotation_x(rolled);
            let at = spec.wheels[i] - Vec3::Y * springs[i];
            let place = car * Mat4::from_rotation_translation(turn, at);
            game.mark(format!("{}.t{i}", self.name), On::Me, Shape::Body { look: look.clone(), place });
        }
    }

    /// A car that stands on show, level, its wheels just touching.
    pub fn put_show(&self, game: &mut Game, spec: &Spec, floor: Vec3, turn: f32) {
        let springs = [spec.rest; WHEELS];
        let up = spec.rest + spec.front_radius - spec.wheels[0].y;
        let pose = Pose::new(floor + Vec3::Y * up, turn);
        self.put(game, spec, &pose, 0.0, 0.0, springs);
    }

    pub fn put_own(&self, game: &mut Game, car: &Car) {
        let look = car.look();
        self.put(game, car.spec(), &car.drawn(), look.front, look.rolled, look.springs);
    }

    pub fn put_rival(&self, game: &mut Game, rival: &Rival) {
        let spec = &rival.spec;
        self.put(game, spec, &rival.pose(), 0.0, rival.rolled, [spec.rest; WHEELS]);
    }

    pub fn remove(&self, game: &mut Game) {
        for i in 0..self.parts.len() {
            game.unmark(format!("{}.{i}", self.name));
        }
        for i in 0..self.tyres.len() {
            game.unmark(format!("{}.t{i}", self.name));
        }
    }
}

/// A car's own axes in the world.
pub fn placement(pose: &Pose) -> Mat4 {
    let [x, y, z] = pose.basis;
    Mat4::from_translation(pose.position) * Mat4::from_mat3(Mat3::from_cols(x, y, z))
}

/// The camera behind the car: (R) in every number.
#[derive(Default)]
pub struct Chase {
    /// Where it looks along, flat; follows the car's way with a delay.
    way: Option<Vec3>,
    rise: f32,
    fov: f32,
    /// How far behind the car it is; what stands in the way brings it nearer.
    long: Option<f32>,
    /// Where the car was, and how fast.
    last: Option<(Vec3, f32)>,
}

impl Chase {
    /// Only what stops the car, in `world`, stops the eye: the scenery's meshes also hold the curtains of
    /// the checkpoints, and bushes that a car drives through.
    pub fn shoot(&mut self, game: &mut Game, car: &Car, world: &World) {
        const BEHIND: f32 = 6.2;
        const OVER: f32 = 2.5;
        /// Metres in a second.
        const QUICK: f32 = 30.0;
        let pose = car.drawn();
        let speed = car.velocity().length();
        // Put down somewhere else: on the grid, or back on the track.
        let far = |(at, before): (Vec3, f32)| at.distance(pose.position) > 2.0 + 2.0 * speed.max(before) * game.dt;
        if self.last.is_some_and(far) {
            *self = Self::default();
        }
        self.last = Some((pose.position, speed));
        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
        let velocity = flat(car.velocity());
        let nose = flat(pose.forward()).normalize_or(Vec3::Z);
        // In a slide it shows more of where the car goes, and backwards it stays behind.
        let wanted = if velocity.dot(nose) > 4.0 { (nose * 2.0 + velocity.normalize_or_zero()).normalize_or(nose) } else { nose };
        let soft = |seconds: f32| 1.0 - (-game.dt / seconds).exp();
        let way = self.way.map_or(wanted, |old| old.lerp(wanted, soft(0.18)).normalize_or(wanted));
        self.way = Some(way);
        self.rise += (pose.forward().y.clamp(-0.5, 0.5) - self.rise) * soft(0.25);
        let fast = (speed / 45.0).min(1.0) * 0.12 + if car.boosting() { 0.12 } else { 0.0 };
        self.fov += (fast - self.fov) * soft(0.3);
        let head = pose.position + Vec3::Y * 1.3;
        let back = (Vec3::Y * (OVER - 1.3 - self.rise * BEHIND) - way * BEHIND).normalize_or(-way);
        let whole = BEHIND.hypot(OVER - 1.3);
        let free = world.ray(head, back, whole + 0.3).map_or(whole, |wall| (wall.distance - 0.3).max(1.0));
        // In quickly, out slowly, and never in a jump: an edge that the car only brushes past is behind it for
        // a few frames.
        let long = self.long.map_or(free, |old| {
            if free < old { old - ((old - free) * soft(0.05)).min(QUICK * game.dt) } else { old + (free - old) * soft(0.5) }
        });
        self.long = Some(long);
        let eye = head + back * long;
        let target = head + way * 6.0 + Vec3::Y * self.rise * 6.0;
        game.shoot(Shot { eye, target, fov_y: 1.0 + self.fov, alone: None });
    }
}
