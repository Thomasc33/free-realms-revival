//! Bounded native soccer lifecycle/wire service for the MMO005 restoration.
//!
//! This module is the callable seam between a gateway session and the
//! client-reader-derived soccer wire codec, `soccer_match` (server-owned
//! authority) and the frozen private
//! sub-14 state adapter
//! (`lab/reports/soccer-state-adapter-20261009T174320Z/src/adapter.rs`, sha256
//! `FROZEN_ADAPTER_SHA256`, 13 lead + 14 builder tests). The adapter code below
//! is copied verbatim apart from doc-comment corrections and its import paths
//! (`crate::` here, so the module compiles both inside this crate and as the
//! owned `#[path]` test module); its equations are not rewritten here.
//!
//! Evidence split, kept explicit on purpose:
//!
//! - **Client facts.** The native readers establish the family-76 envelope and
//!   layouts for Soccer sub-14, sub-16 and sub-13. Sub-14 vecA is the action
//!   direction and aux is quantized charge; its `u32` is a client state-change
//!   counter, not transport replay state. See the Soccer build guide and the
//!   accepted native-map labels it cites.
//! - **Reconstructed policy (R).** Every roster limit, team assignment, bot,
//!   clock, physics value, impulse output mapping, scoreboard relay, lifecycle
//!   transition, result and reward in this service. Client readers establish
//!   packet shape, not historical server values or behavior.
//! - **Open evidence.** The native client path does not establish the original
//!   match launch, result exchange, reward table, or authoritative server
//!   emission of sub-13. Those remain unverified.
//!
//! The service serializes a bounded set of candidate outputs. Only sub-13's
//! body layout in that output set has a cited client reader here; all output
//! packet choices, field values and acceptance by a retail Soccer client remain
//! R/open. Opaque position/ball tails, game-state words and unrecovered
//! statistics are not authored.
//!
//! This is a bounded server slice. It makes no native playability claim, sends
//! no packet and touches no shared gateway, content or save file.

#![allow(dead_code)] // Module is exercised by an owned `#[path]` test until the lead registers it.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicI32, Ordering};

use crate::minigame::{
    Activity, ActivityFinish, MinigameRuns, RunMode, RunOutcome, RunSpec, RunState,
};
use crate::rewards::{RewardGrant, RewardState};
use crate::soccer::{self, Evidence, Message, SoccerPacket, ZONE};
use crate::soccer_match::{
    Authority, ClientPacket, Intent, KickKind, MatchConfig, MatchPhase, Outcome, PlayerState,
    StateAction, StateRequest, TEAM_SLOT_COUNT, classify_state, client_packet,
};
use crate::zone_transition::{self, ZoneTransition};

/// Frozen private sub-14 adapter source pin (lead + builder verified).
pub const FROZEN_ADAPTER_SHA256: &str =
    "11d291c2284922e3cde7549632a969b85261a2c12a7ba59464178281c2de5dd7";

/// R fixture spawn position; it is not a native client fact.
pub const R_ENTRY_POSITION: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// R fixture spawn rotation; it is not a native client fact.
pub const R_ENTRY_ROTATION: [f32; 4] = [0.0, 0.0, 1.0, 0.0];
/// R candidate for the begin-zoning envelope flag.
pub const ENTRY_FLAG: u8 = 1;
/// R candidate begin-zoning type.
pub const ENTRY_TYPE: i32 = 2;
/// R candidate sky definition.
pub const ENTRY_SKY: &str = "sky_wilds24.xml";
/// R candidate begin-zoning byte.
pub const ENTRY_UNKNOWN: u8 = 1;
/// R candidate geometry id.
pub const ENTRY_GEOMETRY_ID: i32 = 107;
/// (R) Server-owned scene/instance id for the soccer arena. The candidate frame
/// used `0`, which is also the public overworld instance id, so a match shared
/// public-world presence and proximity. The client reader `0x008e4ae0` reads
/// this field as the 4-byte i32 after the tutorial and unknown bytes; the value
/// itself is server policy, not a recovered client fact.
pub const SCENE_ID: i32 = 47_000_000;
/// (R) First lifecycle instance id. A fresh id per match keeps a replayed `39/*`
/// packet from an earlier match from matching a later run.
pub const FIRST_INSTANCE_ID: i32 = 47_000_001;
/// Process-wide lifecycle id source: match runs outlive one `SoccerService`.
static NEXT_INSTANCE_ID: AtomicI32 = AtomicI32::new(FIRST_INSTANCE_ID);
/// R candidate server registration marker.
pub const REGISTER_MARKER: [u8; 2] = [0, 1];
/// R candidate possession flag.
pub const POSSESSION_FLAG: u8 = 0;
/// R candidate free-ball scale.
pub const FREE_BALL_SCALE: f32 = 1.0;
/// R sentinel for "no previous holder".
pub const NO_HOLDER: u64 = 0;
/// R candidate value for the sub-13 leading word.
pub const IMPULSE_WORD: u32 = 0;
/// Sub-13 fourth vector component: unnamed, emitted as the reconstructed zero.
pub const IMPULSE_W: f32 = 0.0;
/// R shot action code; the client groups state 1 against states 0/2/3.
pub const SHOT_ACTION: u32 = 0;
/// R pass action code.
pub const PASS_ACTION: u32 = 1;

const BOT_ID_BASE: u64 = u64::MAX - 7;
/// L943: the live 76/14 states of a running and a standing bot.
const BOT_RUNNING: u8 = 2;
/// L955: seconds between a moving bot's poses, as live (scratchpad derby/bot_poses.py: 0.153 s).
const BOT_POSE_EVERY: f32 = 0.15;
/// L955: a bot keeps its stick while the AI's heading stays within 45 degrees of it (cos 45).
const OCTANT_KEEP: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// L955: the client's ball position is its centre; ours is its lowest point. Live rolling balls sat
/// at y 0.23-0.31 and resting ones at 0.29-0.35 (Fable review); a ball sent at the floor bounced up
/// and down fast in the client.
const BALL_CENTRE: f32 = 0.3;
/// L955: extra reach (m) for the player's own tackle (R): the client shows the bots about 0.15-0.2 s
/// behind where the server has them (1.2-1.6 m at their pace), so a tackle inside the carrier's
/// circle on screen missed on the server (owner, native 2026-11-03).
const PLAYER_TACKLE_LAG: f32 = 1.5;
const BOT_STANDING: u8 = 1;
/// L948: bot kick states (client state table 0x1BA2338): 17 KickRight, 22 SuperKick at full charge.
const KICK_RIGHT: u8 = 17;
const SUPER_KICK: u8 = 22;
/// L948: a kicker plays its kick this long before its next state (live: 0.41 s to the release).
const KICK_HOLD: f32 = 0.4;
/// L955: the client's receive states (12 ReceiveBall, 13 RunningReceiveBall) and how long a bot
/// shows one (R: live went 13, Idle, RunWithBall within about 0.9 s).
const RECEIVE: u8 = 12;
const RUNNING_RECEIVE: u8 = 13;
const RECEIVE_HOLD: f32 = 0.4;
/// L955: a bot's slide tackle as live sent it (Fable review: SlideTackleStart with the steal, Middle
/// 0.32 s and End 0.37 s later, its run again about 0.8 s on); before, the ball changed feet with
/// no animation at all.
const SLIDE_MIDDLE: u8 = 37;
const SLIDE_END: u8 = 38;
const SLIDE_STEPS: [(f32, u8); 2] =
    [(0.32, SLIDE_MIDDLE), (crate::soccer_bots::SLIDE_DURATION, SLIDE_END)];
const SLIDE_HOLD: f32 = 0.8;
/// L955: how long the player's slide can still take the ball (R): the client slides them about
/// 5 m over 0.7 s, and live resolved a tackle 0.1-0.4 s into the slide; we judged it once, at the
/// start, on positions up to 0.15 s old, so the ball rarely came loose (owner).
const PLAYER_SLIDE_WINDOW: f32 = 0.5;
/// L955: seconds before the player's next slide counts (R: about the slide's own length), so a
/// client spamming SlideTackleStart cannot keep a steal window open (Opus review).
const SLIDE_COOLDOWN: f32 = 0.8;
/// L948: the loose ball goes out about this often (live 76/4 cadence).
const BALL_EVERY: f32 = 0.15;
/// L948: a kick's ball effect drains at this rate over two seconds (live: KickRight 4, SuperKick 5).
const KICK_EFFECT_RATE: f32 = 4.0;
const SUPER_EFFECT_RATE: f32 = 5.0;
const KICK_EFFECT_SECONDS: f32 = 2.0;
/// L949: Dissapointed1-3 (client state table 0x1BA2338) and how long a goal shows them (the
/// celebration).
const DISAPPOINTED: u8 = 48;
const DISAPPOINTED_HOLD: f32 = 3.0;
/// L948: the byte the client keeps at ball +0x14, as sent live while the ball is in play (R).
const IN_PLAY: u8 = 0xFF;

#[derive(Clone)]
struct ParticipantRun {
    runs: MinigameRuns,
    instance_id: i32,
    team: u32,
    grant: RewardGrant,
}

/// Generic lifecycle plus soccer cleanup from a 39/* client packet.
pub struct LifecycleChange {
    pub run: RunOutcome,
    pub soccer_events: Vec<ServiceEvent>,
}

/// R result adapter: report team goals as score, award one star to a win,
/// treat ties as losses for the per-player generic result, and round elapsed
/// server time to whole seconds.
struct SoccerActivity<'a> {
    authority: &'a Authority,
    team: u32,
}

impl Activity for SoccerActivity<'_> {
    fn score(&self) -> u32 {
        self.authority.score()[self.team as usize]
    }

    fn finish(&self) -> Option<ActivityFinish> {
        let outcome = self.authority.outcome()?;
        let won = outcome.winner == Some(self.team);
        Some(ActivityFinish {
            won,
            stars: u32::from(won),
            elapsed_seconds: self.authority.elapsed().round() as u32,
        })
    }
}

/// Validate the RECONSTRUCTED candidate policy before it shapes any intent:
/// the two scales must be finite and positive, and the charge floor must be a
/// finite fraction in `0..=1`. Copied from the frozen adapter.
fn validate_policy(policy: &AdapterPolicy) -> io::Result<()> {
    if !policy.max_power.is_finite() || policy.max_power <= 0.0 {
        return Err(invalid(
            "soccer adapter policy max_power must be finite and positive",
        ));
    }
    if !policy.min_direction_norm.is_finite() || policy.min_direction_norm <= 0.0 {
        return Err(invalid(
            "soccer adapter policy min_direction_norm must be finite and positive",
        ));
    }
    if !policy.charge_floor.is_finite() || policy.charge_floor < 0.0 || policy.charge_floor > 1.0 {
        return Err(invalid(
            "soccer adapter policy charge_floor must be finite and in 0..=1",
        ));
    }
    Ok(())
}

/// RECONSTRUCTED service policy, identical to the frozen adapter's:
/// `max_power` scales the proven `aux / 255` charge into intent power and the
/// authority's own `max_kick_power` bounds the resulting value; `charge_floor`
/// is the explicit refusal for zero/near-zero charge; `min_direction_norm`
/// rejects a degenerate vecA.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdapterPolicy {
    pub max_power: f32,
    pub charge_floor: f32,
    pub min_direction_norm: f32,
}

