//! The client's effects: sparks, smoke, fire, fountains. To show one:
//!
//! ```ignore
//! let glow = game.cast.effects.play(5131, On::Actor(guid));   // by its number in the client's table
//! game.cast.effects.stop(glow);                               // only for one that has no end
//! ```
//!
//! Nothing has to be loaded or drawn by the caller. An effect follows its actor, ends when the actor
//! goes, and is gone with the place. One that is not in the client's files is a warning in the log.
//!
//! What is heard of an effect is not played here: it waits in [`Effects::sounds`].
mod budget;
mod life;
mod load;

use crate::{
    actor::Character,
    library::Library,
    scene::{Camera, EffectQuad, Frustum, Sphere},
    stage::On,
};
use budget::{Bit, Glare, Layer, Wishes};
use fr_assets::effects::{Beam, Blend, Facing, Instance, Kind, Row, Space};
use glam::{EulerRot, Mat3, Mat4, Quat, Vec2, Vec3};
use load::{File, Loader, State};
use std::{cell::RefCell, collections::VecDeque, ops::Range, sync::Arc};

/// The most that one picture may hold, for phones.
const MOST_QUADS: usize = 4000;
const MOST_RUNS: usize = 96;
/// The most effects at once, those of the server and those that stand in the world.
const MOST_PLAYING: usize = 160;
const MOST_STANDING: usize = 120;
const MOST_SOUNDS: usize = 64;
/// (R) A stopped effect is gone after this many seconds, however long its particles live.
const LINGER_S: f32 = 5.0;
/// With "Fewer flashes": the least time between two starts of one effect on one actor, and how long a
/// new particle takes to show.
const PAUSE_S: f32 = 0.5;
const FADE_IN_S: f32 = 0.2;

/// One playing effect. 0 is never one.
pub type Handle = u64;

/// Composite effect `id`, which has sounds, begins or ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sound {
    pub id: i32,
    pub on: On,
    pub effect: Handle,
    /// False when it ends before its time.
    pub start: bool,
}

/// Particles that belong to a placed object of the world, such as a torch's flame.
pub struct Standing {
    /// Names the object: the same one can be in two chunks.
    pub key: u64,
    pub place: Mat4,
    pub rows: Vec<Row>,
}

/// An actor as an effect needs it: where it stands, and its body once that is loaded.
pub type Body<'a> = (Mat4, Option<&'a Character>);

enum What {
    Composite(i32),
    /// One particle row that an actor brings along itself.
    Row(Row),
}

/// How one emitter of a file moves.
struct Mover {
    clock: f32,
    ended: Option<f32>,
    /// Where the whole effect was, by `clock`, for particles that stay behind.
    trail: VecDeque<(f32, Mat4)>,
}

/// One particle file at work.
struct Part {
    row: Row,
    /// Seconds after the effect's start.
    from: f32,
    to: Option<f32>,
    file: Option<Arc<File>>,
    movers: Vec<Mover>,
    place: Mat4,
    /// In the actor's own space.
    bones: Vec<(Vec3, Vec3)>,
}

struct Playing {
    handle: Handle,
    what: What,
    on: On,
    /// For objects of the world.
    fixed: Option<Mat4>,
    /// Negative while it waits for its time.
    age: f32,
    seconds: Option<f32>,
    stopped: bool,
    /// `None` until the tables are read.
    parts: Option<Vec<Part>>,
    /// Its number, if it has sounds, and whether they have begun.
    sound: Option<(i32, bool)>,
}

/// The quads of one picture, far to near, in runs of the same material.
#[derive(Default)]
pub struct Drawn {
    pub quads: Vec<EffectQuad>,
    pub runs: Vec<(Range<u32>, Arc<wgpu::BindGroup>, Blend)>,
}

#[derive(Default)]
pub struct Effects {
    loader: Option<Loader>,
    playing: Vec<Playing>,
    standing: Vec<(u64, Playing)>,
    look_again: f32,
    /// The player's place; far effects give way to near ones.
    pub ears: Vec3,
    /// What began lately, and seconds since, negative until it shows; only kept for "Fewer flashes".
    lately: Vec<(On, i32, f32)>,
    glare: RefCell<Glare>,
    pub wishes: Wishes,
    last: Handle,
    /// What the sound part of the game should play or stop; it empties the list.
    pub sounds: Vec<Sound>,
}

impl Effects {
    pub fn new(library: Arc<Library>) -> Self {
        Self { loader: Some(Loader::new(library)), ..Self::default() }
    }

    /// Read and keep the player's wishes in this folder.
    pub fn keep(&mut self, save: &std::path::Path) {
        self.wishes = Wishes::open(save.join("effects.txt"));
    }

    /// Show composite effect `id` until its own end, or until [`Effects::stop`] if it has none.
    pub fn play(&mut self, id: i32, on: On) -> Handle {
        self.play_timed(id, on, 0.0, None)
    }

    /// The same after `delay` seconds, and for at most `seconds`.
    pub fn play_timed(&mut self, id: i32, on: On, delay: f32, seconds: Option<f32>) -> Handle {
        const LONGEST_WAIT_S: f32 = 60.0;
        self.add(What::Composite(id), on, delay.clamp(0.0, LONGEST_WAIT_S), seconds)
    }

