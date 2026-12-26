//! Fishing (family 138): the hole's fish and schools, the cast, the bite and the catch.
//!
//! The requests and the smaller packets are the server's own types in `osfr_tools::fishing`. The
//! registration (138/3), the fish list (138/4) and the schools (138/11) have only writers there
//! (`fishing_service`: `registration_reply`, `push_fish_entry`, `school_reply`); they are read here.
use super::{Op, Reader};
use crate::packets::sane;
use osfr_tools::fishing::{self, ClientRequest, Handle, ServerPacket, Sub, Vec4};

pub const FISHING: Op = Op::Family(fishing::OPCODE);

/// (R) More fish or schools than any hole has are a broken packet.
const MOST: u32 = 64;

/// A kind of fish that lives in the hole, a row of the Fish Finder. `name` is an id for
/// [`crate::text`], `icon` an image set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fish {
    pub name: i32,
    pub icon: i32,
    /// The school it swims with.
    pub school: u32,
    /// The player's level is enough.
    pub catchable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct School {
    pub id: u32,
    pub position: [f32; 3],
    /// An id of `Models.txt`; 0 for none.
    pub model: i32,
    pub heading: f32,
}

/// The fish that was landed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Catch {
    pub name: i32,
    pub icon: i32,
    pub weight: f32,
    /// 1 small to 4.
    pub grade: u32,
    pub model: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// The player may cast, this near and this far.
    Ready { near: f32, far: f32, fish: Vec<Fish> },
    Fish(Vec<Fish>),
    School(School),
    SchoolMoved { id: u32, position: [f32; 3] },
    SchoolGone(u32),
    /// The bobber lies on the water.
    Bobber([f32; 3]),
    /// What swims at the hook: its size from 1 to 4.
    Run { size: u32 },
    /// The fish has a question mark over its head.
    Interest,
    Hooked,
    /// It let go; [`News::Escaped`] follows.
    Loose,
    Escaped,
    /// Pulled out of the water; [`News::Caught`] follows.
    PulledUp,
    Caught(Catch),
}

fn fish(r: &mut Reader) -> Option<Vec<Fish>> {
    let count = r.u32().filter(|count| *count <= MOST)?;
    let one = |_| {
        r.skip(4)?;
        let (name, icon) = (r.i32()?, r.i32()?);
        r.skip(6)?;
        r.word()?;
        let school = r.u32()?;
        let catchable = r.take(1)?[0] != 0;
        r.skip(4)?;
        Some(Fish { name, icon, school, catchable })
    };
    (0..count).map(one).collect()
}

/// What a packet says to the player `me`; `None` for what cannot be read, and for others' lines.
pub fn read(message: &[u8], me: u64) -> Option<News> {
    if !FISHING.matches(message) {
        return None;
    }
    let mut r = Reader(message);
    r.skip(2)?;
    let sub = Sub::from_u16(r.u16()?)?;
    match sub {
        Sub::RegisterPlayerResponse => {
            let [_, near, far] = r.floats()?;
            r.skip(13 * 4)?;
            r.word()?;
            r.skip(5 * 4)?;
            let models = r.u32().filter(|count| *count <= MOST)?;
            r.skip(models as usize * 4)?;
            return Some(News::Ready { near, far, fish: fish(&mut r)? });
        }
        Sub::FishInfoUpdate => return fish(&mut r).map(News::Fish),
        Sub::SpawnSchool => {
            let id = r.u32()?;
            let [x, y, z, _] = r.floats()?;
            r.skip(16)?;
            let models = r.u32().filter(|count| *count <= MOST)?;
            let (model, heading) = if models > 0 { (r.i32()?, r.floats::<1>()?[0]) } else { (0, 0.0) };
            return Some(News::School(School { id, position: [x, y, z], model, heading }));
        }
        _ => {}
    }
    let mine = |actor: Handle| actor == handle(me);
    let place = |at: Vec4| [at.x, at.y, at.z].into_iter().all(sane).then_some([at.x, at.y, at.z]);
    Some(match ServerPacket::decode_known(sub, r.0).ok()? {
        ServerPacket::UpdateSchool { school, position } => News::SchoolMoved { id: school, position: place(position)? },
        ServerPacket::DespawnSchool { school } => News::SchoolGone(school),
        ServerPacket::SpawnBobber { actor, position, .. } if mine(actor) => News::Bobber(place(position)?),
        ServerPacket::SpawnFishRun { run } => News::Run { size: run.fish.first()?.size_grade.clamp(1, 4) },
        ServerPacket::UpdateBobber { actor, a, b, .. } if mine(actor) => match (a, b) {
            (true, _) => News::Hooked,
            (false, true) => News::Interest,
            (false, false) => News::Loose,
        },
        ServerPacket::Result { body } if mine(body.actor) && body.valid() => match body.at_18 {
            4 => News::PulledUp,
            5 => News::Caught(Catch {
                name: body.at_20 as i32,
                icon: body.at_24 as i32,
                weight: body.at_38,
                grade: body.at_3c,
                model: body.at_50 as i32,
            }),
            _ => News::Escaped,
        },
        _ => return None,
    })
}

