//! The place where characters are made and chosen: a piece of the open world, with a light of its own.
//! It is small, because it is loaded before anything can be seen, and gone before the world comes.
use super::World;
use crate::{creator::Spot, library::Library, sky};
use fr_assets::terrain::Lamp;
use glam::{Vec3, Vec4};
use std::{sync::Arc, time::Instant};

/// The road before the gate of Sanctuary, looking at the town.
pub const SPOT: Spot = Spot { feet: Vec3::new(-1414.636, -27.631, 351.567), look: 0.0 };
const ZONE: &str = "FabledRealms";
/// (R) Late in the afternoon, when the light is warm.
const HOUR: f32 = 16.5;
/// (R) How far the land is seen, in metres, and how much of it is loaded, around a place so far ahead.
/// The land goes over into the very sky behind it, so that no edge shows between leaves; the fog itself is thin.
const FOG: Vec4 = Vec4::new(12.0, 420.0, 25.0, 250.0);
const HAZE: Vec3 = Vec3::new(0.88, 0.90, 0.82);
const REACH: f32 = 230.0;
const AHEAD: f32 = 150.0;
/// (R) After so many seconds it is shown as it is, and the curtain takes so long to open.
const PATIENCE_S: f32 = 8.0;
const OPEN_S: f32 = 0.7;

pub struct Backdrop {
    /// `None` when this copy of the game has no such place.
    pub world: Option<World>,
    waited: f32,
    ready: bool,
    /// 1 while nothing is to be seen yet, 0 when the curtain is open.
    pub veil: f32,
    pub lamps: [Lamp; 2],
}

impl Backdrop {
    pub fn open(library: &Arc<Library>) -> Self {
        let began = Instant::now();
        let world = World::open(library, ZONE, sky::USUAL, HOUR, true);
        let mut world = world.inspect_err(|error| library.failed("the place behind the creator", error)).ok();
        let (ahead, right) = SPOT.axes();
        if let Some(light) = world.as_mut().and_then(|world| world.environment.as_mut()) {
            // From before the figure, a little from the side.
            light.to_sun = (Vec3::Y * 0.75 - ahead * 0.8 - right * 0.55).normalize();
            light.sun_color *= Vec3::new(1.12, 1.02, 0.88);
            light.ambient *= 1.15;
            (light.fog_color, light.fog_range) = (HAZE, FOG);
        }
        // Behind the figure on both sides: a bright rim, warm and cool.
        let lamp = |at: Vec3, color| Lamp { position: (SPOT.feet + at).to_array(), range: 4.5, color };
        let lamps = [
            lamp(ahead * 1.5 + right * 1.3 + Vec3::Y * 2.2, [2.0, 1.6, 1.0]),
            lamp(ahead * 1.6 - right * 1.4 + Vec3::Y * 1.9, [0.8, 1.1, 1.6]),
        ];
        log::info!("the creator's place was opened in {} ms", began.elapsed().as_millis());
        Self { world, waited: 0.0, ready: false, veil: 1.0, lamps }
    }

    /// Once a frame.
    pub fn update(&mut self, dt: f32) {
        self.waited += dt;
        let eye = SPOT.feet + SPOT.axes().0 * AHEAD;
        let complete = self.world.as_mut().is_none_or(|world| world.stream_within(eye, REACH));
        if !self.ready && (complete || self.waited > PATIENCE_S) {
            self.ready = true;
            log::info!("the creator's place is there after {:.1} s", self.waited);
        }
        if self.ready {
            self.veil = (self.veil - dt.min(0.1) / OPEN_S).max(0.0);
        }
    }
}
