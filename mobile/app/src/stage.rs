//! What features put into the world: a camera of their own, marks on actors and places, models, and
//! simple painted shapes.
use crate::{
    actor::{Player, stand},
    cast::{Cast, View},
    hud::{Color, Hud, Rect},
    icons::{Icon, Icons, Picture},
    library::{Library, Look},
    scene::{self, Camera, PaintVertex, Sphere},
};
use glam::{Mat4, Vec2, Vec3};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

/// A camera that a feature points itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    pub eye: Vec3,
    pub target: Vec3,
    /// Radians; the camera behind the player has 1.
    pub fov_y: f32,
    /// It shows the player alone, turned this way: others are not drawn, who may stand between.
    pub alone: Option<f32>,
}

impl Shot {
    pub fn camera(&self) -> Option<Camera> {
        let forward = (self.target - self.eye).try_normalize()?;
        (self.eye.is_finite() && self.fov_y > 0.05 && self.fov_y < 3.0).then_some(())?;
        // Straight up or down has no "up" to stand on.
        let forward = if forward.y.abs() > 0.999 { Vec3::new(0.03, forward.y, 0.0).normalize() } else { forward };
        Some(Camera { eye: self.eye, forward, fov_y: self.fov_y })
    }
}

/// What a mark follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum On {
    Actor(u64),
    /// The player.
    Me,
    Place(Vec3),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A picture above the head, this many points large. Seen through walls.
    Icon(Icon, f32),
    /// Words above the head.
    Text(String, Color),
    /// A ring on the ground.
    Ring(f32, Color),
    /// A column of light of this height.
    Beam(f32, Color),
    /// A model of the packs (`.adr`) standing there, turned by `yaw` and scaled.
    Model { file: String, yaw: f32, scale: f32 },
    /// A dressed model at a full placement, metres and world axes. The mark's `On` is not used.
    Body { look: Look, place: Mat4 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub on: On,
    pub shape: Shape,
}

/// Simple shapes in the world, drawn again every frame. Hidden by what stands before them.
#[derive(Default)]
pub struct Paint {
    pub vertices: Vec<PaintVertex>,
    pub runs: Vec<(Range<u32>, Option<Arc<Picture>>)>,
}

impl Paint {
    /// Corners in the order of reading: top left, top right, bottom left, bottom right.
    pub fn quad(&mut self, corners: [Vec3; 4], color: Color, picture: Option<Arc<Picture>>) {
        let shape = if picture.is_some() { [3.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let uv = if picture.is_some() { [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]] } else { [[0.0; 2]; 4] };
        if corners.iter().any(|corner| !corner.is_finite()) {
            return;
        }
        let first = self.vertices.len() as u32;
        let vertex = |i: usize| PaintVertex { position: corners[i].to_array(), uv: uv[i], color, shape };
        self.vertices.extend([0, 1, 2, 2, 1, 3].map(vertex));
        let same = |a: &Option<Arc<Picture>>| a.as_ref().map(Arc::as_ptr) == picture.as_ref().map(Arc::as_ptr);
        match self.runs.last_mut() {
            Some((range, last)) if same(last) => range.end = first + 6,
            _ => self.runs.push((first..first + 6, picture)),
        }
    }

    /// A line `wide` metres wide that turns its flat side to the camera.
    pub fn line(&mut self, eye: Vec3, a: Vec3, b: Vec3, wide: f32, color: Color) {
        let side = (b - a).cross(eye - a).normalize_or_zero() * wide * 0.5;
        self.quad([a - side, a + side, b - side, b + side], color, None);
    }

    pub fn ring(&mut self, center: Vec3, radius: f32, wide: f32, color: Color) {
        const PARTS: u32 = 40;
        let at = |i: u32, r: f32| {
            let (sin, cos) = (i as f32 / PARTS as f32 * std::f32::consts::TAU).sin_cos();
            center + Vec3::new(cos * r, 0.0, sin * r)
        };
        for i in 0..PARTS {
            let (inner, outer) = ((radius - wide).max(0.0), radius);
            self.quad([at(i, inner), at(i, outer), at(i + 1, inner), at(i + 1, outer)], color, None);
        }
    }

    /// A picture that faces the camera, `size` metres high.
    pub fn board(&mut self, eye: Vec3, center: Vec3, size: f32, color: Color, picture: Arc<Picture>) {
        let forward = (center - eye).normalize_or(Vec3::X);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::Z) * size * 0.5 * picture.aspect;
        let up = right.cross(forward).normalize_or(Vec3::Y) * size * 0.5;
        let corners = [center + up - right, center + up + right, center - up - right, center - up + right];
        self.quad(corners, color, Some(picture));
    }
}