/// Proven native charge scaling: `aux / 255` (`DAT_017ed9d0 = 255.0`,
/// `DAT_017f1ae4 = 1/255`).
pub fn charge_from_aux(aux: u8) -> f32 {
    f32::from(aux) / 255.0
}

/// L952: 76/5 word 0. At the results (step 10) it is the winner, `u32::MAX` on a draw: the client
/// shows YOU WIN when it is the local player's team (`FUN_00b7de60`: soccer+0x140 ==
/// player+0x18). Before, it is the last scoring team (`u32::MAX` before any goal).
pub fn scoreboard_team(state: u32, [home, away]: [u32; 2], last_goal_team: Option<u32>) -> u32 {
    match (state, home.cmp(&away)) {
        (10, std::cmp::Ordering::Greater) => 0,
        (10, std::cmp::Ordering::Less) => 1,
        (10, std::cmp::Ordering::Equal) => u32::MAX,
        _ => last_goal_team.unwrap_or(u32::MAX),
    }
}

/// Build the server-owned kick intent for one typed sub-14 state request.
///
/// Copied from the frozen private adapter; the authority's own guards still
/// gate application. `target` is the caller-supplied, server-verified teammate
/// id; it is never guessed from the unnamed `player+0x1C == 3` selector.
pub fn state_request_intent(
    request: &StateRequest,
    policy: &AdapterPolicy,
    target: Option<u64>,
) -> io::Result<Intent> {
    validate_policy(policy)?;
    // L955: the client's standing pass is a kick state (Alt sends 17 KickRight, 18/31 back,
    // `01074b50`), and a pass state with no team-mate in line goes as a kick, so either action
    // may ride on those states; the service decides (`SoccerService::pass_target`).
    let standing_pass = matches!(request.state, 17 | 18 | 31);
    if match request.action {
        StateAction::Kick => classify_state(request.state).is_none(),
        StateAction::Pass => {
            !standing_pass && !matches!(classify_state(request.state), Some(StateAction::Pass))
        }
    } {
        return Err(invalid(
            "soccer state action does not match the classified state",
        ));
    }
    let vec_a = request.action_direction;
    let direction = [vec_a[0], vec_a[1], vec_a[2]];
    if !direction.iter().all(|value| value.is_finite()) {
        return Err(invalid("soccer state direction is not finite"));
    }
    let norm = direction
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt();
    if norm < f64::from(policy.min_direction_norm) {
        return Err(invalid("soccer state direction is degenerate"));
    }

    // L952: a quick click kicks with no charge (aux 0, native 2026-11-03). It is the weakest kick,
    // at the floor, not a refusal: refusing it ended the player's session mid-shot. A non-positive
    // power is left to the authority's own `(0, max_kick_power]` bound.
    let charge = charge_from_aux(request.aux).max(policy.charge_floor);
    let power = charge * policy.max_power;
    if !power.is_finite() {
        return Err(invalid("soccer state power is not finite"));
    }

    let kind = match request.action {
        StateAction::Kick => {
            if target.is_some() {
                return Err(invalid("soccer kick state must not carry a pass target"));
            }
            KickKind::Shot
        }
        StateAction::Pass => {
            let target = target.ok_or_else(|| {
                invalid("soccer pass state needs an explicit server-verified target")
            })?;
            if target == request.player {
                return Err(invalid("soccer pass target is the kicker"));
            }
            KickKind::Pass
        }
    };

    Ok(Intent::Kick {
        player: request.player,
        sequence: request.sequence,
        kind,
        direction,
        power,
        target: match kind {
            KickKind::Shot => None,
            KickKind::Pass => target,
        },
    })
}

/// Validate and apply one sub-14 state request through the existing
/// `Authority::apply` contract. Copied from the frozen private adapter.
///
/// `sender` is the authenticated session guid and `now` the authoritative
/// server time in seconds; both are gateway inputs, never payload fields. All
/// validation runs before the authority is touched, so every refusal leaves
/// the match snapshot unchanged.
pub fn apply_state_request(
    authority: &mut Authority,
    sender: u64,
    now: f32,
    request: &StateRequest,
    policy: &AdapterPolicy,
    target: Option<u64>,
) -> io::Result<()> {
    if sender != request.player {
        return Err(invalid(
            "soccer state sender does not match the payload player",
        ));
    }
    let state = authority
        .player(request.player)
        .ok_or_else(|| invalid("soccer state from an unregistered player"))?;
    if request.sequence <= state.sequence {
        return Err(invalid("stale soccer state request"));
    }
    // L955: the action/state check is `state_request_intent`'s (a standing pass rides on 17).
    if request.action == StateAction::Pass {
        let target = target
            .ok_or_else(|| invalid("soccer pass state needs an explicit server-verified target"))?;
        let target_state: &PlayerState = authority
            .player(target)
            .ok_or_else(|| invalid("soccer pass target is unregistered"))?;
        if target_state.team != state.team {
            return Err(invalid("soccer pass target is not a teammate"));
        }
    }
    let intent = state_request_intent(request, policy, target)?;
    authority.apply(sender, now, intent)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn wrap(packet: SoccerPacket) -> Vec<u8> {
    soccer::encode(&Message {
        outer: 5,
        flag: true,
        packet,
    })
}

/// One server event and its R-selected packet mapping. Only sub-13 has a
/// cited client reader in this service's emitted set; original server output
/// layouts and field values for these events remain open evidence.
#[derive(Clone, Debug, PartialEq)]
pub enum ServiceEvent {
    /// L940: one of the live server's match setup records (`Setup`), sent as captured.
    Setup(SoccerPacket),
    /// L955: a bot's control stick (76/16 UpdatePlayerControls), as live: x and z are -1, 0 or 1
    /// and the client moves the bot along normalize(x, -z).
    Controls { player: u64, stick: [f32; 2] },
    /// L942: a power-up spawn, clear (76/9) or grab (76/10) from `soccer_pickups`.
    Pickup(SoccerPacket),
    /// L943: a bot's 76/14 state. The live server sent one on every start (state 2, with the move
    /// direction) and stop (state 1) of a bot, counting them per bot. The client animates a remote
    /// soccer player from it; without one a field player drew no body (native 2026-11-03).
    /// L948: and a kick (stop, charge in `aux`, then the kick state).
    BotState {
        player: u64,
        state: u8,
        aux: u8,
        counter: u32,
        direction: [f32; 2],
        position: [f32; 3],
    },
    /// L948: the loose ball (76/4) as the live server streamed it. `live` is in play (cleared by a
    /// goal), `effect` a kick's effect amount and drain rate, `snap` the kickoff drop.
    Ball {
        position: [f32; 3],
        velocity: [f32; 3],
        owner: u8,
        live: bool,
        effect: [f32; 2],
        snap: bool,
    },
    /// R server-assigned roster entry.
    Registered { player: u64, marker: [u8; 2] },
    /// R server-assigned team/slot for one player.
    TeamAssigned { player: u64, team: u32, slot: u32 },
    /// R possession relay; `previous` is the last reported holder (`0` none).
    Possession { holder: u64, previous: u64 },
    /// R free-ball relay at `position`; `previous` is the last reported holder.
    FreeBall {
        position: [f32; 3],
        scale: f32,
        previous: u64,
    },
    /// R scoreboard step; the candidate wire carries `[a, b, a + b]`.
    Goal { score: [u32; 2] },
    /// R sub-13 impulse candidate for an accepted kick/pass. `vector` is the
    /// server unit direction (`w` zero); `charge` uses the client-proven
    /// `aux / 255`; `power`, `action` and `value_c` mapping remain R.
    Impulse {
        player: u64,
        kind: KickKind,
        vector: [f32; 4],
        charge: f32,
        power: f32,
        action: u32,
        value_c: f32,
    },
    /// R match clock.
    GameTime { remaining: f32, elapsed: f32 },
    /// L932: a server player's pose, in the live 76/1 layout (position, w 1.0, facing and move
    /// direction as (x, 0, z, 0), server time, speed, flag byte).
    PlayerPos {
        player: u64,
        position: [f32; 3],
        facing: [f32; 2],
        time: f32,
        speed: f32,
        /// L942: the flag byte. The live server set it only on the opening line-up (every player,
        /// the human included); the client then places the player there, its own one too.
        snap: bool,
    },
}

impl ServiceEvent {
    /// The codec packet layout selected by this R event.
    pub fn packet(&self) -> SoccerPacket {
        match self {
            ServiceEvent::Setup(packet) | ServiceEvent::Pickup(packet) => packet.clone(),
            ServiceEvent::Controls { player, stick } => SoccerPacket::UpdatePlayerControls {
                player: *player,
                direction: *stick,
                controls: 0,
            },
            ServiceEvent::BotState {
                player,
                state,
                aux,
                counter,
                direction,
                position,
            } => {
                // As sent live: running is up (0, 1, 0, 0) then the move direction; standing and
                // kicking face the direction with no move; then the position.
                let direction = [direction[0], 0.0, direction[1], 0.0];
                let (first, second) = if *state == BOT_RUNNING {
                    ([0.0, 1.0, 0.0, 0.0], direction)
                } else {
                    (direction, [0.0; 4])
                };
                SoccerPacket::UpdatePlayerState {
                    player: *player,
                    state: *state,
                    aux: *aux,
                    state_counter: *counter,
                    vectors: [first, second, [position[0], position[1], position[2], 1.0]],
                }
            }
            ServiceEvent::Ball {
                position,
                velocity,
                owner,
                live,
                effect,
                snap,
            } => {
                // As the client reads it (0xb80ac0 case 4): the transform (no spin, the position
                // in row 3), the velocity with w 1.0, the owner byte, flags (bit 0 in play, bit 1
                // physics on, ball slot 0 in bits 3-4, the top bits and the drop's 0x20 as sent),
                // the effect amount and rate (ball +0x74, +0x78), then the snap byte.
                let mut transform = [0.0f32; 16];
                for diagonal in [0, 5, 10, 15] {
                    transform[diagonal] = 1.0;
                }
                transform[12..15].copy_from_slice(position);
                transform[13] += BALL_CENTRE;
                let mut tail = [0u8; 15];
                tail[..4].copy_from_slice(&1.0f32.to_le_bytes());
                tail[4] = *owner;
                tail[5] = 0xC2 | u8::from(*live) | if *snap { 0x20 } else { 0 };
                tail[6..10].copy_from_slice(&effect[0].to_le_bytes());
                tail[10..14].copy_from_slice(&effect[1].to_le_bytes());
                tail[14] = u8::from(*snap);
                SoccerPacket::UpdateSoccerBall {
                    transform,
                    velocity: *velocity,
                    tail,
                }
            }
            ServiceEvent::Registered { player, marker } => SoccerPacket::RegisterPlayer {
                player: *player,
                marker: *marker,
            },
            ServiceEvent::TeamAssigned { player, team, slot } => SoccerPacket::SetPlayerTeam {
                player: *player,
                team: *team,
                slot: *slot,
            },
            ServiceEvent::Possession { holder, previous } => SoccerPacket::AcquireBall {
                flag: POSSESSION_FLAG,
                holder: *holder,
                previous: *previous,
            },
            ServiceEvent::FreeBall {
                position,
                scale,
                previous,
            } => SoccerPacket::FreeBall {
                flag: POSSESSION_FLAG,
                position: *position,
                scale: *scale,
                previous: *previous,
            },
            ServiceEvent::Goal { score } => SoccerPacket::GoalMade {
                fields: [score[0], score[1], score[0] + score[1]],
            },
            ServiceEvent::Impulse {
                vector,
                charge,
                power,
                action,
                value_c,
                ..
            } => SoccerPacket::ImpulseBall {
                word: IMPULSE_WORD,
                vector: *vector,
                value_a: *charge,
                value_b: *power,
                action: *action,
                value_c: *value_c,
            },
            ServiceEvent::GameTime { remaining, elapsed } => SoccerPacket::UpdateGameTime {
                remaining: *remaining,
                elapsed: *elapsed,
            },
            ServiceEvent::PlayerPos {
                player,
                position,
                facing,
                time,
                speed,
                snap,
            } => {
                // w 1.0, facing and move direction as float4s, time, speed, then the snap flag.
                let direction = [facing[0], 0.0, facing[1], 0.0];
                let values = [1.0f32]
                    .into_iter()
                    .chain(direction)
                    .chain(direction)
                    .chain([*time, *speed]);
                let mut bytes = [0u8; 45];
                for (slot, value) in bytes.chunks_exact_mut(4).zip(values) {
                    slot.copy_from_slice(&value.to_le_bytes());
                }
                bytes[44] = u8::from(*snap);
                SoccerPacket::UpdatePlayerPos {
                    player: *player,
                    position: *position,
                    tail: bytes,
                }
            }
        }
    }

    /// The family-76 envelope around this R event's payload.
    pub fn wire(&self) -> Vec<u8> {
        wrap(self.packet())
    }

    /// The inner family-76 body for `Outcome::replies` (the gateway adds the
    /// tunnel envelope itself).
    pub fn inner(&self) -> Vec<u8> {
        soccer::encode_inner(&self.packet())
    }
}

/// Codec gate for the service's bounded R output set. It refuses variants with
/// opaque tails or unsupported fields; this does not establish client acceptance.
pub fn emit_packet(packet: &SoccerPacket) -> io::Result<Vec<u8>> {
    match packet {
        SoccerPacket::RegisterPlayer { .. }
        | SoccerPacket::SetPlayerTeam { .. }
        | SoccerPacket::GoalMade { .. }
        | SoccerPacket::AcquireBall { .. }
        | SoccerPacket::FreeBall { .. }
        | SoccerPacket::ImpulseBall { .. }
        | SoccerPacket::UpdateGameTime { .. } => Ok(wrap(packet.clone())),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "soccer packet {other:?} is not emittable by this service: {}",
                unsupported_reason(other)
            ),
        )),
    }
}

