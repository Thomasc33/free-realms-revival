//! Bodies: an outfit of skinned models on one skeleton, moved by the client's Granny clips, and the
//! player's own walking.
use crate::{
    cast::Motion,
    ground::{self, Ground},
    library::{Library, Look, guarded, nameless},
    scene::{MAX_BONES, Skinned},
};
use fr_assets::{Result, adr, dme, effects::Row, gr2, name_hash, reader::Error};
use fr_sound::ActorSounds;
use glam::{Mat4, Quat, Vec2, Vec3};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

/// A joint's place relative to its parent.
type Pose = Vec<(Vec3, Quat)>;

/// Animation slots of an actor file, see `AnimationTypes.xml`.
pub const STAND: &str = "loc_stand";
pub const WALK: &str = "loc_walk";
pub const RUN: &str = "loc_run";
const JUMP: &str = "loc_jump";
const FALL: &str = "loc_fall";
const LAND: &str = "loc_land";
const DANCE: &str = "emo_dance_freestyle_01";
/// What the player needs at once; other clips load when something asks for them.
pub const PLAYER_SLOTS: [&str; 7] = [STAND, WALK, RUN, JUMP, FALL, LAND, DANCE];

/// A clip with its tracks matched to the skeleton.
struct Clip {
    clip: gr2::Clip,
    tracks: Vec<Option<usize>>,
}

/// A skeleton and its clips. A body that does not move has no joints.
#[derive(Default)]
pub struct Rig {
    /// The skeleton's file without its ending, in lower case.
    pub skeleton: String,
    joints: Vec<dme::Joint>,
    hashes: Vec<u32>,
    rest: Pose,
    /// Clip files by lower-case slot.
    files: HashMap<String, String>,
    /// `None` for a clip that cannot be read.
    clips: Mutex<HashMap<String, Option<Arc<Clip>>>>,
}

fn matrix(rows: [[f32; 3]; 4]) -> Mat4 {
    let [x, y, z, t] = rows.map(Vec3::from);
    Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), t.extend(1.0))
}

impl Rig {
    pub fn load(library: &Library, body: &adr::Actor) -> Result<Self> {
        let Some(skeleton) = body.skeleton.as_deref() else { return Ok(Self::default()) };
        let joints = dme::parse_skeleton(&library.read(skeleton)?)?;
        let rest = |j: &dme::Joint| {
            let (_, rotation, position) = matrix(j.local).to_scale_rotation_translation();
            (position, rotation)
        };
        Ok(Self {
            skeleton: skeleton.to_lowercase().trim_end_matches(".dsk").into(),
            hashes: joints.iter().map(|j| name_hash(&j.name.to_ascii_uppercase())).collect(),
            rest: joints.iter().map(rest).collect(),
            files: body.animations.iter().map(|a| (a.slot.to_lowercase(), a.file.clone())).collect(),
            clips: Mutex::default(),
            joints,
        })
    }

    pub fn joint(&self, name: &str) -> Option<usize> {
        let hash = name_hash(&name.to_ascii_uppercase());
        self.hashes.iter().position(|&one| one == hash)
    }

    /// Whether the body can do this at all.
    pub fn has(&self, slot: &str) -> bool {
        self.files.contains_key(slot)
            && !matches!(self.clips.lock().unwrap_or_else(PoisonError::into_inner).get(slot), Some(None))
    }

    /// Read a clip unless it is there; not on the frame's thread.
    pub fn load_clip(&self, library: &Library, slot: &str) {
        let clips = || self.clips.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(file) = self.files.get(slot).filter(|_| !clips().contains_key(slot)) else { return };
        let clip = guarded(|| gr2::parse_clip(&library.read(file)?));
        let clip = clip.inspect_err(|error| library.failed(file, error)).ok().map(|clip| {
            let of = |j: &dme::Joint| clip.tracks.iter().position(|t| t.bone.eq_ignore_ascii_case(&j.name));
            Arc::new(Clip { tracks: self.joints.iter().map(of).collect(), clip })
        });
        clips().insert(slot.into(), clip);
    }

