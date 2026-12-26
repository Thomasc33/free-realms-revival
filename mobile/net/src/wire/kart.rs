//! Kart races (family 33). The phone drives its own kart and claims the gates and boxes it passes;
//! the server judges the claims and runs the clock, the opponents, the weapons and the standings.
//!
//! In order: the Games window's Play (`portal::play`) leads to the track's zone; `ENTERED` names the race;
//! `register` brings the karts, `joined` the grid, `go` the countdown; then `pose` twenty times a
//! second until the state is `DONE`. `leave` or `quit` lead back.
use super::{Op, Reader, Writer};
use osfr_tools::{
    kart_entry::{CREATE_VEHICLE_SUBTYPE, REGISTER_SUBTYPE, decode_inner},
    kart_pickups as pickups,
    kart_progress_native::{NonFinitePolicy, decode_progress},
    kart_service as race, kart_weapons as weapons,
};

pub const FAMILY: Op = Op::Family(33);
/// The race is ready to begin, and names itself.
pub const ENTERED: Op = Op::Kind(41, 107);
/// A race or a match is over for the player.
pub const LEFT: Op = Op::Kind(41, 121);

/// 33/1 while the countdown runs, when cars may drive, and at the end.
pub const RACING: i32 = 9;
pub const FINISHED: i32 = 10;
pub const DONE: i32 = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encounter {
    pub id: u32,
    pub instance: u32,
}

/// Three rows of the basis (the kart's own +x, up and forward), then the place, then m/s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub basis: [[f32; 3]; 3],
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub boosting: bool,
}

/// The end of a 33/11, behind the kart's definition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entrant {
    pub guid: u64,
    /// 0 is the player; the others' poses name only this.
    pub slot: u8,
    pub pose: Pose,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Standing {
    pub guid: u64,
    /// 1 leads.
    pub place: u32,
    /// Metres.
    pub behind_leader: f32,
    pub laps_done: u32,
    pub laps: u32,
    /// Seconds; `None` before there is one.
    pub lap: Option<f32>,
    pub best_lap: Option<f32>,
    pub total: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Missile,
    Mine,
    Shield,
    Boost,
}

