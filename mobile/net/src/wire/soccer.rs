//! Soccer (family 76): the pitch, the players, the ball and the score, and what the player does.
//! The packets are the server's own types in `osfr_tools::soccer`; this says what their numbers mean.
use super::Op;
use crate::packets::sane;
use osfr_tools::{
    soccer::{self, SoccerPacket},
    soccer_service::wire_from_inner,
};

pub use osfr_tools::soccer_ball::{BallTuning, advance};

pub const SOCCER: Op = Op::Family(soccer::TUNNEL_OPCODE);

/// How far the match is, in [`State::step`] (`soccer_service::step`; the other steps are its setup).
pub mod step {
    pub const HALF_TIME: u32 = 8;
    pub const RESULT: u32 = 10;
    pub const PLAY: u32 = 12;
    pub const GOAL: [u32; 2] = [16, 17];
}

/// What a player does, codes of the client's state table (0x01BA2338, `soccer_match`).
pub mod act {
    pub const RUN: [u8; 2] = [2, 11];
    pub const DODGE: u8 = 5;
    pub const KICKS: std::ops::RangeInclusive<u8> = 16..=34;
    pub const HIGH_KICK: u8 = 20;
    pub const SUPER_KICK: u8 = 22;
    pub const PASS: u8 = 27;
    pub const STEAL: u8 = 35;
    pub const SLIDE: u8 = 36;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Who scored last; at [`step::RESULT`] who won.
    pub team: Option<u32>,
    /// 0 or 1. The teams change sides between.
    pub half: u32,
    pub score: [u32; 2],
    /// Shots, steals, dodges and knockdowns of this half, by team.
    pub stats: [[u32; 2]; 4],
    pub step: u32,
}

/// The lines of the pitch, along x and z. The goals stand at both ends of x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub enum News {
    State(State),
    /// Team 0 attacks towards -x in the first half (`Authority::attack_sign`).
    Team { player: u64, team: u32 },
    Field(Field),
    /// Ids of the teams' names for [`crate::text`].
    Names([i32; 2]),
    Ball { at: [f32; 3], velocity: [f32; 3] },
    Held { by: u64 },
    Loose { at: [f32; 3] },
    /// A player's place, and the way they look over x and z (0, 0 when it does not say).
    Stands { player: u64, at: [f32; 3], facing: [f32; 2] },
    Does { player: u64, act: u8 },
    /// Seconds left in this half.
    Clock(f32),
    /// Something to run over lies there; kind 0 takes it away.
    PickUp { kind: u8, at: [f32; 3] },
    /// Who ran over one, and for how many seconds it helps.
    PickedUp { kind: u8, player: u64, seconds: f32 },
}

