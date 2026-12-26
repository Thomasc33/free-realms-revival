//! Rides (family 168, one-byte kinds): what the player owns, getting on and off, and the speed the
//! server gives the player (38/7). Layouts: `osfr_tools::mounts` (`encode_mount_list`,
//! `encode_mount_response`, `encode_dismount_response`, `decode_request`) and
//! `startup_catalogues::build_stat_update`.
use super::{Op, Reader, Writer};
use osfr_tools::mounts::MountService;

const FAMILY: u16 = 168;
pub const LIST: Op = Op::Byte(FAMILY, 5);
pub const ON: Op = Op::Byte(FAMILY, 2);
pub const OFF: Op = Op::Byte(FAMILY, 4);
pub const STATS: Op = Op::Kind(38, 7);

/// (R) Far more than there are rides in the game.
const MAX_RIDES: u32 = 1024;
const MAX_STATS: u32 = 256;
/// `CharacterStatId.txt`: MaxMovementSpeed, metres a second.
const SPEED: i32 = 2;

/// A ride the player owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ride {
    /// The owned item; [`call`] with it.
    pub id: i32,
    /// For [`crate::text`].
    pub name: i32,
    /// A set of pictures.
    pub icon: i32,
    /// It is out in the world.
    pub out: bool,
}

pub fn list(message: &[u8]) -> Option<Vec<Ride>> {
    if !LIST.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(3)?;
    let count = r.u32().filter(|count| *count <= MAX_RIDES)?;
    let rides = (0..count).map(|_| {
        let (id, name, icon) = (r.i32()?, r.i32()?, r.i32()?);
        let out = r.u64()? != 0;
        r.skip(1 + 4)?;
        r.text()?;
        r.skip(2)?;
        Some(Ride { id, name, icon, out })
    });
    rides.collect()
}

/// Somebody sits on a ride now: who, and the ride's actor.
pub fn on(message: &[u8]) -> Option<(u64, u64)> {
    if !ON.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(3)?;
    let (rider, ride) = (r.u64()?, r.u64()?);
    r.skip(4)?;
    // The place in the queue; the original client sits down when it is 1.
    (r.i32()? == 1).then_some((rider, ride))
}

/// Somebody got off.
pub fn off(message: &[u8]) -> Option<u64> {
    if !OFF.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(3)?;
    r.u64()
}

/// Whose speed changes, and to how many metres a second.
pub fn speed(message: &[u8]) -> Option<(u64, f32)> {
    if !STATS.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(4)?;
    let guid = r.u64()?;
    let count = r.u32().filter(|count| *count <= MAX_STATS)?;
    let mut speed = None;
    for _ in 0..count {
        let (id, kind, value) = (r.i32()?, r.i32()?, r.u32()?);
        if id == SPEED {
            speed = Some(if kind == 1 { f32::from_bits(value) } else { value as i32 as f32 });
        }
    }
    Some((guid, speed.filter(|speed| speed.is_finite() && *speed >= 0.0)?))
}

/// The actor of a player's ride.
pub fn actor(owner: u64) -> u64 {
    MountService::ride_guid(owner)
}

/// Bring a ride here. Its actor follows, to be mounted with [`mount`].
pub fn call(id: i32) -> Vec<u8> {
    Writer::family(FAMILY).u8(6).i32(id).done()
}

pub fn mount(ride: u64) -> Vec<u8> {
    Writer::family(FAMILY).u8(1).u64(ride).done()
}

/// Get off and send the ride away; the server does not know one without the other.
pub fn dismount() -> Vec<u8> {
    Writer::family(FAMILY).u8(3).done()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::mounts::{MountRequest, decode_request};

    #[test]
    fn rides_are_read_whole_or_not_at_all_and_requests_are_understood() {
        let row = |id: i32, guid: u64| {
            Writer::default().i32(id).i32(2001).i32(77).u64(guid).u8(1).i32(0).text("Red").u8(1).u8(0).done()
        };
        let rows = Writer::family(168).u8(5).u32(2).bytes(&row(5, 0)).bytes(&row(6, 9)).done();
        let ride = |id, out| Ride { id, name: 2001, icon: 77, out };
        assert_eq!(list(&rows), Some(vec![ride(5, false), ride(6, true)]));
        let seated = Writer::family(168).u8(2).u64(7).u64(8).i32(0).i32(1).i32(1).i32(0).f32(0.0).done();
        assert_eq!(on(&seated), Some((7, 8)));
        assert_eq!(off(&Writer::family(168).u8(4).u64(7).i32(0).done()), Some(7));
        let stats = |value| Writer::new(38, 7).u64(7).u32(2).i32(68).i32(0).i32(3).i32(2).i32(1).f32(value).done();
        assert_eq!((speed(&stats(12.5)), speed(&stats(f32::NAN))), (Some((7, 12.5)), None));
        for end in 0..rows.len() {
            assert_eq!(list(&rows[..end]), None);
        }
        for end in 0..23 {
            assert_eq!((on(&seated[..end]), speed(&stats(1.0)[..end])), (None, None));
        }
        assert_eq!(list(&Writer::family(168).u8(5).u32(u32::MAX).done()), None);
        let asked = |request: &[u8]| decode_request(request).unwrap().unwrap();
        assert_eq!(asked(&call(5)), MountRequest::Spawn { mount_id: 5 });
        assert_eq!(asked(&mount(8)), MountRequest::Mount { target: 8 });
        assert_eq!(asked(&dismount()), MountRequest::Dismount);
    }
}