    fn clip(&self, slot: &str) -> Option<Arc<Clip>> {
        self.clips.lock().unwrap_or_else(PoisonError::into_inner).get(slot).cloned().flatten()
    }

    fn pose(&self, clip: Option<&Clip>, time: f32) -> Pose {
        let Some(Clip { clip, tracks }) = clip else { return self.rest.clone() };
        let track = |(&rest, track): (&(Vec3, Quat), &Option<usize>)| {
            let Some(track) = track.map(|t| &clip.tracks[t]) else { return rest };
            let position = track.position.sample::<3>(time).map_or(Vec3::ZERO, Vec3::from);
            let rotation = track.rotation.sample::<4>(time).map_or(Quat::IDENTITY, Quat::from_array);
            (position, rotation.normalize())
        };
        self.rest.iter().zip(tracks).map(track).collect()
    }
}

/// One model of an outfit.
struct Piece {
    skinned: Skinned,
    /// The joint that moves each bone, the bone's inverse bind matrix, and the room of what it moves, as
    /// the bone sees it.
    bones: Vec<(Option<usize>, Mat4, Room)>,
}

/// The least and the greatest corner.
pub type Room = [Vec3; 2];

impl Piece {
    /// What moves each bone. `world` is where the joints are, `place` the whole body.
    fn palette<'a>(&'a self, world: &'a [Mat4], place: Mat4) -> impl Iterator<Item = Mat4> + 'a {
        self.bones.iter().map(move |(joint, inverse_bind, _)| match joint.and_then(|j| world.get(j)) {
            Some(world) => *world * *inverse_bind,
            None => place,
        })
    }
}

pub struct Character {
    pub rig: Arc<Rig>,
    pieces: Vec<Piece>,
    /// Of the body as modelled, in metres.
    pub height: f32,
    /// What is heard of it, by slot and second.
    pub sounds: Arc<ActorSounds>,
    slot: String,
    clip: Option<Arc<Clip>>,
    once: bool,
    time: f32,
    /// The pose being left behind, and how much of it is still shown.
    old: (Pose, f32),
    /// Particles that always play on it.
    pub standing: Vec<Row>,
    /// What goes with its clips: the names of moments, and particles.
    moments: Vec<(adr::Moment, Option<Row>)>,
}