fn unsupported_reason(packet: &SoccerPacket) -> &'static str {
    match packet {
        SoccerPacket::UpdatePlayerPos { .. } | SoccerPacket::UpdateSoccerBall { .. } => {
            "its trailing block is not established by the native reader map"
        }
        SoccerPacket::UpdateGameState { .. } | SoccerPacket::BallBounce { .. } => {
            "its word block has no recovered meaning"
        }
        SoccerPacket::SetClientConfig { .. }
        | SoccerPacket::TeamColours { .. }
        | SoccerPacket::SpawnPickUp { .. }
        | SoccerPacket::AcquirePickUp { .. } => {
            "its native reader layout is outside this task's recovered set"
        }
        SoccerPacket::UpdatePlayerState { .. } | SoccerPacket::UpdatePlayerControls { .. } => {
            "it is a client-authored relay packet, not server authority"
        }
        SoccerPacket::UpdatePlayerStats { .. }
        | SoccerPacket::PlayerVariableStats { .. }
        | SoccerPacket::SetSoccerPlayerOneTimeStats { .. } => {
            "its statistic values are not recovered"
        }
        SoccerPacket::HighArcBall { .. } => "its trailing bytes are opaque",
        SoccerPacket::Unknown { .. } => "its payload layout was never recovered",
        _ => "it is not in this slice's emission set",
    }
}

/// L940: the match setup records the live server sent (live capture `packets_soccer_minigame.pcapng`;
/// data in `soccer.json` `setup`). Without them the client draws no players, ball or HUD after Go
/// (native 2026-11-03). As captured, after the encounter start (41/2): `76/5 (1,0) (2,0)`, `76/7`,
/// `76/5 (2,1) (3,1) (4,1)`, the roster, `76/5 (5,n)`, `76/8`, `76/21 + 76/19` per player,
/// `76/5 (6,n)`, then `(7,n) (11,n) (12,n)`; `(12,n)` again at each restart. Our roster already
/// went out at Loaded; the client closed when these records came with it (native 2026-11-03), so
/// the whole block follows our 41/2 at the first kickoff.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// 76/7, 221 bytes: the pitch box, tuning floats and the ball model `sg_soccerball_bbe.adr`.
    pub match_config: Vec<u8>,
    /// 76/8: the two teams' names and colours.
    pub teams: Vec<u8>,
    /// 76/21 tuning floats and 76/19 stat words per role: `human`, `team_0`, `team_1`,
    /// `keeper_0`, `keeper_1`.
    pub roles: BTreeMap<String, ([f32; 42], [u32; 9])>,
}

/// 76/5: `ffffffff`, zeros, the state step and the player count at words 12/13, `ffffffff`.
/// L942: the opening line-up's poses carry the snap flag (see `ServiceEvent::PlayerPos`).
/// L955: the 8-way octant ([x, z] each -1, 0 or 1) nearest a unit world heading.
fn octant(heading: [f32; 2]) -> [i8; 2] {
    let sector = (heading[1].atan2(heading[0]) / std::f32::consts::FRAC_PI_4).round();
    let angle = sector * std::f32::consts::FRAC_PI_4;
    // The cast is exact: each component rounds to -1, 0 or 1.
    let unit = |v: f32| (v * std::f32::consts::SQRT_2).round().clamp(-1.0, 1.0) as i8;
    [unit(angle.cos()), unit(angle.sin())]
}

/// L955: the unit world heading of an 8-way stick (zero for none).
fn stick_world(stick: [i8; 2]) -> [f32; 2] {
    let [x, z] = [f32::from(stick[0]), f32::from(stick[1])];
    let length = x.hypot(z);
    if length > 0.0 {
        [x / length, z / length]
    } else {
        [0.0; 2]
    }
}

fn snapped(mut events: Vec<ServiceEvent>) -> Vec<ServiceEvent> {
    for event in &mut events {
        if let ServiceEvent::PlayerPos { snap, .. } = event {
            *snap = true;
        }
    }
    events
}

/// L940: the setup role a player's 76/21 + 76/19 come from.
fn role(bot: bool, team: u32, slot: u32) -> String {
    match (bot, slot) {
        (false, _) => "human".to_owned(),
        (true, crate::soccer_bots::KEEPER_SLOT) => format!("keeper_{team}"),
        (true, _) => format!("team_{team}"),
    }
}

/// L947: the team counters the results board shows per half (76/5 words 4..11 as pairs of team 0,
/// team 1). Shots on goal comes first (the live server's shot raised word 5); the rest is R.
const SHOTS: usize = 0;
const STEALS: usize = 1;
const DODGES: usize = 2;
const KNOCKDOWNS: usize = 3;
/// What a lost match pays: `percent` of the win's coins and job XP, or `None` for nothing at all.
fn played_grant(win: &RewardGrant, percent: u32) -> Option<RewardGrant> {
    let share = |value: u32| u32::try_from(u64::from(value) * u64::from(percent) / 100).unwrap_or(value);
    let mut grant = win.clone();
    grant.coins = share(win.coins);
    grant.job_xp = (win.job_xp.iter())
        .map(|(&profile, &xp)| (profile, share(xp)))
        .filter(|(_, xp)| *xp > 0)
        .collect();
    (grant.coins > 0 || !grant.job_xp.is_empty()).then_some(grant)
}

/// L947: a player's results row (76/15 words, R past the live goal in word 3 and knockdown in 1).
const PLAYER_STEALS: usize = 0;
const PLAYER_KNOCKDOWNS: usize = 1;
const PLAYER_DODGES: usize = 2;
const PLAYER_GOALS: usize = 3;
const PLAYER_SCORE: usize = 4;
/// (R) What each counts toward the row's score: the client's tooltip names goals, knockdowns,
/// steals and dodges (416504). Fitted to the boards in `xnSYw_7vi5E_418.00`, not an exact fit.
const GOAL_POINTS: u32 = 140_250;
const STEAL_POINTS: u32 = 25_000;
const DODGE_POINTS: u32 = 30_025;

/// L947: what the scoreboard and the results board count.
#[derive(Clone, Debug, Default)]
struct Tally {
    last_goal_team: Option<u32>,
    /// [half][stat][team].
    team: [[[u32; 2]; 4]; 2],
    players: BTreeMap<u64, [u32; 5]>,
}

/// A joined session's server-assigned roster entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SessionEntry {
    team: u32,
    slot: u32,
}

/// Bounded soccer session service: roster entry/exit, kickoff/tick lifecycle and
/// client family-76 processing over one `Authority`.
///
/// The session guid is the authenticated identity guid used by the gateway,
/// which is also the authority's player id, so a client packet can never name
/// another session; [`SoccerService::handle_client`] takes the authenticated
/// sender separately from the payload and the authority refuses a mismatch.
#[derive(Clone)]
pub struct SoccerService {
    /// What the offer card shows: name, icon, description and difficulty.
    offer_card: (i32, i32, i32, i32),
    authority: Authority,
    policy: AdapterPolicy,
    sessions: BTreeMap<u64, SessionEntry>,
    runs: BTreeMap<u64, ParticipantRun>,
    bots: BTreeSet<u64>,
    /// L932: each bot's AI memory and the last pose sent (time, facing).
    bot_memory: BTreeMap<u64, crate::soccer_bots::BotMemory>,
    /// L955: (time, facing, speed) of each bot's last 76/1.
    bot_sent: BTreeMap<u64, (f32, [f32; 2], f32)>,
    /// L943: each bot's last 76/14 (running) and its count.
    bot_states: BTreeMap<u64, (bool, u32)>,
    /// L955: each bot's 8-way stick ([x, z] in world terms, 0 = standing) and where the service
    /// left it (the start of its next step).
    bot_stick: BTreeMap<u64, [i8; 2]>,
    bot_at: BTreeMap<u64, [f32; 3]>,
    bots_filled: bool,
    lobby: bool,
    cancelled: bool,
    /// L940: the live setup records and whether the first kickoff has sent its steps.
    setup: Option<Setup>,
    kicked_off: bool,
    /// L946: a goal's celebration runs until the next kickoff (steps 16, 17, then 18).
    celebrating: bool,
    /// L947: the scoreboard and results counters sent in 76/5 and 76/15.
    tally: Tally,
    /// L942: the power-ups on the pitch, when the content has them.
    pickups: Option<crate::soccer_pickups::Pickups>,
    /// The share of a win's reward a lost match pays (`soccer.json` `reward.loss_percent`).
    loss_percent: u32,
    /// L948: the ball feed: when it last went out, in play, the kick effect, and each kicker's
    /// state hold.
    ball_sent_at: f32,
    ball_live: bool,
    ball_effect: [f32; 2],
    kick_hold: BTreeMap<u64, f32>,
    /// L955: a bot's slide tackle states still to show (due time, bot, state).
    slides: Vec<(f32, u64, u8)>,
    /// L955: the player's slide tackle while it can still land (player, until), and when each
    /// player's next slide counts.
    sliding: BTreeMap<u64, f32>,
    slide_ready: BTreeMap<u64, f32>,
    /// R relay bookkeeping: last holder reported on the service wire (`0` none).
    last_holder: u64,
}

