//! What a timed run in the open world has beyond the messages of every game (`minigame.rs`): the
//! clock, the arrow to the next place, and the things of the course.
//!
//! Layouts: `world_challenge/wire.rs` and `quest_journal.rs` (`Pin::encode`) of the server.
use super::{Op, Reader};

pub const CLOCK: Op = Op::Byte(47, 10);
pub const CLOCK_STOPPED: Op = Op::Byte(47, 11);
/// Quests move the same arrow.
pub const PIN: Op = Op::Byte(47, 14);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    /// The actor itself, 0 when only its place is known.
    pub guid: u64,
    pub at: [f32; 3],
}

/// Seconds left.
pub fn clock(message: &[u8]) -> Option<i32> {
    CLOCK.matches(message).then(|| Reader(&message[3..]).i32())?
}

/// `Some(None)` takes the arrow away.
pub fn pin(message: &[u8]) -> Option<Option<Pin>> {
    if !PIN.matches(message) {
        return None;
    }
    let mut r = Reader(&message[3..]);
    if r.take(1)? == [0] {
        return Some(None);
    }
    r.skip(12)?;
    let guid = r.u64()?;
    r.skip(4)?;
    Some(Some(Pin { guid, at: r.floats()? }))
}

/// Whether an actor is a thing of a challenge: a crate to take, a target, a flag. As
/// `THING_GUID_TAG` in the server's `world_challenge.rs`.
pub fn is_thing(guid: u64) -> bool {
    guid >> 48 == 0x5743
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::minigame::{self, News};
    use osfr_tools::{minigame::MinigameRuns, quest_journal, world_challenge::Challenges};

    #[test]
    fn the_clock_and_the_arrow_are_read_whole_or_not_at_all() {
        assert_eq!(clock(&[47, 0, 10, 30, 0, 0, 0]), Some(30));
        assert_eq!((clock(&[47, 0, 10, 30, 0, 0]), clock(&[47, 0, 11, 30, 0, 0, 0]), clock(&[])), (None, None, None));
        let sent = quest_journal::Pin { quest_id: 1, objective_id: 2, guid: 9, zone_id: 0, position: [1.0, 2.0, 3.0] };
        let sent = quest_journal::Pin::encode(Some(&sent));
        assert_eq!(pin(&sent), Some(Some(Pin { guid: 9, at: [1.0, 2.0, 3.0] })));
        // The last eight bytes are a 1.0 and the zone.
        for end in 0..sent.len() - 8 {
            assert_eq!(pin(&sent[..end]), None);
        }
        assert_eq!(pin(&quest_journal::Pin::encode(None)), Some(None));
    }

    /// Every challenge of the server opens the common start window.
    #[test]
    fn every_challenge_is_offered_with_a_start_and_a_result() {
        let content = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prototype/osfr-tools/data/content");
        let content = Challenges::load(content.as_ref()).unwrap().unwrap();
        assert!(content.rows().count() > 50);
        for row in content.rows() {
            let mut runs = MinigameRuns::new(1).unwrap();
            let sent = runs.offer(row.run_spec(1)).unwrap().replies;
            let offer = sent.iter().find_map(|one| match minigame::news(one) {
                Some(News::Offer(offer)) => Some(offer),
                _ => None,
            });
            let offer = offer.unwrap_or_else(|| panic!("challenge {} has no offer", row.id));
            assert_eq!((offer.game, offer.kind), (row.id as i32, osfr_tools::world_challenge::TYPE_ID));
            assert!(offer.results && !offer.micro && !offer.hidden && offer.battle.is_none(), "{}", row.id);
        }
    }
}
