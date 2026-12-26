//! Portraits: small pictures of a head as the game itself draws it, so that one face can be told from
//! another. Each is painted once, one in a frame, and kept while it is used.
use super::FRONT;
use crate::{
    actor::{Character, STAND, stand},
    cast::Cast,
    effects::Drawn,
    gpu::Gpu,
    hud::Layer,
    icons::Picture,
    pace::Detail,
    scene::{Camera, Environment, Frame, Scene},
    stage::Paint,
};
use freerealms_net::Actor;
use glam::Vec3;
use std::sync::Arc;

/// (R) Pixels of a side: the largest medal on a phone with three pixels in a point.
const SIDE: u32 = 240;
/// (R) Each is a quarter of a megabyte. More than a tab shows, with the kinds and the characters.
const KEPT: usize = 40;
/// (R) At most so many bodies on their way: the figure itself waits for the same loader.
const LOADING: usize = 2;

enum State {
    Wanted,
    Loading(u32),
    Loaded(Box<Character>),
    /// `None` for one that cannot be shown.
    Done(Option<Arc<Picture>>),
}

struct Portrait {
    look: Actor,
    near: bool,
    state: State,
    used: u64,
}

#[derive(Default)]
pub struct Faces {
    all: Vec<Portrait>,
    number: u32,
    frame: u64,
}

impl Faces {
    pub fn any(&self) -> bool {
        !self.all.is_empty()
    }

    /// The portrait, once it is painted. `near`: nothing but the face.
    pub fn get(&mut self, look: &Actor, near: bool) -> Option<Arc<Picture>> {
        if let Some(one) = self.all.iter_mut().find(|one| one.near == near && one.look == *look) {
            one.used = self.frame;
            return if let State::Done(picture) = &one.state { picture.clone() } else { None };
        }
        self.all.push(Portrait { look: look.clone(), near, state: State::Wanted, used: self.frame });
        None
    }

    /// Once a frame: load what was asked for in the last one.
    pub fn update(&mut self, cast: &mut Cast) {
        for (number, body) in cast.posed() {
            if let Some(one) = self.all.iter_mut().find(|one| matches!(one.state, State::Loading(n) if n == number)) {
                one.state = body.map_or(State::Done(None), |body| State::Loaded(Box::new(body)));
            }
        }
        let now = self.frame;
        // Whoever goes through the looks fast does not wait for those they have passed.
        self.all.retain(|one| !matches!(one.state, State::Wanted) || one.used >= now);
        while self.all.len() > KEPT {
            let oldest = self.all.iter().enumerate().filter(|(_, one)| one.used < now).min_by_key(|(_, one)| one.used);
            let Some((at, _)) = oldest else { break };
            self.all.swap_remove(at);
        }
        let mut busy = self.all.iter().filter(|one| matches!(one.state, State::Loading(_))).count();
        for one in self.all.iter_mut().filter(|one| matches!(one.state, State::Wanted)) {
            if busy >= LOADING || !cast.pose(self.number, &one.look) {
                break;
            }
            one.state = State::Loading(self.number);
            (busy, self.number) = (busy + 1, self.number.wrapping_add(1));
        }
        self.frame += 1;
    }

    /// Paint one that is loaded.
    pub fn paint(&mut self, scene: &mut Scene, gpu: &Gpu, letters: &wgpu::BindGroup, light: Option<&Environment>) {
        let Some(one) = self.all.iter_mut().find(|one| matches!(one.state, State::Loaded(_))) else { return };
        let State::Loaded(mut body) = std::mem::replace(&mut one.state, State::Done(None)) else { return };
        body.play(STAND, false);
        body.advance(0.4);
        let (_, turned) = body.gaze().unwrap_or_default();
        // The face is turned a little from the camera, as in portraits.
        let place = stand(Vec3::ZERO, FRONT + turned + 0.22, 1.0);
        body.place(gpu, place);
        let eyes = body.gaze().map_or(Vec3::Y * body.height * 0.9, |(eyes, _)| place.transform_point3(eyes));
        // (R) The share of the body's height that shows the head with its hair, or the face alone. A pixie's
        // head is larger.
        let (head, face) = if super::lift(&one.look) > 0.0 { (0.27, 0.19) } else { (0.215, 0.125) };
        let (middle, span) = if one.near { (eyes.y - body.height * 0.012, face) } else { (eyes.y + body.height * 0.005, head) };
        let span = body.height * span;
        const FOV: f32 = 0.35;
        let away = span * 0.5 / (FOV * 0.5f32).tan();
        let frame = Frame {
            camera: Camera { eye: Vec3::new(eyes.x, middle, eyes.z + away), forward: Vec3::NEG_Z, fov_y: FOV },
            player: None,
            environment: light,
            terrain: Vec::new(),
            lamps: Vec::new(),
            instances: Vec::new(),
            characters: body.pieces().collect(),
            paint: Some(&ground(middle)),
            effects: Drawn::default(),
            hud: Layer::default(),
            scale: 1.0,
            letters,
            time: 0.0,
            detail: Detail { extras: 0.0, size: 1.0 },
        };
        one.state = State::Done(Some(Arc::new(scene.portrait(&frame, SIDE))));
    }
}

/// A wall of summer sky behind the head.
fn ground(middle: f32) -> Paint {
    let mut paint = Paint::default();
    let corner = |x: f32, y: f32| Vec3::new(x, middle + y, -2.0);
    paint.quad([corner(-3.0, 1.0), corner(3.0, 1.0), corner(-3.0, -1.0), corner(3.0, -1.0)], [0.30, 0.55, 0.80, 1.0], None);
    // Its two upper corners are paler.
    for at in [0, 1, 4] {
        paint.vertices[at].color = [0.72, 0.89, 0.98, 1.0];
    }
    paint
}
