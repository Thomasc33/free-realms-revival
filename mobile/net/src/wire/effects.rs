//! Effects that the server shows on actors and at places. The numbers are those of the client's
//! `ActorCompositeEffectDefinitions.xml`. Writers: `osfr_tools` `restoration/piece_056.rs`.
use super::{Op, Reader};
use osfr_tools::startup_world::parse_add_npc;

/// One effect, once.
pub const PLAY: Op = Op::Kind(35, 16);
/// One that stays on an actor under a tag until it is taken off.
pub const ADD: Op = Op::Kind(35, 41);
pub const REMOVE: Op = Op::Kind(35, 42);
/// An NPC comes, and an actor goes. [`crate::Event`] tells of these too; they are handed on raw
/// only when they bring an effect.
pub const SPAWN: Op = Op::Kind(35, 2);
pub const GONE: Op = Op::Kind(35, 3);
/// The player's job has a new level (`osfr_tools` `rewards.rs`).
pub const LEVEL: Op = Op::Kind(38, 18);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Play {
    pub guid: u64,
    pub effect: i32,
    /// Seconds to wait first.
    pub delay: f32,
    /// Seconds it lasts; `None` for the effect's own time.
    pub life: Option<f32>,
    /// Where, when it is not on the actor: the client looks at the guid only without a place
    /// (`0x00931cfd`).
    pub place: Option<[f32; 3]>,
}

/// Two times follow the effect: the client waits for the first and ends the effect after the second
/// (`0x00931e7f`, `0x00969a34`). `osfr_tools` calls the second one a delay.
pub fn play(message: &[u8]) -> Option<Play> {
    let mut r = Reader(message);
    r.skip(4)?;
    let guid = r.u64()?;
    r.skip(8)?;
    let effect = r.i32()?;
    let [delay, life] = [r.i32()?, r.i32()?].map(|ms| ms.max(0) as f32 / 1000.0);
    let place = r.floats::<3>()?;
    let life = Some(life).filter(|life| *life > 0.0);
    Some(Play { guid, effect, delay, life, place: Some(place).filter(|place| *place != [0.0; 3]) })
}

/// Guid, tag and effect of [`ADD`] (`encode_add_composite_effect`).
pub fn add(message: &[u8]) -> Option<(u64, i32, i32)> {
    let mut r = Reader(message);
    r.skip(4)?;
    Some((r.u64()?, r.i32()?, r.i32()?))
}

/// Guid and tag of [`REMOVE`] (`encode_remove_composite_effect`).
pub fn remove(message: &[u8]) -> Option<(u64, i32)> {
    let mut r = Reader(message);
    r.skip(4)?;
    Some((r.u64()?, r.i32()?))
}

/// The actor and the effects that its spawn brings along.
pub fn spawn(message: &[u8]) -> Option<(u64, Vec<i32>)> {
    /// (R) The most of one actor that are kept.
    const MOST: usize = 8;
    let spawn = parse_add_npc(message).ok()?;
    let own = std::iter::once(spawn.composite_effect_id);
    let all = own.chain(spawn.effect_tags.iter().map(|tag| tag.composite_effect_id));
    Some((spawn.actor_id, all.filter(|effect| *effect > 0).take(MOST).collect()))
}

/// An actor goes with an effect where it stood (`encode_remove_gracefully`): the guid, the effect
/// and the seconds before it.
pub fn gone(message: &[u8]) -> Option<(u64, i32, f32)> {
    let mut r = Reader(message);
    r.skip(4)?;
    if r.u16()? != 1 {
        return None;
    }
    let guid = r.u64()?;
    r.skip(1 + 4)?;
    let delay = r.i32()?.max(0) as f32 / 1000.0;
    Some((guid, r.i32()?, delay)).filter(|(_, effect, _)| *effect > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Writer;

    #[test]
    fn effects_read_as_the_server_writes_them_and_cut_ones_do_not() {
        let at = |place: [f32; 3]| {
            let head = Writer::new(35, 16).u64(7).u64(0).i32(5236).i32(500).u32(2000);
            place.into_iter().fold(head, Writer::f32).f32(1.0).u8(0).done()
        };
        let there = at([1.0, 2.0, 3.0]);
        let wanted = Play { guid: 7, effect: 5236, delay: 0.5, life: Some(2.0), place: Some([1.0, 2.0, 3.0]) };
        assert_eq!(play(&there), Some(wanted));
        assert_eq!(play(&at([0.0; 3])).unwrap().place, None);
        let end = |effect| Writer::new(35, 3).u16(1).u64(9).bytes(&[0; 9]).i32(effect).u32(0).done();
        assert_eq!((gone(&end(46)), gone(&end(0))), (Some((9, 46, 0.0)), None));
        let tagged = Writer::new(35, 41).u64(7).i32(3).i32(46).u64(8).u64(0).done();
        assert_eq!((add(&tagged), remove(&tagged)), (Some((7, 3, 46)), Some((7, 3))));
        for cut in 0..23 {
            assert!(play(&there[..cut]).is_none() && gone(&end(46)[..cut]).is_none() && spawn(&there[..cut]).is_none());
        }
    }
}
