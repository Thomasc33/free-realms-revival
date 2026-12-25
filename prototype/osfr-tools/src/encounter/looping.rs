//! Effects the client never ends by itself: named `..._loop` in its
//! `ActorCompositeEffectDefinitions`, and without the `defaultLifeTime` that ends others of that
//! name (Warcry, Protective Barrier). Sent like a single burst they stay where they were cast
//! until the client closes, also through a change of zone (seen with Volley's rain of arrows).

use crate::abilities::effect_packets::{encode_brief_composite_effect, encode_play_composite_effect};

/// (R) How long one cast shows a looping effect, in milliseconds.
const LOOPS: [(i32, u32); 3] = [
    (16204, 2_500), // arrows_rain_land_loop: Volley, Volcanic Rain, Chugawug Volley
    (16291, 1_000), // lightning_blue_trail_loop: Chain Lightning
    (5593, 5_000),  // pillar-of-fire-trailing_world_loop: Vale Fire Column burns that long
];

pub(super) fn is_endless(effect: i32) -> bool {
    LOOPS.iter().any(|(id, _)| *id == effect)
}

/// One effect at a place or on an actor, gone when its cast is over.
pub(super) fn composite_effect(guid: u64, effect: i32, position: [f32; 3]) -> Vec<u8> {
    match LOOPS.iter().find(|(id, _)| *id == effect) {
        Some(&(_, lifetime_ms)) => encode_brief_composite_effect(guid, effect, position, lifetime_ms),
        None => encode_play_composite_effect(guid, effect, position),
    }
}
