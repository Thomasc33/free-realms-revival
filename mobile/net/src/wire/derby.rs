//! Demolition derbies (family 34). The phone drives its own car, reports how hard it hit whom and
//! claims power-ups; the server counts health, points and knock-outs.
//!
//! In order: the Games window's Play (`kart::play`) leads to the arena's zone; `offered` names the
//! match; `start` begins it and `register` brings the cars; every state from 3 to 8 is answered with
//! `ready`, every count with `counted`; then `pose` until state `RESULTS`, and `close`.
use super::{Op, Reader, Writer, kart::countable};
use osfr_tools::derby::{
    DerbyMessage, ParticipantKey, PickupKind, VehicleHitReport, VehiclePose, decode_inner, encode_inner,
};

pub const FAMILY: Op = Op::Family(34);
/// The match is known and may be started.
pub const OFFERED: Op = Op::Byte(39, 16);
pub const STARTED: Op = Op::Byte(39, 17);
/// It is over for the player.
pub const REMOVED: Op = Op::Byte(39, 19);

pub const RUNNING: i32 = 9;
pub const RESULTS: i32 = 10;
/// The results may be closed.
pub const CLOSING: i32 = 11;

/// As [`super::kart::Pose`], with what the car does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub basis: [[f32; 3]; 3],
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub spin: [f32; 3],
    pub gas: f32,
    pub brake: f32,
    pub steer: f32,
    pub boosting: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Score {
    pub guid: u64,
    pub health: u32,
    pub points: u32,
    pub knockouts: u32,
    pub knocked_out: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Car { guid: u64, definition: Vec<u8>, basis: [[f32; 3]; 3], position: [f32; 3] },
    CarGone(u64),
    State(i32),
    /// 4 to 1, and 0 for go.
    Countdown(u32),
    Pose { guid: u64, pose: Pose },
    Score(Score),
    PowerUp { id: u32, position: [f32; 3] },
    PowerUpGone(u32),
    /// The player's power-up; `amount` is what is in the boost then.
    Got { kind: PickupKind, amount: f32 },
    /// Its time is over.
    Ended(PickupKind),
    /// Back on the grid.
    Reset(u64),
}

pub fn message(packet: &[u8]) -> Option<Message> {
    Some(match decode_inner(packet).ok()? {
        DerbyMessage::CreateVehicle(car) => {
            let (basis, position) = matrix(&car.start_transform_bits)?;
            Message::Car { guid: car.key.raw(), definition: car.definition, basis, position }
        }
        DerbyMessage::DestroyVehicle(key) | DerbyMessage::KickVehicle(key) => Message::CarGone(key.raw()),
        DerbyMessage::GameState(state) => Message::State(state),
        DerbyMessage::CountdownStatus { count, .. } => Message::Countdown(count),
        DerbyMessage::VehiclePose(pose) => {
            let (basis, position) = matrix(&pose.transform_bits)?;
            let [gas, brake, steer] = numbers(&pose.controls_bits)?;
            let pose_of = Pose {
                basis,
                position,
                velocity: numbers(pose.vector_a_bits.first_chunk()?)?,
                spin: numbers(pose.vector_b_bits.first_chunk()?)?,
                gas,
                brake,
                steer,
                boosting: pose.flags[3] != 0,
            };
            Message::Pose { guid: pose.key.raw(), pose: pose_of }
        }
        DerbyMessage::VehicleState(state) => Message::Score(Score {
            guid: state.key.raw(),
            health: state.health,
            points: state.score,
            knockouts: state.knockouts[0],
            knocked_out: state.knockouts[1],
        }),
        DerbyMessage::CreatePickup(body) => {
            Message::PowerUp { id: body.id, position: numbers(body.position_bits.first_chunk()?)? }
        }
        DerbyMessage::DestroyPickup(id) => Message::PowerUpGone(id),
        DerbyMessage::PickupHitResponse { kind, parameters_bits, .. } => {
            let [amount, ..] = numbers(&parameters_bits)?;
            Message::Got { kind: power(kind)?, amount }
        }
        DerbyMessage::ItemExpired(kind) => Message::Ended(power(kind)?),
        DerbyMessage::ResetVehicle(key) => Message::Reset(key.raw()),
        _ => return None,
    })
}