    /// Show a particle row that an actor's own file holds.
    pub fn play_row(&mut self, row: Row, on: On, seconds: Option<f32>) -> Handle {
        self.add(What::Row(row), on, 0.0, seconds)
    }

    fn add(&mut self, what: What, on: On, mut delay: f32, seconds: Option<f32>) -> Handle {
        if matches!(on, On::Place(at) if !at.is_finite()) {
            return 0;
        }
        if let (What::Composite(id), true) = (&what, self.wishes.fewer_flashes()) {
            match self.pause(*id, on, delay) {
                Some(pause) => delay = pause,
                // One that goes on has to wait, or it would be missing when the first is stopped.
                None if self.goes_on(&what, seconds) => delay = delay.max(PAUSE_S),
                None => return 0,
            }
        }
        if self.playing.len() >= MOST_PLAYING && !self.make_room(on == On::Me, self.goes_on(&what, seconds)) {
            return 0;
        }
        self.last += 1;
        self.playing.push(Playing::new(self.last, what, on, -delay, seconds));
        self.last
    }

    /// How long an effect has to wait so that it does not flash; `None` when it is about to show anyway.
    fn pause(&mut self, id: i32, on: On, delay: f32) -> Option<f32> {
        const MOST: usize = 256;
        let same = |other: On| match (on, other) {
            (On::Place(a), On::Place(b)) => a.distance(b) < 3.0,
            _ => on == other,
        };
        let Some((_, _, since)) = self.lately.iter_mut().find(|(at, what, _)| *what == id && same(*at)) else {
            if self.lately.len() >= MOST {
                self.lately.remove(0);
            }
            self.lately.push((on, id, -delay));
            return Some(delay);
        };
        // What still waited and was stopped gives its turn to the next, or none would ever show.
        let wait = delay.max(if *since < 0.0 { (-*since).min(PAUSE_S) } else { PAUSE_S - *since });
        let shows = |p: &Playing| !p.stopped && p.age < PAUSE_S && same(p.on) && matches!(p.what, What::Composite(i) if i == id);
        if wait > delay && self.playing.iter().any(shows) {
            return None;
        }
        *since = -wait;
        Some(wait)
    }

    /// Whether an effect goes on until somebody stops it.
    fn lasts(&self, playing: &Playing) -> bool {
        !playing.stopped
            && match &playing.parts {
                Some(parts) => {
                    let goes_on = |part: &Part| part.file.as_ref().is_none_or(|file| file.particles.continuous);
                    playing.seconds.is_none() && parts.iter().any(|part| part.to.is_none() && goes_on(part))
                }
                None => self.goes_on(&playing.what, playing.seconds),
            }
    }

    /// The same, as far as the tables tell it before the files are there.
    fn goes_on(&self, what: &What, seconds: Option<f32>) -> bool {
        let known = |id| self.loader.as_ref()?.tables.as_ref()?.composites.get(id);
        seconds.is_none()
            && match what {
                What::Row(_) => true,
                What::Composite(id) => known(id).is_some_and(|c| {
                    c.life.is_none() && c.least <= 0.0 && c.parts.iter().any(|p| p.kind == Kind::Particle && p.stops.is_empty())
                }),
            }
    }