/// A look that can be looked up: the file's name in small letters, and the colour by its bits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    actor: String,
    textures: Vec<String>,
    tint: String,
    color: Option<[u32; 3]>,
}

impl From<&Look> for Key {
    fn from(look: &Look) -> Self {
        Self {
            actor: look.actor.to_lowercase(),
            textures: look.textures.clone(),
            tint: look.tint.clone(),
            color: look.color.map(|color| color.map(f32::to_bits)),
        }
    }
}

/// `None` while a model loads, and for one that cannot be read.
struct Known {
    model: Option<Arc<scene::Model>>,
    /// Asked for since the last tidying.
    used: bool,
}

/// Models by look, read on a thread.
struct Models {
    jobs: Sender<(Key, Look)>,
    done: Receiver<(Key, Option<Arc<scene::Model>>)>,
    known: HashMap<Key, Known>,
}

impl Models {
    fn new(library: Arc<Library>) -> Self {
        let (jobs, queue) = mpsc::channel::<(Key, Look)>();
        let (finished, done) = mpsc::channel();
        std::thread::spawn(move || {
            for (key, look) in queue {
                let look = Look { actor: key.actor.clone(), ..look };
                let model = library.actor(&look.actor).and_then(|actor| library.dressed(&actor, &look, 0));
                let model = model.inspect_err(|error| library.failed(&look.actor, error)).ok();
                if finished.send((key, model)).is_err() {
                    return;
                }
            }
        });
        Self { jobs, done, known: HashMap::new() }
    }

    fn get(&mut self, look: &Look) -> Option<Arc<scene::Model>> {
        let key = Key::from(look);
        if let Some(known) = self.known.get_mut(&key) {
            known.used = true;
            return known.model.clone();
        }
        self.known.insert(key.clone(), Known { model: None, used: true });
        let _ = self.jobs.send((key, look.clone()));
        None
    }

    /// Take what is ready; one that was forgotten meanwhile is not wanted any more.
    fn collect(&mut self) {
        for (key, model) in self.done.try_iter() {
            if let Some(known) = self.known.get_mut(&key) {
                known.model = model;
            }
        }
    }

    /// Once a frame: over the limit, only what this frame shows stays.
    fn tidy(&mut self) {
        tidy(&mut self.known);
    }
}

fn tidy(known: &mut HashMap<Key, Known>) {
    /// (R) Enough for a race or a furnished room without loading anything twice.
    const KEPT: usize = 96;
    if known.len() > KEPT {
        known.retain(|_, one| one.used);
    }
    known.values_mut().for_each(|one| one.used = false);
}

/// How much the longest direction of a placement grows.
fn growth(place: &Mat4) -> f32 {
    [place.x_axis, place.y_axis, place.z_axis].map(|axis| axis.truncate().length()).into_iter().fold(0.0, f32::max)
}