impl SoccerService {
    /// Create the service from caller-supplied match bounds and adapter policy.
    /// Field dimensions and all physics values are R configuration.
    pub fn new(config: MatchConfig, policy: AdapterPolicy) -> io::Result<Self> {
        validate_policy(&policy)?;
        Ok(Self {
            authority: Authority::new(config)?,
            policy,
            sessions: BTreeMap::new(),
            runs: BTreeMap::new(),
            bots: BTreeSet::new(),
            bot_memory: BTreeMap::new(),
            bot_sent: BTreeMap::new(),
            bot_states: BTreeMap::new(),
            bot_stick: BTreeMap::new(),
            bot_at: BTreeMap::new(),
            bots_filled: false,
            lobby: false,
            cancelled: false,
            offer_card: (0, 0, 0, 1),
            setup: None,
            kicked_off: false,
            celebrating: false,
            tally: Tally::default(),
            pickups: None,
            loss_percent: 0,
            ball_sent_at: 0.0,
            ball_live: false,
            ball_effect: [0.0; 2],
            kick_hold: BTreeMap::new(),
            slides: Vec::new(),
            sliding: BTreeMap::new(),
            slide_ready: BTreeMap::new(),
            last_holder: NO_HOLDER,
        })
    }

    /// L940: send the live server's setup records around the roster (see [`Setup`]).
    pub fn set_setup(&mut self, setup: Setup) {
        self.setup = Some(setup);
    }

    /// L945: the player's own tackle (a client 76/14 StealTackle or SlideTackleStart). A tackle in
    /// reach of an opposing carrier steals the ball and knocks the carrier down; anything else
    /// (out of reach, no carrier, not in play) changes nothing.
    pub fn player_tackle(&mut self, player: u64) -> io::Result<Vec<ServiceEvent>> {
        if !self.sessions.contains_key(&player) || self.authority.phase() != MatchPhase::Running {
            return Ok(Vec::new());
        }
        let now = self.authority.server_time();
        if self.tackle_blocked(player, now)
            || self
                .slide_ready
                .get(&player)
                .is_some_and(|ready| now < *ready)
        {
            return Ok(Vec::new());
        }
        self.slide_ready.insert(player, now + SLIDE_COOLDOWN);
        let events = self.land_tackle(player)?;
        if events.is_empty() {
            self.sliding.insert(player, now + PLAYER_SLIDE_WINDOW);
        }
        Ok(events)
    }

    // Check at slide start and again at contact: either player can change state in between.
    // Only bots respect the additional protection window after a steal.
    fn tackle_blocked(&self, player: u64, now: f32) -> bool {
        self.bot_memory.get(&player).is_some_and(|m| now < m.down_until)
            || self.authority.possession()
                .and_then(|carrier| self.bot_memory.get(&carrier))
                .is_some_and(|m| now < m.dodge_until)
    }

    /// L955: the player's tackle against the carrier as things stand; nothing when it misses. A
    /// steal goes out as live: the victim frees the ball (76/12), then the tackler takes it (76/11).
    fn land_tackle(&mut self, player: u64) -> io::Result<Vec<ServiceEvent>> {
        let now = self.authority.server_time();
        let reach = crate::soccer_bots::TACKLE_REACH + PLAYER_TACKLE_LAG;
        let Some(victim) = self.authority.tackle(player, reach)? else {
            return Ok(Vec::new());
        };
        self.sliding.remove(&player);
        crate::soccer_bots::won_by_tackle(&mut self.bot_memory, player, victim, now);
        self.last_holder = player;
        let mut events = vec![
            ServiceEvent::FreeBall {
                position: self.authority.ball_position(),
                scale: FREE_BALL_SCALE,
                previous: victim,
            },
            ServiceEvent::Possession {
                holder: player,
                previous: victim,
            },
        ];
        events.extend(self.count(
            player,
            &[STEALS, KNOCKDOWNS],
            &[PLAYER_STEALS, PLAYER_KNOCKDOWNS],
        ));
        if self.setup.is_some() {
            events.push(self.step(12, self.player_count()));
        }
        Ok(events)
    }

    /// L955: the player's own juke (client 76/14 states 4-6, the Ctrl dodge): no tackle lands on
    /// them for `soccer_bots::DODGE_TIME`. A juke that counts is a dodge on the results board.
    pub fn player_juke(&mut self, player: u64) -> Vec<ServiceEvent> {
        if !self.sessions.contains_key(&player) || self.authority.phase() != MatchPhase::Running {
            return Vec::new();
        }
        let now = self.authority.server_time();
        if crate::soccer_bots::juke(&mut self.bot_memory, player, now) {
            self.count(player, &[DODGES], &[PLAYER_DODGES])
        } else {
            Vec::new()
        }
    }

    pub fn set_loss_percent(&mut self, percent: u32) {
        self.loss_percent = percent;
    }

    /// L942: run power-ups on the pitch (see `soccer_pickups`).
    pub fn set_pickups(&mut self, settings: crate::soccer_pickups::Settings) -> io::Result<()> {
        self.pickups = Some(crate::soccer_pickups::Pickups::new(settings)?);
        Ok(())
    }

    /// L942: power-ups during play. A grab gives its player one boost at a time (the bots use it;
    /// Charge only fills the client's kick meter faster).
    fn pickup_step(&mut self, dt: f32) -> Vec<ServiceEvent> {
        let Some(pickups) = &mut self.pickups else { return Vec::new() };
        if self.authority.phase() != MatchPhase::Running {
            return Vec::new();
        }
        let players: Vec<_> = self
            .authority
            .players()
            .filter_map(|(id, state)| state.position.map(|at| (id, at)))
            .collect();
        let (records, grabs) = pickups.step(dt, &players);
        let settings = pickups.settings();
        let now = self.authority.server_time();
        for grab in grabs {
            let until = now + grab.duration;
            let memory = self.bot_memory.entry(grab.player).or_default();
            memory.speed_boost = (grab.kind == crate::soccer_pickups::SPEED)
                .then_some((until, settings.speed_factor));
            memory.tough_boost = (grab.kind == crate::soccer_pickups::TOUGHNESS)
                .then_some((until, settings.toughness_factor));
        }
        records.into_iter().map(ServiceEvent::Pickup).collect()
    }

    fn player_count(&self) -> u32 {
        u32::try_from(self.authority.players().count()).unwrap_or(u32::MAX)
    }

    /// L944: every player's 76/19 stats into the bot rules (`soccer_bots::Stats`), the words the
    /// client gets too.
    fn apply_stats(&mut self) {
        let Some(setup) = &self.setup else { return };
        for (id, state) in self.authority.players() {
            let role = role(self.bots.contains(&id), state.team, state.slot);
            if let Some((_, words)) = setup.roles.get(&role) {
                self.bot_memory.entry(id).or_default().stats =
                    Some(crate::soccer_bots::Stats::from_words(words));
            }
        }
    }

    /// L940: the steps and match config before the first roster entry.
    fn setup_opening(&self) -> Vec<ServiceEvent> {
        let Some(setup) = &self.setup else { return Vec::new() };
        let config = SoccerPacket::Unknown { sub: 7, payload: setup.match_config.clone() };
        vec![
            self.step(1, 0),
            self.step(2, 0),
            ServiceEvent::Setup(config),
            self.step(2, 1),
            self.step(3, 1),
            self.step(4, 1),
        ]
    }

    /// L940: after the roster, the teams and every player's 76/21 + 76/19 by role.
    fn setup_roster(&self) -> Vec<ServiceEvent> {
        let Some(setup) = &self.setup else { return Vec::new() };
        let players = self.player_count();
        let mut events = vec![
            self.step(5, players),
            ServiceEvent::Setup(SoccerPacket::Unknown { sub: 8, payload: setup.teams.clone() }),
        ];
        for (id, state) in self.authority.players() {
            let role = role(self.bots.contains(&id), state.team, state.slot);
            let Some((stats, words)) = setup.roles.get(&role) else { continue };
            events.push(ServiceEvent::Setup(SoccerPacket::SetSoccerPlayerOneTimeStats {
                player: id,
                stats: *stats,
            }));
            events.push(ServiceEvent::Setup(SoccerPacket::PlayerVariableStats { player: id, words: *words }));
        }
        events.push(self.step(6, players));
        events
    }

    pub fn authority(&self) -> &Authority {
        &self.authority
    }

    pub fn policy(&self) -> AdapterPolicy {
        self.policy
    }

    pub fn phase(&self) -> MatchPhase {
        self.authority.phase()
    }

    pub fn score(&self) -> [u32; 2] {
        self.authority.score()
    }

    pub fn remaining(&self) -> f32 {
        self.authority.remaining()
    }

    pub fn elapsed(&self) -> f32 {
        self.authority.elapsed()
    }

    pub fn revision(&self) -> u64 {
        self.authority.revision()
    }

    pub fn ball_position(&self) -> [f32; 3] {
        self.authority.ball_position()
    }

    pub fn ball_velocity(&self) -> [f32; 3] {
        self.authority.ball_velocity()
    }

    pub fn possession(&self) -> Option<u64> {
        self.authority.possession()
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.authority.outcome()
    }

    pub fn player(&self, session: u64) -> Option<&PlayerState> {
        self.authority.player(session)
    }