    /// End the effect that is missed least: of others before the player's own, one that is over soon
    /// before one that lasts, and what looks smallest from here first. It is for one of the player's
    /// own, or one that `goes_on`. False when what plays matters more.
    fn make_room(&mut self, mine: bool, goes_on: bool) -> bool {
        let looks = |playing: &Playing| {
            let size = |part: &Part| part.file.as_ref().map_or(1.0, |f| f.particles.radius * scale_of(part.place));
            let near = |part: &Part| size(part) / part.place.w_axis.truncate().distance(self.ears).max(1.0);
            playing.parts.iter().flatten().filter(|part| part.file.is_some()).map(near).reduce(f32::max).unwrap_or(0.1)
        };
        let worth = |playing: &Playing| (playing.on == On::Me, self.lasts(playing), looks(playing));
        let all = self.playing.iter().map(worth).enumerate();
        let least = all.min_by(|(_, a), (_, b)| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)));
        let Some((i, _)) = least.filter(|(_, (own, lasts, _))| mine || !own && (goes_on || !lasts)) else { return false };
        let gone: Playing = self.playing.remove(i);
        if let Some((id, true)) = gone.sound {
            self.sounds.push(Sound { id, on: gone.on, effect: gone.handle, start: false });
        }
        true
    }

    /// Nothing new comes out of the effect; what is in the air still flies on.
    pub fn stop(&mut self, effect: Handle) {
        if let Some(playing) = self.playing.iter_mut().find(|playing| playing.handle == effect) {
            playing.stopped = true;
        } else if effect != 0 {
            // Its particles are gone, but a song may go on.
            self.sounds.push(Sound { id: 0, on: On::Me, effect, start: false });
        }
    }

    /// The server is gone: nobody will end what it or a feature started.
    pub fn stop_all(&mut self) {
        self.playing.iter_mut().for_each(|playing| playing.stopped = true);
    }

    /// An actor goes. If it is there again in the same frame, it brings its effects anew.
    pub fn leave(&mut self, on: On) {
        self.playing.iter_mut().filter(|playing| playing.on == on).for_each(|playing| playing.stopped = true);
    }

    /// Let go of the files that nothing on the screen needs.
    pub fn free_memory(&mut self) {
        if let Some(loader) = &mut self.loader {
            loader.tidy();
        }
    }

    /// The place is gone, with everything in it.
    pub fn clear(&mut self) {
        self.playing.clear();
        self.lately.clear();
        self.standing.clear();
        self.sounds.clear();
        self.look_again = 0.0;
        self.free_memory();
    }

    pub fn is_playing(&self, effect: Handle) -> bool {
        self.playing.iter().any(|playing| playing.handle == effect && !playing.stopped)
    }

    /// The effects at work, those of the server first, then those that stand in the world.
    pub fn count(&self) -> (usize, usize) {
        (self.playing.len(), self.standing.len())
    }

    /// What the client calls an effect; `None` for an unknown number or before the tables are read.
    pub fn title(&self, id: i32) -> Option<&str> {
        Some(&self.loader.as_ref()?.tables.as_ref()?.composites.get(&id)?.name)
    }

    /// Choose the objects of the world near enough to show their effects, a few times a second.
    pub fn stand<'a>(&mut self, dt: f32, eye: Vec3, near: impl Iterator<Item = &'a Standing>) {
        const AGAIN_S: f32 = 0.4;
        /// (R) A small flame farther away than this is not seen.
        const REACH: f32 = 70.0;
        self.ears = eye;
        self.look_again -= dt;
        if self.look_again > 0.0 {
            return;
        }
        self.look_again = AGAIN_S;
        let mut wanted: Vec<(f32, &Standing)> = near
            .map(|one| (one.place.w_axis.truncate().distance(eye), one))
            .filter(|(distance, one)| *distance < REACH * one.place.x_axis.truncate().length().max(1.0))
            .collect();
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Objects on a chunk border are in both chunks.
        let mut kept: Vec<(u64, Playing)> = Vec::new();
        for (_, one) in wanted {
            if kept.len() >= MOST_STANDING {
                break;
            }
            if kept.iter().any(|(key, _)| *key == one.key) {
                continue;
            }
            if self.standing.iter().any(|(key, _)| *key == one.key) {
                let (old, rest) = std::mem::take(&mut self.standing).into_iter().partition(|(key, _)| *key == one.key);
                self.standing = rest;
                kept.extend::<Vec<_>>(old);
                continue;
            }
            for row in &one.rows {
                self.last += 1;
                // It has burned for long when the player comes.
                let before = 60.0 + self.last as f32 % 7.0;
                let mut playing = Playing::new(self.last, What::Row(row.clone()), On::Place(Vec3::ZERO), before, None);
                playing.fixed = Some(one.place);
                kept.push((one.key, playing));
            }
        }
        self.standing = kept;
    }

    /// Move everything on. `body` finds an actor, or nothing when it is gone.
    pub fn advance<'a>(&mut self, dt: f32, body: impl Fn(On) -> Option<Body<'a>>) {
        let Some(loader) = &mut self.loader else { return };
        loader.collect();
        if loader.tables.is_none() {
            return;
        }
        let sounds = &mut self.sounds;
        // An end is always told, or a loop would never stop.
        let mut hear = |sound: Sound| {
            if !sound.start || sounds.len() < MOST_SOUNDS {
                sounds.push(sound);
            }
        };
        let mut poses = Vec::new();
        self.playing.retain_mut(|playing| playing.advance(dt, loader, &body, &mut poses, &mut hear));
        self.standing.retain_mut(|(_, playing)| playing.advance(dt, loader, &body, &mut poses, &mut hear));
        self.lately.retain_mut(|(_, _, since)| {
            *since += dt;
            *since < PAUSE_S
        });
        self.glare.get_mut().pass(dt);
    }

    /// Everything in view as quads, or without what is on others, for the player `alone`; `aspect` is
    /// that of the picture.
    pub fn draw(&self, camera: &Camera, aspect: f32, frustum: &Frustum, alone: bool) -> Drawn {
        let all = self.playing.iter().chain(self.standing.iter().map(|(_, playing)| playing));
        let all = all.filter(|playing| !(alone && matches!(playing.on, On::Actor(_))));
        let mut parts: Vec<(f32, &Playing, u32, &Part, &File)> = Vec::new();
        for playing in all {
            for (i, part) in (0..).zip(playing.parts.iter().flatten()) {
                let Some(file) = part.file.as_deref().filter(|_| playing.age >= part.from) else { continue };
                let center = part.place.w_axis.truncate();
                // (R) The files' radius is often tight; what flies on leaves it.
                let radius = (file.particles.radius * scale_of(part.place)).max(1.0) * 2.0;
                let distance = center.distance(camera.eye);
                const SMALL: f32 = 0.012;
                if radius > distance * SMALL && frustum.sees(&Sphere { center, radius }) {
                    parts.push((distance, playing, playing.handle as u32 ^ i << 24, part, file));
                }
            }
        }
        // The player's own effects are drawn whatever else there is, then the nearest.
        let mine = |playing: &Playing| playing.on == On::Me;
        parts.sort_by(|a, b| mine(b.1).cmp(&mine(a.1)).then(a.0.total_cmp(&b.0)));
        // Far effects get by with fewer particles, and all of them when there are too many.
        let share = |distance: f32| (18.0 / distance.max(18.0)).max(0.2);
        let wanted: f32 = parts.iter().map(|(distance, .., file)| share(*distance) * file.weight()).sum();
        let squeeze = (MOST_QUADS as f32 * 0.9 / wanted.max(1.0)).min(1.0);
        let calm = self.wishes.fewer_flashes();
        let painter = Painter::new(camera, aspect, calm);
        let (mut layers, mut room) = (Vec::new(), MOST_QUADS);
        for (distance, playing, seed, part, file) in parts {
            let share = share(distance) * squeeze;
            for (mover, instance) in part.movers.iter().zip(&file.particles.instances) {
                let Some(material) = &file.materials[instance.emitter] else { continue };
                if layers.len() >= MOST_RUNS || room == 0 {
                    break;
                }
                let bits = painter.quads(part, mover, file, instance, seed ^ (instance.emitter as u32) << 16, share, room);
                if !bits.is_empty() {
                    room -= bits.len();
                    let blend = file.particles.emitters[instance.emitter].material.blend;
                    let (mine, material) = (mine(playing), material.clone());
                    layers.push(Layer { distance, mine, blend, material, bits });
                }
            }
        }
        budget::limit(&mut layers, self.wishes.screens(), !calm);
        if calm {
            let mut glare = self.glare.borrow_mut();
            glare.begin();
            layers.iter().for_each(|layer| layer.bits.iter().for_each(|bit| painter.glare(&bit.quad, layer.blend, &mut glare)));
            let share = glare.share();
            layers.iter_mut().for_each(|layer| layer.dim(share));
        }
        // Far to near; the emitters of one effect stay in the file's order.
        layers.sort_by(|a, b| b.distance.total_cmp(&a.distance));
        let mut drawn = Drawn::default();
        for Layer { bits, material, blend, .. } in layers {
            let first = drawn.quads.len() as u32;
            drawn.quads.extend(bits.into_iter().map(|bit| bit.quad));
            let end = drawn.quads.len() as u32;
            match drawn.runs.last_mut() {
                Some((range, last, _)) if Arc::ptr_eq(last, &material) => range.end = end,
                _ if end > first => drawn.runs.push((first..end, material, blend)),
                _ => {}
            }
        }
        drawn
    }
}

