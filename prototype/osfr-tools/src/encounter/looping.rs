//! Effects the client never ends by itself. Its `ActorCompositeEffectDefinitions` names them
//! `..._loop`; sent like a single burst they stay where they were cast until the client closes,
//! also through a change of zone (seen with Volley's rain of arrows).

use crate::abilities::effect_packets::{encode_brief_composite_effect, encode_play_composite_effect};

/// (R) How long one cast shows a looping effect, in milliseconds.
const LOOPS: [(i32, u32); 6] = [
    (16204, 2_500), // arrows_rain_land_loop: Volley, Volcanic Rain, Chugawug Volley
    (16140, 1_500), // ninja-flame-wave_loop
    (16129, 1_500), // ninja-flame-breath_loop
    (16199, 1_500), // warrior-warcry_loop
    (16124, 3_000), // wizard-protective-barrier loop
    (5593, 5_000),  // pillar-of-fire-trailing_world_loop: Vale Fire Column burns that long
];

/// One effect at a place or on an actor, gone when its cast is over.
pub(super) fn composite_effect(guid: u64, effect: i32, position: [f32; 3]) -> Vec<u8> {
    match LOOPS.iter().find(|(id, _)| *id == effect) {
        Some(&(_, lifetime_ms)) => encode_brief_composite_effect(guid, effect, position, lifetime_ms),
        None => encode_play_composite_effect(guid, effect, position),
    }
}