    pub fn session_team(&self, session: u64) -> Option<(u32, u32)> {
        self.sessions
            .get(&session)
            .map(|entry| (entry.team, entry.slot))
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn bot_count(&self) -> usize {
        self.bots.len()
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn run_state(&self, session: u64) -> Option<RunState> {
        let run = self.runs.get(&session)?;
        run.runs.state(run.instance_id)
    }

    pub fn instance_id(&self, session: u64) -> Option<i32> {
        self.runs.get(&session).map(|run| run.instance_id)
    }

    /// Server-side roster entry. Emits R registration and team assignment
    /// relays for the joining session. Duplicate joins, an
    /// out-of-range team and a taken slot are refused before any mutation.
    pub fn join(&mut self, session: u64, team: u32, slot: u32) -> io::Result<Vec<ServiceEvent>> {
        if self.cancelled || self.bots_filled || self.phase() != MatchPhase::Kickoff
            || session == 0 || session >= BOT_ID_BASE
        {
            return Err(invalid("soccer session cannot join this match"));
        }
        if self.sessions.contains_key(&session) {
            return Err(invalid("soccer session is already joined"));
        }
        let mut events = Vec::new();
        self.authority.register(session, team, slot)?;
        self.sessions.insert(session, SessionEntry { team, slot });
        events.extend([
            ServiceEvent::Registered {
                player: session,
                marker: REGISTER_MARKER,
            },
            ServiceEvent::TeamAssigned {
                player: session,
                team,
                slot,
            },
        ]);
        Ok(events)
    }

    /// A lobby fills the field slots on alternate sides, in seat order.
    /// A bad seat or pitch must not leave a partial team.
    pub fn join_lobby(&mut self, seats: &[u64]) -> io::Result<Vec<ServiceEvent>> {
        if !(2..=2 * crate::soccer_bots::KEEPER_SLOT as usize).contains(&seats.len())
            || !self.sessions.is_empty()
            || !self.authority.config().bot_ai
        {
            return Err(invalid("soccer lobby roster is invalid"));
        }
        let mut staged = self.clone();
        staged.lobby = true;
        let mut roster = Vec::new();
        for (i, &guid) in seats.iter().enumerate() {
            roster.extend(staged.join(guid, (i % 2) as u32, (i / 2) as u32)?);
        }
        roster.extend(staged.fill_open_slots()?);
        *self = staged;
        Ok(roster)
    }

    pub(crate) fn humans(&self) -> impl Iterator<Item = u64> + '_ {
        self.sessions.keys().copied()
    }

    /// R: fill every open 4v4 roster slot with server bots for solo play. Bots
    /// never submit client intents; with `bot_ai` they play (`soccer_bots`).
    pub fn fill_bots_for_solo(&mut self, session: u64) -> io::Result<Vec<ServiceEvent>> {
        if self.cancelled
            || self.authority.phase() != MatchPhase::Kickoff
            || self.sessions.len() != 1
            || !self.sessions.contains_key(&session)
            || self.bots_filled
        {
            return Err(invalid("soccer solo bot fill is not available"));
        }
        self.fill_open_slots()
    }

    fn fill_open_slots(&mut self) -> io::Result<Vec<ServiceEvent>> {
        let mut fill = Vec::new();
        for team in 0..2 {
            for slot in 0..TEAM_SLOT_COUNT {
                if self
                    .sessions
                    .values()
                    .any(|entry| entry.team == team && entry.slot == slot)
                {
                    continue;
                }
                let bot = BOT_ID_BASE + (team * TEAM_SLOT_COUNT + slot) as u64;
                if self.authority.player(bot).is_some() {
                    return Err(invalid("soccer bot identity collision"));
                }
                fill.push((bot, team, slot));
            }
        }
        let mut events = Vec::with_capacity(fill.len() * 2);
        for (bot, team, slot) in fill {
            self.authority.register(bot, team, slot)?;
            self.bots.insert(bot);
            events.push(ServiceEvent::Registered {
                player: bot,
                marker: REGISTER_MARKER,
            });
            events.push(ServiceEvent::TeamAssigned {
                player: bot,
                team,
                slot,
            });
        }
        self.bots_filled = true;
        events.extend(self.line_up_humans()?);
        let lined = crate::soccer_bots::line_up(&mut self.authority, &self.bots)?;
        events.extend(snapped(self.bot_poses(lined, true, 0.0)));
        Ok(events)
    }

    /// Seed the movement budget at each field player's own spot, not the single
    /// solo spawn. A restart or a side change moves the same players together.
    fn line_up_humans(&mut self) -> io::Result<Vec<ServiceEvent>> {
        if !self.lobby {
            return Ok(Vec::new());
        }
        let players = self.humans().collect();
        let mut poses = Vec::with_capacity(self.sessions.len());
        for event in crate::soccer_bots::line_up(&mut self.authority, &players)? {
            if let crate::soccer_bots::BotEvent::Moved { player, position, facing, speed } = event {
                poses.push(ServiceEvent::PlayerPos {
                    player, position, facing, speed, time: self.authority.server_time(), snap: true,
                });
            }
        }
        Ok(poses)
    }

    /// L955: the team-mate a kick is passed to, as the client picks it (`00b77480`: the mate best
    /// aligned with the kick direction). A pass state (27-30) takes the best mate within 60
    /// degrees; a standing kick (17 KickRight, 18/31 back) is a pass when it points at a mate more
    /// than at the goal, because the client's Space kick aims at the goal and its Alt pass at a
    /// mate, both as 17. None: the kick is a shot along its direction. Before, every pass was
    /// refused and the ball stayed at the player's feet (owner: team-mates never got it).
    fn pass_target(&self, request: &StateRequest) -> Option<u64> {
        let me = self.authority.player(request.player)?;
        let at = me.position?;
        let d = request.action_direction;
        let length = d[0].hypot(d[2]);
        if length <= 1e-6 {
            return None;
        }
        let along = [d[0] / length, d[2] / length];
        let aim = |to: [f32; 3]| {
            let way = [to[0] - at[0], to[2] - at[2]];
            let length = way[0].hypot(way[1]);
            if length <= 1e-6 {
                -1.0
            } else {
                (way[0] * along[0] + way[1] * along[1]) / length
            }
        };
        let (mate, dot) = self
            .authority
            .players()
            .filter(|(id, state)| *id != request.player && state.team == me.team)
            .filter_map(|(id, state)| Some((id, aim(state.position?))))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let pass = match classify_state(request.state) {
            Some(StateAction::Pass) => dot >= 0.5,
            // R: within about 25 degrees of the mate, and nearer it than the goal.
            _ if matches!(request.state, 17 | 18 | 31) => {
                dot >= 0.9 && dot > aim(self.authority.attack_goal(me.team))
            }
            _ => false,
        };
        pass.then_some(mate)
    }

    /// L955: bot moves as live drove them: the client dead-reckons every player from its 76/16 stick
    /// (`01075880`, `00cd8020`) and 76/1 only corrects drift, so each bot's moves this tick become one
    /// step along an 8-way stick at its pace (kept until the AI's heading leaves its octant by more
    /// than 45 degrees), Run/Idle go with the stick's starts and stops, and a pose every 0.15 s.
    /// `force` is the kickoff line-up. Lab notes: opus/minigames/soccer-sync-fable.md.
    fn bot_poses(
        &mut self,
        events: Vec<crate::soccer_bots::BotEvent>,
        force: bool,
        dt: f32,
    ) -> Vec<ServiceEvent> {
        let time = self.authority.server_time();
        // One move per bot per tick: the AI's last spot, its last facing and its pace.
        let mut moves: BTreeMap<u64, ([f32; 3], [f32; 2], f32)> = BTreeMap::new();
        for event in events {
            if let crate::soccer_bots::BotEvent::Moved {
                player,
                position,
                facing,
                speed,
            } = event
            {
                let entry = moves.entry(player).or_insert((position, facing, 0.0));
                entry.0 = position;
                if facing != [0.0; 2] {
                    entry.1 = facing;
                }
                entry.2 = entry.2.max(speed);
            }
        }
        // A running bot the AI did not move this tick (its kick or tackle) stops where it is: the
        // client would otherwise run it on along its stick.
        let idle: Vec<u64> = self
            .bot_stick
            .iter()
            .filter(|(bot, stick)| **stick != [0, 0] && !moves.contains_key(*bot))
            .map(|(bot, _)| *bot)
            .collect();
        for bot in idle {
            if let Some(at) = self.authority.player(bot).and_then(|state| state.position) {
                moves.insert(bot, (at, [0.0; 2], 0.0));
            }
        }
        let mut out = Vec::new();
        for (player, (aimed, aim_facing, pace)) in moves {
            let from = self.bot_at.get(&player).copied().unwrap_or(aimed);
            let old = self.bot_stick.get(&player).copied().unwrap_or([0, 0]);
            let step = pace * dt;
            let want = [aimed[0] - from[0], aimed[2] - from[2]];
            let distance = want[0].hypot(want[1]);
            // Under half a step of intent is a stop (R).
            let stick = if force || pace <= 0.0 || distance < 0.5 * step {
                [0, 0]
            } else {
                let heading = [want[0] / distance, want[1] / distance];
                let kept = stick_world(old);
                if old != [0, 0] && heading[0] * kept[0] + heading[1] * kept[1] >= OCTANT_KEEP {
                    old
                } else {
                    octant(heading)
                }
            };
            let world = stick_world(stick);
            let position = if stick == [0, 0] {
                aimed
            } else {
                let along = [from[0] + world[0] * step, aimed[1], from[2] + world[1] * step];
                if self.authority.place_server_player(player, along).is_ok() {
                    along
                } else {
                    aimed
                }
            };
            self.bot_at.insert(player, position);
            self.bot_stick.insert(player, stick);
            if stick != old {
                out.push(ServiceEvent::Controls {
                    player,
                    stick: [f32::from(stick[0]), -f32::from(stick[1])],
                });
            }
            let last = self.bot_sent.get(&player).copied();
            let facing = if stick != [0, 0] {
                world
            } else if aim_facing != [0.0; 2] {
                aim_facing
            } else {
                last.map_or([1.0, 0.0], |sent| sent.1)
            };
            let speed = if stick == [0, 0] { 0.0 } else { pace };
            // A pace change goes out at once: the client runs the bot at the last pose's speed.
            let due = force
                || stick != old
                || last.is_some_and(|sent| sent.2 != speed)
                || (stick != [0, 0] && last.is_none_or(|sent| time - sent.0 >= BOT_POSE_EVERY));
            if due {
                self.bot_sent.insert(player, (time, facing, speed));
                out.push(ServiceEvent::PlayerPos {
                    player,
                    position,
                    facing,
                    time,
                    speed,
                    snap: false,
                });
            }
            // L948: a kicker shows its kick first; then its state goes out again.
            if !force && self.kick_hold.get(&player).is_some_and(|until| time < *until) {
                continue;
            }
            let after_kick = self.kick_hold.remove(&player).is_some();
            // A bot starts standing (the line-up sends no state); each start and stop is counted.
            let running = stick != [0, 0];
            let (last_running, counter) = self.bot_states.entry(player).or_insert((false, 0));
            if running != *last_running || after_kick {
                *last_running = running;
                *counter += 1;
                out.push(ServiceEvent::BotState {
                    player,
                    state: if running { BOT_RUNNING } else { BOT_STANDING },
                    aux: 0,
                    counter: *counter,
                    direction: facing,
                    position,
                });
            }
        }
        out
    }

    /// Offer the type-12 Soccer run through the shared lifecycle. `game_id`,
    /// `encounter_id`, the 39/16 defaults and the reward grant are caller data
    /// or R policy; the native soccer completion/reward exchange is unknown.
    /// The run id is process-wide unique (R), so a stale lifecycle packet from
    /// an earlier match can never address a later run.
    /// The words and dots of the next offer; the client shows the card blank without them.
    pub fn set_offer_card(&mut self, card: (i32, i32, i32, i32)) {
        self.offer_card = card;
    }

    pub fn offer_minigame(
        &mut self,
        session: u64,
        game_id: i32,
        encounter_id: i32,
        grant: RewardGrant,
    ) -> io::Result<RunOutcome> {
        let Some(team) = self.sessions.get(&session).map(|entry| entry.team) else {
            return Err(invalid("soccer minigame offer is invalid"));
        };
        if self.cancelled
            || self.authority.phase() != MatchPhase::Kickoff
            || self.runs.contains_key(&session)
            || game_id <= 0
            || encounter_id <= 0
        {
            return Err(invalid("soccer minigame offer is invalid"));
        }
        let instance_id = NEXT_INSTANCE_ID
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| invalid("soccer minigame instance counter exhausted"))?;
        let mut runs = MinigameRuns::new(instance_id)?;
        let mut spec = RunSpec::empty(
            game_id,
            soccer::SOCCER_TYPE_ID,
            RunMode::Encounter {
                encounter_id,
                player_guid: session,
            },
        );
        (spec.name_id, spec.icon_id, spec.description_id, spec.difficulty) = self.offer_card;
        spec.hidden_offer = self.lobby;
        let offered = runs.offer(spec)?;
        if !offered.accepted {
            return Err(invalid("soccer minigame offer was refused"));
        }
        self.runs.insert(
            session,
            ParticipantRun {
                runs,
                instance_id,
                team,
                grant,
            },
        );
        Ok(offered)
    }