/// What a packet says; `None` for what nobody needs, and for broken ones.
pub fn read(message: &[u8]) -> Option<News> {
    if !SOCCER.matches(message) {
        return None;
    }
    let packet = soccer::decode(&wire_from_inner(message).ok()?).ok()?.packet;
    let sane = |values: &[f32]| values.iter().copied().all(sane);
    let float = |bytes: &[u8], at: usize| Some(f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    Some(match packet {
        SoccerPacket::UpdateGameState { words: w } => News::State(State {
            team: (w[0] < 2).then_some(w[0]),
            half: w[1].min(1),
            score: [w[2], w[3]],
            stats: [[w[4], w[5]], [w[6], w[7]], [w[8], w[9]], [w[10], w[11]]],
            step: w[12],
        }),
        SoccerPacket::SetPlayerTeam { player, team, .. } if team < 2 => News::Team { player, team },
        SoccerPacket::SetClientConfig { raw, .. } => {
            let [x0, z0, x1, z1] = [0, 4, 8, 12].map(|at| float(&raw, at).unwrap_or(f32::NAN));
            let field = Field { min: [x0.min(x1), z0.min(z1)], max: [x0.max(x1), z0.max(z1)] };
            let size = [x1 - x0, z1 - z0].map(f32::abs);
            // (R) Smaller or larger than this it is no pitch.
            size.iter().all(|s| (5.0..500.0).contains(s)).then_some(News::Field(field))?
        }
        SoccerPacket::TeamColours { team_a_id, team_b_id, .. } => News::Names([team_a_id as i32, team_b_id as i32]),
        SoccerPacket::UpdateSoccerBall { transform: t, velocity, .. } => {
            let at = [t[12], t[13], t[14]];
            (sane(&at) && sane(&velocity)).then_some(News::Ball { at, velocity })?
        }
        SoccerPacket::AcquireBall { holder, .. } => News::Held { by: holder },
        SoccerPacket::FreeBall { position, .. } => sane(&position).then_some(News::Loose { at: position })?,
        SoccerPacket::UpdatePlayerPos { player, position, tail } => {
            let facing = [4, 12].map(|at| float(&tail, at).unwrap_or(0.0));
            (sane(&position) && sane(&facing)).then_some(News::Stands { player, at: position, facing })?
        }
        SoccerPacket::UpdatePlayerState { player, state, .. } => News::Does { player, act: state },
        SoccerPacket::UpdateGameTime { remaining, .. } => sane(&[remaining]).then_some(News::Clock(remaining))?,
        SoccerPacket::SpawnPickUp { state, position, .. } => {
            sane(&position).then_some(News::PickUp { kind: state, at: position })?
        }
        SoccerPacket::AcquirePickUp { flag, value, player } => {
            sane(&[value]).then_some(News::PickedUp { kind: flag, player, seconds: value })?
        }
        _ => return None,
    })
}

/// Where the player is. The server takes steps of up to 10 m on the pitch, and only during play.
pub fn stand(me: u64, at: [f32; 3]) -> Vec<u8> {
    soccer::encode_inner(&SoccerPacket::UpdatePlayerPos { player: me, position: at, tail: [0; 45] })
}

/// Kick, pass, tackle or dodge: `act` is one of [`act`], `power` from 0 to 1, `way` a direction, `nth`
/// counts them.
pub fn play(me: u64, act: u8, power: f32, nth: u32, way: [f32; 3], at: [f32; 3]) -> Vec<u8> {
    let four = |[x, y, z]: [f32; 3]| [x, y, z, 0.0];
    soccer::encode_inner(&SoccerPacket::UpdatePlayerState {
        player: me,
        state: act,
        aux: (power.clamp(0.0, 1.0) * 255.0) as u8,
        state_counter: nth,
        vectors: [four(way), four([way[0], 0.0, way[2]]), four(at)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_tools::soccer_match::{ClientPacket, StateAction, client_packet};

    #[test]
    fn a_match_is_read_whole_or_not_at_all() {
        let mut words = [0; 18];
        (words[0], words[2], words[3], words[7], words[12]) = (u32::MAX, 2, 1, 4, step::PLAY);
        let state =
            State { team: None, half: 0, score: [2, 1], stats: [[0, 0], [0, 4], [0, 0], [0, 0]], step: step::PLAY };
        let mut transform = [0.0; 16];
        transform[12..15].copy_from_slice(&[1.0, 2.0, 3.0]);
        let mut tail = [0; 45];
        tail[4..8].copy_from_slice(&1f32.to_le_bytes());
        for (packet, news) in [
            (SoccerPacket::UpdateGameState { words }, News::State(state)),
            (
                SoccerPacket::UpdateSoccerBall { transform, velocity: [4.0, 0.0, 0.0], tail: [0; 15] },
                News::Ball { at: [1.0, 2.0, 3.0], velocity: [4.0, 0.0, 0.0] },
            ),
            (
                SoccerPacket::UpdatePlayerPos { player: 7, position: [1.0; 3], tail },
                News::Stands { player: 7, at: [1.0; 3], facing: [1.0, 0.0] },
            ),
            (SoccerPacket::UpdateGameTime { remaining: 90.0, elapsed: 90.0 }, News::Clock(90.0)),
        ] {
            let bytes = soccer::encode_inner(&packet);
            for end in 0..bytes.len() {
                assert_eq!(read(&bytes[..end]), None);
            }
            assert_eq!(read(&bytes), Some(news));
        }
        // A place that is none, and a ball too fast to count with.
        for (y, speed) in [(f32::NAN, 0.0), (2.0, 1e30)] {
            transform[13] = y;
            let lost = SoccerPacket::UpdateSoccerBall { transform, velocity: [speed, 0.0, 0.0], tail: [0; 15] };
            assert_eq!(read(&soccer::encode_inner(&lost)), None);
        }
    }

    /// The server takes a shot and a pass for what they are.
    #[test]
    fn what_the_player_does_is_understood() {
        let say = |act| client_packet(&wire_from_inner(&play(7, act, 0.5, 1, [1.0, 0.1, 0.0], [0.0; 3])).unwrap(), 1);
        for (act, action) in [(act::HIGH_KICK, StateAction::Kick), (act::PASS, StateAction::Pass)] {
            assert!(matches!(say(act), Ok(ClientPacket::State(request)) if request.action == action && request.aux == 127));
        }
        assert!(matches!(say(act::SLIDE), Ok(ClientPacket::ReadOnly(_))));
        let stands = client_packet(&wire_from_inner(&stand(7, [1.0, 0.0, 2.0])).unwrap(), 1);
        assert!(matches!(stands, Ok(ClientPacket::Intent(_))));
    }
}