impl Character {
    /// Load an outfit; its first part is the body with the skeleton and the clips. `slots` are
    /// loaded with it. `who` is for the log.
    pub fn load(library: &Library, who: &str, outfit: &[Look], slots: &[&str]) -> Result<Self> {
        let mut parts = Vec::new();
        for (i, look) in outfit.iter().enumerate() {
            match library.actor(&look.actor) {
                Ok(actor) => parts.push((look, actor)),
                // Without its body there is nothing to dress.
                Err(error) if i == 0 => return Err(error),
                Err(error) => library.failed(&format!("{who}, part {i}"), &nameless(&error)),
            }
        }
        let (look, body) = parts.first().ok_or(Error::Invalid("outfit"))?;
        let rig = library.rig(&look.actor, body)?;
        for slot in slots {
            rig.load_clip(library, slot);
        }
        let hidden = parts.iter().fold(0, |zones, (look, actor)| zones | actor.covers(&look.textures));
        let (mut pieces, mut height) = (Vec::new(), 0.0);
        for (i, (look, actor)) in parts.iter().enumerate() {
            // Some actors are only an effect or a sound.
            if actor.model.is_none() {
                continue;
            }
            match library.dressed(actor, look, if i == 0 { hidden } else { 0 }) {
                Ok(model) => {
                    let carrier = actor.carried_by.as_ref().map(|name| name_hash(&name.to_ascii_uppercase()));
                    let joint = |hash: u32| rig.hashes.iter().position(|&h| h == hash);
                    let whole = [model.geometry.model.min, model.geometry.model.max].map(Vec3::from);
                    let bone = |b: &dme::Bone| match carrier {
                        Some(carrier) => (joint(carrier), Mat4::IDENTITY, whole),
                        None => {
                            let joint = joint(b.name).or((!rig.joints.is_empty()).then_some(0));
                            (joint, matrix(b.inverse_bind), b.room.map(Vec3::from))
                        }
                    };
                    let mut bones: Vec<_> = model.geometry.model.bones.iter().take(MAX_BONES).map(bone).collect();
                    if bones.is_empty() {
                        bones.push((carrier.and_then(joint), Mat4::IDENTITY, whole));
                    }
                    if carrier.is_none() {
                        height = f32::max(height, model.geometry.model.max[1]);
                    }
                    pieces.push(Piece { bones, skinned: library.skinned(model) });
                }
                Err(error) => library.failed(&format!("{who}, part {i}"), &nameless(&error)),
            }
        }
        let (mut standing, mut moments) = (Vec::new(), Vec::new());
        for (_, actor) in &parts {
            let row = |id: i32| actor.emitters.iter().find(|(one, _)| *one == id).map(|(_, row)| row.clone());
            standing.extend(actor.standing.iter().filter_map(|id| row(*id)));
            moments.extend(actor.moments.iter().map(|moment| (moment.clone(), row(moment.emitter))));
        }
        let clip = rig.clip(STAND);
        let old = (Pose::new(), 0.0);
        let sounds = library.sounds(&look.actor);
        Ok(Self { standing, moments, rig, pieces, height, sounds, slot: STAND.into(), clip, once: false, time: 0.0, old })
    }

    fn pose(&self) -> Pose {
        let mut pose = self.rig.pose(self.clip.as_deref(), self.moment().1);
        let (old, share) = &self.old;
        if *share > 0.0 {
            for (new, old) in pose.iter_mut().zip(old) {
                *new = (new.0.lerp(old.0, *share), new.1.slerp(old.1, *share));
            }
        }
        pose
    }

    /// The slot and the second of its clip that is shown.
    pub fn moment(&self) -> (&str, f32) {
        let length = self.clip.as_ref().map_or(0.0, |c| c.clip.duration);
        (&self.slot, second(self.time, length, self.once))
    }

    pub fn slot(&self) -> &str {
        &self.slot
    }

    /// Change to another clip, again and again until its end or `once`. False while the clip is
    /// not loaded.
    pub fn play(&mut self, slot: &str, once: bool) -> bool {
        if slot == self.slot && self.clip.is_some() {
            return true;
        }
        let Some(clip) = self.rig.clip(slot) else { return false };
        self.old = (self.pose(), 1.0);
        (self.slot, self.clip, self.once, self.time) = (slot.into(), Some(clip), once, 0.0);
        true
    }

    /// Show this share of the clip, 0 to 1, whatever time has passed.
    pub fn hold(&mut self, share: f32) {
        // The end of a clip that goes round is its beginning.
        const LAST: f32 = 0.999;
        if let Some(clip) = self.clip.as_ref().filter(|_| share.is_finite()) {
            self.time = clip.clip.duration * share.clamp(0.0, LAST);
        }
    }

    /// Whether a one-off clip has played to its end.
    pub fn finished(&self) -> bool {
        self.clip.as_ref().is_none_or(|c| self.time >= c.clip.duration)
    }

    /// Seconds until a named moment of the clip that plays, such as `ap_contact`.
    pub fn wait(&self, moment: &str) -> Option<f32> {
        let named = |(one, _): &&(adr::Moment, Option<Row>)| one.slot == self.slot && one.trigger.eq_ignore_ascii_case(moment);
        self.moments.iter().find(named).map(|(one, _)| (one.start - self.time).max(0.0))
    }