    /// A room's countdown already supplied Go. Only the authenticated seat's
    /// Loaded may start its encounter; the shared pitch still waits on the others.
    pub(crate) fn loaded_in_lobby(&mut self, guid: u64) -> io::Result<Vec<Vec<u8>>> {
        let run = self.runs.get_mut(&guid).ok_or_else(|| invalid("soccer seat has no offer"))?;
        let started = run.runs.start(run.instance_id)?;
        self.mark_ready(guid)?;
        Ok(started.replies)
    }

    /// Route shared 39/* lifecycle messages to MinigameRuns. A cancellation
    /// or quit relinquishes control even if the player stays on the loss screen.
    pub fn handle_minigame_lifecycle(
        &mut self,
        session: u64,
        packet: &[u8],
    ) -> io::Result<LifecycleChange> {
        let results = self.forfeit_results(session);
        let runs = &mut self
            .runs
            .get_mut(&session)
            .ok_or_else(|| invalid("soccer minigame session is not offered"))?
            .runs;
        // L957: the HUD Leave (39/6 [instance, -1, -1]) in play is a forfeit, so the client gets
        // its end screen and the player's Close returns them; before play the shared cancel stands.
        let quit = packet.len() == 15 && packet.starts_with(&[39, 0, 6]) && packet[7..] == [0xFF; 8];
        let forfeit = if quit {
            runs.forfeit(i32::from_le_bytes([packet[3], packet[4], packet[5], packet[6]]))?
        } else {
            RunOutcome::default()
        };
        let forfeited = forfeit.accepted;
        let outcome = if forfeited {
            let mut outcome = forfeit;
            outcome.replies.splice(0..0, results);
            outcome
        } else {
            runs.handle_client(packet)?
        };
        let left = forfeited || outcome.state == Some(RunState::Cancelled);
        let soccer_events = if left {
            self.leave(session)?
        } else {
            Vec::new()
        };
        Ok(LifecycleChange {
            run: outcome,
            soccer_events,
        })
    }

    /// The results step (76/5, step 10) for a player who leaves in play, naming the other team as
    /// the winner. The client opens the soccer results board on that step alone, never on the
    /// shared 39/18..39/19 set: without it a Leave froze the pitch for good (native 2026-12-22).
    /// In the first half this half's counters go ahead in play step 12, and the results name the
    /// second half with zeros: the client shows both halves and never clears one it was not sent.
    fn forfeit_results(&self, session: u64) -> Vec<Vec<u8>> {
        let Some(team) = self.runs.get(&session).map(|run| run.team) else { return Vec::new() };
        if self.setup.is_none() {
            return Vec::new();
        }
        let players = self.player_count();
        let ServiceEvent::Setup(SoccerPacket::UpdateGameState { mut words }) =
            self.step(10, players)
        else {
            return Vec::new();
        };
        let mut replies = Vec::new();
        if words[1] == 0 {
            replies.push(self.step(12, players).inner());
            words[1] = 1;
            words[4..12].fill(0);
        }
        words[0] = 1 - (team as u32).min(1);
        replies.push(ServiceEvent::Setup(SoccerPacket::UpdateGameState { words }).inner());
        replies
    }

    /// R adapter: complete the generic start handshake. The match begins when
    /// all connected humans have reached Playing; local bots need no run.
    pub fn mark_started(&mut self, session: u64) -> io::Result<Vec<ServiceEvent>> {
        self.mark_ready(session)?;
        if self.ready() {
            self.start()
        } else {
            Ok(Vec::new())
        }
    }

    /// Hosted kickoff is published once from the World's clock, not to the last seat alone.
    pub(crate) fn mark_ready(&mut self, session: u64) -> io::Result<()> {
        if self.cancelled {
            return Err(invalid("soccer match is cancelled"));
        }
        let participant = self
            .runs
            .get_mut(&session)
            .ok_or_else(|| invalid("soccer minigame session is not offered"))?;
        let started = participant.runs.started(participant.instance_id);
        if !started.changed {
            return Err(invalid("soccer minigame is not starting"));
        }
        Ok(())
    }

    pub(crate) fn ready(&self) -> bool {
        !self.sessions.is_empty() && self.humans().all(|id| self.run_state(id) == Some(RunState::Playing))
    }

    /// Settle the terminal score through MinigameRuns and rewards. The grant is
    /// applied to the caller's live inventory and profiles, never to a snapshot
    /// taken at entry, so a claim or trade made during the match survives the
    /// payout. The configured win grant, per-team outcome mapping and
    /// tie-as-loss rule are R; no historical Soccer reward amount is known.
    pub fn finish_minigame(&mut self, session: u64, live: &RewardState) -> io::Result<RunOutcome> {
        let run = self
            .runs
            .get_mut(&session)
            .ok_or_else(|| invalid("soccer minigame session is not offered"))?;
        if self.authority.phase() != MatchPhase::Finished {
            return Ok(RunOutcome::default());
        }
        let activity = SoccerActivity {
            authority: &self.authority,
            team: run.team,
        };
        let won = (self.authority.outcome()).is_some_and(|outcome| outcome.winner == Some(run.team));
        if won {
            return run.runs.finish(run.instance_id, &activity, Some((live, &run.grant)));
        }
        match played_grant(&run.grant, self.loss_percent) {
            Some(grant) => (run.runs).finish_loss_with_grant(run.instance_id, &activity, (live, &grant)),
            None => run.runs.finish(run.instance_id, &activity, None),
        }
    }

    /// A lobby keeps the same on-pitch actor under AI control, including possession.
    /// The departing controller loses its run and all client input rights.
    pub fn leave(&mut self, session: u64) -> io::Result<Vec<ServiceEvent>> {
        if self.sessions.remove(&session).is_none() {
            return Err(invalid("soccer session is not joined"));
        }
        if let Some(run) = self.runs.get_mut(&session) {
            let _ = run.runs.disconnect();
        }
        self.sliding.remove(&session);
        self.slide_ready.remove(&session);
        self.cancelled = self.sessions.is_empty();
        if self.lobby && !self.cancelled && self.phase() != MatchPhase::Finished {
            self.bots.insert(session);
            return Ok(Vec::new());
        }
        let released = self.authority.possession() == Some(session);
        let ball = self.authority.ball_position();
        self.authority.unregister(session)?;
        if self.last_holder == session {
            self.last_holder = NO_HOLDER;
        }
        if released {
            Ok(vec![ServiceEvent::FreeBall {
                position: ball,
                scale: FREE_BALL_SCALE,
                previous: session,
            }])
        } else {
            Ok(Vec::new())
        }
    }

    /// The gateway owns the timeout threshold (R) and calls this on expiry.
    pub fn timeout(&mut self, session: u64) -> io::Result<Vec<ServiceEvent>> {
        self.disconnect(session)
    }

    /// Disconnect never pays; no human left cancels the match.
    pub fn disconnect(&mut self, session: u64) -> io::Result<Vec<ServiceEvent>> {
        self.leave(session)
    }

    /// R: kick off from `Kickoff` or a goal `Restart` after every joined human
    /// completes the shared minigame start handshake.
    pub fn start(&mut self) -> io::Result<Vec<ServiceEvent>> {
        if self.cancelled {
            return Err(invalid("soccer match is cancelled"));
        }
        if !self.ready() {
            return Err(invalid("soccer minigame start handshake is incomplete"));
        }
        self.authority.kickoff()?;
        let mut events = Vec::new();
        if self.setup.is_some() {
            let players = self.player_count();
            if !self.kicked_off {
                self.apply_stats();
                events.extend(self.setup_opening());
                events.extend(self.setup_roster());
            }
            // L946: after a goal the celebration ends (18) before the kickoff (11, 12).
            let steps: &[u32] = match (self.kicked_off, self.celebrating) {
                (false, _) => &[7, 11, 12],
                (true, true) => &[18, 11, 12],
                (true, false) => &[12],
            };
            events.extend(steps.iter().map(|step| self.step(*step, players)));
        }
        let opening = !self.kicked_off;
        self.kicked_off = true;
        self.celebrating = false;
        let lined = crate::soccer_bots::line_up(&mut self.authority, &self.bots)?;
        self.bot_memory
            .values_mut()
            .for_each(crate::soccer_bots::BotMemory::forget_plans);
        self.slides.clear();
        self.sliding.clear();
        if !opening {
            events.extend(self.line_up_humans()?);
        }
        let poses = self.bot_poses(lined, true, 0.0);
        events.extend(if opening { snapped(poses) } else { poses });
        events.extend(self.ball_drop());
        events.push(self.game_time());
        Ok(events)
    }

    /// Start the second half from the interval and report the clock.
    pub fn second_half(&mut self) -> io::Result<Vec<ServiceEvent>> {
        if self.cancelled {
            return Err(invalid("soccer match is cancelled"));
        }
        self.authority.start_second_half()?;
        let mut events = self.stages(&[11, 12]);
        // L932: the sides swap, so the bots line up on their new kickoff spots.
        let lined = crate::soccer_bots::line_up(&mut self.authority, &self.bots)?;
        self.bot_memory
            .values_mut()
            .for_each(crate::soccer_bots::BotMemory::forget_plans);
        self.slides.clear();
        self.sliding.clear();
        events.extend(self.line_up_humans()?);
        events.extend(self.bot_poses(lined, true, 0.0));
        events.extend(self.ball_drop());
        events.push(self.game_time());
        Ok(events)
    }