fn scale_of(place: Mat4) -> f32 {
    place.x_axis.truncate().length()
}

impl Playing {
    fn new(handle: Handle, what: What, on: On, age: f32, seconds: Option<f32>) -> Self {
        Self { handle, what, on, fixed: None, age, seconds, stopped: false, parts: None, sound: None }
    }

    /// Look the effect up: its particle files with their times.
    fn resolve(&mut self, loader: &Loader, body: Option<Body>) -> Vec<Part> {
        /// Times that one part begins again.
        const MOST_STARTS: usize = 8;
        let part = |row: &Row, from: f32, to: Option<f32>| Part {
            row: row.clone(),
            from,
            to,
            file: None,
            movers: Vec::new(),
            place: Mat4::IDENTITY,
            bones: Vec::new(),
        };
        let id = match &self.what {
            What::Row(row) => return vec![part(row, 0.0, None)],
            What::Composite(id) => *id,
        };
        let Some(tables) = &loader.tables else { return Vec::new() };
        let Some(composite) = tables.composites.get(&id) else {
            log::warn!("effect {id} is not in the client's table");
            return Vec::new();
        };
        // Client `0x00969a34`.
        let life = self.seconds.or(composite.life).unwrap_or(0.0).max(composite.least);
        self.seconds = Some(life).filter(|life| *life > 0.0);
        let mut parts = Vec::new();
        for one in &composite.parts {
            // Some parts wait for a moment of the actor's animation, such as the blow of a sword.
            let waits = one.trigger.as_deref().and_then(|name| body?.1?.wait(name)).unwrap_or(0.0);
            let starts = if one.starts.is_empty() { &[0.0][..] } else { &one.starts };
            for &start in starts.iter().take(MOST_STARTS) {
                let to = one.stops.iter().copied().filter(|stop| *stop > start).reduce(f32::min);
                match one.kind {
                    Kind::Particle => {
                        if let Some(row) = tables.particles.get(&one.id) {
                            parts.push(part(row, start + waits, to.map(|to| to + waits)));
                        }
                    }
                    Kind::Sound => self.sound = Some((id, false)),
                    // Not shown yet: models, lights, shaking and rumbling, and tints.
                    Kind::Mesh | Kind::Light | Kind::Camera | Kind::Rumble | Kind::Material => {}
                }
            }
        }
        parts
    }