    /// The particles whose moment came in the last `dt` seconds, and how long they play.
    pub fn due(&self, dt: f32) -> impl Iterator<Item = (&Row, Option<f32>)> {
        let length = self.clip.as_ref().map_or(0.0, |c| c.clip.duration);
        // A pose has no moments, and neither has a clip that is not there (`second`).
        let moves = self.moment().1 > 0.0;
        let (now, again) =
            if self.once { (self.time, false) } else { (self.moment().1, self.time >= length) };
        // A loop that has just begun again also passed the end of the round before.
        let passed = move |at: f32| (now - dt..now).contains(&at) || again && (now - dt..now).contains(&(at - length));
        self.moments.iter().filter(move |(one, _)| moves && one.slot == self.slot && passed(one.start)).filter_map(
            |(one, row)| Some((row.as_ref()?, one.stop.map(|stop| (stop - one.start).max(0.0)))),
        )
    }

    pub fn advance(&mut self, dt: f32) {
        /// (R) How long one motion takes to blend into the next.
        const BLEND_S: f32 = 0.15;
        self.time += dt;
        self.old.1 = (self.old.1 - dt / BLEND_S).max(0.0);
    }

    /// Where the joints are in the world.
    pub fn joints(&self, place: Mat4) -> Vec<Mat4> {
        let mut world: Vec<Mat4> = Vec::with_capacity(self.rig.joints.len());
        for (joint, (position, rotation)) in self.rig.joints.iter().zip(self.pose()) {
            let parent = joint.parent.and_then(|p| world.get(p)).copied().unwrap_or(place);
            world.push(parent * Mat4::from_rotation_translation(rotation, position));
        }
        world
    }

    /// The point between the eyes, and how far the face is turned from the way the body faces, from z to x.
    /// The standing body looks along +z. `None` without a face.
    pub fn gaze(&self) -> Option<(Vec3, f32)> {
        let joints = self.joints(Mat4::IDENTITY);
        let [left, right] = ["L_EYE", "R_EYE"].map(|eye| Some(joints.get(self.rig.joint(eye)?)?.w_axis.truncate()));
        let (left, right) = (left?, right?);
        let ahead = (left - right).cross(Vec3::Y);
        (ahead.length_squared() > 1e-6).then(|| ((left + right) * 0.5, ahead.x.atan2(ahead.z)))
    }

    /// The bones between [`Character::joints`].
    pub fn bones(&self, joints: &[Mat4]) -> Vec<(Vec3, Vec3)> {
        let at = |joint: usize| joints.get(joint).map(|place| place.w_axis.truncate());
        (0..).zip(&self.rig.joints).filter_map(|(i, joint)| Some((at(joint.parent?)?, at(i)?))).collect()
    }

    /// Put the bones where `place` and the clip say. Only needed for what is drawn.
    pub fn place(&self, gpu: &crate::gpu::Gpu, place: Mat4) {
        let world = self.joints(place);
        for piece in &self.pieces {
            let mut palette = [place; MAX_BONES];
            palette.iter_mut().zip(piece.palette(&world, place)).for_each(|(slot, bone)| *slot = bone);
            let used = &palette[..piece.bones.len()];
            gpu.queue.write_buffer(&piece.skinned.palette, 0, bytemuck::cast_slice(used));
        }
    }

    /// The rooms that its parts fill in the pose of now, each with what puts it into the world.
    pub fn rooms(&self, place: Mat4) -> Vec<(Mat4, Room)> {
        let world = self.joints(place);
        let rooms = |piece: &Piece| {
            let rooms = piece.palette(&world, place).zip(&piece.bones);
            let rooms = rooms.map(|(moved, (_, inverse_bind, room))| (moved * inverse_bind.inverse(), *room));
            rooms.filter(|(_, [low, high])| low != high).collect::<Vec<_>>()
        };
        self.pieces.iter().flat_map(rooms).collect()
    }