    /// Advance the deterministic R simulation and report its candidate events:
    /// a goal, a possession change, then the clock (L955: the pitch is walled, so no out of play).
    /// Invalid steps are refused and
    /// leave the match untouched.
    pub fn tick(&mut self, dt: f32) -> io::Result<Vec<ServiceEvent>> {
        if self.cancelled {
            return Err(invalid("soccer match is cancelled"));
        }
        if !(dt > 0.0 && dt <= self.authority.config().physics.max_tick) {
            return Err(invalid("soccer tick step is out of range"));
        }
        if self.authority.phase() != MatchPhase::Running {
            return Err(invalid("soccer tick requires a running match"));
        }
        // The authority checks the clock before ball motion. A whistle must likewise
        // precede bot actions, pending tackles and their scoreboard updates.
        if dt >= self.remaining() {
            self.authority.advance(dt)?;
            self.last_holder = NO_HOLDER;
            let mut events = match self.authority.phase() {
                MatchPhase::HalfTime => self.stages(&[8]),
                MatchPhase::Finished => self.stages(&[10]),
                _ => return Err(invalid("match clock expired without a whistle")),
            };
            events.push(self.game_time());
            return Ok(events);
        }
        let before_score = self.authority.score();
        let mut before_possession = self.authority.possession();
        let mut previous_holder = self.last_holder;
        let acted =
            crate::soccer_bots::step(&mut self.authority, &self.bots, &mut self.bot_memory, dt)?;
        let mut bot_events = Vec::new();
        let mut counted = Vec::new();
        let mut shot = false;
        let mut kicked = false;
        for event in &acted {
            if let crate::soccer_bots::BotEvent::Goalie {
                player,
                state,
                hold,
            } = *event
            {
                if self.setup.is_some() {
                    bot_events.push(self.show(player, state, hold));
                }
            }
            if let crate::soccer_bots::BotEvent::Tackled { tackler, .. } = *event {
                if self.setup.is_some() {
                    let time = self.authority.server_time();
                    let start = crate::soccer_match::SLIDE_TACKLE_START;
                    bot_events.push(self.show(tackler, start, SLIDE_HOLD));
                    self.slides
                        .extend(SLIDE_STEPS.map(|(after, state)| (time + after, tackler, state)));
                }
                counted.extend(self.count(
                    tackler,
                    &[STEALS, KNOCKDOWNS],
                    &[PLAYER_STEALS, PLAYER_KNOCKDOWNS],
                ));
            }
            if let crate::soccer_bots::BotEvent::Kicked {
                player,
                kind,
                power,
            } = *event
            {
                // L949: a keeper's clear is no shot on goal.
                let keeper = self
                    .authority
                    .player(player)
                    .is_some_and(|bot| bot.slot == crate::soccer_bots::KEEPER_SLOT);
                if kind == KickKind::Shot && !keeper {
                    self.count(player, &[SHOTS], &[]);
                    shot = true;
                }
                if self.setup.is_some() {
                    // L955: a kick ends any slide still playing (its states would cut the kick).
                    self.slides.retain(|slide| slide.1 != player);
                    // L948: the live server sent a bot's kick as its 76/14 states, never a 76/13.
                    let charge = power / self.authority.config().physics.max_kick_power;
                    let aux = (charge.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let (state, effect) = kick_style(kind == KickKind::Shot, aux);
                    self.ball_effect = effect;
                    kicked = true;
                    // L949: a keeper's throw or clear shows its goalie state instead.
                    if !keeper {
                        bot_events.extend(self.bot_kick(player, state, aux));
                    }
                    continue;
                }
                let direction = unit(self.authority.ball_velocity())?;
                bot_events.push(ServiceEvent::Impulse {
                    player,
                    kind,
                    vector: [direction[0], direction[1], direction[2], IMPULSE_W],
                    charge: 1.0,
                    power,
                    action: match kind {
                        KickKind::Shot => SHOT_ACTION,
                        KickKind::Pass => PASS_ACTION,
                    },
                    value_c: 0.0,
                });
            }
        }
        let time = self.authority.server_time();
        let (due, later): (Vec<_>, Vec<_>) = self.slides.drain(..).partition(|s| s.0 <= time);
        self.slides = later;
        for (_, bot, state) in due {
            let after = SLIDE_STEPS.iter().find(|s| s.1 == state).map_or(0.0, |s| s.0);
            bot_events.push(self.show(bot, state, SLIDE_HOLD - after));
        }
        self.sliding.retain(|_, until| time <= *until);
        for player in self.sliding.keys().copied().collect::<Vec<_>>() {
            if self.tackle_blocked(player, time) {
                continue;
            }
            let landed = self.land_tackle(player)?;
            if !landed.is_empty() {
                // Its free and acquire are out: the change below must not send them again.
                before_possession = self.authority.possession();
                previous_holder = self.last_holder;
            }
            counted.extend(landed);
        }
        bot_events.extend(self.bot_poses(acted, false, dt));
        let toucher = self.authority.last_touch();
        let carried = self.authority.ball_velocity();
        let passed_to = self.authority.live_pass();
        // A diving keeper is stationary, not knocked down: it can still make the save.
        let memory = &self.bot_memory;
        self.authority.advance_with(dt, |id, slot| {
            slot == crate::soccer_bots::KEEPER_SLOT
                || memory.get(&id).is_none_or(|mind| time >= mind.down_until)
        })?;

        if self.authority.score() != before_score {
            for participant in self.runs.values_mut() {
                let activity = SoccerActivity {
                    authority: &self.authority,
                    team: participant.team,
                };
                participant.runs.score(participant.instance_id, &activity);
            }
        }

        let mut events = bot_events;
        events.extend(self.pickup_step(dt));
        if self.setup.is_some() && (shot || !counted.is_empty()) {
            // As live: a player's row, then the stage again with the new counters.
            counted.push(self.step(12, self.player_count()));
            events.extend(counted);
        }
        if self.authority.score() != before_score {
            let after = self.authority.score();
            self.tally.last_goal_team = Some(u32::from(after[1] != before_score[1]));
            events.push(ServiceEvent::Goal { score: after });
            if self.setup.is_some() {
                // L948: as live, the goal's ball carries the scoring team and leaves play, still
                // moving (the client plays it into the net).
                self.ball_live = false;
                let scored = u32::from(after[1] != before_score[1]);
                events.push(self.ball(scored as u8, carried, false));
                // L949: as live, the conceding side's field bots are disappointed (states 48-50).
                let downcast: Vec<(u64, u32)> = self
                    .bots
                    .iter()
                    .filter_map(|&bot| self.authority.player(bot).map(|p| (bot, p.team, p.slot)))
                    .filter(|&(_, team, slot)| {
                        team != scored && slot != crate::soccer_bots::KEEPER_SLOT
                    })
                    .map(|(bot, _, slot)| (bot, slot))
                    .collect();
                for (bot, slot) in downcast {
                    let state = DISAPPOINTED + (slot % 3) as u8;
                    events.push(self.show(bot, state, DISAPPOINTED_HOLD));
                }
            }
            if let Some(scorer) = toucher {
                events.extend(self.count(scorer, &[], &[PLAYER_GOALS]));
            }
            events.extend(self.stages(&[16, 17]));
            self.celebrating = self.setup.is_some();
            self.last_holder = NO_HOLDER;
        } else if self.authority.phase() == MatchPhase::Running {
            let after_possession = self.authority.possession();
            if after_possession != before_possession {
                match after_possession {
                    Some(holder) => {
                        // L955: a steal (holder to holder) frees the ball from the victim first,
                        // as live.
                        if before_possession == Some(previous_holder) && previous_holder != NO_HOLDER
                        {
                            events.push(ServiceEvent::FreeBall {
                                position: self.authority.ball_position(),
                                scale: FREE_BALL_SCALE,
                                previous: previous_holder,
                            });
                        }
                        events.push(ServiceEvent::Possession {
                            holder,
                            previous: previous_holder,
                        });
                        self.last_holder = holder;
                        // L955: a bot meeting a pass shows the receive, as live (76/14 13
                        // RunningReceiveBall with the 76/11, or 12 ReceiveBall standing).
                        if passed_to == Some(holder) && self.bots.contains(&holder) {
                            let running = self.bot_stick.get(&holder).is_some_and(|s| *s != [0, 0]);
                            let state = if running { RUNNING_RECEIVE } else { RECEIVE };
                            events.push(self.show(holder, state, RECEIVE_HOLD));
                        }
                    }
                    None => {
                        if previous_holder != NO_HOLDER {
                            events.push(ServiceEvent::FreeBall {
                                position: self.authority.ball_position(),
                                scale: FREE_BALL_SCALE,
                                previous: previous_holder,
                            });
                        }
                        self.last_holder = NO_HOLDER;
                    }
                }
            }
        }
        // L948: the loose ball goes out (76/4) right after a kick, then every 0.15 s, as live.
        if self.setup.is_some() {
            self.ball_effect[0] = (self.ball_effect[0] - self.ball_effect[1] * dt).max(0.0);
            let time = self.authority.server_time();
            if self.authority.phase() == MatchPhase::Running
                && self.authority.possession().is_none()
                && (kicked || time - self.ball_sent_at >= BALL_EVERY)
            {
                self.ball_sent_at = time;
                events.push(self.ball(IN_PLAY, self.authority.ball_velocity(), false));
            }
        }
        events.push(self.game_time());
        Ok(events)
    }

    /// L946: whether the live setup records (and so the stage steps) are sent.
    pub fn has_setup(&self) -> bool {
        self.setup.is_some()
    }

    /// L946: a goal's celebration is running; the next kickoff waits for it (`soccer_entry`).
    pub fn celebrating(&self) -> bool {
        self.celebrating
    }

    /// L948: the ball as the live server streamed it (76/4). `owner` is the byte the client keeps at
    /// ball +0x14: 0xFF in play, the scoring team on a goal, 0 on the kickoff drop (as sent; R).
    fn ball(&self, owner: u8, velocity: [f32; 3], snap: bool) -> ServiceEvent {
        ServiceEvent::Ball {
            position: self.authority.ball_position(),
            velocity,
            owner,
            live: self.ball_live,
            effect: self.ball_effect,
            snap,
        }
    }

    /// L948: a kickoff drops the ball on its spot (snap) and puts it in play, with the live setup.
    fn ball_drop(&mut self) -> Vec<ServiceEvent> {
        if self.setup.is_none() {
            return Vec::new();
        }
        self.ball_live = true;
        self.ball_effect = [0.0; 2];
        self.ball_sent_at = self.authority.server_time();
        vec![self.ball(0, [0.0; 3], true)]
    }

    /// L949: a bot's one-off 76/14 state (a save, a throw, a goal against), shown for `hold` seconds
    /// before its run and stop states go out again.
    fn show(&mut self, player: u64, state: u8, hold: f32) -> ServiceEvent {
        let position = self
            .authority
            .player(player)
            .and_then(|bot| bot.position)
            .unwrap_or_default();
        let direction = self.bot_sent.get(&player).map_or([0.0; 2], |sent| sent.1);
        self.kick_hold
            .insert(player, self.authority.server_time() + hold);
        let (running, counter) = self.bot_states.entry(player).or_insert((false, 0));
        *running = false;
        *counter += 1;
        ServiceEvent::BotState {
            player,
            state,
            aux: 0,
            counter: *counter,
            direction,
            position,
        }
    }

    /// L948: a bot's kick as the live server sent it (76/14): it stops (when running), charges and
    /// kicks facing the ball's way, each change of state counted; its next state waits for the kick
    /// to play out.
    fn bot_kick(&mut self, player: u64, state: u8, aux: u8) -> Vec<ServiceEvent> {
        let velocity = self.authority.ball_velocity();
        let flat = velocity[0].hypot(velocity[2]).max(f32::EPSILON);
        let direction = [velocity[0] / flat, velocity[2] / flat];
        let position = self
            .authority
            .player(player)
            .and_then(|bot| bot.position)
            .unwrap_or_default();
        self.kick_hold
            .insert(player, self.authority.server_time() + KICK_HOLD);
        let (running, counter) = self.bot_states.entry(player).or_insert((false, 0));
        if *running {
            *running = false;
            *counter += 1;
        }
        let stop = *counter;
        *counter += 1;
        [
            (BOT_STANDING, 0, stop),
            (BOT_STANDING, aux, stop),
            (state, aux, *counter),
        ]
        .map(|(state, aux, counter)| ServiceEvent::BotState {
            player,
            state,
            aux,
            counter,
            direction,
            position,
        })
        .to_vec()
    }

    /// L947: one 76/5 with the match in it (client handler 0xb82fb6): the last scoring team, the
    /// half, both scores, this half's team counters, the step and the player count.
    fn step(&self, state: u32, players: u32) -> ServiceEvent {
        let half = usize::from(self.authority.half().saturating_sub(1)).min(1);
        let [home, away] = self.authority.score();
        let mut words = [0u32; 18];
        // L952: at the results (step 10) the client shows YOU WIN when this word is the local
        // player's team (`FUN_00b7de60`: soccer+0x140 == player+0x18), so there it names the
        // winner (none on a draw); before, it is the last scoring team. A 4-3 win whose last goal
        // was the other team's showed TRY AGAIN (owner playtest 2026-11-03).
        words[0] = scoreboard_team(state, [home, away], self.tally.last_goal_team);
        words[1] = half as u32;
        words[2] = home;
        words[3] = away;
        for (stat, teams) in self.tally.team[half].iter().enumerate() {
            words[4 + 2 * stat] = teams[0];
            words[5 + 2 * stat] = teams[1];
        }
        words[12] = state;
        words[13] = players;
        // As sent live: 1 once kicked off; 17 leaves its 0xFFFFFFFF at the first goal.
        words[16] = u32::from(self.kicked_off);
        words[17] = if self.tally.last_goal_team.is_some() { 0 } else { u32::MAX };
        ServiceEvent::Setup(SoccerPacket::UpdateGameState { words })
    }

    /// L947: count a shot, a tackle (a steal and a knockdown) or a goal for `player` and its team;
    /// returns the player's new results row (76/15) when it changed.
    fn count(&mut self, player: u64, team_stats: &[usize], player_stats: &[usize]) -> Vec<ServiceEvent> {
        let Some(team) = self.authority.player(player).map(|state| (state.team & 1) as usize) else {
            return Vec::new();
        };
        let half = usize::from(self.authority.half().saturating_sub(1)).min(1);
        for &stat in team_stats {
            self.tally.team[half][stat][team] += 1;
        }
        if player_stats.is_empty() || self.setup.is_none() {
            return Vec::new();
        }
        let row = self.tally.players.entry(player).or_default();
        for &stat in player_stats {
            row[stat] += 1;
        }
        row[PLAYER_SCORE] = row[PLAYER_GOALS] * GOAL_POINTS
            + row[PLAYER_STEALS] * STEAL_POINTS
            + row[PLAYER_DODGES] * DODGE_POINTS;
        vec![ServiceEvent::Setup(SoccerPacket::UpdatePlayerStats {
            player,
            words: *row,
        })]
    }

    /// L946: match-stage steps (76/5), with the live setup only.
    fn stages(&self, steps: &[u32]) -> Vec<ServiceEvent> {
        if self.setup.is_none() {
            return Vec::new();
        }
        let players = self.player_count();
        steps.iter().map(|step| self.step(*step, players)).collect()
    }

    /// Process one decoded client family-76 packet.
    ///
    /// Position and control intents go through the authority's own bounds; a
    /// sub-14 kick/pass state goes through the frozen adapter, and an accepted
    /// kick emits the reconstructed sub-13 impulse. Read-only client packets
    /// (registration, non kick/pass states) are refused with their actual
    /// reason instead of being silently swallowed, and every refusal leaves the
    /// match untouched.
    pub fn handle_client(
        &mut self,
        sender: u64,
        now: f32,
        bytes: &[u8],
        sequence: u64,
        pass_target: Option<u64>,
    ) -> io::Result<Vec<ServiceEvent>> {
        if self.cancelled || !self.sessions.contains_key(&sender) {
            return Err(invalid("soccer sender is not joined"));
        }
        match client_packet(bytes, sequence)? {
            ClientPacket::Intent(intent) => {
                self.authority.apply(sender, now, intent)?;
                Ok(Vec::new())
            }
            ClientPacket::State(mut request) => {
                // L955: the client names no pass target; resolve it as the client chose it.
                let pass_target = pass_target.or_else(|| self.pass_target(&request));
                request.action = if pass_target.is_some() {
                    StateAction::Pass
                } else {
                    StateAction::Kick
                };
                let intent = state_request_intent(&request, &self.policy, pass_target)?;
                let (kind, power) = match intent {
                    Intent::Kick { kind, power, .. } => (kind, power),
                    _ => return Err(invalid("soccer state adapter returned a non-kick intent")),
                };
                // Validate and simulate on a probe clone first, so the emitted
                // impulse direction is the frozen authority's own accepted
                // result and every refusal still happens before the live match
                // is touched. An accepted kick always leaves a non-degenerate
                // velocity (power is in `(0, max_kick_power]`).
                let mut probe = self.authority.clone();
                apply_state_request(&mut probe, sender, now, &request, &self.policy, pass_target)?;
                let direction = unit(probe.ball_velocity())?;
                apply_state_request(
                    &mut self.authority,
                    sender,
                    now,
                    &request,
                    &self.policy,
                    pass_target,
                )?;
                self.last_holder = request.player;
                if kind == KickKind::Shot {
                    self.count(request.player, &[SHOTS], &[]);
                }
                if self.setup.is_some() {
                    // L948: the live server never sent a 76/13; the ball leaves the kicker (76/12)
                    // and goes out as the server moves it (76/4).
                    self.ball_effect = kick_style(kind == KickKind::Shot, request.aux).1;
                    self.ball_sent_at = self.authority.server_time();
                    return Ok(vec![
                        ServiceEvent::FreeBall {
                            position: self.authority.ball_position(),
                            scale: FREE_BALL_SCALE,
                            previous: request.player,
                        },
                        self.ball(IN_PLAY, self.authority.ball_velocity(), false),
                    ]);
                }
                Ok(vec![ServiceEvent::Impulse {
                    player: request.player,
                    kind,
                    vector: [direction[0], direction[1], direction[2], IMPULSE_W],
                    charge: charge_from_aux(request.aux),
                    power,
                    action: match request.action {
                        StateAction::Kick => SHOT_ACTION,
                        StateAction::Pass => PASS_ACTION,
                    },
                    value_c: 0.0,
                }])
            }
            ClientPacket::ReadOnly(SoccerPacket::RegisterPlayer { .. }) => Err(invalid(
                "client registration input is read-only; the roster entry is server-assigned",
            )),
            ClientPacket::ReadOnly(_) => {
                Err(invalid("client state is read-only for the authority"))
            }
        }
    }

    /// Reconnect save seam: an exact clone of the authoritative state.
    pub fn snapshot(&self) -> Authority {
        self.authority.snapshot()
    }

    /// Restore a snapshot from the same configuration. The frozen authority
    /// rules apply: configuration mismatch, corrupt state and stale revisions
    /// are refused, and the receiver's clock domain is preserved.
    pub fn restore(&mut self, snapshot: &Authority) -> io::Result<()> {
        self.authority.restore(snapshot)
    }

    fn game_time(&self) -> ServiceEvent {
        ServiceEvent::GameTime {
            remaining: self.authority.remaining(),
            elapsed: self.authority.elapsed(),
        }
    }
}

/// L948: a kick's 76/14 state and the ball effect it starts (76/4 tail: an amount the client drains
/// at a rate). Live: KickRight at aux 233 started 7.3 draining 4 a second, a full-charge SuperKick
/// 10 draining 5, both over two seconds; a pass goes out as KickRight (R: no live bot pass).
fn kick_style(shot: bool, aux: u8) -> (u8, [f32; 2]) {
    let (state, rate) = if shot && aux == u8::MAX {
        (SUPER_KICK, SUPER_EFFECT_RATE)
    } else {
        (KICK_RIGHT, KICK_EFFECT_RATE)
    };
    (
        state,
        [charge_from_aux(aux) * rate * KICK_EFFECT_SECONDS, rate],
    )
}

/// Unit direction with the same acceptance threshold as `soccer_match`'s own
/// normalize step (`length > 1.0e-6`), evaluated before any mutation.
fn unit(value: [f32; 3]) -> io::Result<[f32; 3]> {
    let length = (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt();
    if !length.is_finite() || length <= 1.0e-6 {
        return Err(invalid("soccer impulse direction has no usable length"));
    }
    Ok([value[0] / length, value[1] / length, value[2] / length])
}

/// Encode a candidate opcode-31 `ClientBeginZoning` frame. The native layout
/// is shared (reader `0x008e4ae0`); the scene/config values below are R
/// candidates, not client facts. `SCENE_ID` keeps a match out of the public
/// instance that zone `0` names.
pub fn entry_scene(position: [f32; 4], rotation: [f32; 4]) -> io::Result<ZoneTransition> {
    let scene = ZoneTransition {
        envelope_flag: ENTRY_FLAG,
        scene: ZONE.to_string(),
        type_id: ENTRY_TYPE,
        position,
        rotation,
        sky: ENTRY_SKY.to_string(),
        tutorial: false,
        unknown: ENTRY_UNKNOWN,
        id: SCENE_ID,
        update_radius: 0.0,
        geometry_id: ENTRY_GEOMETRY_ID,
        override_update_radius: true,
        wait_for_zone_ready: false,
    };
    // Validate through the registered native codec before the caller stages a
    // zone change: bounds, finite floats and string limits.
    zone_transition::encode(&scene)?;
    Ok(scene)
}

/// Encode a candidate opcode-31 `ClientBeginZoning` frame. The native layout
/// is shared; scene/config values below are R candidates, not client facts.
pub fn entry_frame(position: [f32; 4], rotation: [f32; 4]) -> io::Result<Vec<u8>> {
    zone_transition::encode(&entry_scene(position, rotation)?)
}

/// Rebuild the family-76 gateway envelope around an application body that the
/// gateway already stripped (`u16 76 | u16 sub | payload`). The soccer codec's
/// own `decode` keeps its captured-envelope contract; this is the live route's
/// adapter to it.
pub fn wire_from_inner(inner: &[u8]) -> io::Result<Vec<u8>> {
    if inner.len() < 4 || u16::from_le_bytes([inner[0], inner[1]]) != soccer::TUNNEL_OPCODE {
        return Err(invalid("not a soccer application body"));
    }
    let mut bytes = Vec::with_capacity(inner.len() + 7);
    bytes.extend(5u16.to_le_bytes());
    bytes.push(1);
    bytes.extend(
        u32::try_from(inner.len())
            .map_err(|_| invalid("soccer application body too large"))?
            .to_le_bytes(),
    );
    bytes.extend(inner);
    Ok(bytes)
}

/// Result packet and reward semantics remain open native evidence.
pub const COMPLETION_EVIDENCE: Evidence = Evidence::Missing;