fn handle(me: u64) -> Handle {
    Handle { id: me as u32, seq: (me >> 32) as u32 }
}

fn point([x, y, z]: [f32; 3]) -> Vec4 {
    Vec4 { x, y, z, w: 1.0 }
}

/// Begin, once the game runs. [`News::Ready`] answers.
pub fn register(me: u64) -> Vec<u8> {
    ClientRequest::RegisterPlayer { actor: handle(me), flag: 1 }.encode()
}

/// Throw the line there: the swing that others see, then the cast. [`News::Bobber`] answers.
pub fn cast(me: u64, distance: f32, target: [f32; 3]) -> [Vec<u8>; 2] {
    let (actor, target) = (handle(me), point(target));
    [
        ClientRequest::CastAnim { actor, distance, position: target }.encode(),
        ClientRequest::Cast { actor, target, flag: 1 }.encode(),
    ]
}

/// Pull. Before [`News::Interest`] it scares the fish away, after it the fish is caught.
pub fn reel_in(me: u64) -> Vec<u8> {
    ClientRequest::ReelIn { actor: handle(me), flag: 1 }.encode()
}

/// The line snapped. The original client never says this; [`News::Escaped`] answers.
pub fn lose(me: u64) -> Vec<u8> {
    ClientRequest::ReelIn { actor: handle(me), flag: 0 }.encode()
}

#[cfg(test)]
mod tests {
    use super::super::Writer;
    use super::*;

    const ME: u64 = 0x5_0000_0007;

    #[test]
    fn fishing_is_read_whole_or_not_at_all() {
        let row = |w: Writer| w.u32(2868).i32(23278).i32(4264).u16(0).u32(0).text("").u32(41).u8(1).u32(16086);
        let known = vec![Fish { name: 23278, icon: 4264, school: 41, catchable: true }];
        let mut ready = Writer::new(138, 3).f32(0.5).f32(3.0).f32(20.0);
        for _ in 0..13 {
            ready = ready.u32(1);
        }
        let ready = row(ready.text("sky").bytes(&[0; 20]).u32(2).u32(1670).u32(1671).u32(1)).done();
        let school = Writer::new(138, 11).u32(41).f32(1.0).f32(2.0).f32(3.0).f32(1.0).bytes(&[0; 16]);
        let school = school.u32(1).i32(1605).f32(0.5).f32(1.0).done();
        let spoken = |sub, rest: &[u8]| Writer::new(138, sub).u64(ME).bytes(rest).done();
        let bobber = Writer::new(138, 8).u64(ME).u32(1063).f32(4.0).f32(5.0).f32(6.0).f32(1.0).bytes(&[0; 16]).done();
        let school_read = School { id: 41, position: [1.0, 2.0, 3.0], model: 1605, heading: 0.5 };
        for (packet, news) in [
            (ready, News::Ready { near: 3.0, far: 20.0, fish: known.clone() }),
            (row(Writer::new(138, 4).u32(1)).done(), News::Fish(known)),
            (school, News::School(school_read)),
            (bobber, News::Bobber([4.0, 5.0, 6.0])),
            (spoken(10, &[9, 0, 0, 0, 0, 1]), News::Interest),
            (spoken(10, &[9, 0, 0, 0, 1, 0]), News::Hooked),
        ] {
            // The school's animation speed at the end is not needed.
            let least = packet.len() - if matches!(news, News::School(_)) { 4 } else { 0 };
            for end in 0..least {
                assert_eq!(read(&packet[..end], ME), None, "{news:?} cut at {end}");
            }
            assert_eq!(read(&packet, ME), Some(news));
        }
        // Another player's line, a count that the packet does not hold, a place that is none.
        assert_eq!(read(&spoken(10, &[9, 0, 0, 0, 0, 1]), ME + 1), None);
        assert_eq!(read(&Writer::new(138, 4).u32(u32::MAX).done(), ME), None);
        let nowhere = Writer::new(138, 13).u32(41).f32(f32::NAN).f32(0.0).f32(0.0).f32(0.0).done();
        assert_eq!(read(&nowhere, ME), None);
    }

    /// The server reads back what is asked of it.
    #[test]
    fn requests_are_the_servers() {
        for request in [vec![register(ME), reel_in(ME)], cast(ME, 9.0, [1.0, 2.0, 3.0]).to_vec()].concat() {
            assert_eq!(ClientRequest::decode(&request).unwrap().actor(), handle(ME));
        }
    }
}