impl Item {
    fn new(id: u32) -> Option<Self> {
        Some(match id {
            pickups::MISSILE_ITEM_TYPE => Self::Missile,
            pickups::MINE_ITEM_TYPE => Self::Mine,
            pickups::SHIELD_ITEM_TYPE => Self::Shield,
            pickups::BOOST_ITEM_TYPE => Self::Boost,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message<'a> {
    /// A kart on the grid: its definition and, behind that, what [`entrant`] reads.
    Kart(&'a [u8]),
    /// The race may be joined; which map of the track belongs to it.
    Config { map: u32 },
    State(i32),
    /// 4 to 1, and 0 for go.
    Countdown(u32),
    Pose { slot: u8, pose: Pose },
    Standing(Standing),
    Box { id: u32, position: [f32; 3] },
    BoxGone(u32),
    /// The player's, to use in the order they came.
    Got(Item),
    /// The full meter became a boost item.
    MeterTaken,
    Used(Item),
    ShieldEnded,
    /// The shot itself moves by [`Message::Missile`] alone.
    Missile { id: u32, position: [f32; 3] },
    Mine { id: u32, position: [f32; 3] },
    Explosion { id: u32, owner: u64, position: [f32; 3] },
    WeaponGone(u32),
    KartGone(u64),
}

pub fn message(packet: &[u8]) -> Option<Message<'_>> {
    let (kind, body) = decode_inner(packet).ok()?;
    let mut r = Reader(body);
    let at = |m: &[f32; 16]| [m[12], m[13], m[14]];
    Some(match kind {
        CREATE_VEHICLE_SUBTYPE => Message::Kart(body),
        34 => {
            r.skip(4)?;
            Message::Config { map: r.u32()? }
        }
        race::GAME_STATE_SUBTYPE => Message::State(r.i32()?),
        race::COUNTDOWN_SUBTYPE => {
            r.skip(8)?;
            Message::Countdown(r.u32()?)
        }
        5 => {
            let (pose, control) = read_pose(&mut r)?;
            Message::Pose { slot: control >> 3 & 7, pose }
        }
        14 => {
            let row = decode_progress(body, NonFinitePolicy::Preserve).ok()?;
            let seconds = |s: f32| (s.is_finite() && s > 0.0 && s < 1e5).then_some(s);
            let behind = row.unknown_0c();
            Message::Standing(Standing {
                guid: row.racer_guid,
                place: u32::try_from(row.slot).ok()?.checked_add(1)?,
                behind_leader: if behind.is_finite() { behind.max(0.0) } else { 0.0 },
                laps_done: u32::try_from(row.laps_completed).ok()?,
                laps: u32::try_from(row.lap_limit).ok()?,
                lap: seconds(row.unknown_1d()),
                best_lap: seconds(row.best_lap_time()),
                total: seconds(row.total_time()),
            })
        }
        pickups::CREATE_SUBTYPE => {
            let id = r.u32()?;
            r.skip(4)?;
            Message::Box { id, position: countable(r.floats()?)? }
        }
        pickups::DESTROY_SUBTYPE => Message::BoxGone(r.u32()?),
        pickups::GRANT_SUBTYPE => Message::Got(Item::new(r.u32()?)?),
        race::BOOST_RESPONSE_SUBTYPE => Message::MeterTaken,
        race::USE_ITEM_RESPONSE_SUBTYPE => Message::Used(Item::new(r.u32()?)?),
        pickups::EXPIRE_SUBTYPE => match r.u32()? {
            pickups::SHIELD_EXPIRE_VALUE => Message::ShieldEnded,
            _ => return None,
        },
        weapons::MISSILE_UPDATE_SUBTYPE => {
            let shot = weapons::decode_missile_update(body).ok()?;
            Message::Missile { id: shot.id, position: countable(at(&shot.matrix))? }
        }
        weapons::MINE_UPDATE_SUBTYPE => {
            let mine = weapons::decode_mine_update(body).ok()?;
            Message::Mine { id: mine.id, position: countable(at(&mine.matrix))? }
        }
        weapons::EXPLOSION_CREATE_SUBTYPE => {
            let blast = weapons::decode_explosion_create(body).ok()?;
            let [x, y, z, _] = blast.block_0x20;
            Message::Explosion { id: blast.id, owner: blast.field_0x18, position: countable([x, y, z])? }
        }
        weapons::MISSILE_DESTROY_SUBTYPE | weapons::MINE_DESTROY_SUBTYPE | weapons::EXPLOSION_DESTROY_SUBTYPE => {
            Message::WeaponGone(r.u32()?)
        }
        12 => Message::KartGone(r.u64()?),
        _ => return None,
    })
}

/// Numbers of a server that the game can reckon with: as the shared reader, nothing beyond 1,000,000.
pub(super) fn countable<const N: usize>(numbers: [f32; N]) -> Option<[f32; N]> {
    // False for what is not a number.
    numbers.iter().all(|value| value.abs() <= 1e6).then_some(numbers)
}

fn read_pose(r: &mut Reader) -> Option<(Pose, u8)> {
    let basis = [r.floats()?, r.floats()?, r.floats()?];
    let (position, velocity) = (countable(r.floats()?)?, countable(r.floats()?)?);
    r.skip(16)?;
    let &[control] = r.take(1)? else { return None };
    Some((Pose { basis, position, velocity, boosting: control & BOOSTING != 0 }, control))
}

/// What follows the definition in a [`Message::Kart`].
pub fn entrant(rest: &[u8]) -> Option<Entrant> {
    let mut r = Reader(rest);
    let guid = r.u64()?;
    let basis = [r.floats()?, r.floats()?, r.floats()?];
    let position = countable(r.floats()?)?;
    let &[_, slot] = r.take(2)? else { return None };
    Some(Entrant { guid, slot, pose: Pose { basis, position, ..Pose::default() } })
}

/// Which race the player came into.
pub fn entered(packet: &[u8]) -> Option<Encounter> {
    let mut r = Reader(packet);
    ENTERED.matches(packet).then_some(())?;
    r.skip(4)?;
    Some(Encounter { id: r.u32()?, instance: r.u32()? })
}

fn message_of(kind: u16) -> Writer {
    Writer::new(33, kind)
}

/// Ask for the karts, once the track is loaded. The word is the captured client's.
pub fn register(me: u64) -> Vec<u8> {
    message_of(REGISTER_SUBTYPE).u64(me).u32(0x2a6a_c44a).u32(1).done()
}

/// The karts are here and drawn.
pub fn joined(me: u64) -> Vec<u8> {
    message_of(2).u64(me).u32(2).done()
}

/// Start the countdown.
pub fn go(race: Encounter, me: u64) -> Vec<u8> {
    Writer::new(41, 108).u32(race.id).u32(race.instance).u64(me).done()
}

const BOOSTING: u8 = 4;
const MOVING: u8 = 0x40;

/// Where the player's kart is, about every 50 ms. `clock` counts milliseconds.
pub fn pose(pose: &Pose, clock: u32) -> Vec<u8> {
    let moving = pose.velocity.iter().any(|v| v.abs() > 0.05);
    let control = if pose.boosting { BOOSTING } else { 0 } | if moving { MOVING } else { 0 };
    let numbers = pose.basis.iter().flatten().chain(&pose.position).chain(&pose.velocity);
    let body = numbers.fold(message_of(race::SERVER_DATA_SUBTYPE), |to, v| to.f32(*v));
    body.bytes(&[0; 16]).u8(control).u32(clock).u32(1).done()
}

fn claim(kind: u16, me: u64, [x, y, z]: [f32; 3]) -> Vec<u8> {
    message_of(kind).u64(me).f32(x).f32(y).f32(z).f32(1.0).done()
}

/// Passed a checkpoint, here.
pub fn gate(me: u64, position: [f32; 3]) -> Vec<u8> {
    claim(race::GATE_HIT_SUBTYPE, me, position)
}

/// Drove into a box, here.
pub fn take_box(me: u64, position: [f32; 3]) -> Vec<u8> {
    claim(race::PICKUP_HIT_SUBTYPE, me, position)
}

/// The meter is full: may it be a boost item?
pub fn meter_full(me: u64) -> Vec<u8> {
    message_of(race::BOOST_REQUEST_SUBTYPE).u64(me).done()
}

/// Use the oldest item.
pub fn use_item(me: u64) -> Vec<u8> {
    message_of(race::USE_ITEM_SUBTYPE).u64(me).done()
}

/// Close the results.
pub fn leave(race: Encounter) -> Vec<u8> {
    Writer::family(39).u8(7).u32(race.id).i32(-1).i32(-1).done()
}

/// Give up before the end.
pub fn quit(race: Encounter) -> Vec<u8> {
    Writer::new(41, 109).u32(0).u32(race.instance).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::derby;
    use osfr_tools::{derby::DerbyMessage, kart_entry, kart_pickups::PickupSpec, kart_progress_native as progress};

    /// Each group is written or read by the server's own code.
    #[test]
    fn races_read_what_the_server_writes_and_write_what_it_reads() {
        let kart = Pose {
            basis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            position: [795.0, 86.5, 365.0],
            velocity: [0.0, -0.5, 31.0],
            boosting: true,
        };
        // The pose has one layout both ways; only the kind differs.
        let mut frame = pose(&kart, 700);
        assert_eq!((frame.len(), frame[80]), (4 + kart_entry::CLIENT_DATA_PAYLOAD_LEN, BOOSTING | MOVING));
        frame[2] = 5;
        frame[80] |= 3 << 3;
        assert_eq!(message(&frame), Some(Message::Pose { slot: 3, pose: kart }));

        let (kind, body) = kart_entry::decode_inner(&register(7)).map(|(k, b)| (k, b.to_vec())).unwrap();
        assert_eq!((kind, kart_entry::decode_register(&body).unwrap().session), (9, 7));

        let spec = PickupSpec::native(9, [1.0, 2.0, 3.0]);
        assert_eq!(message(&pickups::encode_create(&spec)), Some(Message::Box { id: 9, position: [1.0, 2.0, 3.0] }));
        assert_eq!(message(&pickups::encode_grant(5)), Some(Message::Got(Item::Boost)));

        let state = kart_entry::encode_inner(1, &progress::encode_game_state(9));
        assert_eq!(message(&state), Some(Message::State(RACING)));
        // Nothing of any length may panic, and a wrong number must not come through.
        for kind in 0..40u16 {
            for length in 0..140 {
                let frame = kart_entry::encode_inner(kind, &vec![0xff; length]);
                let read = message(&frame);
                assert!(!matches!(read, Some(Message::Pose { .. } | Message::Box { .. })), "{read:?}");
                let mut derby = frame;
                derby[0] = 34;
                let _ = derby::message(&derby);
            }
        }
    }

    #[test]
    fn a_derby_pose_comes_back_as_it_was_sent() {
        let car = derby::Pose {
            basis: [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            position: [373.0, 6.0, 274.0],
            velocity: [13.0, 0.0, 0.0],
            gas: 1.0,
            boosting: true,
            ..derby::Pose::default()
        };
        assert_eq!(derby::message(&derby::pose(5, &car, 1)), Some(derby::Message::Pose { guid: 5, pose: car }));
        for damaged in [1e30, f32::NAN, f32::INFINITY] {
            let car = derby::Pose { position: [373.0, damaged, 274.0], ..car };
            assert_eq!(derby::message(&derby::pose(5, &car, 1)), None);
            assert_eq!(countable([0.0, damaged]), None);
        }
        let read = |packet: &[u8]| osfr_tools::derby::decode_inner(packet).unwrap();
        assert!(matches!(read(&derby::hit(5, 6, 900.0)), DerbyMessage::VehicleHit(hit) if hit.other.raw() == 6));
        assert_eq!(derby::offered(&[39, 0, 16, 4, 0, 0, 0, 1]), Some(4));
    }
}
