//! The invitation of a group to a battle. Its card, goals and result are in [`super::minigame`].
use super::{Op, Writer};

pub use osfr_tools::encounter_invite::{InvitePacket as Invite, decode_invite as read};

pub const INVITED: Op = Op::Kind(41, 102);

/// Say yes or no to a group's invitation.
pub fn answer(me: u64, accept: bool) -> Vec<u8> {
    Writer::new(41, 103).i32(0).i32(0).u64(me).u8(accept.into()).done()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_reads_the_answer() {
        use osfr_tools::encounter_invite::decode_reply;
        assert!(decode_reply(&answer(9, true)).is_some_and(|reply| reply.accept));
        assert!(decode_reply(&answer(9, false)).is_some_and(|reply| !reply.accept));
    }
}