#[derive(Default)]
pub struct Stage {
    /// Who points the camera, and where.
    pub shot: Option<(&'static str, Shot)>,
    /// By the feature that put them and its own name for them.
    pub marks: HashMap<(&'static str, String), Mark>,
    pub paint: Paint,
    models: Option<Models>,
    /// The marks' models at their places of this frame.
    pub instances: Vec<scene::Instance>,
}

impl Stage {
    pub fn open(&mut self, library: Arc<Library>) {
        *self = Self { models: Some(Models::new(library)), ..Self::default() };
    }

    /// Everything a feature put here goes with the place.
    pub fn clear(&mut self) {
        (self.shot, self.instances) = (None, Vec::new());
        self.marks.clear();
        if let Some(models) = &mut self.models {
            models.known.clear();
        }
    }

    /// Where the player's own body stands, turned as the camera wants it.
    pub fn me(&self, player: &Player) -> Mat4 {
        let yaw = self.shot.and_then(|(_, shot)| shot.alone).unwrap_or(player.yaw);
        stand(player.feet, yaw, 1.0)
    }

    pub fn begin(&mut self) {
        self.paint = Paint::default();
    }

    /// Put the marks where their actors are now.
    pub fn place(&mut self, cast: &Cast, me: Vec3) {
        self.instances.clear();
        if let Some(models) = &mut self.models {
            models.collect();
        }
        for mark in self.marks.values() {
            if let Shape::Body { look, place } = &mark.shape {
                if place.is_finite()
                    && let Some(model) = self.models.as_mut().and_then(|models| models.get(look))
                {
                    self.instances.push(instance(model, *place));
                }
                continue;
            }
            let Some((foot, _)) = foot(mark.on, cast, me) else { continue };
            match &mark.shape {
                Shape::Ring(radius, color) => self.paint.ring(foot + Vec3::Y * 0.08, *radius, 0.12, *color),
                Shape::Beam(high, color) => {
                    for side in [Vec3::X, Vec3::Z].map(|side| side * 0.35) {
                        let top = Vec3::Y * *high;
                        self.paint.quad([foot + top - side, foot + top + side, foot - side, foot + side], *color, None);
                    }
                }
                Shape::Model { file, yaw, scale } => {
                    let look = Look { actor: file.clone(), ..Look::default() };
                    let Some(model) = self.models.as_mut().and_then(|models| models.get(&look)) else { continue };
                    self.instances.push(instance(model, stand(foot, *yaw, *scale)));
                }
                Shape::Icon(..) | Shape::Text(..) | Shape::Body { .. } => {}
            }
        }
        if let Some(models) = &mut self.models {
            models.tidy();
        }
    }

    /// The marks that lie on the screen rather than in the world, except where they would be `covered`.
    pub fn label(&self, hud: &mut Hud, view: &View, icons: Option<&Icons>, cast: &Cast, me: Vec3, covered: &[Rect]) {
        let free = |room: Rect| !covered.iter().any(|other| other.meets(&room));
        for mark in self.marks.values() {
            let Some(at) = foot(mark.on, cast, me).and_then(|(_, top)| view.point(top)) else { continue };
            match &mark.shape {
                Shape::Icon(icon, size) => {
                    let rect = Rect::around(at - Vec2::new(0.0, size * 0.5 + 10.0), Vec2::splat(*size));
                    if free(rect) && let Some(picture) = icons.and_then(|icons| icons.get(icon)) {
                        hud.picture(rect, &picture, [1.0; 4]);
                    }
                }
                Shape::Text(text, color) => {
                    let at = at - Vec2::new(0.0, 16.0);
                    if free(hud.around(at, 11.0, text)) {
                        hud.centered(at, 11.0, *color, text);
                    }
                }
                _ => {}
            }
        }
    }
}

fn instance(model: Arc<scene::Model>, place: Mat4) -> scene::Instance {
    let bounds = Sphere {
        center: place.transform_point3(model.bounds.center),
        radius: model.bounds.radius * growth(&place),
    };
    scene::Instance { model, placement: scene::placement(place), bounds, id: 0 }
}

/// Where a mark's owner stands, and the top of its head.
fn foot(on: On, cast: &Cast, me: Vec3) -> Option<(Vec3, Vec3)> {
    match on {
        On::Actor(guid) => cast.get(guid).map(|person| (person.feet, person.top())),
        On::Me => Some((me, me + Vec3::Y * 2.1)),
        On::Place(at) => at.is_finite().then_some((at, at)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_looks_do_not_stay_for_ever() {
        let look = |i: usize| Key::from(&Look { actor: "Car.adr".into(), tint: i.to_string(), ..Look::default() });
        let mut known: HashMap<_, _> = (0..500).map(|i| (look(i), Known { model: None, used: i < 4 })).collect();
        tidy(&mut known);
        assert!(known.len() == 4 && known.contains_key(&look(3)));
        // Below the limit what is out of sight for a moment stays.
        tidy(&mut known);
        assert_eq!(known.len(), 4);
    }
}