    /// Whether there is anything to see of it.
    pub fn visible(&self) -> bool {
        !self.pieces.is_empty()
    }

    pub fn pieces(&self) -> impl Iterator<Item = &Skinned> {
        self.pieces.iter().map(|p| &p.skinned)
    }
}

/// Where a body stands and how it is turned; `yaw` goes from x to z, and the models face +z.
pub fn stand(feet: Vec3, yaw: f32, scale: f32) -> Mat4 {
    let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 - yaw);
    Mat4::from_scale_rotation_translation(Vec3::splat(scale), turn, feet)
}

/// The shortest way from one angle to another.
pub fn turn_between(from: f32, to: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (to - from + PI).rem_euclid(TAU) - PI
}

/// What the player asks for this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wish {
    /// Direction over the ground (x, z), up to length 1.
    pub walk: Vec2,
    pub jump: bool,
    pub act: bool,
}

/// The player's body in the world.
#[derive(Clone)]
pub struct Player {
    pub feet: Vec3,
    /// Direction faced, turning from x to z.
    pub yaw: f32,
    fall_speed: f32,
    standing: bool,
    emoting: bool,
    landing: bool,
    /// The way travelled since the last [`Player::animate`].
    moved: f32,
}

/// The on-foot speed the server restores on dismount, `restoration/piece_092.rs`.
const SPEED: f32 = 8.0;
/// (R) Below this speed the walk clip plays, above it the run clip.
pub const WALK_SPEED: f32 = 3.5;
/// (R) Neither the jump nor gravity has been measured in the original.
const JUMP_SPEED: f32 = 7.5;
const GRAVITY: f32 = 20.0;

impl Player {
    pub fn new(feet: Vec3, yaw: f32) -> Self {
        Self { feet, yaw, fall_speed: 0.0, standing: false, emoting: false, landing: false, moved: 0.0 }
    }

    /// Put the player on the ground under or near a point whose height is only roughly known.
    pub fn settle(&mut self, grounds: &[&Ground]) -> bool {
        // They may have stood on steep ground, with the next floor far under it.
        let near = ground::floor(grounds.iter().copied(), self.feet, ground::STEP);
        let steep = ground::slope(grounds.iter().copied(), self.feet, near).filter(|(y, _)| (y - self.feet.y).abs() < ground::STEP);
        if let Some((y, _)) = steep {
            self.feet.y = y;
            self.standing = true;
            return true;
        }
        let floor = ground::floor(grounds.iter().copied(), self.feet, ground::STEP * 4.0)
            .or_else(|| ground::floor(grounds.iter().copied(), self.feet, 1e5));
        if let Some(y) = floor {
            self.feet.y = y;
            self.standing = true;
        }
        floor.is_some()
    }

    /// Stay where there is no floor.
    pub fn hover(&mut self) {
        self.standing = true;
    }

    pub fn step(&mut self, wish: Wish, grounds: &[&Ground], dt: f32) {
        // Steps stay shorter than a body is wide, or a slow frame would walk through walls.
        let steps = (dt * SPEED / (ground::PLAYER_RADIUS * 0.5)).ceil().max(1.0);
        for _ in 0..steps as u32 {
            self.small_step(wish, grounds, dt / steps);
        }
        self.moved = wish.walk.length().min(1.0) * SPEED;
        if self.moved > 0.0 || !self.standing {
            self.emoting = false;
        } else if wish.act {
            self.emoting = !self.emoting;
        }
        if self.moved > 0.05 {
            // Turn towards the way walked, quickly but not at once.
            let turn = turn_between(self.yaw, wish.walk.y.atan2(wish.walk.x));
            self.yaw += turn * (1.0 - (-14.0 * dt).exp());
        }
    }