    /// Without particles only its sound is left, which the player of sounds ends by itself; one with
    /// a time of its own is told to.
    fn lasts(&self) -> bool {
        self.sound.is_some() && self.seconds.is_some()
    }

    /// False when nothing is left of it.
    fn advance<'a>(
        &mut self,
        dt: f32,
        loader: &mut Loader,
        body: &impl Fn(On) -> Option<Body<'a>>,
        poses: &mut Vec<(On, Vec<Mat4>)>,
        hear: &mut impl FnMut(Sound),
    ) -> bool {
        let body = if self.fixed.is_some() { self.fixed.map(|place| (place, None)) } else { body(self.on) };
        // Its actor is gone; the last sparks still fall.
        self.stopped |= body.is_none();
        let mut parts = match self.parts.take() {
            Some(parts) => parts,
            None if self.stopped => return false,
            None => self.resolve(loader, body),
        };
        let mut loading = false;
        parts.retain_mut(|part| {
            if part.file.is_none() {
                match loader.get(&part.row.file) {
                    State::Ready(file) => {
                        let mover = |_: &Instance| Mover { clock: self.age.max(part.from) - part.from, ended: None, trail: VecDeque::new() };
                        part.movers = file.particles.instances.iter().map(mover).collect();
                        part.file = Some(file);
                    }
                    State::Loading => loading = true,
                    State::Failed => return false,
                }
            }
            true
        });
        // It begins when it can be seen whole.
        if !loading {
            self.age += dt;
        }
        self.stopped |= self.seconds.is_some_and(|seconds| self.age >= seconds);
        let mut tell = |id: i32, start: bool| hear(Sound { id, on: self.on, effect: self.handle, start });
        match self.sound {
            Some((id, false)) if self.age >= 0.0 && !self.stopped => {
                self.sound = Some((id, true));
                tell(id, true);
            }
            Some((id, true)) if self.stopped => {
                self.sound = None;
                tell(id, false);
            }
            _ => {}
        }
        let on = self.on;
        let (age, stopped) = (self.age, self.stopped);
        parts.retain_mut(|part| {
            let Some(file) = part.file.clone().filter(|_| age >= part.from) else { return !stopped };
            if let Some((place, body)) = body {
                let body = body.filter(|_| file.on_bones || part.row.bone.is_some());
                let posed = pose(poses, on, body);
                part.place = anchor(loader, &part.row, place, posed);
                if file.on_bones {
                    part.bones = posed.map(|(body, joints)| body.bones(joints)).unwrap_or_default();
                }
            }
            let over = stopped || part.to.is_some_and(|to| age >= to);
            let mut alive = false;
            for (mover, instance) in part.movers.iter_mut().zip(&file.particles.instances) {
                alive |= mover.advance(dt, &file, instance, part.place, over);
            }
            alive
        });
        let going = !parts.is_empty() || !self.stopped && (self.age < 0.0 || self.lasts());
        self.parts = Some(parts);
        going
    }
}

/// An actor with its joints in its own space, worked out once a frame.
fn pose<'p>(
    poses: &'p mut Vec<(On, Vec<Mat4>)>,
    on: On,
    body: Option<&'p Character>,
) -> Option<(&'p Character, &'p [Mat4])> {
    let body = body?;
    let i = poses.iter().position(|(who, _)| *who == on).unwrap_or_else(|| {
        poses.push((on, body.joints(Mat4::IDENTITY)));
        poses.len() - 1
    });
    Some((body, &poses[i].1))
}

/// Where a row of the particle table puts its file: on a socket, a joint or the actor's feet.
fn anchor(loader: &Loader, row: &Row, place: Mat4, body: Option<(&Character, &[Mat4])>) -> Mat4 {
    let bone = row.bone.as_deref().zip(body).and_then(|(name, (body, joints))| {
        let sockets = loader.tables.as_ref()?.sockets.get(&body.rig.skeleton);
        let socket = sockets.and_then(|sockets| sockets.get(&name.to_lowercase()));
        let Some(socket) = socket else { return joints.get(body.rig.joint(name)?).copied() };
        let joint = joints.get(body.rig.joint(socket.joint.as_deref()?)?)?;
        let [heading, pitch, roll] = socket.turn.map(f32::to_radians);
        let turn = Quat::from_euler(EulerRot::YXZ, heading, pitch, roll);
        Some(*joint * Mat4::from_scale_rotation_translation(socket.scale.into(), turn, socket.offset.into()))
    });
    let mut at = bone.map_or(place, |bone| place * bone);
    if row.world {
        at = Mat4::from_scale_rotation_translation(Vec3::splat(scale_of(at)), Quat::IDENTITY, at.w_axis.truncate());
    }
    let [heading, pitch] = row.turn;
    let turn = Quat::from_euler(EulerRot::YXZ, heading, pitch, 0.0);
    at * Mat4::from_scale_rotation_translation(Vec3::splat(row.scale), turn, row.offset.into())
}