fn power(kind: u32) -> Option<PickupKind> {
    use PickupKind::*;
    [Health, Boost, Shield, AttackUp, Ultimate].into_iter().find(|known| *known as u32 == kind)
}

fn numbers<const N: usize>(bits: &[u32; N]) -> Option<[f32; N]> {
    countable(bits.map(f32::from_bits))
}

/// Rows of the basis with the place in the last one.
fn matrix(bits: &[u32; 16]) -> Option<([[f32; 3]; 3], [f32; 3])> {
    let m = numbers(bits)?;
    let row = |i: usize| [m[i], m[i + 1], m[i + 2]];
    Some(([row(0), row(4), row(8)], row(12)))
}

/// The match that waits for [`start`].
pub fn offered(packet: &[u8]) -> Option<i32> {
    OFFERED.matches(packet).then_some(())?;
    let mut r = Reader(packet);
    r.skip(3)?;
    r.i32()
}

fn of_match(kind: u8, instance: i32) -> Vec<u8> {
    Writer::family(39).u8(kind).i32(instance).i32(-1).i32(-1).done()
}

pub fn start(instance: i32) -> Vec<u8> {
    of_match(5, instance)
}

/// Give up before the end.
pub fn quit(instance: i32) -> Vec<u8> {
    of_match(6, instance)
}

/// Close the results, or an offer.
pub fn close() -> Vec<u8> {
    Writer::new(26, 42).done()
}

fn send(message: &DerbyMessage) -> Vec<u8> {
    // Only a name or a definition that is too long fails, and the phone sends neither.
    encode_inner(message).unwrap_or_default()
}

pub fn register(me: u64) -> Vec<u8> {
    send(&DerbyMessage::RegisterPlayer { key: ParticipantKey(me), unknown_key: me })
}

pub fn ready(me: u64, state: i32) -> Vec<u8> {
    send(&DerbyMessage::PlayerPhase { key: ParticipantKey(me), phase: state })
}

pub fn counted(me: u64, count: u32) -> Vec<u8> {
    send(&DerbyMessage::CountdownStatus { key: ParticipantKey(me), count })
}

/// Where the player's car is. `clock` counts milliseconds and must grow.
pub fn pose(me: u64, pose: &Pose, clock: u64) -> Vec<u8> {
    let four = |[x, y, z]: [f32; 3], w: f32| [x, y, z, w].map(f32::to_bits);
    let mut transform_bits = [0; 16];
    let rows = [four(pose.basis[0], 0.0), four(pose.basis[1], 0.0), four(pose.basis[2], 0.0), four(pose.position, 1.0)];
    for (to, from) in transform_bits.iter_mut().zip(rows.iter().flatten()) {
        *to = *from;
    }
    send(&DerbyMessage::VehiclePose(VehiclePose {
        key: ParticipantKey(me),
        transform_bits,
        vector_a_bits: four(pose.velocity, 0.0),
        vector_b_bits: four(pose.spin, 0.0),
        controls_bits: [pose.gas, pose.brake, pose.steer].map(f32::to_bits),
        flags: [0, 0, 0, pose.boosting.into()],
        sequence: clock,
    }))
}

/// Hit another car. `impact` is the closing speed times the mass, as `fr_driving` reports it.
pub fn hit(me: u64, other: u64, impact: f32) -> Vec<u8> {
    let (reporter, other) = (ParticipantKey(me), ParticipantKey(other));
    send(&DerbyMessage::VehicleHit(VehicleHitReport { reporter, other, impact_bits: impact.to_bits() }))
}

pub fn take_power_up(me: u64, [x, y, z]: [f32; 3]) -> Vec<u8> {
    let position_bits = [x, y, z, 1.0].map(f32::to_bits);
    send(&DerbyMessage::PickupHitRequest { key: ParticipantKey(me), position_bits })
}