    fn small_step(&mut self, wish: Wish, grounds: &[&Ground], dt: f32) {
        if wish.jump && self.standing {
            self.fall_speed = -JUMP_SPEED;
            self.standing = false;
        }
        let walk = wish.walk.clamp_length_max(1.0) * SPEED * dt;
        let from = self.feet;
        let mut to = ground::push_out(grounds.iter().copied(), from + Vec3::new(walk.x, 0.0, walk.y));
        // The edge of the loaded world holds the player like a wall, in the air too, and where a
        // bridge or a rock sticks out over it.
        let covered = |at: Vec3| grounds.iter().any(|g| g.covers(at));
        if !covered(to) {
            to = from;
        }
        let under = |at: Vec3| {
            let floor = ground::floor(grounds.iter().copied(), at, ground::STEP);
            (floor, ground::slope(grounds.iter().copied(), at, floor))
        };
        let (mut floor, mut slope) = under(to);
        if self.standing {
            if let Some(floor) = floor.filter(|floor| from.y - floor <= ground::STEP) {
                self.feet = to.with_y(floor);
                self.fall_speed = 0.0;
                return;
            }
            // Steep ground is a way down, never up. A hole in the ground is no way at all.
            let held = match slope {
                Some((y, _)) => y > from.y + 0.01 || (walk == Vec2::ZERO && (floor.is_none() || from.y - y <= ground::STEP)),
                None => floor.is_none(),
            };
            if held {
                return;
            }
            self.standing = false;
        } else if slope.is_some_and(|(y, _)| y > from.y) && to != from {
            // Nor does a jump lead into it.
            to = from;
            (floor, slope) = under(to);
        }
        self.feet = to;
        self.fall_speed += GRAVITY * dt;
        self.feet.y -= self.fall_speed * dt;
        if self.fall_speed < 0.0 {
            // A run uphill can outpace the jump, which then goes along the ground and not into it.
            self.feet.y = self.feet.y.max(floor.unwrap_or(self.feet.y));
            return;
        }
        if let Some((y, way)) = slope.filter(|(y, _)| self.feet.y <= *y) {
            // Slide down, and where it goes no further down stand, so that a jump leads out again.
            self.feet.y = y;
            self.fall_speed = 0.0;
            let down = way * SPEED * dt;
            let next = ground::push_out(grounds.iter().copied(), self.feet + Vec3::new(down.x, 0.0, down.y));
            let (floor, slope) = under(next);
            let lower = floor.into_iter().chain(slope.map(|(y, _)| y)).reduce(f32::max).filter(|lower| *lower < y - 1e-3 && covered(next));
            match lower {
                Some(lower) => self.feet = next.with_y(lower.max(y - ground::STEP)),
                None => self.standing = true,
            }
        } else if let Some(floor) = floor.filter(|floor| self.feet.y <= *floor) {
            self.feet.y = floor;
            self.standing = true;
            self.landing = true;
            self.fall_speed = 0.0;
        }
    }

    /// Choose the clip for what the player does, or what the server says they do. Walking ends a blow, as
    /// it does for everybody else.
    pub fn animate(&mut self, character: &mut Character, motion: &mut Motion, dt: f32) {
        if self.moved > 0.05 || (character.slot() == LAND && character.finished()) {
            self.landing = false;
        }
        let struck = |character: &Character, slot: &String| character.slot() == slot && character.finished();
        if !self.standing || self.moved > 0.05 || motion.once.as_ref().is_some_and(|slot| struck(character, slot)) {
            motion.once = None;
        }
        // Until its clip is loaded the body goes on as before.
        if let Some(slot) = &motion.once
            && character.play(slot, true)
        {
            return character.advance(dt);
        }
        let (slot, once) = match () {
            _ if !self.standing && self.fall_speed < 0.0 => (JUMP, true),
            _ if !self.standing => (FALL, false),
            _ if self.moved > WALK_SPEED => (RUN, false),
            _ if self.moved > 0.05 => (WALK, false),
            _ if self.landing && character.rig.has(LAND) => (LAND, true),
            _ if self.emoting => (DANCE, false),
            _ => (motion.base.as_deref().unwrap_or(STAND), false),
        };
        character.play(slot, once);
        character.advance(dt);
    }

