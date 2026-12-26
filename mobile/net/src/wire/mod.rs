//! What features say to the server and hear from it, one file per feature: its decoders and its
//! requests. Everything a file here does not read is still there raw, as `Event::Packet`.
//!
//! Layouts come from the server's own writers and readers in `osfr_tools` (see [`server`]). Write one
//! out here only when the server's is private to it, and cite the function. A decoder returns
//! `None` for bytes it does not understand and never panics.
pub mod cards;
pub mod challenge;
pub mod clock;
pub mod combat;
pub mod derby;
pub mod effects;
pub mod encounter;
pub mod fishing;
pub mod garage;
pub mod housing;
pub mod items;
pub mod kart;
pub mod mail;
pub mod map;
pub mod market;
pub mod minigame;
pub mod mounts;
pub mod pets;
pub mod portal;
pub mod quests;
pub mod recipes;
pub mod records;
pub mod reward;
pub mod ships;
pub mod shop;
pub mod soccer;
pub mod social;
pub mod talk;

pub use crate::packets::Reader;
/// The server's own packet modules, so that a feature need not write a layout twice.
pub use osfr_tools as server;

/// Which messages somebody wants. A message begins with a little-endian u16 family; most families
/// go on with a u16 kind, some with a single byte (39, 45, 167), a few with none (125).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Family(u16),
    Kind(u16, u16),
    Byte(u16, u8),
}

impl Op {
    pub fn matches(self, message: &[u8]) -> bool {
        let word = |at: usize| Some(u16::from_le_bytes([*message.get(at)?, *message.get(at + 1)?]));
        match self {
            Self::Family(family) => word(0) == Some(family),
            Self::Kind(family, kind) => word(0) == Some(family) && word(2) == Some(kind),
            Self::Byte(family, kind) => word(0) == Some(family) && message.get(2) == Some(&kind),
        }
    }
}

/// What comes as another [`crate::Event`] and not as `Event::Packet`: zones, chat, and actors that
/// come, move and are animated. Raw it comes only when it cannot be read. [`SAID`] is not here: only what
/// is said aloud becomes an event.
pub const READ: [Op; 10] = [
    Op::Family(31),
    Op::Family(43),
    Op::Family(77),
    Op::Family(125),
    Op::Kind(15, 3),
    Op::Kind(15, 4),
    Op::Kind(35, 1),
    Op::Kind(35, 8),
    Op::Kind(35, 26),
    Op::Kind(38, 12),
];

/// A line of chat. Those of the other channels (whispers, group, guild) come raw.
const SAID: Op = Op::Kind(15, 1);

/// Whether [`crate::Event`] tells of this message. [`effects::SPAWN`] and [`effects::GONE`] come raw as
/// well when they bring an effect.
pub(crate) fn is_read(message: &[u8]) -> bool {
    READ.iter().chain(&[SAID, effects::SPAWN, effects::GONE]).any(|op| op.matches(message))
}

/// A request, written field by field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writer(Vec<u8>);

impl Writer {
    /// A request of a family with a u16 kind.
    pub fn new(family: u16, kind: u16) -> Self {
        Self::family(family).u16(kind)
    }

    pub fn family(family: u16) -> Self {
        Self::default().u16(family)
    }

    pub fn bytes(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self
    }

    pub fn u8(self, value: u8) -> Self {
        self.bytes(&[value])
    }

    pub fn u16(self, value: u16) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u32(self, value: u32) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    pub fn i32(self, value: i32) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u64(self, value: u64) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    pub fn f32(self, value: f32) -> Self {
        self.bytes(&value.to_le_bytes())
    }

    /// The length in bytes, then UTF-8.
    pub fn text(self, text: &str) -> Self {
        self.u32(text.len() as u32).bytes(text.as_bytes())
    }

    pub fn done(self) -> Vec<u8> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_reaches_those_who_asked_for_its_family_or_kind() {
        let message = Writer::new(26, 0x0103).u64(7).done();
        assert_eq!(message[..6], [26, 0, 3, 1, 7, 0]);
        for (op, wanted) in [
            (Op::Family(26), true),
            (Op::Family(27), false),
            (Op::Kind(26, 0x0103), true),
            (Op::Kind(26, 3), false),
            (Op::Byte(26, 3), true),
        ] {
            assert_eq!(op.matches(&message), wanted, "{op:?}");
        }
        assert!(Op::Family(26).matches(&[26, 0]) && !Op::Kind(26, 0).matches(&[26, 0, 0]));
        assert!(!Op::Family(0).matches(&[0]));
    }
}