impl Mover {
    /// False when its last particle is gone.
    fn advance(&mut self, dt: f32, file: &File, instance: &Instance, place: Mat4, over: bool) -> bool {
        const STEPS: usize = 48;
        let emitter = &file.particles.emitters[instance.emitter];
        let cycle = life::cycle(emitter);
        let moved = self.trail.back().map_or(0.0, |(_, was)| was.w_axis.distance(place.w_axis));
        // Client `0x0086bd50`. Farther than this in one frame is a jump.
        let hurried = if moved < 5.0 { (instance.hurry * moved * cycle).min(1.0) } else { 0.0 };
        self.clock += dt + hurried;
        if instance.space == Space::World || instance.trail == Space::World {
            let n = self.trail.len();
            let dense = n >= 2 && self.clock - self.trail[n - 2].0 < cycle / STEPS as f32;
            let still = n >= 2 && self.trail[n - 1].1 == place && self.trail[n - 2].1 == place;
            if dense || still {
                self.trail.pop_back();
            }
            self.trail.push_back((self.clock, place));
            // One from before the oldest particle stays.
            while self.trail.len() > STEPS || self.trail.len() > 2 && self.trail[1].0 < self.clock - cycle * 2.0 {
                self.trail.pop_front();
            }
        } else {
            self.trail.clear();
            self.trail.push_back((self.clock, place));
        }
        if over && self.ended.is_none() {
            self.ended = Some(self.clock);
        }
        let own = (!file.particles.continuous).then_some(file.particles.end);
        own.is_none_or(|end| self.clock <= end + cycle)
            && self.ended.is_none_or(|end| self.clock <= end + cycle.min(LINGER_S))
    }

    /// Where the effect was then.
    fn place(&self, clock: f32) -> Mat4 {
        let after = self.trail.partition_point(|(at, _)| *at <= clock);
        let Some(&(to, next)) = self.trail.get(after) else { return self.trail.back().map_or(Mat4::IDENTITY, |t| t.1) };
        let Some(&(from, last)) = after.checked_sub(1).and_then(|i| self.trail.get(i)) else { return next };
        let share = (clock - from) / (to - from).max(1e-6);
        last * (1.0 - share) + next * share
    }
}

/// Turns particles into quads for one camera.
struct Painter {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    /// Half the picture, a metre away.
    half: Vec2,
    /// For "Fewer flashes".
    calm: bool,
}

impl Painter {
    fn new(camera: &Camera, aspect: f32, calm: bool) -> Self {
        let half = (camera.fov_y * 0.5).tan() * Vec2::new(aspect, 1.0);
        let forward = camera.forward.normalize_or(Vec3::X);
        let right = forward.cross(Vec3::Y).normalize_or(Vec3::Z);
        Self { eye: camera.eye, forward, right, up: right.cross(forward), half, calm }
    }

    /// How much of the screen a quad covers.
    fn area(&self, quad: &EffectQuad) -> f32 {
        /// Nearer than that the shader shows nothing.
        const NEAR: f32 = 0.3;
        let [start, end, side0, side1] = [quad.start, quad.end, quad.side0, quad.side1].map(Vec3::from);
        let (middle, along, across) = ((start + end) * 0.5 - self.eye, (end - start) * 0.5, (side0 + side1) * 0.5);
        let deep = middle.dot(self.forward);
        if deep + along.dot(self.forward).abs() + across.dot(self.forward).abs() < NEAR {
            return 0.0;
        }
        let flat = |v: Vec3| Vec2::new(v.dot(self.right), v.dot(self.up)) / self.half / deep.max(NEAR);
        let (middle, along, across) = (flat(middle), flat(along), flat(across));
        // The part of the box around it that is on the screen stands for the quad.
        let reach = along.abs() + across.abs();
        let seen = (middle + reach).min(Vec2::ONE) - (middle - reach).max(-Vec2::ONE);
        let share = (seen.max(Vec2::ZERO) / (reach * 2.0).max(Vec2::splat(1e-6))).min(Vec2::ONE);
        let area = along.perp_dot(across).abs() * share.x * share.y;
        if area.is_finite() { area } else { 1.0 }
    }