    /// Stand somewhere else at once.
    pub fn put(&mut self, feet: Vec3, yaw: f32) {
        *self = Self::new(feet, yaw);
    }

    pub fn standing(&self) -> bool {
        self.standing
    }

    /// Metres in a second, downwards.
    pub fn fall_speed(&self) -> f32 {
        self.fall_speed
    }

    /// Falling for so long that no ground will come any more.
    pub fn lost(&self) -> bool {
        /// (R) After 4 s and 160 m, far more than any cliff.
        const FAST: f32 = 80.0;
        self.fall_speed > FAST
    }
}

/// The second of a clip of this length that is shown after `time`. A single pose, or no clip at all,
/// stands still: every step back is heard as a new round of the clip.
fn second(time: f32, length: f32, once: bool) -> f32 {
    const POSE: f32 = 1.0 / 30.0;
    if length > POSE {
        if once { time.min(length) } else { time % length }
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Off a ledge above steep ground the way leads down to the meadow, by foot and by jump, but not
    /// back up, and never under the land. Beside Farnum's farm a rider could get off and not walk away.
    #[test]
    fn steep_ground_is_a_way_down_only() {
        let mut land = Ground::over(Vec2::splat(-50.0), Vec2::splat(50.0));
        // From the west: a hill of 45 degrees, a ledge at 20 m, a slope of 60 degrees down to 0, and a meadow.
        let foot = 20.0 / 60f32.to_radians().tan();
        for [(x0, y0), (x1, y1)] in [[(-44.0, 60.0), (-4.0, 20.0)], [(-4.0, 20.0), (0.0, 20.0)], [(0.0, 20.0), (foot, 0.0)], [(foot, 0.0), (45.0, 0.0)]] {
            let [a, b, c, d] = [(x0, y0, -45.0), (x1, y1, -45.0), (x0, y0, 45.0), (x1, y1, 45.0)].map(Vec3::from);
            land.add([a, b, c]);
            land.add([d, b, c]);
        }
        let go = |from: Vec3, east: f32, jumps: bool| {
            let mut player = Player::new(from, 0.0);
            player.settle(&[&land]);
            for frame in 0..300 {
                let wish = Wish { walk: Vec2::new(east, 0.1), jump: jumps && frame % 30 == 0, act: false };
                player.step(wish, &[&land], 1.0 / 60.0);
                assert!(player.feet.y > -0.01, "under the land at {}", player.feet);
            }
            player
        };
        for jumps in [false, true] {
            let down = go(Vec3::new(-1.0, 20.0, 0.0), 1.0, jumps).feet;
            assert!(down.x > foot && down.y < 2.0, "{jumps} {down}");
            let up = go(Vec3::new(foot + 3.0, 0.0, 0.0), -1.0, jumps).feet;
            assert!(up.y < 5.0, "{jumps} {up}");
            let hill = go(Vec3::new(-1.0, 20.0, 0.0), -1.0, jumps).feet;
            assert!(hill.y > 45.0, "{jumps} {hill}");
        }
    }

    /// Who logged out on a steep slope above a cave came back in the cave.
    #[test]
    fn who_stood_on_steep_ground_stands_there_again() {
        let mut land = Ground::over(Vec2::splat(-20.0), Vec2::splat(20.0));
        let v = Vec3::new;
        for y in [[-9.0, -9.0], [0.0, 60.0]] {
            land.add([v(-20.0, y[0], -20.0), v(20.0, y[1], -20.0), v(-20.0, y[0], 20.0)]);
            land.add([v(20.0, y[1], 20.0), v(20.0, y[1], -20.0), v(-20.0, y[0], 20.0)]);
        }
        let mut player = Player::new(v(0.0, 30.2, 3.0), 0.0);
        assert!(player.settle(&[&land]) && player.standing());
        assert!((player.feet.y - 30.0).abs() < 1e-3, "{}", player.feet);
        // The floor of the cave is still found from inside it.
        let mut player = Player::new(v(0.0, -8.8, 3.0), 0.0);
        assert!(player.settle(&[&land]));
        assert_eq!(player.feet.y, -9.0);
    }

    #[test]
    fn a_clip_without_length_stands_still() {
        // Each step back would be heard as a new round of the clip, with all its sounds.
        let shown = |frame: u8| second(f32::from(frame) / 60.0, 0.0, false);
        assert!((0..100).all(|frame| shown(frame) == 0.0));
        assert_eq!(second(2.5, 1.0, false), 0.5);
    }

    fn yard() -> Ground {
        let mut g = Ground::over(Vec2::splat(-20.0), Vec2::splat(20.0));
        let v = Vec3::new;
        g.add([v(-20.0, 0.0, -20.0), v(20.0, 0.0, -20.0), v(-20.0, 0.0, 20.0)]);
        g.add([v(20.0, 0.0, 20.0), v(20.0, 0.0, -20.0), v(-20.0, 0.0, 20.0)]);
        g.add([v(5.0, 0.0, -20.0), v(5.0, 0.0, 20.0), v(5.0, 9.0, -20.0)]);
        g.add([v(5.0, 9.0, 20.0), v(5.0, 0.0, 20.0), v(5.0, 9.0, -20.0)]);
        g
    }

    #[test]
    fn walking_turns_the_player_and_a_wall_stops_them_at_any_frame_rate() {
        let g = yard();
        for dt in [0.01, 0.1, 0.5] {
            let mut player = Player::new(Vec3::new(0.0, 0.3, 0.0), 1.0);
            assert!(player.settle(&[&g]));
            let wish = Wish { walk: Vec2::X, ..Wish::default() };
            for _ in 0..(3.0 / dt) as u32 {
                player.step(wish, &[&g], dt);
            }
            assert!((player.feet.x - 4.6).abs() < 0.1 && player.feet.y == 0.0, "{dt}: {}", player.feet);
            assert!(player.yaw.abs() < 0.01);
        }
    }

    #[test]
    fn a_jump_goes_up_and_comes_down_and_the_edge_holds() {
        let g = yard();
        let mut player = Player::new(Vec3::ZERO, 0.0);
        player.settle(&[&g]);
        player.step(Wish { jump: true, ..Wish::default() }, &[&g], 0.02);
        let mut top = 0.0f32;
        for _ in 0..100 {
            player.step(Wish::default(), &[&g], 0.02);
            top = top.max(player.feet.y);
        }
        assert!((1.0..2.0).contains(&top), "{top}");
        assert_eq!((player.feet.y, player.standing()), (0.0, true));
        for _ in 0..300 {
            player.step(Wish { walk: -Vec2::X, ..Wish::default() }, &[&g], 0.02);
        }
        assert!(player.feet.x >= -20.1 && player.feet.y == 0.0);
    }

    /// A jump over the end of the land once left the player where nothing can be loaded, and that
    /// place was saved.
    #[test]
    fn a_jump_does_not_leave_the_land() {
        let mut g = yard();
        // A plank that sticks out.
        g.add([Vec3::new(-30.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, -5.0), Vec3::new(-10.0, 0.0, 5.0)]);
        let mut player = Player::new(Vec3::new(-19.0, 0.0, 0.0), 0.0);
        player.settle(&[&g]);
        for i in 0..200 {
            player.step(Wish { walk: -Vec2::X, jump: i % 5 == 0, act: false }, &[&g], 0.02);
            assert!(player.feet.x >= -20.0, "{}", player.feet);
        }
        for _ in 0..60 {
            player.step(Wish::default(), &[&g], 0.02);
        }
        assert_eq!((player.feet.y, player.standing()), (0.0, true));
    }
}