    /// Count a quad where it is seen, for "Fewer flashes".
    fn glare(&self, quad: &EffectQuad, blend: Blend, glare: &mut Glare) {
        let [start, end, side0, side1] = [quad.start, quad.end, quad.side0, quad.side1].map(Vec3::from);
        let (middle, along, across) = ((start + end) * 0.5 - self.eye, (end - start) * 0.5, (side0 + side1) * 0.5);
        let strength = [quad.color0, quad.color1].map(|[r, g, b, a]| match blend {
            Blend::Screen => a * r.max(g).max(b).min(1.0),
            _ => a,
        });
        let depth = |v: Vec3| v.dot(self.forward);
        let deep = depth(along).abs() + depth(across).abs();
        // What reaches from near to far is wider at its near end.
        let pieces = if deep > depth(middle) * 0.25 { 4 } else { 1 };
        let (along, across) = (along / pieces as f32, across / pieces as f32);
        for (i, j) in (0..pieces * pieces).map(|n| (n / pieces, n % pieces)) {
            let at = |n: i32| (2 * n + 1 - pieces) as f32;
            let middle = middle + along * at(i) + across * at(j);
            let far = depth(middle) + deep / pieces as f32;
            // As in the shader, too near shows nothing.
            let seen = ((far - 0.3) / 0.7).clamp(0.0, 1.0);
            let flat = |v: Vec3| Vec2::new(v.dot(self.right), v.dot(self.up)) / self.half / depth(middle).max(0.3);
            glare.add(flat(middle), flat(along), flat(across), strength[0].max(strength[1]) * seen);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn quads(
        &self,
        part: &Part,
        mover: &Mover,
        file: &File,
        instance: &Instance,
        seed: u32,
        share: f32,
        room: usize,
    ) -> Vec<Bit> {
        let emitter = &file.particles.emitters[instance.emitter];
        let (now, whole) = (mover.clock, scale_of(part.place));
        // The few particles of a small emitter each matter.
        let share = if emitter.count <= 4 { 1.0 } else { share.max(4.0 / emitter.count as f32) };
        let shown = |slot: u32| (slot as f32 * share) as u32 != ((slot + 1) as f32 * share) as u32 || share >= 1.0;
        // The corners of a sprite in the emitter's space are scaled along with it (`SpriteParticle`'s
        // vertex shader adds them before the matrix).
        let stretch = (instance.space == Space::Emitter).then(|| {
            let turn = Mat3::from_quat(part.place.to_scale_rotation_translation().1);
            turn * Mat3::from_diagonal(instance.scale.into()) * turn.transpose()
        });
        // Stopped effects whose particles live long fade away.
        let leaves = mover.ended.filter(|_| life::cycle(emitter) > LINGER_S);
        let left = leaves.map_or(1.0, |ended| (ended + LINGER_S - now).clamp(0.0, 1.0));
        let mut bits: Vec<Bit> = Vec::new();
        let mut quads = Vec::new();
        for window in life::windows(&file.particles, instance, emitter, now, mover.ended) {
            for slot in (0..emitter.count).filter(|slot| shown(*slot)) {
                let Some((born, turn)) = life::birth(emitter, window, slot, now) else { continue };
                let dice = life::Dice::new(seed, slot, turn);
                let life = life::life(emitter, dice);
                let spawn = match instance.space {
                    Space::World => mover.place(born) * life::stand(instance, born),
                    Space::Entity => life::stand(instance, born),
                    Space::Emitter => Mat4::IDENTITY,
                };
                let world = instance.space == Space::World;
                let source = life::Source { place: spawn, scale: if world { whole } else { 1.0 }, bones: &part.bones };
                // From the particle's space into the world, `clock` being when it was there.
                let show = |clock: f32| {
                    let place = if instance.trail == Space::World { mover.place(clock) } else { part.place };
                    match instance.space {
                        Space::World => Mat4::IDENTITY,
                        Space::Entity => place,
                        Space::Emitter => place * life::stand(instance, clock),
                    }
                };
                let see = |age: f32| {
                    let mut seen = life::look(emitter, &source, slot, dice, life, age);
                    seen.color[3] *= left * if self.calm { (age / FADE_IN_S).min(1.0) } else { 1.0 };
                    if !world {
                        seen.position = show(if emitter.beam.is_some() { born + age } else { now }).transform_point3(seen.position);
                        seen.size *= whole;
                    }
                    seen
                };
                if let Some(beam) = emitter.beam {
                    self.ribbon(&mut quads, beam, emitter.material.tiling, emitter.material.depth_bias, life, now - born, see);
                } else if now - born <= life {
                    let seen = see(now - born);
                    let facing = match emitter.facing {
                        Facing::Fixed(way) => Facing::Fixed(show(now).transform_vector3(way.into()).to_array()),
                        other => other,
                    };
                    let edge = file.edges[instance.emitter];
                    let mut quad = self.sprite(&seen, facing, (emitter.material.frames, edge), emitter.material.depth_bias);
                    if let (Some(quad), Some(stretch)) = (&mut quad, stretch) {
                        let far = |corner: [f32; 3]| (seen.position + stretch * (Vec3::from(corner) - seen.position)).to_array();
                        let side = (stretch * Vec3::from(quad.side0)).to_array();
                        (quad.start, quad.end, quad.side0, quad.side1) = (far(quad.start), far(quad.end), side, side);
                    }
                    quads.extend(quad);
                }
                let rank = life::Dice::new(!seed, slot, turn).roll();
                bits.extend(quads.drain(..).map(|quad| Bit { area: self.area(&quad), quad, rank }));
                if bits.len() >= room {
                    bits.truncate(room);
                    return bits;
                }
            }
        }
        if emitter.beam.is_none() && emitter.material.blend != Blend::Screen {
            let depth = |bit: &Bit| (Vec3::from(bit.quad.start) - self.eye).dot(self.forward);
            bits.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        }
        bits
    }

    fn sprite(&self, seen: &life::Seen, facing: Facing, (frames, edge): (u32, f32), bias: f32) -> Option<EffectQuad> {
        if seen.size <= 0.0 || seen.color[3] <= 0.0 || !seen.position.is_finite() || !seen.size.is_finite() {
            return None;
        }
        let (right, up) = match facing {
            Facing::Camera => (self.right, self.up),
            Facing::Upright => (self.right, Vec3::Y),
            Facing::Fixed(way) => {
                let normal = Vec3::from(way).normalize_or(Vec3::Y);
                let right = Vec3::Y.cross(normal).normalize_or(Vec3::X);
                (right, normal.cross(right))
            }
        };
        let (sin, cos) = seen.angle.sin_cos();
        // From the middle to an edge, as the client's sprite and beam shaders have it.
        let along = (right * cos + up * sin) * seen.size;
        let across = (up * cos - right * sin) * seen.size;
        let frame = seen.frame.max(0.0).floor() % frames as f32;
        // The frames lie side by side: keep out of the next one.
        let u = Vec2::new(frame, frame + 1.0) / frames as f32 + Vec2::new(edge, -edge);
        Some(EffectQuad {
            start: (seen.position - along).to_array(),
            u0: u.x,
            end: (seen.position + along).to_array(),
            u1: u.y,
            side0: across.to_array(),
            bias: bias * seen.size,
            side1: across.to_array(),
            _pad: 0.0,
            color0: seen.color,
            color1: seen.color,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn ribbon(
        &self,
        quads: &mut Vec<EffectQuad>,
        beam: Beam,
        tiling: f32,
        bias: f32,
        life: f32,
        age: f32,
        see: impl Fn(f32) -> life::Seen,
    ) {
        let points: Vec<_> = life::ribbon(beam, life, age).map(|t| (t, see(t * life))).collect();
        let sides: Vec<Vec3> = (0..points.len())
            .map(|i| {
                let (last, next) = (&points[i.saturating_sub(1)].1, &points[(i + 1).min(points.len() - 1)].1);
                let at = &points[i].1;
                let way = next.position - last.position;
                way.cross(self.eye - at.position).normalize_or_zero() * at.size
            })
            .collect();
        let u = |t: f32| (age / life - t) / beam.length * tiling;
        for (pair, side) in points.windows(2).zip(sides.windows(2)) {
            let [(t0, a), (t1, b)] = pair else { continue };
            if !(a.position.is_finite() && b.position.is_finite() && side[0].is_finite() && side[1].is_finite()) {
                continue;
            }
            quads.push(EffectQuad {
                start: a.position.to_array(),
                u0: u(*t0),
                end: b.position.to_array(),
                u1: u(*t1),
                side0: side[0].to_array(),
                bias: bias * a.size,
                side1: side[1].to_array(),
                _pad: 0.0,
                color0: a.color,
                color1: b.color,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crowd_does_not_end_what_matters() {
        let mut effects = Effects::default();
        let row = |seconds| (Row { file: "a.xml".into(), ..Row::default() }, seconds);
        let play = |effects: &mut Effects, on, (row, seconds)| effects.play_row(row, on, seconds);
        let own = play(&mut effects, On::Me, row(None));
        let theirs = play(&mut effects, On::Actor(7), row(None));
        let loud = play(&mut effects, On::Actor(8), row(Some(3.0)));
        effects.playing[2].sound = Some((5, true));
        (0..200).for_each(|i| assert_ne!(play(&mut effects, On::Actor(100 + i), row(Some(3.0))), 0));
        assert_eq!(effects.count().0, MOST_PLAYING);
        assert!(effects.is_playing(own) && effects.is_playing(theirs) && !effects.is_playing(loud));
        // Its loop is told to end.
        assert_eq!(effects.sounds, [Sound { id: 5, on: On::Actor(8), effect: loud, start: false }]);
        // Something short of somebody else ends nothing that lasts, but the player's own always comes.
        (0..200).for_each(|i| assert_ne!(play(&mut effects, On::Actor(300 + i), row(None)), 0));
        assert_eq!(play(&mut effects, On::Actor(9), row(Some(3.0))), 0);
        (0..200).for_each(|_| assert_ne!(play(&mut effects, On::Me, row(None)), 0));
        effects.clear();
        let theirs = play(&mut effects, On::Actor(7), row(None));
        // Gone and back within one frame: only the new one goes on.
        effects.leave(On::Actor(7));
        let again = play(&mut effects, On::Actor(7), row(None));
        assert!(effects.is_playing(again) && !effects.is_playing(theirs));
    }

    #[test]
    fn with_fewer_flashes_nothing_starts_again_at_once() {
        let mut effects = Effects::default();
        assert!(effects.play(46, On::Me) != 0 && effects.play(46, On::Me) != 0);
        effects.clear();
        effects.wishes.system = true;
        let first = effects.play(46, On::Me);
        assert!(first != 0 && effects.play(46, On::Actor(3)) != 0 && effects.play(47, On::Me) != 0);
        assert_eq!(effects.play(46, On::Me), 0);
        // A tag set anew stays, but it waits.
        effects.stop(first);
        assert_ne!(effects.play(46, On::Me), 0);
        assert_eq!(effects.playing.last().unwrap().age, -PAUSE_S);
        // Set anew again and again, it keeps its turn.
        for _ in 0..10 {
            let last = effects.last;
            effects.stop(last);
            assert_ne!(effects.play(46, On::Me), 0);
        }
        assert_eq!(effects.playing.last().unwrap().age, -PAUSE_S);
    }
}
