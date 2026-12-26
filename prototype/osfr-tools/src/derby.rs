//! Native Demo Derby packets and a bounded server-authoritative bout candidate.
//!
//! Client facts come from Build Guides/Gameplay/Demo Derby and the accepted native map:
//! the processor reader is 009f39b0, client senders include 009f1550 and 009f1680,
//! and field readers include 009ef570, 009ef5e0, 009f3800, 009ee850, 009ee9e0,
//! 009eeba0, 009eec60 and 009eeeb0. No OSFR packet capture is used here.
//!
//! All game rules in DerbyRules, NPC fill/keys, combat, pickup selection, timers, result
//! ordering and generic minigame defaults are reconstructed policy (R). Human `34/16` reports
//! are bounded by pose age, radius, cooldown and impact; server-driven rivals use measured
//! closing motion. The gateway pays its flat completion reward and credits
//! `finish_minigame` once per match at the Results phase (T219/T369), reached by the score target
//! or the time limit.
//! Unknown reader fields remain raw words/bytes. Native launch and gateway routing are external
//! integration responsibilities.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

mod bank_route;
mod banks;
pub use banks::{BankSlice, DrivingBank};
mod barriers;
mod evasion;
mod grid;
mod motion;
mod pair_contact;
mod pincer;
mod podium;
mod repair;
mod tactics;
mod wreck;
pub(crate) use tactics::DEFAULT_AGGRESSION_PCT;
/// Reconstructed minimum rise per 100 horizontal metres for a rival to spend boost uphill.
pub(crate) const DEFAULT_CLIMB_BOOST_GRADE_PCT: u8 = 12;
pub(crate) const DEFAULT_CLIMB_MAX_GRADE_PCT: u8 = 100;
mod room;

pub const DEMO_DERBY_TYPE_ID: i32 = 11;
pub const DEMO_DERBY_LOBBY_NAME_ID: i32 = 3053;
pub const DEMO_DERBY_INNER_OPCODE: u16 = 34;
pub const MAX_DERBY_DRIVERS: usize = 8;
pub const DERBY_ACTIVE_STATUS_BIT: u32 = 11;
const MAX_OPAQUE_BYTES: usize = 1024 * 1024;
const CREATE_VEHICLE_TAIL_LEN: usize = 69;
// 009f39b0/11 starts the local five-second RespawnWindow. 34/18 starts, rather than
// finishes, the last second: 00c56c60 saves the transform; 00c5fd21 applies it on expiry.
const RECOVERY_HUD_MS: u64 = 5_000;
const RESET_ANIMATION_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticipantKey(pub u64);

impl ParticipantKey {
    pub fn raw(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketDirection {
    ServerToClient,
    ClientToServer,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubtypeSpec {
    pub subtype: u16,
    pub direction: PacketDirection,
    pub packet_class: &'static str,
    pub client_evidence: &'static str,
}

/// Direction and client handler/sender provenance from the Demo Derby guide's Network table.
/// The body reader/writer addresses are recorded beside each message variant below.
pub const SUBTYPE_SPECS: [SubtypeSpec; 20] = [
    spec(
        1,
        PacketDirection::ServerToClient,
        "UpdateVehicleGameState",
        "reader 009ef570; handler 009f39b0",
    ),
    spec(
        2,
        PacketDirection::ClientToServer,
        "UpdateVehicleGamePlayerState",
        "writer 009f0a50; sender 009f1440",
    ),
    spec(
        3,
        PacketDirection::ServerToClient,
        "UpdatePlayerCount",
        "reader 009ef330; handler 009f39b0",
    ),
    spec(
        4,
        PacketDirection::ServerToClient,
        "UpdateNpcCount",
        "reader 009ef370; handler 009f39b0",
    ),
    spec(
        5,
        PacketDirection::Both,
        "UpdateVehicleDemolitionDerbyData",
        "reader 009ef5e0; writer 009f0ce0",
    ),
    spec(
        6,
        PacketDirection::ClientToServer,
        "RegisterVehicleDemolitionDerbyPlayer",
        "sender 009f1790; activation 009f1b80",
    ),
    spec(
        7,
        PacketDirection::Both,
        "VehicleDemolitionDerbyCountdownStatus",
        "reader 009eedb0; sender 009f20f0",
    ),
    spec(
        8,
        PacketDirection::ServerToClient,
        "DestroyProxiedVehicleDemolitionDerby",
        "handler 009f39b0 case 8",
    ),
    spec(
        9,
        PacketDirection::ServerToClient,
        "KickProxiedVehicleDemolitionDerby",
        "handler 009f39b0 case 9",
    ),
    spec(
        10,
        PacketDirection::ServerToClient,
        "CreateProxiedVehicleDemolitionDerby",
        "reader 009f3800; vehicle reader 009d7b50",
    ),
    spec(
        11,
        PacketDirection::ServerToClient,
        "UpdateVehicleDemolitionDerbyStateData",
        "reader 009ee850; handler 009f39b0",
    ),
    spec(
        12,
        PacketDirection::ServerToClient,
        "CreateProxiedVehicleDemolitionDerbyPickup",
        "reader 009ee9e0; handler 009f39b0",
    ),
    spec(
        13,
        PacketDirection::ServerToClient,
        "DestroyProxiedVehicleDemolitionDerbyPickup",
        "handler 009f39b0 case 13",
    ),
    spec(
        14,
        PacketDirection::ClientToServer,
        "PickupHitRequest",
        "sender 009f1550",
    ),
    spec(
        15,
        PacketDirection::ServerToClient,
        "PickupHitResponse",
        "reader 009eec60; handler 009f39b0",
    ),
    spec(
        16,
        PacketDirection::Both,
        "VehicleHit",
        "reader 009eeba0; sender 009f22c0 via 009f1680",
    ),
    spec(
        17,
        PacketDirection::ServerToClient,
        "ItemExpired",
        "reader 009ef4d0; handler 009f39b0",
    ),
    spec(
        18,
        PacketDirection::ServerToClient,
        "ResetProxiedVehicleDemolitionDerby",
        "reader 009ef520; handler 009f39b0",
    ),
    spec(
        19,
        PacketDirection::ServerToClient,
        "SetDerbyConfig",
        "reader 009ee190; handler 009f39b0",
    ),
    spec(
        20,
        PacketDirection::ServerToClient,
        "AnnouncerMessage",
        "reader 009eeeb0; handler 009f39b0",
    ),
];

const fn spec(
    subtype: u16,
    direction: PacketDirection,
    packet_class: &'static str,
    client_evidence: &'static str,
) -> SubtypeSpec {
    SubtypeSpec {
        subtype,
        direction,
        packet_class,
        client_evidence,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DerbyError {
    TooShort,
    WrongOpcode(u16),
    UnknownSubtypeLength { subtype: u16, length: usize },
    TrailingBytes,
    InvalidField(&'static str),
    InvalidPhase,
    InvalidIdentity,
}

/// (R) rc-0137: a human's hit report is judged against the server's pose of the car it hit, but the
/// client drew that car where its relayed pose put it, 99-174 ms behind (1.3-2.3 m at the NPCs'
/// 13 m/s, run 20261112T020333Z). Real rams the client measured at 5.3 m and 6.1 m were refused at
/// the 5 m contact radius, so a report gets this much more; an NPC's own bump keeps the radius.
const HUMAN_REPORT_SLACK: f32 = 1.5;

/// (R) Wildwood run 20261201T035927Z had a 340 ms AI step and a 357 ms old relayed sample
/// at missed contacts. Cap their use at 400 ms rather than expanding the radius of every car.
const NPC_CONTACT_WINDOW_MS: u64 = 400;

// 00feaa30 clamps physics+0x114 to this float (DAT_017ec67c); 00c5f7c0 fills it on reset.
const BOOST_CAPACITY: f32 = 100.0;

#[derive(Clone, Copy)]
struct NpcMotor {
    boost_accel: f32,
    refill: f32,
    drain: f32,
}

impl NpcMotor {
    // Retail slot 1; also the driving policy for legacy rows with an opaque/non-native car.
    const STANDARD: Self = Self { boost_accel: 27_500.0 / 400.0, refill: 5.0, drain: 65.0 };

    // Follow ReadVehicleDefinition (009d7b50) through the energy fields. Config offsets
    // are NOT wire offsets: each car has its own variable-length livery, parts and curves.
    fn from_definition(definition: &[u8]) -> Option<Self> {
        let mut r = Reader::new(definition);
        let counted = |r: &mut Reader<'_>, stride: usize| {
            let n = r.u32().ok()? as usize;
            r.bytes(n.checked_mul(stride)?).ok()?;
            Some(())
        };
        counted(&mut r, 1)?; // collision asset
        let mass = f32::from_bits(r.u32().ok()?);
        r.bytes(28).ok()?; // two float3s and the appearance id
        for _ in 0..3 { counted(&mut r, 1)?; }
        for _ in 0..6 { // 009d65e0: six lists of part asset names
            for _ in 0..r.u32().ok()? { counted(&mut r, 1)?; }
        }
        for _ in 0..13 { counted(&mut r, 1)?; }
        r.bytes(15 * 4).ok()?;
        counted(&mut r, 4)?;
        counted(&mut r, 1)?;
        r.bytes(6 * 4).ok()?;
        counted(&mut r, 4)?;
        for _ in 0..3 { counted(&mut r, 1)?; }
        r.bytes(24 * 4).ok()?;
        counted(&mut r, 72)?; // 009d5b10: two words and a matrix
        counted(&mut r, 1)?;
        r.bytes(9 * 4).ok()?;
        counted(&mut r, 20)?; // 009d5940: key plus four floats
        r.bytes(4).ok()?;
        for stride in [12, 12, 4, 4, 12] { counted(&mut r, stride)?; }
        // Fixed fields from +64c; +6d8 is a one-byte boolean on the wire.
        r.bytes(0x6d8 - 0x64c + 1 + 0x730 - 0x6dc).ok()?;
        let force = f32::from_bits(r.u32().ok()?); // +730 applied along the chassis by 00feaa30
        r.bytes(12).ok()?;
        let [refill, drain] = r.words().ok()?.map(f32::from_bits); // +740/+744, units per second
        let boost_accel = force / mass;
        (mass > 0.0 && [boost_accel, refill, drain].iter().all(|v| v.is_finite() && *v > 0.0))
            .then_some(Self { boost_accel, refill, drain })
    }
}

/// A driver key the session checked a moment earlier is missing: refuse rather than panic.
const UNKNOWN_DRIVER: DerbyError = DerbyError::InvalidField("unknown driver");

impl fmt::Display for DerbyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => f.write_str("Demo Derby packet is truncated"),
            Self::WrongOpcode(opcode) => write!(f, "inner opcode {opcode} is not Demo Derby"),
            Self::UnknownSubtypeLength { subtype, length } => {
                write!(
                    f,
                    "Demo Derby subtype {subtype} has invalid body length {length}"
                )
            }
            Self::TrailingBytes => f.write_str("Demo Derby packet has trailing bytes"),
            Self::InvalidField(field) => write!(f, "invalid Demo Derby field: {field}"),
            Self::InvalidPhase => f.write_str("Demo Derby operation is invalid in this phase"),
            Self::InvalidIdentity => f.write_str("Demo Derby identity does not match the session"),
        }
    }
}

impl std::error::Error for DerbyError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum PickupKind {
    Health = 1,
    Boost = 2,
    Shield = 3,
    AttackUp = 4,
    Ultimate = 5,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VehicleCreate {
    pub key: ParticipantKey,
    pub name: Vec<u8>,
    /// Complete variable-length ReadVehicleDefinition bytes; its interior remains opaque.
    pub definition: Vec<u8>,
    /// Four float4 blocks read by 009f3800. Their meanings are unknown.
    pub start_transform_bits: [u32; 16],
    pub unknown_flag: bool,
    pub unknown_value_bits: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehiclePose {
    pub key: ParticipantKey,
    /// The reader at 009ef5e0 consumes the vehicle's 4x4 block.
    pub transform_bits: [u32; 16],
    /// Two float4 values; 00c546a0 and 00c546e0 are not semantically named.
    pub vector_a_bits: [u32; 4],
    pub vector_b_bits: [u32; 4],
    pub controls_bits: [u32; 3],
    /// Four bytes; the fourth requests boost on the remote vehicle (physics +0x64).
    pub flags: [u8; 4],
    /// Client-side 64-bit value; time-versus-sequence meaning remains unknown.
    pub sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleState {
    pub key: ParticipantKey,
    /// Client displays this as health; semantic identification is a strong pseudocode inference.
    pub health: u32,
    /// Confirmed consumer: score field in the HUD and results list.
    pub score: u32,
    /// Knock-outs made, then times knocked out (live capture: the human's final 34/11 reads
    /// score 6, [3, 1], as the match it played).
    pub knockouts: [u32; 2],
    /// Client result damage is raw field E minus raw field F. Mapping these to dealt/received is R.
    pub damage_dealt: u32,
    pub damage_received: u32,
    /// Client turns each byte into a boolean and passes three effect slots to 00fe9650.
    pub flags: [u8; 3],
    /// Four checked float fields with unknown meaning.
    pub unknown_floats_bits: [u32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerbyConfig {
    pub value_a_bits: u32,
    pub value_b: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerbyPickup {
    pub id: u32,
    pub definition_id: u32,
    pub kind: PickupKind,
    pub position_bits: [u32; 4],
    pub unknown_floats_bits: [u32; 2],
    /// Reader consumes three floats; their client-side meanings are not recovered.
    pub response_parameters_bits: [u32; 3],
}

impl DerbyPickup {
    fn position(&self) -> [f32; 3] {
        std::array::from_fn(|k| f32::from_bits(self.position_bits[k]))
    }
}

/// (R) When power-ups appear. The capture has nothing on the floor at the start, the first 12.4 s
/// after Go, then more a few seconds apart, and a spot's pickup back after it is taken.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PickupSchedule {
    pub first_ms: u64,
    /// Between one spot's first appearance and the next's.
    pub gap_ms: u64,
    /// From a pickup being taken to its spot filling again.
    pub respawn_ms: u64,
    /// What a spot holds next, by pickup id, in turn; a spot not listed keeps its pickup.
    #[serde(default)]
    pub turns: BTreeMap<u32, Vec<PickupTurn>>,
}

/// One turn of a spot: a different pickup at the same place (capture: spot 2 held 469, then 943).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PickupTurn {
    pub definition_id: u32,
    pub kind: PickupKind,
    pub unknown_floats_bits: [u32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DerbyPickupBody {
    pub id: u32,
    pub definition_id: u32,
    pub position_bits: [u32; 4],
    pub unknown_floats_bits: [u32; 2],
}

fn pickup_body(pickup: &DerbyPickup) -> DerbyPickupBody {
    DerbyPickupBody {
        id: pickup.id,
        definition_id: pickup.definition_id,
        position_bits: pickup.position_bits,
        unknown_floats_bits: pickup.unknown_floats_bits,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleHitReport {
    /// Sender writes its local vehicle key first and the contacted key second.
    pub reporter: ParticipantKey,
    pub other: ParticipantKey,
    pub impact_bits: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DerbyMessage {
    GameState(i32),
    PlayerPhase {
        key: ParticipantKey,
        phase: i32,
    },
    PlayerCount(i32),
    NpcCount(i32),
    VehiclePose(VehiclePose),
    RegisterPlayer {
        key: ParticipantKey,
        unknown_key: u64,
    },
    CountdownStatus {
        key: ParticipantKey,
        count: u32,
    },
    DestroyVehicle(ParticipantKey),
    KickVehicle(ParticipantKey),
    CreateVehicle(VehicleCreate),
    VehicleState(VehicleState),
    CreatePickup(DerbyPickupBody),
    DestroyPickup(u32),
    PickupHitRequest {
        key: ParticipantKey,
        position_bits: [u32; 4],
    },
    PickupHitResponse {
        key: ParticipantKey,
        kind: u32,
        parameters_bits: [u32; 3],
    },
    VehicleHit(VehicleHitReport),
    ItemExpired(u32),
    ResetVehicle(ParticipantKey),
    SetConfig(DerbyConfig),
    Announcer {
        kind: u32,
        sub_kind: u32,
        first: ParticipantKey,
        second: ParticipantKey,
    },
    Unknown {
        subtype: u16,
        body: Vec<u8>,
    },
}

impl DerbyMessage {
    pub fn subtype(&self) -> u16 {
        match self {
            Self::GameState(_) => 1,
            Self::PlayerPhase { .. } => 2,
            Self::PlayerCount(_) => 3,
            Self::NpcCount(_) => 4,
            Self::VehiclePose(_) => 5,
            Self::RegisterPlayer { .. } => 6,
            Self::CountdownStatus { .. } => 7,
            Self::DestroyVehicle(_) => 8,
            Self::KickVehicle(_) => 9,
            Self::CreateVehicle(_) => 10,
            Self::VehicleState(_) => 11,
            Self::CreatePickup(_) => 12,
            Self::DestroyPickup(_) => 13,
            Self::PickupHitRequest { .. } => 14,
            Self::PickupHitResponse { .. } => 15,
            Self::VehicleHit(_) => 16,
            Self::ItemExpired(_) => 17,
            Self::ResetVehicle(_) => 18,
            Self::SetConfig(_) => 19,
            Self::Announcer { .. } => 20,
            Self::Unknown { subtype, .. } => *subtype,
        }
    }

    fn write_body(&self, out: &mut Vec<u8>) -> Result<(), DerbyError> {
        match self {
            Self::GameState(value) | Self::PlayerCount(value) | Self::NpcCount(value) => {
                put_i32(out, *value)
            }
            Self::PlayerPhase { key, phase } => {
                put_key(out, *key);
                put_i32(out, *phase);
            }
            Self::VehiclePose(pose) => {
                put_key(out, pose.key);
                put_words(out, &pose.transform_bits);
                put_words(out, &pose.vector_a_bits);
                put_words(out, &pose.vector_b_bits);
                put_words(out, &pose.controls_bits);
                out.extend(pose.flags);
                put_u64(out, pose.sequence);
            }
            Self::RegisterPlayer { key, unknown_key } => {
                put_key(out, *key);
                put_u64(out, *unknown_key);
            }
            Self::CountdownStatus { key, count } => {
                put_key(out, *key);
                put_u32(out, *count);
            }
            Self::DestroyVehicle(key) | Self::KickVehicle(key) | Self::ResetVehicle(key) => {
                put_key(out, *key)
            }
            Self::CreateVehicle(vehicle) => {
                if vehicle.name.len() > MAX_OPAQUE_BYTES
                    || vehicle.definition.len() > MAX_OPAQUE_BYTES
                {
                    return Err(DerbyError::InvalidField("vehicle create blob"));
                }
                put_key(out, vehicle.key);
                put_i32(
                    out,
                    i32::try_from(vehicle.name.len())
                        .map_err(|_| DerbyError::InvalidField("vehicle name length"))?,
                );
                out.extend(&vehicle.name);
                out.extend(&vehicle.definition);
                put_words(out, &vehicle.start_transform_bits);
                out.push(u8::from(vehicle.unknown_flag));
                put_u32(out, vehicle.unknown_value_bits);
            }
            Self::VehicleState(state) => {
                put_key(out, state.key);
                put_u32(out, state.health);
                put_u32(out, state.score);
                put_words(out, &state.knockouts);
                put_u32(out, state.damage_dealt);
                put_u32(out, state.damage_received);
                out.extend(state.flags);
                put_words(out, &state.unknown_floats_bits);
            }
            Self::CreatePickup(pickup) => {
                put_u32(out, pickup.id);
                put_u32(out, pickup.definition_id);
                put_words(out, &pickup.position_bits);
                put_words(out, &pickup.unknown_floats_bits);
            }
            Self::DestroyPickup(id) | Self::ItemExpired(id) => put_u32(out, *id),
            Self::PickupHitRequest { key, position_bits } => {
                put_key(out, *key);
                put_words(out, position_bits);
            }
            Self::PickupHitResponse {
                key,
                kind,
                parameters_bits,
            } => {
                put_key(out, *key);
                put_u32(out, *kind);
                put_words(out, parameters_bits);
            }
            Self::VehicleHit(report) => {
                put_key(out, report.reporter);
                put_key(out, report.other);
                put_u32(out, report.impact_bits);
            }
            Self::SetConfig(config) => {
                put_u32(out, config.value_a_bits);
                put_u32(out, config.value_b);
            }
            Self::Announcer {
                kind,
                sub_kind,
                first,
                second,
            } => {
                put_u32(out, *kind);
                put_u32(out, *sub_kind);
                put_key(out, *first);
                put_key(out, *second);
            }
            Self::Unknown { subtype, body } => {
                if SUBTYPE_SPECS.iter().any(|spec| spec.subtype == *subtype)
                    || body.len() > MAX_OPAQUE_BYTES
                {
                    return Err(DerbyError::InvalidField("unknown subtype"));
                }
                out.extend(body);
            }
        }
        Ok(())
    }
}

/// Encode one inner message: u16 opcode 34, u16 subtype, then the exact client-reader body.
/// The outer SOE tunnel is owned by the transport layer.
pub fn encode_inner(message: &DerbyMessage) -> Result<Vec<u8>, DerbyError> {
    let mut body = Vec::new();
    message.write_body(&mut body)?;
    let mut packet = Vec::with_capacity(4 + body.len());
    put_u16(&mut packet, DEMO_DERBY_INNER_OPCODE);
    put_u16(&mut packet, message.subtype());
    packet.extend(body);
    Ok(packet)
}

/// Decode all twenty client packet classes. Unknown subtype numbers remain byte-preserved;
/// known-but-truncated bodies fail rather than borrowing capture lengths.
pub fn decode_inner(packet: &[u8]) -> Result<DerbyMessage, DerbyError> {
    if packet.len() < 4 {
        return Err(DerbyError::TooShort);
    }
    let opcode = u16::from_le_bytes([packet[0], packet[1]]);
    if opcode != DEMO_DERBY_INNER_OPCODE {
        return Err(DerbyError::WrongOpcode(opcode));
    }
    let subtype = u16::from_le_bytes([packet[2], packet[3]]);
    let mut reader = Reader::new(&packet[4..]);
    let message = match subtype {
        1 => DerbyMessage::GameState(reader.i32()?),
        2 => DerbyMessage::PlayerPhase {
            key: reader.key()?,
            phase: reader.i32()?,
        },
        3 => DerbyMessage::PlayerCount(reader.i32()?),
        4 => DerbyMessage::NpcCount(reader.i32()?),
        5 => DerbyMessage::VehiclePose(VehiclePose {
            key: reader.key()?,
            transform_bits: reader.words()?,
            vector_a_bits: reader.words()?,
            vector_b_bits: reader.words()?,
            controls_bits: reader.words()?,
            flags: reader.array()?,
            sequence: reader.u64()?,
        }),
        6 => DerbyMessage::RegisterPlayer {
            key: reader.key()?,
            unknown_key: reader.u64()?,
        },
        7 => DerbyMessage::CountdownStatus {
            key: reader.key()?,
            count: reader.u32()?,
        },
        8 => DerbyMessage::DestroyVehicle(reader.key()?),
        9 => DerbyMessage::KickVehicle(reader.key()?),
        10 => {
            let key = reader.key()?;
            let name_len = reader.i32()?;
            if name_len < 0 || name_len as usize > MAX_OPAQUE_BYTES {
                return Err(DerbyError::InvalidField("vehicle name length"));
            }
            let name = reader.bytes(name_len as usize)?.to_vec();
            if reader.remaining() < CREATE_VEHICLE_TAIL_LEN {
                return Err(DerbyError::UnknownSubtypeLength {
                    subtype,
                    length: packet.len() - 4,
                });
            }
            let definition = reader
                .bytes(reader.remaining() - CREATE_VEHICLE_TAIL_LEN)?
                .to_vec();
            DerbyMessage::CreateVehicle(VehicleCreate {
                key,
                name,
                definition,
                start_transform_bits: reader.words()?,
                unknown_flag: reader.u8()? != 0,
                unknown_value_bits: reader.u32()?,
            })
        }
        11 => DerbyMessage::VehicleState(VehicleState {
            key: reader.key()?,
            health: reader.u32()?,
            score: reader.u32()?,
            knockouts: reader.words()?,
            damage_dealt: reader.u32()?,
            damage_received: reader.u32()?,
            flags: reader.array()?,
            unknown_floats_bits: reader.words()?,
        }),
        12 => DerbyMessage::CreatePickup(DerbyPickupBody {
            id: reader.u32()?,
            definition_id: reader.u32()?,
            position_bits: reader.words()?,
            unknown_floats_bits: reader.words()?,
        }),
        13 => DerbyMessage::DestroyPickup(reader.u32()?),
        14 => DerbyMessage::PickupHitRequest {
            key: reader.key()?,
            position_bits: reader.words()?,
        },
        15 => DerbyMessage::PickupHitResponse {
            key: reader.key()?,
            kind: reader.u32()?,
            parameters_bits: reader.words()?,
        },
        16 => DerbyMessage::VehicleHit(VehicleHitReport {
            reporter: reader.key()?,
            other: reader.key()?,
            impact_bits: reader.u32()?,
        }),
        17 => DerbyMessage::ItemExpired(reader.u32()?),
        18 => DerbyMessage::ResetVehicle(reader.key()?),
        19 => DerbyMessage::SetConfig(DerbyConfig {
            value_a_bits: reader.u32()?,
            value_b: reader.u32()?,
        }),
        20 => DerbyMessage::Announcer {
            kind: reader.u32()?,
            sub_kind: reader.u32()?,
            first: reader.key()?,
            second: reader.key()?,
        },
        _ => {
            return Ok(DerbyMessage::Unknown {
                subtype,
                body: reader.remaining_bytes().to_vec(),
            });
        }
    };
    reader.finish(subtype, packet.len() - 4)?;
    Ok(message)
}

/// L959: an AI car's driver as the client knows it: an NPC with this name and body, added before the
/// car (the live server sent a 35/2 AddNpc with the car's key before each AI 34/10; the 34/10 handler
/// names the car from that entity, `FUN_009f39b0` case 10, so without it the results and kill feed
/// show blank names).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerbyDriver {
    pub name_string_id: i32,
    pub model_id: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerbyVehicleTemplate {
    pub name: Vec<u8>,
    /// Serialized ReadVehicleDefinition bytes; content owns the still-opaque client schema.
    pub definition: Vec<u8>,
    pub start_transform_bits: [u32; 16],
    pub unknown_flag: bool,
    pub unknown_value_bits: u32,
}

impl DerbyVehicleTemplate {
    fn grid_pose(&self, key: ParticipantKey, sequence: u64) -> VehiclePose {
        VehiclePose {
            key,
            transform_bits: self.start_transform_bits,
            vector_a_bits: [0; 4],
            vector_b_bits: [0; 4],
            controls_bits: [0; 3],
            flags: [0; 4],
            sequence,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerbyRules {
    /// All numeric combat and scheduling values here are reconstructed policy (R).
    pub max_drivers: usize,
    pub start_health: u32,
    pub contact_damage_per_unit: f32,
    /// Rear/side damage ratio; front uses its reciprocal. One disables panel differences.
    #[serde(default = "default_panel_ratio")]
    pub panel_ratio: f32,
    pub contact_cooldown_ms: u64,
    /// Maximum centre-to-centre distance for a reported vehicle contact (R).
    #[serde(default = "default_contact_radius_m")]
    pub contact_radius_m: f32,
    /// Largest reportable impact; larger values are not plausible contacts (R).
    #[serde(default = "default_max_impact")]
    pub max_impact: f32,
    /// A contact needs both drivers' latest poses to be this recent (R).
    #[serde(default = "default_max_pose_age_ms")]
    pub max_pose_age_ms: u64,
    /// Hard ceiling on one contact's resolved damage (R).
    #[serde(default = "default_max_damage_per_contact")]
    pub max_damage_per_contact: u32,
    /// An offered game that the client never starts is retired after this delay (R).
    #[serde(default = "default_lobby_timeout_ms")]
    pub lobby_timeout_ms: u64,
    pub pickup_radius: f32,
    pub health_pickup: u32,
    /// Absolute charge on Boost Overload (34/15 sets the native meter; it does not add).
    pub boost_pickup: f32,
    pub shield_duration_ms: u64,
    pub attack_duration_ms: u64,
    pub ultimate_duration_ms: u64,
    pub attack_multiplier: f32,
    pub ultimate_multiplier: f32,
    /// Total knockout delay, including the native reset animation. A human also waits out the HUD.
    pub respawn_delay_ms: u64,
    pub results_duration_ms: u64,
    pub knockout_points: u32,
    pub leader_knockout_points: u32,
    pub knockout_point_loss: u32,
    pub score_target: Option<u32>,
    pub time_limit_ms: Option<u64>,
    /// Client reads one float and one dword at 009ee190; meanings are unknown.
    pub config: DerbyConfig,
}

fn default_panel_ratio() -> f32 {
    2.0
}

fn default_contact_radius_m() -> f32 {
    5.0
}

/// Above the largest retail report seen (17,281); `derby_entry.json` sets the same.
fn default_max_impact() -> f32 {
    20_000.0
}

fn default_max_pose_age_ms() -> u64 {
    5_000
}

fn default_max_damage_per_contact() -> u32 {
    100
}

fn default_lobby_timeout_ms() -> u64 {
    120_000
}

impl Default for DerbyRules {
    fn default() -> Self {
        Self {
            max_drivers: MAX_DERBY_DRIVERS,
            start_health: 100,
            contact_damage_per_unit: 1.0,
            panel_ratio: default_panel_ratio(),
            contact_cooldown_ms: 500,
            contact_radius_m: default_contact_radius_m(),
            max_impact: default_max_impact(),
            max_pose_age_ms: default_max_pose_age_ms(),
            max_damage_per_contact: default_max_damage_per_contact(),
            lobby_timeout_ms: default_lobby_timeout_ms(),
            pickup_radius: 3.0,
            health_pickup: 25,
            boost_pickup: BOOST_CAPACITY,
            shield_duration_ms: 5_000,
            attack_duration_ms: 5_000,
            ultimate_duration_ms: 5_000,
            attack_multiplier: 2.0,
            ultimate_multiplier: 2.0,
            respawn_delay_ms: RECOVERY_HUD_MS,
            results_duration_ms: 10_000,
            knockout_points: 2,
            leader_knockout_points: 3,
            knockout_point_loss: 1,
            score_target: None,
            time_limit_ms: None,
            config: DerbyConfig {
                value_a_bits: 0,
                value_b: 0,
            },
        }
    }
}

/// (R) A row's goal: what this driver's finished match must show for the row to count as won
/// (`DerbyParticipantResult::won`, the quest credit). Every unset bound is free; an empty goal is
/// always met, so free play and the tutorials credit on finishing. The bounds are the fanbyte
/// minigame pages' goals and the client's goal strings (`opus/minigames/derby.md`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DerbyGoal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_placement: Option<u8>,
    /// Knock-outs made, any driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_knockouts: Option<u32>,
    /// Times knocked out, at most (0 is "don't get knocked out").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_knockouts_taken: Option<u32>,
    /// Knock-outs of each named AI driver (`DerbyDriver::name_string_id`), this many each.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub named_knockouts: BTreeMap<i32, u32>,
    /// Power-ups taken, this many of each kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pickups: BTreeMap<PickupKind, u32>,
}

impl DerbyGoal {
    /// No bound at all: the match counts as won on finishing.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Content bounds: positive counts, a placement a results list can hold, real name ids.
    pub fn is_valid(&self) -> bool {
        self.min_score.is_none_or(|score| (1..=1_000_000).contains(&score))
            && self
                .max_placement
                .is_none_or(|place| (1..=MAX_DERBY_DRIVERS as u8).contains(&place))
            && self.min_knockouts.is_none_or(|count| (1..=10_000).contains(&count))
            && self.max_knockouts_taken.is_none_or(|count| count <= 10_000)
            && self
                .named_knockouts
                .iter()
                .all(|(name, count)| *name > 0 && (1..=10_000).contains(count))
            && self.pickups.values().all(|count| (1..=10_000).contains(count))
    }

    /// Whether `state`, placed `placement` in the results, meets every bound.
    pub fn met(&self, state: &DerbyDriverState, placement: u8) -> bool {
        self.min_score.is_none_or(|min| state.score >= min)
            && self.max_placement.is_none_or(|max| placement <= max)
            && self.min_knockouts.is_none_or(|min| state.knockouts_made >= min)
            && self
                .max_knockouts_taken
                .is_none_or(|max| state.knockouts_taken <= max)
            && self.named_knockouts.iter().all(|(name, count)| {
                state.named_knockouts.get(name).is_some_and(|made| made >= count)
            })
            && self.pickups.iter().all(|(kind, count)| {
                state.pickups_taken.get(kind).is_some_and(|taken| taken >= count)
            })
    }
}

/// (R) The local road surface seen by Derby cars, including placed arena geometry.
/// Samples are absolute chassis heights (not terrain elevations), in rows along Z, then X.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrivingSurface {
    pub origin_xz: [f32; 2],
    pub cell_m: f32,
    pub columns: usize,
    pub chassis_y: Vec<f32>,
    /// Optional open XZ polylines at bumper height. Repeat the first point only for a closed rail.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub barriers: Vec<Vec<[f32; 2]>>,
    /// Optional bounded surveys for curved roads finer than one base grid cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub banks: Vec<DrivingBank>,
}

impl DrivingSurface {
    pub fn is_valid(&self) -> bool {
        let n = self.chassis_y.len();
        self.columns >= 2 && n <= 1_048_576 && n / self.columns >= 2 && n % self.columns == 0
            && (0.01..=1_000.0).contains(&self.cell_m)
            && self.origin_xz.iter().chain(&self.chassis_y).all(|v| v.abs() <= 1_000_000.0)
            && barriers::valid(&self.barriers)
            && self.banks.len() <= 16 && self.banks.iter().all(DrivingBank::valid)
    }

    fn sample(&self, at: [f32; 3]) -> (f32, [f32; 2]) {
        self.bank_sample(at).unwrap_or_else(|| self.grid_sample(at))
    }

    /// Bilinear base height and grade, holding the nearest edge outside the grid.
    fn grid_sample(&self, [x, _, z]: [f32; 3]) -> (f32, [f32; 2]) {
        let axis = |v, origin, count: usize| {
            let t: f32 = (v - origin) / self.cell_m;
            let edge = (count - 1) as f32;
            let clamped = t.clamp(0.0, edge);
            let i = (clamped as usize).min(count - 2);
            (i, clamped - i as f32, (0.0..=edge).contains(&t))
        };
        let (col, tx, on_x) = axis(x, self.origin_xz[0], self.columns);
        let (row, tz, on_z) = axis(z, self.origin_xz[1], self.chassis_y.len() / self.columns);
        let i = row * self.columns + col;
        let [a, b, c, d] = [i, i + 1, i + self.columns, i + self.columns + 1]
            .map(|j| self.chassis_y[j]);
        let near = a + (b - a) * tx;
        let far = c + (d - c) * tx;
        let dx = if on_x { ((b - a) * (1.0 - tz) + (d - c) * tz) / self.cell_m } else { 0.0 };
        let dz = if on_z { (far - near) / self.cell_m } else { 0.0 };
        (near + (far - near) * tz, [dx, dz])
    }
}

/// Reconstructed, opt-in reactions for a hosted difficulty. Zero preserves legacy driving.
#[derive(Deserialize, Default, Debug, Clone, Copy, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct DerbyTactics {
    pub reaction_window_ms: u16,
    pub dodge_cooldown_ms: u16,
    pub jump_mps: f32,
    pub flankers: u8,
    pub podium_pressure_pct: u8,
    pub repair_seek_health_pct: u8,
}

/// (R) Server-driven Derby opponents: the original server AI is unknown. An authored car
/// starts at its own grid slot; a missing slot uses the ring. Cars seek other living drivers,
/// keeping room for each other and releasing after contact. Without this they remain inert.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpcDriving {
    /// Movement step and pose broadcast period.
    pub pose_interval_ms: u64,
    pub speed_mps: f32,
    /// Maximum chassis yaw per second, including changes of opponent and avoidance.
    #[serde(default = "default_turn_rate_deg_s")]
    pub turn_rate_deg_s: f32,
    /// Ring radius around the first human pose where the NPCs appear.
    pub spawn_radius_m: f32,
    /// Impact for closing on a stationary car at cruise speed, before damage modifiers (R).
    /// Head-on or boosted closure can supply up to four times this impulse.
    pub bump_impact: f32,
    /// Minimum time between two bumps by the same NPC.
    pub bump_interval_ms: u64,
    /// Maximum opponents assigned to distinct human drivers. Remaining rivals fight each other.
    #[serde(default = "default_human_chasers")]
    pub human_chasers: usize,
}

fn default_turn_rate_deg_s() -> f32 {
    90.0 // (R) A quarter-turn in a second, within the observed moving human car's yaw rates.
}

fn default_human_chasers() -> usize {
    1
}

impl NpcDriving {
    pub fn is_valid(&self, rules: &DerbyRules) -> bool {
        (20..=5_000).contains(&self.pose_interval_ms)
            && self.speed_mps.is_finite()
            && (0.0..=100.0).contains(&self.speed_mps)
            && (1.0..=360.0).contains(&self.turn_rate_deg_s)
            && self.spawn_radius_m.is_finite()
            && (0.0..=1_000.0).contains(&self.spawn_radius_m)
            && self.bump_impact.is_finite()
            && self.bump_impact > 0.0
            && self.bump_impact <= rules.max_impact
            && (100..=60_000).contains(&self.bump_interval_ms)
            && self.human_chasers <= MAX_DERBY_DRIVERS
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DerbyPhase {
    Lobby,
    Starting,
    WaitingForState(i32),
    Countdown,
    Running,
    Results,
    CloseEnabled,
    Closed,
    Aborted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerbyAction {
    /// Participant keys are authenticated human recipients; bots have no network session.
    pub recipients: Vec<ParticipantKey>,
    pub packet: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerbyDriverState {
    pub key: ParticipantKey,
    pub human: bool,
    pub connected: bool,
    pub health: u32,
    pub score: u32,
    pub damage_dealt: u32,
    pub damage_received: u32,
    /// How many drivers this one knocked out in this match (the first 34/11 knock-out word).
    pub knockouts_made: u32,
    /// (R) T787: how many times a contact reduced this driver to zero health in this match (the
    /// second 34/11 knock-out word); a quest `no_knockout` bound reads it.
    pub knockouts_taken: u32,
    pub boost: f32,
    pub shield_until_ms: Option<u64>,
    pub attack_until_ms: Option<u64>,
    pub ultimate_until_ms: Option<u64>,
    /// (R) Knock-outs this driver made of each named AI driver, by `name_string_id`.
    pub named_knockouts: BTreeMap<i32, u32>,
    /// (R) Power-ups this driver took, by kind.
    pub pickups_taken: BTreeMap<PickupKind, u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DerbyParticipantResult {
    pub score: u32,
    /// (R) T787: the Results ordering by score; equal scores share the better rank.
    pub placement: u8,
    /// Any contact reduced this driver to zero health during the match.
    pub knocked_out: bool,
    /// (R) The row's goal was met (an empty goal always is): the quest credit.
    pub won: bool,
}

impl DerbyParticipantResult {
    /// (R) T787: the quest result this participant's finished match reports. A derby
    /// has no finish-time fact; the score is omitted when it is outside the minigame
    /// sanity bound (a settled match must not fail its quest event), and only this
    /// participant's own knock-out counts.
    pub fn quest_result(self) -> crate::quest_engine::MinigameResult {
        crate::quest_engine::MinigameResult {
            won: self.won,
            elapsed_seconds: None,
            score: Some(self.score).filter(|score| *score <= crate::content::MAX_MINIGAME_SCORE),
            placement: Some(self.placement),
            knocked_out: self.knocked_out,
        }
    }
}

#[derive(Clone, Copy)]
enum Recovery {
    ResetAt(u64),
    ReleaseAt(u64),
    AwaitingGridPoseUntil(u64),
}

/// (R) Navigation only. Neither a predicted intercept nor an escape waypoint is a hitbox.
#[derive(Clone, Copy, Default)]
enum DrivingLine {
    #[default]
    New,
    Chase { entry: [f32; 3], mark: [f32; 3], gap: f32, aim: f32, stalled_ms: u64 },
    Exit { origin: [f32; 3], bearing: f32, reverse: bool, side: f32, progress: f32, error: f32,
        stalled_ms: u64, remaining_ms: u64 },
}

impl DrivingLine {
    fn course(mut self, from: [f32; 3], heading: f32, goal: Option<[f32; 3]>, rival_facing: [f32; 2], tracking: bool,
        contact: Option<[f32; 3]>, fresh: bool, open_lane: bool, speed: f32, radius: f32,
        npc: NpcDriving, step_ms: u64,
    ) -> Self {
        if let Self::Chase { stalled_ms, .. } | Self::Exit { stalled_ms, .. } = &mut self {
            *stalled_ms = stalled_ms.saturating_add(step_ms);
        }
        if let Self::Exit { remaining_ms, .. } = &mut self {
            *remaining_ms = remaining_ms.saturating_sub(step_ms);
            if *remaining_ms == 0 { return Self::New; }
        }
        // Leave room to pull through the lower gears again after reversing.
        let runway = (3.0 * radius).max(2.0 * npc.speed_mps);
        let min_gain = (radius * 0.25).min(npc.speed_mps);
        // Give the wheel time to build and finish a U-turn. A slow-turning row
        // should not abandon a legitimate turn before it can face the other way.
        let patience = (1_000.0 + 180_000.0 / npc.turn_rate_deg_s) as u64;
        let exit = |site: [f32; 3], entry: Option<[f32; 3]>| {
            let (s, c) = heading.sin_cos();
            let away = [from[0] - site[0], from[2] - site[2]];
            // Losing the approach is not a collision. Carry speed out past the
            // rival; only back up when a real chassis still obstructs the nose.
            let reverse = contact.is_some() && tactics::bumper_line(from, [s, c], site, 0.8 * radius);
            let straight = if reverse { heading + std::f32::consts::PI } else { heading };
            let (sx, sz) = straight.sin_cos();
            let [fx, fz] = rival_facing;
            let outward = away[0] * sz - away[1] * sx;
            let side = if contact.is_some() || (fx == 0.0 && fz == 0.0) { outward } else {
                // Bend the outbound leg toward the nearest rear quarter of the rival.
                // Commit the bearing once; a rotating target must not drag us into an orbit.
                let flank = (away[0] * fz - away[1] * fx).signum() * 0.5 * runway;
                let x = -away[0] - fx * runway + fz * flank;
                let z = -away[1] - fz * runway - fx * flank;
                x * sz - z * sx
            }.signum();
            // Prefer ground that this driver already covered on the way in, if
            // returning there clears the contact rather than crossing through it.
            let bearing = entry.and_then(|at| {
                let (dx, dz) = (at[0] - from[0], at[2] - from[2]);
                let back = dx.atan2(dz);
                (dx.hypot(dz) >= radius && dx * away[0] + dz * away[1] > 0.0
                    && (back - straight).cos() > 0.7).then_some(back)
            }).unwrap_or_else(|| if contact.is_some() { straight } else { straight + side * 0.4 });
            Self::Exit { origin: from, bearing, reverse, side, progress: 0.0,
                error: angle_delta(straight, bearing).abs(), stalled_ms: 0, remaining_ms: patience.saturating_mul(2) }
        };
        if let Self::Exit { origin, bearing, reverse, side, progress, error, stalled_ms, remaining_ms } = self {
            let (s, c) = bearing.sin_cos();
            let along = (from[0] - origin[0]) * s + (from[2] - origin[2]) * c;
            if !reverse && open_lane && (!tracking || along >= 2.0 * radius) { return Self::New; }
            let needed = if reverse { 1.5 * radius } else { runway };
            if along < needed {
                let travel_heading = if reverse { heading + std::f32::consts::PI } else { heading };
                let aim = angle_delta(travel_heading, bearing).abs();
                if along >= progress + min_gain || aim + 0.35 < error {
                    return Self::Exit { origin, bearing, reverse, side, progress: progress.max(along),
                        error: aim, stalled_ms: 0, remaining_ms };
                }
                if stalled_ms >= 2_000 {
                    // A blocked retreat does not get another reverse pulse. Drive
                    // out across the failed line. Keep trying successive bearings,
                    // not the same two headings in a corner. After backing out, go on to the
                    // side the chassis got to: for a head-on ram the side chosen at the
                    // impact is a rounding error, and may lead back between the two cars.
                    let across = (from[0] - origin[0]) * c - (from[2] - origin[2]) * s;
                    let side = if reverse && across.abs() > 0.1 * radius { across.signum() } else { side };
                    let bearing = bearing + side * std::f32::consts::FRAC_PI_2;
                    return Self::Exit { origin: from, bearing, reverse: false, side,
                        progress: 0.0, error: angle_delta(heading, bearing).abs(), stalled_ms: 0, remaining_ms };
                }
                return self;
            }
            return Self::New;
        }
        let entry = match self { Self::Chase { entry, .. } => Some(entry), _ => None };
        if let Some(site) = contact { return exit(site, entry); }
        let Some(goal) = goal else { return Self::New };
        let (dx, dz) = (goal[0] - from[0], goal[2] - from[2]);
        let gap = dx.hypot(dz);
        let aim = angle_delta(heading, dx.atan2(dz)).abs();
        if let Self::Chase { entry, mark, gap: before, aim: before_aim, stalled_ms } = self
            && tracking && fresh
        {
            // After closing on a rival, a missed bumper inside the turning circle
            // cannot be reached at this speed. Open the next run in forward gear.
            let turn_radius = speed / npc.turn_rate_deg_s.to_radians();
            if !open_lane && speed >= 0.65 * npc.speed_mps && gap < runway
                && (entry[0] - goal[0]).hypot(entry[2] - goal[2]) > gap + radius
                && gap * gap + 1.6 * radius * turn_radius
                    < 2.0 * turn_radius * gap * aim.sin()
            {
                return exit(goal, None);
            }
            // A genuine U-turn can gain heading well before it gains range.
            if before - gap < min_gain && aim + 0.35 >= before_aim {
                if stalled_ms < patience { return self; }
                // Distinguish an orbit from a straight pursuit at matched speed.
                // The latter still displaces the chassis along the line to its rival.
                let (dx, dz) = (from[0] - mark[0], from[2] - mark[2]);
                let moved = dx.hypot(dz);
                let along = dx * (goal[0] - from[0]) + dz * (goal[2] - from[2]);
                if moved < radius || (!open_lane && gap <= 2.0 * runway && along < 0.5 * moved * gap) {
                    return exit(goal, None);
                }
            }
            return Self::Chase { entry, mark: from, gap, aim, stalled_ms: 0 };
        }
        Self::Chase { entry: from, mark: from, gap, aim, stalled_ms: 0 }
    }
}

#[derive(Clone)]
struct Driver {
    state: DerbyDriverState,
    vehicle: DerbyVehicleTemplate,
    motor: NpcMotor,
    pose: Option<VehiclePose>,
    pose_at_ms: Option<u64>,
    /// Preceding AI position and its server step time. Humans never have one.
    previous_npc_pose: Option<(u64, [f32; 3])>,
    npc_contact_approach: Option<(ParticipantKey, [f32; 3])>,
    /// Authenticated translations over a short baseline, independent of packet velocity.
    human_contact_origin: Option<(u64, [f32; 3])>,
    /// For NPC pursuit only: translation between accepted human poses, in server time.
    human_ram_velocity: [f32; 3],
    npc_target: Option<ParticipantKey>,
    driving_line: DrivingLine,
    shoulder: Option<tactics::Shoulder>,
    /// Signed chassis speed over the bounded simulation step, not wall-clock relay velocity.
    sim_speed: f32,
    /// Heading rate commanded by the wheels; chassis roll also contributes to world angular Y.
    steering_yaw_rate: f32,
    motion: motion::Motion,
    recovery: Option<Recovery>,
}

impl Driver {
    fn driving_velocity(&self) -> [f32; 3] {
        if self.state.human { self.human_ram_velocity } else {
            self.pose.map_or([0.0; 3], |p|
                [p.vector_a_bits[0], p.vector_a_bits[1], p.vector_a_bits[2]].map(f32::from_bits))
        }
    }

    fn facing_xz(&self) -> [f32; 2] {
        let Some(p) = self.pose else { return [0.0; 2] };
        let (x, z) = (f32::from_bits(p.transform_bits[8]), f32::from_bits(p.transform_bits[10]));
        let length = x.hypot(z);
        if length > 0.001 { [x / length, z / length] } else { [0.0; 2] }
    }

    fn report_motion(&self) -> Option<([f32; 3], [f32; 3])> {
        let (at, from) = self.human_contact_origin?;
        let dt = self.pose_at_ms?.checked_sub(at)?;
        if dt == 0 || dt > NPC_CONTACT_WINDOW_MS { return None; }
        Some((from, velocity(from, pose_position(self.pose.as_ref()?)?, dt)))
    }

    /// Sample one real AI step as the client could render it. Never move a reported human pose,
    /// use a client timestamp, or project farther than the last step or one contact radius.
    fn near_npc_sample(
        &self,
        point: [f32; 3],
        (at, current): (u64, [f32; 3]),
        now: u64,
        rules: &DerbyRules,
        last_contact: Option<u64>,
    ) -> bool {
        let Some((before, previous)) = self.previous_npc_pose else { return false };
        let Some(step) = at.checked_sub(before) else { return false };
        let window = rules.max_pose_age_ms.min(NPC_CONTACT_WINDOW_MS);
        let age = now - at;
        if age > window || step == 0 || step > window
            || distance_squared(previous, current) > rules.contact_radius_m.powi(2)
        {
            return false;
        }
        let reach2 = (rules.contact_radius_m * HUMAN_REPORT_SLACK).powi(2);
        if now - before <= window && distance_squared(point, previous) <= reach2 {
            return true;
        }
        // Either side of a ram can reverse. Do not project through that change of
        // direction, or extrapolate an unobserved climb beyond the last sampled ground.
        if last_contact.is_some_and(|time| time >= at) {
            return false;
        }
        let fraction = age.min(step) as f32 / step as f32;
        let projected = [
            current[0] + (current[0] - previous[0]) * fraction,
            current[1],
            current[2] + (current[2] - previous[2]) * fraction,
        ];
        distance_squared(point, projected) <= reach2
    }
}

#[derive(Clone)]
pub struct DerbyService {
    instance_id: i32,
    game_id: i32,
    /// The row's MiniGameData name, shown on the offer and the results.
    name_id: i32,
    pub(crate) panel_image_id: i32,
    rules: DerbyRules,
    phase: DerbyPhase,
    drivers: BTreeMap<ParticipantKey, Driver>,
    humans: BTreeSet<ParticipantKey>,
    registered: BTreeSet<ParticipantKey>,
    phase_acks: BTreeSet<ParticipantKey>,
    countdown_acks: BTreeSet<ParticipantKey>,
    countdown_value: u32,
    pickups: BTreeMap<u32, DerbyPickup>,
    pickup_schedule: Option<PickupSchedule>,
    /// Pickups off the floor until their time: the time, then the pickup.
    pickups_due: BTreeMap<u32, (u64, DerbyPickup)>,
    /// Last paid impact, and last continuous touching step, per unordered pair.
    contact_times: BTreeMap<(ParticipantKey, ParticipantKey), (u64, Option<u64>)>,
    /// Last observed entry into the solid bumper (not the wider scoring envelope).
    solid_times: BTreeMap<(ParticipantKey, ParticipantKey), u64>,
    started_at_ms: Option<u64>,
    results_until_ms: Option<u64>,
    lobby_deadline_ms: Option<u64>,
    closed: BTreeSet<ParticipantKey>,
    /// L958: the race was ended by its player's quit; it is not a completion.
    forfeited: bool,
    npc_driving: Option<NpcDriving>,
    npc_stepped_ms: Option<u64>,
    npc_bumped_ms: BTreeMap<ParticipantKey, u64>,
    /// Last physical contact (including being hit), independent of the attacker's damage timer.
    npc_contacts: BTreeMap<ParticipantKey, (u64, ParticipantKey, [f32; 3])>,
    driving_surface: Option<Arc<DrivingSurface>>,
    pub(crate) aggression_pct: u8,
    pub(crate) tactics: DerbyTactics,
    pub(crate) climb_boost_grade_pct: u8,
    pub(crate) climb_max_grade_pct: u8,
    /// L931: the AI cars by slot (body and start transform); a slot past the end reuses the
    /// human's template.
    npc_vehicles: Vec<DerbyVehicleTemplate>,
    /// The shuffled authored grid until the last human registers; empty for legacy in-place play.
    start_grid: Vec<[u32; 16]>,
    /// L959: the AI drivers by slot, slot 1 first; a slot past the end gets no driver NPC.
    npc_drivers: Vec<DerbyDriver>,
    /// (R) The row's goal; empty for free play.
    goal: DerbyGoal,
    /// (R) A room's bound on how far a human's car may move between poses (m/s), and how long a
    /// car that broke it may not hit another human (`room.rs`). None in a solo match.
    pose_guard: Option<(f32, u64)>,
    /// Humans whose last pose jumped, and until when their hits on humans are refused.
    pose_jumps: BTreeMap<ParticipantKey, u64>,
}

/// A fresh driver's facts before the match.
fn fresh_state(key: ParticipantKey, human: bool, health: u32) -> DerbyDriverState {
    DerbyDriverState {
        key,
        human,
        connected: true,
        health,
        score: 0,
        damage_dealt: 0,
        damage_received: 0,
        knockouts_made: 0,
        knockouts_taken: 0,
        boost: if human { 0.0 } else { BOOST_CAPACITY },
        shield_until_ms: None,
        attack_until_ms: None,
        ultimate_until_ms: None,
        named_knockouts: BTreeMap::new(),
        pickups_taken: BTreeMap::new(),
    }
}

impl DerbyService {
    /// A driver's car definition, as its 33/11 carries it.
    pub fn vehicle_definition(&self, key: ParticipantKey) -> Option<&[u8]> {
        self.drivers.get(&key).map(|driver| driver.vehicle.definition.as_slice())
    }

    /// The garage's pick from the offer (139/5): a driver's car changes until the match has
    /// started, when the cars are on the floor. Returns whether it took.
    pub fn set_vehicle_definition(&mut self, key: ParticipantKey, definition: Vec<u8>) -> bool {
        if self.started_at_ms.is_some() || definition.is_empty() || definition.len() > MAX_OPAQUE_BYTES {
            return false;
        }
        match self.drivers.get_mut(&key) {
            Some(driver) => {
                driver.vehicle.definition = definition;
                true
            }
            None => false,
        }
    }

    pub fn new(
        instance_id: i32,
        game_id: i32,
        owner: ParticipantKey,
        vehicle: DerbyVehicleTemplate,
        rules: DerbyRules,
        pickups: Vec<DerbyPickup>,
    ) -> Result<Self, DerbyError> {
        if instance_id <= 0 || game_id <= 0 || owner.0 == 0 {
            return Err(DerbyError::InvalidIdentity);
        }
        if !(2..=MAX_DERBY_DRIVERS).contains(&rules.max_drivers)
            || rules.start_health == 0
            || !rules.contact_damage_per_unit.is_finite()
            || rules.contact_damage_per_unit <= 0.0
            || !(1.0..=10.0).contains(&rules.panel_ratio)
            || !rules.contact_radius_m.is_finite()
            || rules.contact_radius_m <= 0.0
            || rules.contact_radius_m > 1_000.0
            || !rules.max_impact.is_finite()
            || rules.max_impact <= 0.0
            || rules.max_impact > 1_000_000.0
            || !(1..=60_000).contains(&rules.max_pose_age_ms)
            || !(1..=1_000_000).contains(&rules.max_damage_per_contact)
            || !(1..=600_000).contains(&rules.lobby_timeout_ms)
            || !rules.pickup_radius.is_finite()
            || rules.pickup_radius <= 0.0
            || !(0.0..=BOOST_CAPACITY).contains(&rules.boost_pickup)
            || !rules.attack_multiplier.is_finite()
            || !rules.ultimate_multiplier.is_finite()
            || rules.score_target == Some(0)
            || rules.time_limit_ms == Some(0)
            || rules.results_duration_ms == 0
        {
            return Err(DerbyError::InvalidField("reconstructed rules"));
        }
        if vehicle.definition.len() > MAX_OPAQUE_BYTES
            || vehicle.name.len() > MAX_OPAQUE_BYTES
            || vehicle
                .start_transform_bits
                .iter()
                .any(|bits| !f32::from_bits(*bits).is_finite())
        {
            return Err(DerbyError::InvalidField("vehicle template"));
        }
        let mut pickup_map = BTreeMap::new();
        for pickup in pickups {
            if pickup.id == 0
                || pickup.definition_id == 0
                || pickup
                    .position_bits
                    .iter()
                    .any(|bits| !f32::from_bits(*bits).is_finite())
                || pickup
                    .unknown_floats_bits
                    .iter()
                    .any(|bits| !f32::from_bits(*bits).is_finite())
                || pickup
                    .response_parameters_bits
                    .iter()
                    .any(|bits| !f32::from_bits(*bits).is_finite())
                || pickup_map.insert(pickup.id, pickup).is_some()
            {
                return Err(DerbyError::InvalidField("pickup content"));
            }
        }
        let mut drivers = BTreeMap::new();
        drivers.insert(
            owner,
            Driver {
                state: fresh_state(owner, true, rules.start_health),
                vehicle,
                motor: NpcMotor::STANDARD,
                pose: None,
                pose_at_ms: None,
                previous_npc_pose: None,
                npc_contact_approach: None,
                human_contact_origin: None,
                human_ram_velocity: [0.0; 3],
                npc_target: None,
                driving_line: DrivingLine::New,
                shoulder: None,
                motion: motion::Motion::default(),
                sim_speed: 0.0,
                steering_yaw_rate: 0.0,
                recovery: None,
            },
        );
        Ok(Self {
            instance_id,
            game_id,
            name_id: DEMO_DERBY_LOBBY_NAME_ID,
            panel_image_id: 9869, // Wildwood demolition (Images.txt)
            rules,
            phase: DerbyPhase::Lobby,
            drivers,
            humans: BTreeSet::from([owner]),
            registered: BTreeSet::new(),
            phase_acks: BTreeSet::new(),
            countdown_acks: BTreeSet::new(),
            countdown_value: 4,
            pickups: pickup_map,
            pickup_schedule: None,
            pickups_due: BTreeMap::new(),
            contact_times: BTreeMap::new(),
            solid_times: BTreeMap::new(),
            started_at_ms: None,
            results_until_ms: None,
            lobby_deadline_ms: None,
            closed: BTreeSet::new(),
            forfeited: false,
            npc_driving: None,
            npc_stepped_ms: None,
            npc_bumped_ms: BTreeMap::new(),
            npc_contacts: BTreeMap::new(),
            driving_surface: None,
            aggression_pct: DEFAULT_AGGRESSION_PCT,
            tactics: DerbyTactics::default(),
            climb_boost_grade_pct: DEFAULT_CLIMB_BOOST_GRADE_PCT,
            climb_max_grade_pct: DEFAULT_CLIMB_MAX_GRADE_PCT,
            npc_vehicles: Vec::new(),
            start_grid: Vec::new(),
            npc_drivers: Vec::new(),
            goal: DerbyGoal::default(),
            pose_guard: None,
            pose_jumps: BTreeMap::new(),
        })
    }

    /// (R) The row's goal (see [`DerbyGoal`]); call before the match is set up.
    pub fn set_goal(&mut self, goal: DerbyGoal) -> Result<(), DerbyError> {
        if !goal.is_valid() {
            return Err(DerbyError::InvalidField("derby goal"));
        }
        self.goal = goal;
        Ok(())
    }

    /// The name id of an AI driver's NPC (`set_npc_drivers`, by slot); a human or an unnamed slot
    /// has none.
    fn driver_name(&self, key: ParticipantKey) -> Option<i32> {
        let driver = self.drivers.get(&key)?;
        if driver.state.human {
            return None;
        }
        let slot = (key.0 & 0xff) as usize;
        Some(self.npc_drivers.get(slot.checked_sub(1)?)?.name_string_id)
    }

    /// (L931, R) Let the NPC drivers chase and bump instead of standing still; call before the
    /// match is set up. `None` is the inert default.
    pub fn set_npc_driving(&mut self, driving: Option<NpcDriving>) -> Result<(), DerbyError> {
        if driving.is_some_and(|driving| !driving.is_valid(&self.rules)) {
            return Err(DerbyError::InvalidField("npc driving"));
        }
        self.npc_driving = driving;
        Ok(())
    }

    /// Install this arena's sampled chassis surface, shared across rows and matches.
    pub fn set_driving_surface(&mut self, surface: Arc<DrivingSurface>) -> Result<(), DerbyError> {
        if !surface.is_valid() {
            return Err(DerbyError::InvalidField("driving surface"));
        }
        self.driving_surface = Some(surface);
        Ok(())
    }

    /// L931: the arena's AI cars, slot 1 first (the live 34/10 bodies and start slots).
    pub fn set_npc_vehicles(
        &mut self,
        vehicles: Vec<DerbyVehicleTemplate>,
    ) -> Result<(), DerbyError> {
        let finite = |vehicle: &DerbyVehicleTemplate| {
            vehicle
                .start_transform_bits
                .iter()
                .all(|bits| f32::from_bits(*bits).is_finite())
        };
        if vehicles.len() >= MAX_DERBY_DRIVERS || !vehicles.iter().all(finite) {
            return Err(DerbyError::InvalidField("npc vehicles"));
        }
        self.npc_vehicles = vehicles;
        Ok(())
    }

    /// L959: the AI drivers by slot, slot 1 first.
    pub fn set_npc_drivers(&mut self, drivers: Vec<DerbyDriver>) -> Result<(), DerbyError> {
        if drivers.len() >= MAX_DERBY_DRIVERS
            || drivers
                .iter()
                .any(|driver| driver.name_string_id <= 0 || driver.model_id <= 0)
        {
            return Err(DerbyError::InvalidField("npc drivers"));
        }
        self.npc_drivers = drivers;
        Ok(())
    }

    pub fn phase(&self) -> DerbyPhase {
        self.phase
    }

    /// L931: where a car is now (its last pose); `None` before it has one.
    pub fn driver_position(&self, key: ParticipantKey) -> Option<[f32; 3]> {
        self.drivers
            .get(&key)?
            .pose
            .as_ref()
            .and_then(pose_position)
    }

    pub fn instance_id(&self) -> i32 {
        self.instance_id
    }

    pub fn game_id(&self) -> i32 {
        self.game_id
    }

    /// The row's name; a row the table does not name keeps the lobby's.
    pub fn set_name_id(&mut self, name_id: Option<i32>) {
        self.name_id = name_id.unwrap_or(DEMO_DERBY_LOBBY_NAME_ID);
    }

    pub fn set_lobby_deadline(&mut self, now_ms: u64) {
        self.lobby_deadline_ms = (self.phase == DerbyPhase::Lobby)
            .then(|| now_ms.saturating_add(self.rules.lobby_timeout_ms));
    }

    pub fn human_count(&self) -> usize {
        self.drivers
            .values()
            .filter(|driver| driver.state.human && driver.state.connected)
            .count()
    }

    pub fn npc_count(&self) -> usize {
        self.drivers
            .values()
            .filter(|driver| !driver.state.human)
            .count()
    }

    pub fn driver(&self, key: ParticipantKey) -> Option<&DerbyDriverState> {
        self.drivers.get(&key).map(|driver| &driver.state)
    }

    /// (R) T787: one connected participant's completed result, only at the Results
    /// phase. Placement follows the Results ordering by score (higher is better);
    /// tied scores share the better rank, so two leaders are both first.
    ///
    /// F854: the shipped demo package runs one human against inert NPC drivers, so
    /// that match's placement is always 1 and its knock-out always false. These
    /// facts only discriminate once a rival-bearing match is wired; no shipped quest
    /// bounds them yet.
    pub fn participant_result(&self, key: ParticipantKey) -> Option<DerbyParticipantResult> {
        if self.phase != DerbyPhase::Results {
            return None;
        }
        let driver = self
            .drivers
            .get(&key)
            .filter(|driver| driver.state.connected)?;
        let place = 1 + self
            .drivers
            .values()
            .filter(|other| other.state.connected && other.state.score > driver.state.score)
            .count();
        let placement = u8::try_from(place).ok()?;
        Some(DerbyParticipantResult {
            score: driver.state.score,
            placement,
            knocked_out: driver.state.knockouts_taken > 0,
            won: self.goal.met(&driver.state, placement),
        })
    }

    /// (R) The row's goal, for the lines a results screen or a refusal names.
    pub fn goal(&self) -> &DerbyGoal {
        &self.goal
    }

    pub fn add_human(
        &mut self,
        key: ParticipantKey,
        vehicle: DerbyVehicleTemplate,
    ) -> Result<bool, DerbyError> {
        if self.phase != DerbyPhase::Lobby {
            return Err(DerbyError::InvalidPhase);
        }
        if key.0 == 0
            || vehicle.definition.len() > MAX_OPAQUE_BYTES
            || vehicle.name.len() > MAX_OPAQUE_BYTES
        {
            return Err(DerbyError::InvalidIdentity);
        }
        if self.drivers.contains_key(&key) {
            return Ok(false);
        }
        if self.humans.len() >= self.rules.max_drivers {
            return Ok(false);
        }
        self.drivers.insert(
            key,
            Driver {
                state: fresh_state(key, true, self.rules.start_health),
                vehicle,
                motor: NpcMotor::STANDARD,
                pose: None,
                pose_at_ms: None,
                previous_npc_pose: None,
                npc_contact_approach: None,
                human_contact_origin: None,
                human_ram_velocity: [0.0; 3],
                npc_target: None,
                driving_line: DrivingLine::New,
                shoulder: None,
                motion: motion::Motion::default(),
                sim_speed: 0.0,
                steering_yaw_rate: 0.0,
                recovery: None,
            },
        );
        self.humans.insert(key);
        Ok(true)
    }

    /// Build the common 39/16 native-game offer. Unnamed trailing defaults are (R), matching the
    /// shared minigame writer; no Flash launch is emitted for native type 11.
    pub fn offer_packet(&self) -> Result<Vec<u8>, DerbyError> {
        if self.phase != DerbyPhase::Lobby {
            return Err(DerbyError::InvalidPhase);
        }
        Ok(self.offer_bytes(false))
    }

    /// The 39/16 body. `hidden` is the record's `+621` byte: the client keeps the offer window
    /// shut (`009beb70`), as a lobby game's countdown has already been its Go.
    fn offer_bytes(&self, hidden: bool) -> Vec<u8> {
        let mut packet = vec![39, 0, 16];
        put_i32(&mut packet, self.instance_id);
        put_i32(&mut packet, -1);
        put_i32(&mut packet, self.game_id);
        for value in [self.name_id, self.panel_image_id, 0, 1, 0, DEMO_DERBY_TYPE_ID] {
            put_i32(&mut packet, value);
        }
        packet.push(0);
        packet.extend([0; 3 * 69]);
        put_i32(&mut packet, 0);
        packet.extend([1; 5]);
        put_i32(&mut packet, 0);
        put_i32(&mut packet, 1);
        packet.push(1);
        put_i32(&mut packet, self.game_id);
        packet.extend([0, 0, 0, u8::from(hidden)]);
        put_i32(&mut packet, 0);
        put_i32(&mut packet, 0);
        packet
    }

    /// T889: the 41/107 ready sent right after the offer. A type-11 offer has no preload list, so
    /// the client's own ready step never runs and the start dialog stays on "Loading..." (the
    /// fishing and soccer rule, `minigame.rs` `offer`). Dispatcher `00aa36c0` case 0x6b decodes the
    /// bare encounter header (`00a9f990`) and calls `MiniGame:SetMiniGameReady` (`009b0cc0`)
    /// without checking the ids; they are the game id and the instance (R), as fishing sends.
    pub fn ready_packet(&self) -> Vec<u8> {
        crate::minigame::encounter_packet(107, self.game_id, self.instance_id)
    }

    /// A normal Go request is 39/5. The client type-11 status bit then arms processor activation
    /// (bit 11, SetActive 009f1b80); its player-update carrier is not established by the client.
    pub fn handle_minigame_packet(&mut self, packet: &[u8]) -> Result<Vec<u8>, DerbyError> {
        if packet.len() < 3 || packet[..2] != [39, 0] || packet[2] != 5 {
            return Ok(Vec::new());
        }
        if packet.len() != 15 {
            return Err(DerbyError::TooShort);
        }
        let instance_id = read_i32(packet, 3);
        let group_id = read_i32(packet, 7);
        let game_id = read_i32(packet, 11);
        if instance_id != self.instance_id || group_id != -1 || game_id != -1 {
            return Ok(Vec::new());
        }
        if self.phase != DerbyPhase::Lobby {
            return Ok(Vec::new());
        }
        self.phase = DerbyPhase::Starting;
        self.lobby_deadline_ms = None;
        let mut ack = vec![39, 0, 17];
        put_i32(&mut ack, self.instance_id);
        put_i32(&mut ack, -1);
        put_i32(&mut ack, self.game_id);
        Ok(ack)
    }

    /// Retire an unfinished match without a reward. `26/42` is the offer/results-panel close;
    /// `39/6` is the native quit before the race (in the race it is [`Self::forfeit`]) and `39/7`
    /// cancels a pending game. The 39 records must name this live instance. Client CancelMiniGame
    /// `009bef50` calls `009bdc60`, which writes subtype 7 through `008a4420` as
    /// `[39, u16, i32, i32, i32]`. `None` is inert.
    pub fn cancel(
        &mut self,
        sender: ParticipantKey,
        packet: &[u8],
    ) -> Result<Option<Vec<u8>>, DerbyError> {
        // L958: while the results hold (before their Close opens) a 39 record (a second quit, the
        // client's 39/7) changes nothing; aborting there sent 39/19 alone and brought the player
        // back with no HUD. Once the Close is open, the client's 39/6 is that close.
        if !self.is_connected_human(sender)
            || matches!(self.phase, DerbyPhase::Closed | DerbyPhase::Aborted)
            || (packet.starts_with(&[39, 0]) && self.phase == DerbyPhase::Results)
        {
            return Ok(None);
        }
        let accepted = if packet == [26, 0, 42, 0] {
            true
        } else if packet.len() == 15
            && packet[..2] == [39, 0]
            && matches!(packet[2], 6 | 7)
            && read_i32(packet, 3) == self.instance_id
            && read_i32(packet, 7) == -1
            && read_i32(packet, 11) == -1
        {
            true
        } else {
            false
        };
        if !accepted {
            return Ok(None);
        }
        self.phase = DerbyPhase::Aborted;
        self.pickups.clear();
        self.pickups_due.clear();
        Ok(Some(crate::minigame::state_remove_packet(
            self.instance_id,
            self.game_id,
        )))
    }

    /// Client RegisterVehicleDemolitionDerbyPlayer (34/6, sender 009f1790) binds its first key to
    /// the authenticated sender. The second u64 is retained by the codec but its meaning is unknown.
    pub fn handle_client(
        &mut self,
        sender: ParticipantKey,
        packet: &[u8],
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        let message = decode_inner(packet)?;
        match message {
            DerbyMessage::RegisterPlayer { key, .. } => {
                if self.phase != DerbyPhase::Starting
                    || key != sender
                    || !self.humans.contains(&sender)
                {
                    return Ok(Vec::new());
                }
                self.registered.insert(sender);
                if self.registered.len() == self.human_count() {
                    self.setup_match(now_ms)
                } else {
                    Ok(Vec::new())
                }
            }
            DerbyMessage::PlayerPhase { key, phase } if key == sender => {
                self.acknowledge(sender, phase, now_ms)
            }
            DerbyMessage::CountdownStatus { key, count } if key == sender => {
                self.countdown(sender, count, now_ms)
            }
            DerbyMessage::VehiclePose(pose) if pose.key == sender => {
                self.relay_pose(sender, pose, now_ms)
            }
            DerbyMessage::PickupHitRequest { key, position_bits } if key == sender => {
                self.pickup_hit(sender, position_bits, now_ms)
            }
            DerbyMessage::VehicleHit(report) if report.reporter == sender => {
                self.contact(sender, report, now_ms)
            }
            _ => Ok(Vec::new()),
        }
    }

    fn setup_match(&mut self, now_ms: u64) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Starting || self.human_count() == 0 {
            return Err(DerbyError::InvalidPhase);
        }
        self.support_fixed_starts()?;
        self.fill_npcs(now_ms)?;
        let mut actions = Vec::new();
        self.push_broadcast(&mut actions, DerbyMessage::SetConfig(self.rules.config))?;
        self.push_broadcast(
            &mut actions,
            DerbyMessage::PlayerCount(self.human_count() as i32),
        )?;
        self.push_broadcast(
            &mut actions,
            DerbyMessage::NpcCount(self.npc_count() as i32),
        )?;
        for driver in self.drivers.values() {
            // L959: an AI car's driver goes first, as the live server sent it.
            let slot = (driver.state.key.0 & 0xff) as usize;
            if let Some(named) = self.npc_drivers.get(slot.wrapping_sub(1))
                && !driver.state.human
            {
                self.push_packet(
                    &mut actions,
                    driver_npc(driver.state.key, named, &driver.vehicle),
                );
            }
            self.push_broadcast(
                &mut actions,
                DerbyMessage::CreateVehicle(VehicleCreate {
                    key: driver.state.key,
                    name: driver.vehicle.name.clone(),
                    definition: driver.vehicle.definition.clone(),
                    start_transform_bits: driver.vehicle.start_transform_bits,
                    unknown_flag: driver.vehicle.unknown_flag,
                    unknown_value_bits: driver.vehicle.unknown_value_bits,
                }),
            )?;
        }
        if self.pickup_schedule.is_none() {
            for pickup in self.pickups.values() {
                let create = DerbyMessage::CreatePickup(pickup_body(pickup));
                self.push_broadcast(&mut actions, create)?;
            }
        }
        self.phase = DerbyPhase::WaitingForState(3);
        self.push_broadcast(&mut actions, DerbyMessage::GameState(3))?;
        Ok(actions)
    }

    fn fill_npcs(&mut self, now_ms: u64) -> Result<(), DerbyError> {
        // (R) Solo and short lobbies fill to eight drivers. The retail NPC AI/key allocator is unknown.
        let mut remaining = self.remaining_grid();
        let mut slot = 1_u32;
        while self.drivers.len() < self.rules.max_drivers {
            // L931: a car with its own start slot stands there from the start, driven or not.
            let own = self.npc_vehicles.get(slot as usize - 1);
            let start = remaining.next();
            let placed = self.npc_driving.is_none() || own.is_some() || start.is_some();
            let mut vehicle = own.or_else(|| self.drivers.values().find(|d| d.state.human).map(|d| &d.vehicle))
                .ok_or(UNKNOWN_DRIVER)?.clone();
            if let Some(start) = start {
                vehicle.start_transform_bits = start;
            }
            let raw = 0xd000_0000_0000_0000 | ((self.instance_id as u64) << 8) | slot as u64;
            let key = ParticipantKey(raw);
            if self.drivers.contains_key(&key) || key.0 == 0 {
                return Err(DerbyError::InvalidIdentity);
            }
            self.drivers.insert(
                key,
                Driver {
                    state: fresh_state(key, false, self.rules.start_health),
                    // A driven NPC without a start slot has no pose (so no contact) until
                    // `drive_npcs` places it.
                    pose: placed.then(|| vehicle.grid_pose(key, 0)),
                    pose_at_ms: placed.then_some(now_ms),
                    previous_npc_pose: None,
                    npc_contact_approach: None,
                    human_contact_origin: None,
                    human_ram_velocity: [0.0; 3],
                    npc_target: None,
                    driving_line: DrivingLine::New,
                    shoulder: None,
                    sim_speed: 0.0,
                    steering_yaw_rate: 0.0,
                    motion: motion::Motion::default(),
                    motor: NpcMotor::from_definition(&vehicle.definition).unwrap_or(NpcMotor::STANDARD),
                    vehicle,
                    recovery: None,
                },
            );
            slot += 1;
        }
        Ok(())
    }

    fn acknowledge(
        &mut self,
        sender: ParticipantKey,
        phase: i32,
        _now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        if !self.is_connected_human(sender) {
            return Ok(Vec::new());
        }
        if phase == 2 {
            return Ok(Vec::new());
        }
        let DerbyPhase::WaitingForState(waiting) = self.phase else {
            return Ok(Vec::new());
        };
        if phase != waiting || !(3..=8).contains(&phase) {
            return Ok(Vec::new());
        }
        self.phase_acks.insert(sender);
        self.advance_phase()
    }

    /// The next state once every human has acknowledged this one.
    fn advance_phase(&mut self) -> Result<Vec<DerbyAction>, DerbyError> {
        let DerbyPhase::WaitingForState(waiting) = self.phase else {
            return Ok(Vec::new());
        };
        if self.phase_acks.len() != self.human_count() {
            return Ok(Vec::new());
        }
        self.phase_acks.clear();
        if waiting == 8 {
            self.phase = DerbyPhase::Countdown;
            self.countdown_value = 4;
            return self.countdown_actions(4);
        }
        let next = waiting + 1;
        self.phase = DerbyPhase::WaitingForState(next);
        self.broadcast_one(DerbyMessage::GameState(next))
    }

    fn countdown(
        &mut self,
        sender: ParticipantKey,
        count: u32,
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Countdown
            || !self.is_connected_human(sender)
            || count != self.countdown_value
        {
            return Ok(Vec::new());
        }
        self.countdown_acks.insert(sender);
        self.advance_countdown(now_ms)
    }

    /// The next count, or the race, once every human has shown this count.
    fn advance_countdown(&mut self, now_ms: u64) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Countdown || self.countdown_acks.len() != self.human_count() {
            return Ok(Vec::new());
        }
        let count = self.countdown_value;
        self.countdown_acks.clear();
        if count == 0 {
            self.phase = DerbyPhase::Running;
            self.started_at_ms = Some(now_ms);
            if let Some(schedule) = &self.pickup_schedule {
                let (first, gap) = (schedule.first_ms, schedule.gap_ms);
                for (turn, (id, pickup)) in std::mem::take(&mut self.pickups).into_iter().enumerate() {
                    let wait = first.saturating_add(gap.saturating_mul(turn as u64));
                    self.pickups_due.insert(id, (now_ms.saturating_add(wait), pickup));
                }
            }
            let mut actions = self.broadcast_one(DerbyMessage::GameState(9))?;
            // Retail sends every car's health right after state 9. The client zeroes a car's
            // controls while its health field is 0 (`00af6cb0`), so without this no key drives.
            for &key in self.drivers.keys() {
                self.push_broadcast(&mut actions, self.state_message(key))?;
            }
            return Ok(actions);
        }
        self.countdown_value -= 1;
        self.countdown_actions(self.countdown_value)
    }

    /// Timed power-ups (see [`PickupSchedule`]); without one they all lie out from the start.
    pub fn set_pickup_schedule(&mut self, schedule: Option<PickupSchedule>) {
        self.pickup_schedule = schedule;
    }

    fn countdown_actions(&self, count: u32) -> Result<Vec<DerbyAction>, DerbyError> {
        let mut actions = Vec::new();
        for key in self.connected_humans() {
            self.push_to(
                &mut actions,
                key,
                DerbyMessage::CountdownStatus { key, count },
            )?;
        }
        Ok(actions)
    }

    fn relay_pose(
        &mut self,
        sender: ParticipantKey,
        pose: VehiclePose,
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Running || !self.is_connected_human(sender) {
            return Ok(Vec::new());
        }
        // A wreck pose in flight must not pull peers' cars out of the native reset animation.
        if matches!(self.drivers[&sender].recovery, Some(Recovery::ReleaseAt(_))) {
            return Ok(Vec::new());
        }
        let Some(position) = pose_position(&pose) else { return Ok(Vec::new()) };
        if let Some(Recovery::AwaitingGridPoseUntil(until)) = self.drivers[&sender].recovery {
            // (R) Old wreck datagrams can cross the release. Wait for the local physics car near
            // its grid in XZ (it drops under gravity), but don't strand a driver after packet loss.
            if now_ms < until && self.grid_position(sender).is_some_and(|grid| {
                (grid[0] - position[0]).hypot(grid[2] - position[2]) > self.rules.contact_radius_m
            }) {
                return Ok(Vec::new());
            }
            let driver = self.drivers.get_mut(&sender).ok_or(UNKNOWN_DRIVER)?;
            driver.recovery = None;
            driver.pose_at_ms = None; // The server's reset transform is not an observed approach.
        }
        self.guard_pose(sender, &pose, now_ms);
        let driver = self.drivers.get_mut(&sender).ok_or(UNKNOWN_DRIVER)?;
        if driver.human_contact_origin.is_none_or(|(at, _)|
            driver.pose_at_ms.is_some_and(|last| last.saturating_sub(at) >= 50)) {
            driver.human_contact_origin = driver.pose_at_ms.zip(driver.pose.as_ref().and_then(pose_position));
        }
        driver.human_ram_velocity = driver.pose_at_ms.zip(driver.pose.as_ref().and_then(pose_position))
            .and_then(|(at, from)| {
                let dt = now_ms.checked_sub(at)?;
                (dt > 0 && dt <= NPC_CONTACT_WINDOW_MS).then(|| velocity(from, position, dt))
            }).unwrap_or([0.0; 3]);
        driver.pose = Some(pose);
        driver.pose_at_ms = Some(now_ms);
        self.observe_separation(sender, position);
        let recipients: Vec<_> = self
            .connected_humans()
            .into_iter()
            .filter(|key| *key != sender)
            .collect();
        let mut actions = Vec::new();
        if !recipients.is_empty() {
            actions.push(DerbyAction { recipients, packet: encode_inner(&DerbyMessage::VehiclePose(pose))? });
        }
        self.human_contacts(sender, now_ms, &mut actions)?;
        Ok(actions)
    }

    fn contact(
        &mut self,
        sender: ParticipantKey,
        report: VehicleHitReport,
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Running
            || report.reporter != sender
            || sender == report.other
            || !self.is_connected_human(sender)
            || !self.drivers.contains_key(&report.other)
        {
            return Ok(Vec::new());
        }
        let impact = f32::from_bits(report.impact_bits);
        if !impact.is_finite() || impact <= 0.0 || impact > self.rules.max_impact
            || (impact * self.rules.contact_damage_per_unit).ceil() > self.rules.max_damage_per_contact as f32 {
            return Ok(Vec::new());
        }
        if self.pose_jumped(sender, report.other, now_ms) {
            return Ok(Vec::new());
        }
        let attacker = &self.drivers[&sender];
        let victim = &self.drivers[&report.other];
        let fresh = |driver: &Driver| {
            let age = now_ms.checked_sub(driver.pose_at_ms?)?;
            if age > self.rules.max_pose_age_ms {
                return None;
            }
            Some((pose_position(driver.pose.as_ref()?)?, age))
        };
        let (Some((from, attacker_age)), Some((to, victim_age))) = (fresh(attacker), fresh(victim))
        else {
            return Ok(Vec::new());
        };
        if attacker.state.health == 0 || attacker.recovery.is_some() || victim.recovery.is_some()
            || attacker_age > NPC_CONTACT_WINDOW_MS
            || ((victim.state.human || self.npc_driving.is_some()) && victim_age > NPC_CONTACT_WINDOW_MS) {
            return Ok(Vec::new());
        }
        let reach2 = (self.rules.contact_radius_m * HUMAN_REPORT_SLACK).powi(2);
        if distance_squared(from, to) > reach2
            && (self.pose_jumps.get(&sender).is_some_and(|until| *until > now_ms)
                || !victim.near_npc_sample(
                    from, (now_ms - victim_age, to), now_ms, &self.rules,
                    self.npc_contacts.get(&report.other).map(|&(time, _, _)| time),
                ))
        {
            return Ok(Vec::new());
        }
        let Some((prior, v)) = attacker.report_motion() else { return Ok(Vec::new()) };
        let other = if victim.state.human {
            victim.report_motion().map_or([0.0; 3], |(_, v)| v)
        } else { victim.driving_velocity() };
        // The incoming side remains defined when the latest centre has reached or
        // just passed the other car. Never take an impulse from the packet alone.
        let t = pair_contact::entry(prior, to, from, to, self.rules.contact_radius_m);
        let at = t.map_or(from, |t| pair_contact::point(prior, from, t));
        if self.driving_surface.as_ref().is_some_and(|s| barriers::separated(&s.barriers, from, to)) {
            return Ok(Vec::new());
        }
        let passed = (to[0] - from[0]) * (to[0] - at[0]) + (to[2] - from[2]) * (to[2] - at[2]) <= 0.0;
        let centers = if passed && distance_squared(from, to) <= self.rules.contact_radius_m.powi(2) {
            [at, to]
        } else { [from, to] };
        let Some((bound, mutual)) = self.measured_impact([sender, report.other], [at, to], [v, other])
            else { return Ok(Vec::new()) };
        if self.npc_driving.is_some() && !victim.state.human && other == [0.0; 3]
            && let Some((start, _)) = attacker.human_contact_origin {
            self.parked_contact([sender, report.other], prior, from, to, v,
                [start, now_ms - attacker_age], now_ms - victim_age);
        }
        self.apply_hit(sender, report.other, (impact.min(bound), mutual), centers, now_ms)
    }


    /// Resolve one validated hit by `sender` on `other`: damage, shield, knock-out, score, the
    /// announcer and the score-target finish. The scoring contact is not proof of a solid hit.
    fn apply_hit(
        &mut self,
        sender: ParticipantKey,
        other: ParticipantKey,
        (impact, mutual): (f32, bool),
        centers: [[f32; 3]; 2],
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        let report = VehicleHitReport {
            reporter: sender,
            other,
            impact_bits: impact.to_bits(),
        };
        let pair = ordered_pair(sender, other);
        let reported_pair = self.drivers[&sender].state.human || self.drivers[&other].state.human;
        if self.drivers[&other].state.health == 0 || self.contact_times.get(&pair).is_some_and(|&(prev, touch)|
            now_ms.saturating_sub(prev) < self.rules.contact_cooldown_ms || (reported_pair && touch.is_some())
                || (self.drivers[&sender].state.human && self.drivers[&sender].pose_at_ms <= Some(prev))) {
            return Ok(Vec::new());
        }
        self.contact_times.insert(pair, (now_ms, Some(now_ms)));
        let keys = [sender, other];
        if self.npc_driving.is_some() {
            for (i, car, opponent) in [(0, sender, other), (1, other, sender)] {
                if !self.drivers[&car].state.human {
                    self.npc_contacts.insert(car, (now_ms, opponent, centers[1 - i]));
                }
            }
        }
        let mut actions = Vec::new();
        let recipients: Vec<_> = self
            .connected_humans()
            .into_iter()
            .filter(|key| *key != sender)
            .collect();
        if !recipients.is_empty() {
            actions.push(DerbyAction {
                recipients,
                packet: encode_inner(&DerbyMessage::VehicleHit(report))?,
            });
        }
        let was_leader = self.unique_leader();
        let mut wrecks = [false; 2];
        let mut stopped = [None; 2];
        let mut changed = false;
        for i in 0..if mutual { 2 } else { 1 } {
            let (car, other) = (keys[i], keys[1 - i]);
            let active = |end: Option<u64>| end.is_some_and(|t| t > now_ms);
            let victim = &self.drivers[&other];
            if active(victim.state.shield_until_ms) || active(victim.state.ultimate_until_ms) { continue; }
            let damage = self.contact_damage(&self.drivers[&car], victim, [centers[i], centers[1-i]], impact, now_ms);
            changed = true;
            let victim_name = self.driver_name(other);
            let victim = self.drivers.get_mut(&other).ok_or(UNKNOWN_DRIVER)?;
            victim.state.damage_received = victim.state.damage_received.saturating_add(damage);
            victim.state.health = victim.state.health.saturating_sub(damage);
            let ko = victim.state.health == 0;
            wrecks[1 - i] = ko;
            if ko {
                let floor = if victim.state.human { RECOVERY_HUD_MS } else { RESET_ANIMATION_MS };
                let before_reset = self.rules.respawn_delay_ms.max(floor) - RESET_ANIMATION_MS;
                victim.recovery = Some(Recovery::ResetAt(now_ms.saturating_add(before_reset)));
                victim.state.knockouts_taken = victim.state.knockouts_taken.saturating_add(1);
                if !victim.state.human && self.npc_driving.is_some() {
                    victim.previous_npc_pose = None;
                    victim.npc_target = None;
                    victim.driving_line = DrivingLine::New;
                    victim.shoulder = None;
                    victim.sim_speed = 0.0;
                    if let Some(pose) = &mut victim.pose {
                        // Disable the wheels, not the flight of an already airborne wreck.
                        if !victim.motion.airborne { wreck::park(pose); }
                        pose.controls_bits = [0; 3];
                        pose.flags = [0; 4];
                        pose.sequence = now_ms.max(pose.sequence.saturating_add(1));
                        victim.pose_at_ms = Some(now_ms);
                        stopped[1 - i] = Some(*pose);
                    }
                }
            }
            let attacker = self.drivers.get_mut(&car).ok_or(UNKNOWN_DRIVER)?;
            attacker.state.damage_dealt = attacker.state.damage_dealt.saturating_add(damage);
            if ko {
                let points = if was_leader == Some(other) { self.rules.leader_knockout_points }
                    else { self.rules.knockout_points };
                attacker.state.score = attacker.state.score.saturating_add(points);
                attacker.state.knockouts_made = attacker.state.knockouts_made.saturating_add(1);
                if let Some(name) = victim_name {
                    let made = attacker.state.named_knockouts.entry(name).or_insert(0);
                    *made = made.saturating_add(1);
                }
            }
        }
        if !changed { return Ok(actions); }
        for (i, key) in keys.into_iter().enumerate() {
            if wrecks[i] {
                let state = &mut self.drivers.get_mut(&key).ok_or(UNKNOWN_DRIVER)?.state;
                state.score = state.score.saturating_sub(self.rules.knockout_point_loss);
            }
            self.push_broadcast(&mut actions, self.state_message(key))?;
        }
        for pose in stopped.into_iter().flatten() {
            self.push_broadcast(&mut actions, DerbyMessage::VehiclePose(pose))?;
        }
        for (i, key) in keys.into_iter().enumerate() {
            if !wrecks[i] { continue; }
            self.push_broadcast(
                &mut actions,
                DerbyMessage::Announcer {
                    kind: 2,
                    sub_kind: 0,
                    // `009f39b0` prints "player_1 has knocked out player_2": the second key is player_1.
                    first: key,
                    second: keys[1 - i],
                },
            )?;
        }
        if wrecks.contains(&true) {
            if let Some(leader) = self.unique_leader()
                && Some(leader) != was_leader
            {
                self.push_broadcast(
                    &mut actions,
                    DerbyMessage::Announcer {
                        kind: 1,
                        sub_kind: 0,
                        first: leader,
                        second: ParticipantKey(0),
                    },
                )?;
            }
        }
        if self
            .rules
            .score_target
            .is_some_and(|target| keys.iter().any(|k| self.drivers[k].state.score >= target))
        {
            actions.extend(self.finish_match(now_ms)?);
        }
        Ok(actions)
    }

    fn pickup_hit(
        &mut self,
        sender: ParticipantKey,
        position_bits: [u32; 4],
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Running
            || !self.is_connected_human(sender)
            || self.drivers[&sender].state.health == 0
        {
            return Ok(Vec::new());
        }
        let position = [
            f32::from_bits(position_bits[0]),
            f32::from_bits(position_bits[1]),
            f32::from_bits(position_bits[2]),
        ];
        let driver = &self.drivers[&sender];
        let Some(at) = driver.pose.as_ref().and_then(pose_position) else { return Ok(Vec::new()) };
        let offset2 = distance_squared(at, position);
        if driver.recovery.is_some()
            || self.pose_jumps.get(&sender).is_some_and(|until| *until > now_ms)
            || !driver.pose_at_ms.is_some_and(|at| now_ms.saturating_sub(at) <= self.rules.max_pose_age_ms)
            || !offset2.is_finite() || offset2 > self.rules.pickup_radius.powi(2)
        {
            return Ok(Vec::new());
        }
        // A report can confirm proximity, not move the centre of the collection volume.
        self.collect_pickup_at(sender, at, now_ms)
    }

    fn collect_pickup_at(
        &mut self,
        sender: ParticipantKey,
        position: [f32; 3],
        now_ms: u64,
    ) -> Result<Vec<DerbyAction>, DerbyError> {
        let radius2 = self.rules.pickup_radius * self.rules.pickup_radius;
        let nearest = self
            .pickups
            .values()
            .filter_map(|pickup| {
                let p = pickup.position();
                let d2 = distance_squared(p, position);
                (d2.is_finite() && d2 <= radius2 && self.driving_surface.as_ref()
                    .is_none_or(|s| !barriers::separated(&s.barriers, position, p)))
                    .then_some((d2, pickup.id))
            })
            .min_by(|left, right| left.0.total_cmp(&right.0));
        let Some((_, id)) = nearest else {
            return Ok(Vec::new());
        };
        let pickup = self
            .pickups
            .remove(&id)
            .ok_or(DerbyError::InvalidField("unknown pickup"))?;
        let driver = self.drivers.get_mut(&sender).ok_or(UNKNOWN_DRIVER)?;
        let taken = driver.state.pickups_taken.entry(pickup.kind).or_insert(0);
        *taken = taken.saturating_add(1);
        // Native 009f39b0 switches *off* the other two slots on a Shield, Attack or Ultimate.
        // End the replaced local sound loop as well; no stale timer should cancel a later pickup.
        let mut replaced = None;
        if matches!(pickup.kind, PickupKind::Shield | PickupKind::AttackUp | PickupKind::Ultimate) {
            for (kind, deadline) in [
                (PickupKind::Shield, &mut driver.state.shield_until_ms),
                (PickupKind::AttackUp, &mut driver.state.attack_until_ms),
                (PickupKind::Ultimate, &mut driver.state.ultimate_until_ms),
            ] {
                if kind != pickup.kind && deadline.take().is_some() {
                    replaced = Some(kind);
                }
            }
        }
        match pickup.kind {
            PickupKind::Health => {
                driver.state.health = driver
                    .state
                    .health
                    .saturating_add(self.rules.health_pickup)
                    .min(self.rules.start_health);
            }
            PickupKind::Boost => driver.state.boost = self.rules.boost_pickup,
            PickupKind::Shield => {
                driver.state.shield_until_ms =
                    Some(now_ms.saturating_add(self.rules.shield_duration_ms));
            }
            PickupKind::AttackUp => {
                driver.state.attack_until_ms =
                    Some(now_ms.saturating_add(self.rules.attack_duration_ms));
            }
            PickupKind::Ultimate => {
                driver.state.ultimate_until_ms =
                    Some(now_ms.saturating_add(self.rules.ultimate_duration_ms));
            }
        }
        // Case 2 writes physics+0x114, which the local car recharges and spends between pickups.
        let parameters_bits = match pickup.kind {
            PickupKind::Boost => [driver.state.boost.to_bits(), 0, 0],
            _ => pickup.response_parameters_bits,
        };
        let mut actions = Vec::new();
        self.push_broadcast(&mut actions, DerbyMessage::DestroyPickup(id))?;
        if let Some(kind) = replaced {
            self.push_to(&mut actions, sender, DerbyMessage::ItemExpired(kind as u32))?;
        }
        // Only the collector plays the pickup sound. Others see its removal, feed and pose flags.
        self.push_to(
            &mut actions,
            sender,
            DerbyMessage::PickupHitResponse {
                key: sender,
                kind: pickup.kind as u32,
                parameters_bits,
            },
        )?;
        if let Some(schedule) = &mut self.pickup_schedule {
            let mut next = pickup.clone();
            if let Some(turns) = schedule.turns.get_mut(&id).filter(|turns| !turns.is_empty()) {
                let turn = turns.remove(0);
                turns.push(PickupTurn {
                    definition_id: next.definition_id,
                    kind: next.kind,
                    unknown_floats_bits: next.unknown_floats_bits,
                });
                next.definition_id = turn.definition_id;
                next.kind = turn.kind;
                next.unknown_floats_bits = turn.unknown_floats_bits;
            }
            let at = now_ms.saturating_add(schedule.respawn_ms);
            self.pickups_due.insert(id, (at, next));
        }
        if matches!(
            pickup.kind,
            PickupKind::Shield | PickupKind::AttackUp | PickupKind::Ultimate
        ) {
            self.push_broadcast(
                &mut actions,
                DerbyMessage::Announcer {
                    kind: 0,
                    sub_kind: pickup.kind as u32,
                    first: sender,
                    second: ParticipantKey(0),
                },
            )?;
        }
        self.push_broadcast(&mut actions, self.state_message(sender))?;
        Ok(actions)
    }

    fn contact_damage(&self, attacker: &Driver, victim: &Driver, centers: [[f32; 3]; 2], impact: f32, now_ms: u64) -> u32 {
        let active = |end: Option<u64>| end.is_some_and(|t| t > now_ms);
        let multiplier = if active(attacker.state.ultimate_until_ms) { self.rules.ultimate_multiplier }
            else if active(attacker.state.attack_until_ms) { self.rules.attack_multiplier } else { 1.0 };
        let aspect = contact_aspect(centers, victim.pose.as_ref(), &self.rules);
        (impact * self.rules.contact_damage_per_unit * multiplier * aspect)
            .ceil().clamp(1.0, self.rules.max_damage_per_contact as f32) as u32
    }

    fn state_message(&self, key: ParticipantKey) -> DerbyMessage {
        let state = &self.drivers[&key].state;
        DerbyMessage::VehicleState(VehicleState {
            key,
            health: state.health,
            score: state.score,
            knockouts: [state.knockouts_made, state.knockouts_taken],
            // Results show wire E minus F. Send total contact damage in E and received damage in
            // F, so the displayed value is this driver's damage dealt instead of dealt - received.
            damage_dealt: state.damage_dealt.saturating_add(state.damage_received),
            damage_received: state.damage_received,
            // Retail sends 1, 1, 1 on an intact car and 0s as it breaks up, so these look like its
            // panels (R). Shield, attack and ultimate have their own 34/15 and 34/5 state.
            flags: [1, 1, 1],
            unknown_floats_bits: [0; 4],
        })
    }

    fn unique_leader(&self) -> Option<ParticipantKey> {
        let mut scores = self
            .drivers
            .values()
            .filter(|driver| driver.state.connected)
            .map(|driver| (driver.state.key, driver.state.score));
        let (mut key, mut high) = scores.next()?;
        let mut tied = false;
        for (candidate, score) in scores {
            if score > high {
                key = candidate;
                high = score;
                tied = false;
            } else if score == high {
                tied = true;
            }
        }
        (!tied && high > 0).then_some(key)
    }

    /// L958: the HUD Leave (39/6 [instance, -1, -1]) in a race ends it through the results screen
    /// a race end shows (GameState 10, then 11 and the player's Close), as a forfeit: no
    /// completion, so no payout and no quest credit. Answering 39/19 alone left the client with no
    /// end screen and no HUD (native 2026-11-04); the generic loss set showed no screen at all.
    pub fn forfeit(
        &mut self,
        sender: ParticipantKey,
        packet: &[u8],
        now_ms: u64,
    ) -> Result<Option<Vec<DerbyAction>>, DerbyError> {
        let quit = packet.len() == 15
            && packet[..3] == [39, 0, 6]
            && read_i32(packet, 3) == self.instance_id
            && read_i32(packet, 7) == -1
            && read_i32(packet, 11) == -1;
        if !quit || self.phase != DerbyPhase::Running || !self.is_connected_human(sender) {
            return Ok(None);
        }
        self.forfeited = true;
        self.finish_match(now_ms).map(Some)
    }

    /// L958: the race was ended by its player's quit.
    pub fn forfeited(&self) -> bool {
        self.forfeited
    }

    pub fn finish_match(&mut self, now_ms: u64) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase != DerbyPhase::Running {
            return Ok(Vec::new());
        }
        let mut drivers: Vec<_> = self
            .drivers
            .values()
            .filter(|driver| driver.state.connected)
            .collect();
        drivers.sort_by(|left, right| {
            right
                .state
                .score
                .cmp(&left.state.score)
                .then_with(|| right.state.damage_dealt.cmp(&left.state.damage_dealt))
                .then_with(|| left.state.key.cmp(&right.state.key))
        });
        let mut actions = Vec::new();
        for driver in drivers {
            self.push_broadcast(&mut actions, self.state_message(driver.state.key))?;
        }
        self.phase = DerbyPhase::Results;
        self.phase_acks.clear();
        self.results_until_ms = Some(now_ms.saturating_add(self.rules.results_duration_ms));
        self.push_broadcast(&mut actions, DerbyMessage::GameState(10))?;
        Ok(actions)
    }

    /// Advance the server timers, including the native two-stage vehicle recovery.
    pub fn tick(&mut self, now_ms: u64) -> Result<Vec<DerbyAction>, DerbyError> {
        if self.phase == DerbyPhase::Lobby {
            if self
                .lobby_deadline_ms
                .is_some_and(|deadline| deadline <= now_ms)
            {
                self.phase = DerbyPhase::Aborted;
                self.lobby_deadline_ms = None;
                self.pickups.clear();
                let removal = crate::minigame::state_remove_packet(self.instance_id, self.game_id);
                return Ok(self
                    .connected_humans()
                    .into_iter()
                    .map(|key| DerbyAction {
                        recipients: vec![key],
                        packet: removal.clone(),
                    })
                    .collect());
            }
            return Ok(Vec::new());
        }
        if self.phase == DerbyPhase::Results {
            if self
                .results_until_ms
                .is_some_and(|deadline| deadline <= now_ms)
            {
                self.results_until_ms = None;
                self.phase = DerbyPhase::CloseEnabled;
                return self.broadcast_one(DerbyMessage::GameState(11));
            }
            return Ok(Vec::new());
        }
        // The native client settles each 34/10 grid car under gravity. Replaying its
        // airborne spawn transform during staging pulls it back up on every tick.
        if self.phase != DerbyPhase::Running {
            return Ok(Vec::new());
        }
        let mut actions = Vec::new();
        let due: Vec<u32> = (self.pickups_due.iter())
            .filter(|(_, (at, _))| *at <= now_ms)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            if let Some((_, pickup)) = self.pickups_due.remove(&id) {
                self.push_broadcast(&mut actions, DerbyMessage::CreatePickup(pickup_body(&pickup)))?;
                self.pickups.insert(id, pickup);
            }
        }
        // Inert placeholders stay at their known position; driven cars are stamped only on a step.
        if self.npc_driving.is_none() {
            for driver in self.drivers.values_mut().filter(|d| !d.state.human && d.pose.is_some()) {
                driver.pose_at_ms = Some(now_ms);
            }
        }
        actions.extend(self.drive_npcs(now_ms)?);
        if self.phase == DerbyPhase::Running {
            let due: Vec<_> = self.drivers.iter().filter_map(|(&key, driver)| {
                match driver.recovery? {
                    Recovery::ResetAt(at) if at <= now_ms => Some((key, false)),
                    Recovery::ReleaseAt(at) if at <= now_ms => Some((key, true)),
                    _ => None,
                }
            }).collect();
            for (key, release) in due {
                if !release && !self.grid_clear_for_reset(key, now_ms) {
                    continue;
                }
                let has_grid = self.grid_position(key).is_some();
                let driver = self.drivers.get_mut(&key).ok_or(UNKNOWN_DRIVER)?;
                if !release {
                    // Time from actual dispatch: never heal on the same tick as a late reset.
                    driver.recovery = Some(Recovery::ReleaseAt(now_ms.saturating_add(RESET_ANIMATION_MS)));
                    self.push_broadcast(&mut actions, DerbyMessage::ResetVehicle(key))?;
                    continue;
                }
                // Retail local and AI poses both returned to their own 34/10 transform, not
                // the wreck or a random marker. 34/5 is ignored by the local physics car.
                let pose = has_grid.then(|| driver.vehicle.grid_pose(key, now_ms));
                // A driven legacy NPC without an affine grid uses its usual first-placement
                // policy next step; never broadcast an all-zero matrix as a respawn.
                if has_grid || driver.state.human || self.npc_driving.is_some() {
                    driver.pose = pose;
                }
                driver.previous_npc_pose = None;
                driver.npc_contact_approach = None;
                driver.human_contact_origin = None;
                driver.human_ram_velocity = [0.0; 3];
                driver.npc_target = None;
                driver.driving_line = DrivingLine::New;
                driver.shoulder = None;
                driver.sim_speed = 0.0;
                driver.steering_yaw_rate = 0.0;
                driver.motion = motion::Motion::default();
                let human = driver.state.human;
                driver.pose_at_ms = (!human && driver.pose.is_some()).then_some(now_ms);
                driver.recovery = human.then(|| Recovery::AwaitingGridPoseUntil(
                    now_ms.saturating_add(self.rules.max_pose_age_ms)
                ));
                driver.state.health = self.rules.start_health;
                self.pose_jumps.remove(&key);
                // Relocation ends the old overlap, not the interval between paid hits.
                for (&(a, b), (_, touch)) in &mut self.contact_times {
                    if a == key || b == key { *touch = None; }
                }
                self.npc_contacts.retain(|&car, (_, other, _)| car != key && *other != key);
                if !human {
                    driver.state.boost = BOOST_CAPACITY;
                    if let Some(pose) = pose {
                        self.push_broadcast(&mut actions, DerbyMessage::VehiclePose(pose))?;
                    }
                }
                self.push_broadcast(&mut actions, self.state_message(key))?;
            }
        }
        let expired: Vec<_> = self
            .drivers
            .iter()
            .flat_map(|(key, driver)| {
                [
                    (*key, 3, driver.state.shield_until_ms),
                    (*key, 4, driver.state.attack_until_ms),
                    (*key, 5, driver.state.ultimate_until_ms),
                ]
            })
            .filter_map(|(key, category, expiry)| {
                expiry
                    .filter(|deadline| *deadline <= now_ms)
                    .map(|_| (key, category))
            })
            .collect();
        for (key, category) in expired {
            let state = &mut self.drivers.get_mut(&key).ok_or(UNKNOWN_DRIVER)?.state;
            match category {
                3 => state.shield_until_ms = None,
                4 => state.attack_until_ms = None,
                _ => state.ultimate_until_ms = None,
            }
            // 34/17 has no driver key: it always switches off the recipient's own effect.
            self.push_to(&mut actions, key, DerbyMessage::ItemExpired(category))?;
        }
        let timed_out = self.started_at_ms.is_some_and(|started| {
            self.rules
                .time_limit_ms
                .is_some_and(|limit| now_ms.saturating_sub(started) >= limit)
        });
        if timed_out {
            actions.extend(self.finish_match(now_ms)?);
        }
        Ok(actions)
    }

    /// (R) Assign opponents and simulate one bounded step per pose period. Later cars in the
    /// step see their neighbours' new positions, so they cannot both occupy the same gap.
    fn drive_npcs(&mut self, now_ms: u64) -> Result<Vec<DerbyAction>, DerbyError> {
        let Some(npc) = self.npc_driving else {
            return Ok(Vec::new());
        };
        let elapsed_ms = match self.npc_stepped_ms {
            Some(last) if now_ms.saturating_sub(last) < npc.pose_interval_ms => {
                return Ok(Vec::new());
            }
            Some(last) => now_ms - last,
            None => 0,
        };
        self.npc_stepped_ms = Some(now_ms);
        let radius = self.rules.contact_radius_m;
        let anchor = self
            .drivers
            .values()
            .filter(|driver| driver.state.human && driver.state.connected)
            .find_map(|driver| driver.pose.as_ref().and_then(pose_position));
        let mut keys = [ParticipantKey(0); MAX_DERBY_DRIVERS];
        let mut positions = [None; MAX_DERBY_DRIVERS];
        let mut claimed = [0u8; MAX_DERBY_DRIVERS];
        let mut grid_drop = [false; MAX_DERBY_DRIVERS];
        let mut reserved = [None; MAX_DERBY_DRIVERS];
        let count = self.drivers.len();
        let npc_count = self.npc_count();
        let mut needs_ring = false;
        let mut cooling = [false; MAX_DERBY_DRIVERS];
        for (i, (&key, driver)) in self.drivers.iter().enumerate() {
            keys[i] = key;
            positions[i] = driver.pose.as_ref().and_then(pose_position);
            grid_drop[i] = !driver.state.human && !driver.motion.initialized && driver.pose.is_some();
            reserved[i] = self.grid_reserved(key).or_else(|| {
                let at = positions[i]?;
                (driver.state.health > 0 && (driver.motion.dropping || (grid_drop[i]
                    && self.driving_surface.as_ref().is_some_and(|s| at[1] > s.sample(at).0 + 0.001))))
                    .then_some(at)
            });
            if !driver.state.human {
                needs_ring |= positions[i].is_none() && driver.state.health > 0;
                cooling[i] = self.npc_bumped_ms.get(&key).is_some_and(|t| {
                    now_ms.saturating_sub(*t) < npc.bump_interval_ms
                });
                if driver.state.health == 0 {
                    positions[i] = None;
                }
            }
        }
        if needs_ring && let Some(anchor) = anchor {
            // All occupied slots (including higher-numbered humans) must be visible before
            // placing any legacy car. Never use an overlapping ring point as a driven pose.
            let mut slot = 0;
            for (i, key) in keys[..count].iter().enumerate() {
                let d = &self.drivers[key];
                if d.state.human { continue; }
                if d.state.health > 0 && positions[i].is_none() {
                    positions[i] = (0..=2 * count).find_map(|step| {
                        let r = npc.spawn_radius_m.max(radius) + step as f32 * (2.0 * radius);
                        let mut p = ring(anchor, slot, npc_count, r);
                        if let Some(surface) = &self.driving_surface { p[1] = surface.sample(p).0; }
                        let clear = positions[..count].iter().flatten().all(|q| distance_squared(*q, p) >= radius * radius)
                            && reserved[..count].iter().flatten().all(|q| (q[0] - p[0]).hypot(q[2] - p[2]) >= radius);
                        clear.then_some(p)
                    });
                }
                slot += 1;
            }
        }
        // Every observer sees the start of the tick, not another car's future endpoint.
        let observers = (self.tactics.reaction_window_ms != 0 && self.tactics.dodge_cooldown_ms != 0)
            .then(|| evasion::observations(self, &keys[..count], &positions, now_ms, npc.speed_mps));
        let mut repairs = [None; MAX_DERBY_DRIVERS];
        let mut unavailable = cooling;
        if self.tactics.repair_seek_health_pct != 0 && !self.pickups.is_empty() {
            for (i, &key) in keys[..count].iter().enumerate() {
                let driver = &self.drivers[&key];
                if !driver.state.human && let Some(from) = positions[i] {
                    repairs[i] = self.repair_goal(driver, from);
                    unavailable[i] |= repairs[i].is_some();
                }
            }
        }
        // Give each available human one challenger, not a convoy. A living car ready
        // to ram can relieve a cooling one; otherwise finish the pursuit already underway.
        let mut human_target = [None; MAX_DERBY_DRIVERS];
        for _ in 0..npc.human_chasers {
            let mut best = None;
            for (j, &human) in keys[..count].iter().enumerate() {
                let Some(goal) = positions[j] else { continue };
                let victim = &self.drivers[&human];
                if claimed[j] != 0 || !victim.state.human || !victim.state.connected
                    || victim.state.health == 0 || victim.recovery.is_some()
                {
                    continue;
                }
                for (i, &key) in keys[..count].iter().enumerate() {
                    let Some(from) = positions[i] else { continue };
                    let driver = &self.drivers[&key];
                    if driver.state.human || driver.state.health == 0 || human_target[i].is_some() || repairs[i].is_some() {
                        continue;
                    }
                    // A parked human already has a challenger backing up for another run.
                    // Do not pull a rival out of its own fight until the human leaves that site.
                    let covering = driver.npc_target == Some(human)
                        && self.npc_contacts.get(&key).is_some_and(|&(_, other, site)|
                            other == human && distance_squared(site, goal) <= radius * radius
                                && (victim.human_ram_velocity[0].hypot(victim.human_ram_velocity[2]) < npc.speed_mps * 0.2
                                    || distance_squared(site, goal) <= (0.2 * radius).powi(2)));
                    let screened = self.driving_surface.as_ref()
                        .is_some_and(|surface| barriers::separated(&surface.barriers, from, goal));
                    let rank = (cooling[i] && !covering, screened, driver.npc_target != Some(human),
                        distance_squared(from, goal).to_bits(), i, j);
                    if best.is_none_or(|current| rank < current) {
                        best = Some(rank);
                    }
                }
            }
            let Some((_, _, _, _, i, j)) = best else { break };
            human_target[i] = Some(j);
            claimed[j] += 1;
        }
        let podium = self.podium(&keys[..count]);
        let finish = podium.as_ref().and_then(|board| self.assign_finisher(board, &keys[..count],
            &positions[..count], &unavailable[..count], now_ms, npc, &mut human_target, &mut claimed));
        if self.tactics.flankers != 0 {
            self.assign_flanks(&keys[..count], &positions[..count], &unavailable[..count],
                now_ms, npc, &mut human_target, &mut claimed);
        }
        let mut actions = Vec::new();
        // Only a car stopped by its assigned bumper needs a separate incoming velocity.
        let mut incoming = [None; MAX_DERBY_DRIVERS];
        for (i, &key) in keys[..count].iter().enumerate() {
            if self.phase != DerbyPhase::Running {
                break;
            }
            if self.drivers[&key].state.human {
                continue;
            }
            if self.drivers[&key].state.health == 0 {
                positions[i] = None;
                let driver = self.drivers.get_mut(&key).ok_or(UNKNOWN_DRIVER)?;
                if matches!(driver.recovery, Some(Recovery::ResetAt(at)) if now_ms < at)
                    && let Some(pose) = wreck::step(driver, now_ms, elapsed_ms.min(2 * npc.pose_interval_ms).min(1_000),
                        self.driving_surface.as_deref(), radius * 0.6, i, &positions[..count], &reserved[..count])
                {
                    self.push_broadcast(&mut actions, DerbyMessage::VehiclePose(pose))?;
                }
                continue;
            }
            let Some(from) = positions[i] else { continue };
            let driver = &self.drivers[&key];
            let prior = driver.pose;
            let prior_at = driver.pose_at_ms;
            let pose_elapsed_ms = prior_at.map_or(0, |at| now_ms.saturating_sub(at));
            // Never replay a long scheduling gap as a single teleport.
            let step_ms = pose_elapsed_ms.min(elapsed_ms).min(2 * npc.pose_interval_ms).min(1_000);
            let seconds = step_ms as f32 / 1_000.0;
            let contact = self.npc_contacts.get(&key).copied().filter(|(time, _, _)| {
                now_ms.saturating_sub(*time) < npc.bump_interval_ms
            });
            let cooling = cooling[i];
            let protected = |state: &DerbyDriverState| {
                state.shield_until_ms.max(state.ultimate_until_ms).is_some_and(|end| end > now_ms)
            };
            let aggression = tactics::risk(self.aggression_pct, driver.state.health,
                self.rules.start_health, protected(&driver.state));
            // A contact is an edge, not a timed command. Do not restart an exit
            // on successive steps while its damage cooldown is still running.
            let new_contact = self.npc_contacts.get(&key)
                .filter(|(at, _, _)| prior_at.is_some_and(|last| *at >= last))
                .and_then(|&(_, other, _)| self.drivers.get(&other))
                .filter(|other| other.state.health > 0 && other.state.connected)
                .and_then(|other| other.pose.as_ref().and_then(pose_position))
                .filter(|&at| distance_squared(from, at) <= radius * radius);
            // A pickup is a destination, never an opponent. Opponent prediction,
            // contact rewards and the shared physical pickup claim stay separate.
            let repair = repairs[i];
            let target = repair.is_none().then(|| human_target[i]
                .filter(|&j| self.drivers[&keys[j]].state.health > 0)
                .and_then(|j| Some((j, positions[j]?)))
                .or_else(|| {
                    let [hx, hz] = driver.facing_xz();
                    (0..count).filter_map(|j| {
                        let opponent = &self.drivers[&keys[j]];
                        (i != j && opponent.state.connected && opponent.state.health > 0
                            && opponent.recovery.is_none()).then_some((j, positions[j]?))
                    }).min_by_key(|&(j, at)| {
                        let other = &self.drivers[&keys[j]];
                        let (dx, dz) = (at[0] - from[0], at[2] - from[2]);
                        let gap = dx.hypot(dz);
                        let (nx, nz) = (dx / gap.max(0.001), dz / gap.max(0.001));
                        let [vx, _, vz] = other.driving_velocity();
                        let cruise = npc.speed_mps.max(0.1);
                        let leaving = ((vx * nx + vz * nz) / cruise).clamp(0.0, 2.0);
                        let mobile = (vx.hypot(vz) / cruise).min(2.0);
                        let [fx, fz] = other.facing_xz();
                        let front = (-fx * nx - fz * nz).max(0.0);
                        // How much course change this car needs before it can build speed.
                        let turn = 1.0 - (hx * nx + hz * nz).clamp(-1.0, 1.0);
                        let health = other.state.health as f32 / self.rules.start_health as f32;
                        // A car screening the final approach makes the inner car
                        // expensive to reach. Don't penalize traffic beyond either end.
                        let screened = positions[..count].iter().enumerate().any(|(k, p)| {
                            let Some(p) = p else { return false };
                            if k == i || k == j || self.drivers[&keys[k]].state.health == 0 { return false; }
                            let (x, z) = (at[0] - p[0], at[2] - p[2]);
                            let behind = x * nx + z * nz;
                            behind > 0.0 && behind < gap.min(2.5 * radius)
                                && (x * nz - z * nx).abs() < 0.8 * radius && (p[1] - at[1]).abs() < radius
                        });
                        let walled = self.driving_surface.as_ref()
                            .is_some_and(|s| barriers::separated(&s.barriers, from, at));
                        let exposed = !screened && !walled && !protected(&other.state)
                            && gap <= 2.0 * radius + driver.sim_speed.max(npc.speed_mps)
                            && tactics::bumper_line(from, [hx, hz], at, 0.8 * radius);
                        let committed = driver.npc_target == Some(keys[j]) && !cooling
                            && !screened && !walled && !protected(&other.state)
                            && (exposed || driver.pose.is_some_and(|p| p.flags[3] != 0));
                        // Distance in metres plus the equivalent cost of turning, chasing
                        // a departing rival or approaching its nose. An incumbent gets
                        // two radii of hysteresis; a clearly better rival can take its place.
                        let pressure = podium.as_ref().map_or(0.0, |board| {
                            if board.weight[j] == 0 || claimed[j] > self.tactics.flankers || screened || walled
                                || protected(&other.state) || gap > radius + 2.0 * npc.speed_mps
                                || !self.sees_car(i, j, &keys[..count], &positions[..count], now_ms)
                            { return 0.0; }
                            radius * f32::from(board.weight[j]) * f32::from(self.tactics.podium_pressure_pct)
                                * 0.01 * (2.0 - health)
                        });
                        let cost = gap + turn * npc.speed_mps / npc.turn_rate_deg_s.to_radians()
                            + radius * (leaving + mobile * 0.5 + tactics::matchup(aggression,
                                health, front, protected(&other.state)) + f32::from(claimed[j])
                                + if screened { 2.5 } else { 0.0 }
                                + if driver.npc_target == Some(keys[j]) { 0.0 } else { 2.0 });
                        (other.state.human && pressure == 0.0, human_target[j].is_some(),
                            contact.is_some_and(|(_, hit, _)| hit == keys[j]),
                            matches!(driver.driving_line, DrivingLine::Exit { .. }) && gap < 2.0 * radius && !exposed,
                            walled, !committed, matches!(driver.driving_line, DrivingLine::Exit { .. }) && !exposed,
                            (cost - pressure).max(0.0).to_bits())
                    })
                })).flatten();
            let mut motion = driver.motion;
            let prior_heading = if motion.initialized { motion.heading } else {
                prior.map_or(0.0, |p| f32::from_bits(p.transform_bits[8]).atan2(f32::from_bits(p.transform_bits[10])))
            };
            let surface = self.driving_surface.as_deref();
            if !motion.initialized { motion.place(from, surface, prior, prior_heading); }
            let traction = motion.traction();
            let mut position = from;
            let mut heading = prior_heading;
            let (mut yaw_step, mut steering) = (0.0, 0.0);
            let fresh_target = target.is_some_and(|(j, _)| {
                let opponent = &self.drivers[&keys[j]];
                !opponent.state.human || opponent.pose_at_ms.and_then(|at| now_ms.checked_sub(at))
                    .is_some_and(|age| age <= self.rules.max_pose_age_ms.min(NPC_CONTACT_WINDOW_MS))
            });
            let other_speed = target.map_or([0.0; 3], |(j, _)| self.drivers[&keys[j]].driving_velocity());
            let continuous_motion = target.is_some_and(|(j, _)| !self.drivers[&keys[j]].state.human)
                || other_speed[0].hypot(other_speed[2]) <= 2.25 * npc.speed_mps + 0.01;
            let rival_facing = target.map_or([0.0; 2], |(j, _)| self.drivers[&keys[j]].facing_xz());
            let (sx, sz) = prior_heading.sin_cos();
            let lane_to_target = fresh_target && target.is_some_and(|(_, at)|
                tactics::bumper_line(from, [sx, sz], at, 0.8 * radius)
                    && surface.is_none_or(|s| !barriers::separated(&s.barriers, from, at)));
            // A lone survivor can otherwise park on the last opponent's reset column
            // indefinitely. Use the normal exit manoeuvre, never a hit or a teleport.
            let obstruction = new_contact.or_else(|| self.pending_reset_at(from, now_ms));
            let line = driver.driving_line.course(from, prior_heading, target.map(|(_, at)| at), rival_facing,
                target.is_some_and(|(j, _)| driver.npc_target == Some(keys[j])),
                obstruction, fresh_target, lane_to_target, driver.sim_speed, radius, npc, step_ms);
            let release = match line {
                DrivingLine::Exit { bearing, reverse, .. } => Some((bearing, reverse)),
                _ => None,
            };
            let mut sim_speed = 0.0;
            let meter_seconds = pose_elapsed_ms.min(elapsed_ms) as f32 / 1_000.0;
            let motor = driver.motor;
            let boost_cost = motor.drain * meter_seconds;
            let active = |until: Option<u64>| until.is_some_and(|end| end > now_ms);
            let ultimate = active(driver.state.ultimate_until_ms);
            let mut charge = driver.state.boost;
            let mut boosting = false;
            if let Some((j, _)) = target
                && human_target[i].is_none()
            {
                claimed[j] += 1;
            }
            let mut shoulder = driver.shoulder.filter(|_| release.is_none() && target.is_some_and(|(j, goal)|
                driver.npc_target == Some(keys[j]) && surface.is_some_and(|s| s.sample(goal).0 > from[1])));
            let dodge = observers.as_ref().and_then(|seen| {
                (traction && !motion.skidding && seconds > 0.0 && now_ms >= motion.dodge_ready_at
                    && pose_elapsed_ms <= self.rules.max_pose_age_ms.min(NPC_CONTACT_WINDOW_MS))
                    .then(|| seen.plan(i, driver, motion, self.tactics, surface,
                        &reserved[..count], radius, ultimate, npc.speed_mps,
                        finish.filter(|&(attacker, _)| attacker == i).map(|(_, king)| king))).flatten()
            });
            if let Some(dodge) = dodge {
                charge -= dodge.apply(&mut motion, ultimate);
                motion.dodge_ready_at = now_ms.saturating_add(u64::from(self.tactics.dodge_cooldown_ms));
            }
            let traction = traction && dodge.is_none() && !motion.skidding;
            let supply = if traction && fresh_target && release.is_none() && shoulder.is_none()
                && self.tactics.reaction_window_ms != 0 && !self.pickups.is_empty()
            {
                target.and_then(|(_, at)| self.supply_on_run(driver, from, at, now_ms, npc.speed_mps))
            } else { None };
            let pickup = repair.or(supply);
            if traction && let Some(goal) = pickup.or_else(|| target.map(|(_, at)| at)).or_else(|| release.map(|_| from)) {
                let dx = goal[0] - from[0];
                let dz = goal[2] - from[2];
                let gap = dx.hypot(dz);
                let mut wanted = if gap > f32::EPSILON { dx.atan2(dz) } else { prior_heading };
                let clearance = 0.8 * radius;
                let reverse = release.is_some_and(|(_, reverse)| reverse);
                let too_high = gap <= radius && (goal[1] - from[1]).abs() >= clearance;
                let via = if release.is_none() && let Some(s) = surface {
                    if shoulder.is_none() { shoulder = tactics::shoulder(s, from, goal, clearance, self.climb_max_grade_pct); }
                    let via = shoulder.as_mut().and_then(|p| p.via(from, clearance));
                    if via.is_none() { shoulder = None; }
                    via
                } else { None };
                let attacking = pickup.is_none() && release.is_none() && via.is_none() && !too_high;
                if let Some((bearing, _)) = release {
                    wanted = if reverse { bearing + std::f32::consts::PI } else { bearing };
                } else if let Some(p) = via {
                    wanted = (p[0] - from[0]).atan2(p[2] - from[2]);
                } else if attacking && fresh_target && npc.speed_mps > 0.0
                    && continuous_motion
                {
                    // Lead only the approach. Fade to the observed chassis near
                    // contact; jumps, stale samples and packet velocity are not leads.
                    let departing = (dx * other_speed[0] + dz * other_speed[2]) / gap.max(clearance);
                    let closing = (driver.sim_speed.max(npc.speed_mps) - departing).max(0.5 * npc.speed_mps);
                    let lead_s = ((gap - clearance).max(0.0) / closing).min(0.8);
                    if lead_s > 0.0 {
                        let (mut x, mut z) = (dx + other_speed[0] * lead_s, dz + other_speed[2] * lead_s);
                        if let Some((j, _)) = target {
                            let [fx, fz] = rival_facing;
                            let front = (-(dx * fx + dz * fz) / gap).clamp(-1.0, 1.0);
                            let across = dz * fx - dx * fz;
                            let side = if across.abs() > 0.2 * radius { across.signum() }
                                else if (i + j) % 2 == 0 { 1.0 } else { -1.0 };
                            // Approach the near flank rather than always pointing at the
                            // nose. Taper the offset away at the bumpers; never hit that offset.
                            // Start straightening before the final bumper sample.
                            // A fast car travels several car lengths while changing bearing.
                            let runout = (2.0 * radius).max(driver.sim_speed.max(0.0)
                                / npc.turn_rate_deg_s.to_radians().max(f32::EPSILON));
                            let width = clearance * ((gap - clearance) / runout).min(1.0);
                            let flank = side * front.max(0.0) * width;
                            let rear = 0.5 * (1.0 - front.abs()) * width;
                            x += fz * flank - fx * rear;
                            z -= fx * flank + fz * rear;
                        }
                        wanted = x.atan2(z);
                    }
                }
                if prior.is_none() {
                    heading = wanted; // A ring placement has no previous chassis orientation.
                } else if let Some(previous) = prior.as_ref().filter(|_| seconds > 0.0 && npc.speed_mps > 0.0) {
                    let mut victim = target.filter(|_| attacking).map(|(j, _)| j);
                    let forward = driver.sim_speed;
                    let holding = previous.flags[3] != 0;
                    let alignment = (wanted - prior_heading).cos();
                    // Forecast throttle only; scoring and solid contacts still use actual poses.
                    let mut climbing = false;
                    let charged = ultimate || (charge >= boost_cost && (holding || charge >= 0.75 * motor.drain));
                    if !reverse && forward >= 0.0 && pose_elapsed_ms <= (3 * npc.pose_interval_ms).min(1_000)
                        && (charged || (surface.is_some() && self.climb_boost_grade_pct != 0))
                    {
                        let lane = 0.8 * (forward + 0.4 * motor.boost_accel).min(3.6 * npc.speed_mps);
                        let end = [from[0] + sx * lane, from[1], from[2] + sz * lane];
                        let intercept = (attacking && fresh_target && continuous_motion).then(|| {
                            let moving = std::array::from_fn(|k| goal[k] + 0.8 * other_speed[k]);
                            pair_contact::entry(from, goal, end, moving, clearance)
                        }).flatten();
                        let target_speed = (sx * other_speed[0] + sz * other_speed[2])
                            .clamp(-3.6 * npc.speed_mps, 3.6 * npc.speed_mps);
                        let run = intercept.map_or(lane, |t| lane * t);
                        let road = surface.map_or(Some(false), |s| tactics::climbing(
                            s, from, [sx, sz], run, clearance, self.climb_boost_grade_pct, self.climb_max_grade_pct));
                        let pull = attacking && fresh_target && if holding {
                            alignment > 0.45 && forward > 0.4 * npc.speed_mps
                        } else {
                            intercept.is_some_and(|t| t > 0.0 && forward >= (0.6 - 0.35 * aggression) * npc.speed_mps
                                && alignment > 0.88 - 0.4 * aggression)
                                || (alignment > 0.98 - 0.10 * aggression && forward >= 0.65 * npc.speed_mps
                                    && gap - clearance > (lane - 0.8 * target_speed).max(2.0 * radius))
                        };
                        let clear = (pull || road == Some(true)) && road.is_some()
                            && surface.is_none_or(|s| s.drive_obstruction(from, [sx, sz], run, clearance * 0.5).is_none())
                            && positions[..count].iter().enumerate().all(|(k, at)| {
                                let Some(at) = at else { return true };
                                if k == i || (pull && Some(k) == victim) { return true; }
                                let (x, z) = (at[0] - from[0], at[2] - from[2]);
                                let along = x * sx + z * sz;
                                let across = x * sz - z * sx;
                                if along <= 0.0 || along >= run + clearance || across.abs() >= clearance { return true; }
                                let y = surface.map_or(from[1], |s| s.sample(
                                    [from[0] + sx * along, from[1], from[2] + sz * along]).0);
                                across * across + (at[1] - y).powi(2) >= clearance * clearance
                            });
                        let clear = clear && (via.is_none() || alignment > 0.92);
                        climbing = clear && !pull;
                        if climbing {
                            // Drive the supported uphill lane, not a crawl at full lock
                            // trying to point at a rival on the other side of the bank.
                            wanted = prior_heading;
                            victim = None;
                        }
                        // Buy the rise and retain cruise speed at the crest. Spending
                        // the whole tank here sends the car past its next turn in flight.
                        let needs_power = shoulder.is_none_or(|p| forward * forward
                            < npc.speed_mps * npc.speed_mps + 2.0 * motion::GRAVITY * p.rise_left(from[1]));
                        boosting = charged && clear && (pull || needs_power);
                    }
                    // (R) Retail slot 6 under throttle, before its first boost: 3.7, 6.8,
                    // 14.6 and 27.7 m/s at +0.81, 1.63, 2.44 and 3.26 s. Higher revs pull
                    // harder. Straight speed scales with the row; cruise is not top gear.
                    let normal_top = 2.5 * npc.speed_mps;
                    let accel = (1.6 * (forward - 4.0)).clamp(4.25, 16.5);
                    let next = if reverse || surface.is_some_and(|s|
                        barriers::back_out(s, from, prior_heading, clearance, forward, npc.speed_mps)) {
                        (forward - 28.0 * seconds).max(-npc.speed_mps)
                    } else if forward < 0.0 {
                        (forward + 28.0 * seconds).min(0.0)
                    } else {
                        // Release boost without instantly shedding its momentum. Clean
                        // retail off-boost samples above 25 m/s coast at about -1.5 m/s².
                        let coast_speed = if forward > normal_top {
                            (forward - 1.5 * seconds).max(normal_top)
                        } else { (forward + accel * seconds).min(normal_top) };
                        if boosting {
                            (forward + motor.boost_accel * seconds).min(3.6 * npc.speed_mps)
                        } else { coast_speed }
                    };
                    let reach = next * seconds;
                    // Pursue a stale transform but don't enter its bumper while waiting for news.
                    // On a live lane steer the full step first; only a real intersection stops it.
                    let travel = if attacking && !fresh_target && !climbing && reach > 0.0
                        && self.driving_surface.as_ref().is_none_or(|s| !barriers::separated(&s.barriers, from, goal))
                    {
                        let dy = goal[1] - from[1];
                        reach.min((gap - (clearance * clearance - dy * dy).max(0.0).sqrt()).max(0.0))
                    } else { reach };
                    (position, yaw_step, steering, sim_speed) = steer_clear(
                        from, previous, driver.steering_yaw_rate, prior_heading, wanted, travel,
                        seconds, &npc, gap, clearance, i, victim, &positions[..count],
                        surface,
                    );
                    // Use the achieved speed after wheel, rails and traffic, but before
                    // impact. Reaching the intended bumper is not a reason to lift early.
                    boosting &= sim_speed > 0.0 && (climbing || sim_speed > 0.35 * npc.speed_mps)
                        && sim_speed >= forward * if holding { 0.5 } else { 0.95 };
                    heading += yaw_step;
                }
            }
            let solid = 0.6 * radius;
            if prior.is_none() { motion.place(from, surface, None, heading); }
            let before = motion;
            let planned = position;
            position = motion.advance(from, planned, heading, seconds, surface, solid,
                i, &positions[..count], &reserved[..count]);
            let coast_speed = motion.forward_speed();
            if !traction || coast_speed == 0.0 { sim_speed = coast_speed; }
            if !motion.traction() { boosting = false; steering = 0.0; }
            let mut stopped_at_bumper = false;
            if let Some((j, goal)) = target
                && traction && motion.traction() && fresh_target && release.is_none() && sim_speed > 0.0
                && let Some(t) = pair_contact::entry(from, goal, position, goal, solid)
                // A driver placed inside another bumper can still drive out of it.
                && (t > 0.0 || (0..3).map(|k| (goal[k] - from[k]) * (position[k] - from[k])).sum::<f32>() > 0.0)
            {
                let at = pair_contact::point(from, position, t);
                if self.driving_surface.as_ref().is_none_or(|s| !barriers::separated(&s.barriers, at, goal)) {
                    if t > 0.0 { incoming[i] = Some((j, velocity(from, position, pose_elapsed_ms))); }
                    position = at;
                    // Steering chose the heading of this straight swept chord. A bumper
                    // shortens it without rotating it; at zero travel the wheels never turn the body.
                    if t == 0.0 {
                        yaw_step = 0.0;
                        heading = prior_heading;
                    }
                    motion = before;
                    position[1] = motion.advance(from, pair_contact::point(from, planned, t),
                        heading, seconds * t, surface, solid, i, &positions[..count], &reserved[..count])[1];
                    // The bumper clips tread travel, not the clock of the suspension.
                    // Flight/roll steps already swept all bodies inside Motion::advance.
                    motion.stopped();
                    position = motion.advance(position, position, heading, seconds * (1.0 - t),
                        surface, solid, i, &positions[..count], &reserved[..count]);
                    stopped_at_bumper = true;
                    sim_speed = 0.0;
                    boosting &= t > 0.0;
                }
            }
            positions[i] = Some(position);
            if stopped_at_bumper { motion.stopped(); }
            let mut speed = velocity(from, position, pose_elapsed_ms);
            // The first driven sample follows native staging, not a four-second driven chord.
            if elapsed_ms == 0 && grid_drop[i] { speed = [0.0; 3]; }
            speed = motion.velocity(&before, speed);
            // Every step while alive, moving or not: the client interpolates a car from its pose
            // stream and velocity, and retail's AI poses arrive every 51 ms with a real velocity.
            charge = if boosting {
                if ultimate { charge } else { (charge - boost_cost).max(0.0) }
            } else if dodge.is_some_and(|d| d.uses_boost()) {
                charge
            } else {
                (charge + motor.refill * meter_seconds).min(BOOST_CAPACITY)
            };
            let yaw_rate = if pose_elapsed_ms == 0 { 0.0 } else {
                yaw_step * 1_000.0 / pose_elapsed_ms as f32
            };
            let flags = [active(driver.state.shield_until_ms), active(driver.state.attack_until_ms),
                ultimate, boosting].map(u8::from);
            let angular = motion.angular(&before, yaw_rate, pose_elapsed_ms as f32 / 1_000.0);
            let input = if traction && motion.traction() { speed[0] * heading.sin() + speed[2] * heading.cos() } else { 0.0 };
            let pose = npc_pose(key, motion.frame(position), speed, angular, input, steering, flags, now_ms);
            let driver = self.drivers.get_mut(&key).ok_or(UNKNOWN_DRIVER)?;
            driver.state.boost = charge;
            driver.npc_target = target.map(|(j, _)| keys[j]);
            driver.driving_line = line;
            driver.shoulder = shoulder;
            driver.sim_speed = sim_speed;
            driver.steering_yaw_rate = yaw_rate;
            driver.motion = motion;
            driver.previous_npc_pose = prior_at.map(|at| (at, from)).filter(|_| !grid_drop[i] && !before.dropping);
            driver.npc_contact_approach = incoming[i].map(|(j, v)| (keys[j], v));
            driver.pose = Some(pose);
            driver.pose_at_ms = Some(now_ms);
            self.observe_separation(key, position);
            self.push_broadcast(&mut actions, DerbyMessage::VehiclePose(pose))?;
            if let Some((j, goal)) = target
                && self.drivers[&keys[j]].state.human
                && self.drivers[&key].previous_npc_pose.is_some()
                // Unlike two NPC steps, a human observation has no aligned start
                // sample. Both final bumpers must meet; leading is steering only.
                && release.is_none()
                // Chase the last known position, but don't damage a human or spend a ram
                // there after their updates stopped. Only server receipt times are comparable.
                && fresh_target
                && distance_squared(position, goal) <= (0.8 * radius).powi(2)
                && let Some(t) = pair_contact::entry(from, goal, position, goal, 0.8 * radius)
            {
                let at = pair_contact::point(from, position, t);
                if self.driving_surface.as_ref().is_some_and(|s| barriers::separated(&s.barriers, at, goal)) {
                    continue;
                }
                let approach = incoming[i].map_or_else(|| velocity(from, position, pose_elapsed_ms), |(_, v)| v);
                let human = &self.drivers[&keys[j]];
                let other = human.report_motion().map_or([0.0; 3], |(_, v)| v);
                if other == [0.0; 3] && let Some(parked_at) = human.pose_at_ms {
                    self.parked_contact([key, keys[j]], from, position, goal, approach,
                        [now_ms - pose_elapsed_ms, now_ms], parked_at);
                }
                if !cooling && let Some(impact) = self.measured_impact([key, keys[j]], [at, goal], [approach, other])
                {
                    self.npc_hit(key, keys[j], impact, [at, goal], now_ms, &mut actions)?;
                } else if stopped_at_bumper || distance_squared(position, goal) <= solid * solid {
                    // A slow approach in the outer contact band can still finish its
                    // run. Release without damage only once the bodies actually meet.
                    self.npc_contacts.insert(key, (now_ms, keys[j], goal));
                }
            }
        }
        self.rival_contacts(&keys[..count], &positions[..count], &incoming[..count], now_ms, &mut actions)?;
        // Collect only on an actual simulation step, not on another room tick at
        // the same timestamp or on the placement that ends a reset animation.
        if self.phase == DerbyPhase::Running && !self.pickups.is_empty() {
            for (i, &key) in keys[..count].iter().enumerate() {
                let driver = &self.drivers[&key];
                if !driver.state.human && driver.state.connected && driver.state.health > 0
                    && driver.recovery.is_none() && let Some(at) = positions[i]
                {
                    actions.extend(self.collect_pickup_at(key, at, now_ms)?);
                }
            }
        }
        Ok(actions)
    }

    pub fn disconnect(&mut self, key: ParticipantKey) -> Result<Vec<DerbyAction>, DerbyError> {
        if !self.humans.contains(&key) || !self.drivers.contains_key(&key) {
            return Ok(Vec::new());
        }
        self.drivers.remove(&key);
        self.humans.remove(&key);
        self.registered.remove(&key);
        self.phase_acks.remove(&key);
        self.countdown_acks.remove(&key);
        if self.human_count() == 0 {
            self.phase = DerbyPhase::Aborted;
            self.pickups.clear();
            return Ok(Vec::new());
        }
        let mut actions = Vec::new();
        self.push_broadcast(&mut actions, DerbyMessage::DestroyVehicle(key))?;
        self.push_broadcast(
            &mut actions,
            DerbyMessage::PlayerCount(self.human_count() as i32),
        )?;
        self.push_broadcast(
            &mut actions,
            DerbyMessage::NpcCount(self.npc_count() as i32),
        )?;
        Ok(actions)
    }

    /// Called after the common minigame layer validates its Close packet (26/42 and, if enabled,
    /// the 41/109 encounter leave). The client click is enabled only after derby state 11.
    /// F164 withholds derby payouts: every collision is a client `34/16` report, so no
    /// server-verified outcome exists to pay from. The Close still retires the match once.
    pub fn handle_close(
        &mut self,
        sender: ParticipantKey,
        packet: &[u8],
    ) -> Result<bool, DerbyError> {
        if self.phase != DerbyPhase::CloseEnabled
            || !self.is_connected_human(sender)
            || packet != [26, 0, 42, 0]
            || self.closed.contains(&sender)
        {
            return Ok(false);
        }
        self.closed.insert(sender);
        if self.closed.len() == self.human_count() {
            self.phase = DerbyPhase::Closed;
        }
        Ok(true)
    }

    fn is_connected_human(&self, key: ParticipantKey) -> bool {
        self.humans.contains(&key)
            && self
                .drivers
                .get(&key)
                .is_some_and(|driver| driver.state.human && driver.state.connected)
    }

    fn connected_humans(&self) -> Vec<ParticipantKey> {
        self.humans
            .iter()
            .copied()
            .filter(|key| self.is_connected_human(*key))
            .collect()
    }

    fn push_broadcast(
        &self,
        actions: &mut Vec<DerbyAction>,
        message: DerbyMessage,
    ) -> Result<(), DerbyError> {
        self.push_packet(actions, encode_inner(&message)?);
        Ok(())
    }

    /// One ready-made body to every connected human (none when nobody is connected).
    fn push_packet(&self, actions: &mut Vec<DerbyAction>, packet: Vec<u8>) {
        let recipients = self.connected_humans();
        if !recipients.is_empty() {
            actions.push(DerbyAction { recipients, packet });
        }
    }

    fn push_to(
        &self,
        actions: &mut Vec<DerbyAction>,
        recipient: ParticipantKey,
        message: DerbyMessage,
    ) -> Result<(), DerbyError> {
        if self.is_connected_human(recipient) {
            actions.push(DerbyAction {
                recipients: vec![recipient],
                packet: encode_inner(&message)?,
            });
        }
        Ok(())
    }

    fn broadcast_one(&self, message: DerbyMessage) -> Result<Vec<DerbyAction>, DerbyError> {
        let mut actions = Vec::new();
        self.push_broadcast(&mut actions, message)?;
        Ok(actions)
    }
}

fn ordered_pair(left: ParticipantKey, right: ParticipantKey) -> (ParticipantKey, ParticipantKey) {
    if left < right {
        (left, right)
    } else {
        (right, left)
    }
}

/// The derby pose carries a row-major 4x4; translation is in slots 12/13/14 (the same convention
/// proven for the kart weapon matrices). Non-finite matrices are not relayable or contactable.
fn pose_position(pose: &VehiclePose) -> Option<[f32; 3]> {
    if pose
        .transform_bits
        .iter()
        .any(|bits| !f32::from_bits(*bits).is_finite())
    {
        return None;
    }
    Some([
        f32::from_bits(pose.transform_bits[12]),
        f32::from_bits(pose.transform_bits[13]),
        f32::from_bits(pose.transform_bits[14]),
    ])
}

/// Tutorial 116734: rear > side > front. The relative weights are reconstructed
/// from the retail 10/20/~42 HP bands, not multipliers claimed by the client.
fn contact_aspect([from, to]: [[f32; 3]; 2], victim: Option<&VehiclePose>, rules: &DerbyRules) -> f32 {
    let Some(v) = victim else { return 1.0 };
    if distance_squared(from, to) > rules.contact_radius_m.powi(2) {
        return 1.0; // A historical sample can prove a hit, not its present-day side.
    }
    let dx = f64::from(from[0]) - f64::from(to[0]);
    let dz = f64::from(from[2]) - f64::from(to[2]);
    let fx = f64::from(f32::from_bits(v.transform_bits[8]));
    let fz = f64::from(f32::from_bits(v.transform_bits[10]));
    let along = dx * fx + dz * fz;
    let across = (dx * fz - dz * fx).abs();
    if along < -across {
        rules.panel_ratio
    } else if along > across {
        rules.panel_ratio.recip()
    } else {
        1.0
    }
}

fn distance_squared(left: [f32; 3], right: [f32; 3]) -> f32 {
    (left[0] - right[0]).powi(2) + (left[1] - right[1]).powi(2) + (left[2] - right[2]).powi(2)
}

/// Where NPC `slot` of `count` appears: evenly spaced on a ground-plane circle around `center`.
fn ring(center: [f32; 3], slot: usize, count: usize, radius: f32) -> [f32; 3] {
    let angle = std::f32::consts::TAU * slot as f32 / count as f32;
    [
        center[0] + radius * angle.cos(),
        center[1],
        center[2] + radius * angle.sin(),
    ]
}

fn angle_delta(from: f32, to: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (to - from + PI).rem_euclid(TAU) - PI
}

/// (R) Pick a clear course ahead, then sweep the step the chassis can actually turn
/// and drive this frame. A detour must not turn the matrix separately from its motion.
fn steer_clear(
    from: [f32; 3], previous: &VehiclePose, yaw: f32, prior: f32, wanted: f32, travel: f32,
    seconds: f32, npc: &NpcDriving, gap: f32, clearance: f32, own: usize,
    victim: Option<usize>, positions: &[Option<[f32; 3]>],
    surface: Option<&DrivingSurface>,
) -> ([f32; 3], f32, f32, f32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    // Each of the seven retail AI cars' increasing 34/5 steering inputs ramps at a
    // median 0.60 units/s. After release, yaw decays rather than reversing with the wheel.
    const STEER_RISE: f32 = 0.6;
    const YAW_RESPONSE_S: f32 = 0.18; // (R) median release time constant, 0.176 s.
    if travel == 0.0 { return (from, 0.0, 0.0, 0.0); }
    let wheel = f32::from_bits(previous.controls_bits[2]);
    let yaw_limit = npc.turn_rate_deg_s.to_radians();
    let direction = travel.signum();
    // A pursuing car backing out of a wall still wants its *nose* pointed at
    // the forward escape lane. A deliberate reverse exit plans a lane aft.
    let plan_sign = if victim.is_some() { 1.0 } else { direction };
    let room_in = |[sx, sz]: [f32; 2], length: f32, radius: f32, skip: Option<usize>| {
        let mut free = length;
        let mut blocker = None;
        for (j, &other) in positions.iter().enumerate() {
            let Some(other) = other else { continue };
            if j == own || Some(j) == skip { continue; }
            let (x, y, z) = (other[0] - from[0], other[1] - from[1], other[2] - from[2]);
            let along = x * sx + z * sz;
            if along <= 0.0 || along >= free + radius { continue; }
            let side = x * sz - z * sx;
            let chord2 = radius * radius - side * side - y * y;
            if chord2 > 0.0 {
                let entry = (along - chord2.sqrt()).max(0.0);
                if entry < free {
                    free = entry;
                    blocker = Some((x, y, z));
                }
            }
        }
        // Vehicle-to-vehicle clearance includes two chassis. Only one bumper approaches a wall.
        if let Some(hit) = surface.and_then(|s| s.drive_obstruction(from, [sx, sz], free, radius * 0.5)) {
            let [x, z] = hit.offset;
            return (hit.distance, Some((x, 0.0, z)), Some(hit.tangent));
        }
        (free, blocker, None)
    };
    let towards = |bearing: f32, sign: f32| {
        let (s, c) = bearing.sin_cos();
        [s * sign, c * sign]
    };
    let room = |bearing, length, radius| room_in(towards(bearing, plan_sign), length, radius, victim);
    // Plan a little outside the swept chassis. A grazing sightline should blend back
    // into pursuit, not alternate between driving straight and a 45-degree detour.
    let margin = clearance * 0.25;
    let envelope = clearance + margin;
    let mut look = travel.abs().max(2.0 * envelope + npc.speed_mps * YAW_RESPONSE_S);
    if surface.is_some_and(|s| !s.barriers.is_empty() || !s.banks.is_empty()) {
        let [vx, _, vz, _] = previous.vector_a_bits.map(f32::from_bits);
        look = look.max(vx.hypot(vz) / yaw_limit);
    }
    if victim.is_some() { look = look.min(gap); }
    let mut course = wanted;
    let (mut best, blocker, rail) = room(wanted, look, envelope);
    if let Some([tx, tz]) = rail {
        // Once following the wall, keep that side around the bend. The bearing
        // to a screened target switches sides as we pass its nearest rail point.
        let along = |[x, z]: [f32; 2], [tx, tz]: [f32; 2]| x * tx + z * tz;
        let tangent = [tx, tz];
        let existing = along(towards(prior, plan_sign), tangent);
        let goal = towards(wanted, plan_sign);
        let prefer = if existing.abs() >= std::f32::consts::FRAC_1_SQRT_2 {
            existing
        } else { along(goal, tangent) };
        let first = tangent.map(|v| v * prefer.signum());
        // Use the face vector itself: an angle round trip can point a nominal
        // tangent slightly into the wall, rejecting a clear turn at contact.
        let nose = |[x, z]: [f32; 2]| (x * plan_sign).atan2(z * plan_sign);
        for path in [first, first.map(|v| -v), goal.map(|v| -v)] {
            let candidate = nose(path);
            let (free, _, bend) = room_in(path, look, clearance, victim);
            if free >= look { course = candidate; break; }
            if free > best + margin { course = candidate; best = free; }
            // A tangent to the first chord can point into the next. Try the
            // continuation on that face before choosing a U-turn.
            if let Some(face) = bend {
                let next_path = face.map(|v| v * along(face, path).signum());
                let next = nose(next_path);
                let free = room_in(next_path, look, clearance, victim).0;
                if free >= look { course = next; break; }
                if free > best + margin { course = next; best = free; }
            }
        }
    } else if let Some((x, y, z)) = blocker {
        let bearing = (plan_sign * x).atan2(plan_sign * z);
        let distance = x.hypot(z);
        let radius = (envelope * envelope - y * y).sqrt();
        let width = if distance >= radius { (radius / distance).asin() } else {
            // Already in the planning margin: steer outward, not toward a tangent
            // we could only reach by pivoting indefinitely against the bumper.
            FRAC_PI_2 + (distance / radius).acos()
        };
        let route = angle_delta(bearing, wanted);
        let existing = angle_delta(bearing, prior);
        let tie = margin.atan2(distance);
        // Pass on the goal's side, not the old heading's side after a target change.
        // For a near-centred obstacle, keep the side already being driven.
        let side = if route.abs() >= tie { route.signum() }
            else if existing.abs() >= tie { existing.signum() }
            else if wheel != 0.0 { wheel.signum() * direction } else { 1.0 };
        for turn in [width, -width, FRAC_PI_2, -FRAC_PI_2, PI] {
            let candidate = bearing + side * turn;
            let free = room(candidate, look, clearance).0;
            if free >= look || free > best + margin {
                course = candidate;
                best = free;
                if free >= look { break; }
            }
        }
    }
    let error = angle_delta(prior, course);
    // Aim ahead of the coasting yaw so a nearly aligned driver unwinds the wheel
    // instead of overshooting and repeatedly requesting the opposite lock.
    let demand = direction * ((error / YAW_RESPONSE_S - yaw) / yaw_limit).clamp(-1.0, 1.0);
    // The native controller centres on release/opposite input, then builds up the
    // new input (vehicle +0x15d4); the remote client consumes this third control.
    let held = if demand * wheel > 0.0 { wheel.abs() } else { 0.0 };
    let steering = demand.signum() * demand.abs().min(held + STEER_RISE * seconds);
    let next_yaw = yaw + (direction * yaw_limit * steering - yaw) * (seconds / (YAW_RESPONSE_S + seconds));
    let turn = next_yaw * seconds;
    let heading = prior + turn;
    // Limit the speed *for this turn*, not a fraction of last frame's velocity every
    // tick. Compounding a steering correction stalls even a driver unwinding the wheel.
    let alignment = (course - heading).cos().max(0.0);
    let mut corner_limit = npc.speed_mps * (0.25 + 3.5 * alignment * alignment);
    let dir = towards(heading, direction);
    if let Some(goal) = victim.and_then(|j| positions[j])
        && direction > 0.0 && blocker.is_none()
    {
        if tactics::bumper_line(from, dir, goal, clearance) {
            // A bumper is wider than a point. Do not lift in a clear lane just
            // because steering is still correcting towards its centre.
            corner_limit = f32::INFINITY;
        } else if error.abs() > 0.05 {
            let bumper_angle = (clearance / gap.max(clearance)).asin();
            let bend = (error.abs() - bumper_angle).clamp(0.0, FRAC_PI_2).sin();
            let available_yaw = (next_yaw * error.signum()).max(0.35 * yaw_limit);
            if bend > 0.0 {
                corner_limit = corner_limit.min(gap * available_yaw / (2.0 * bend));
            }
            // Limit braking per step, not minimum speed: after passing a blocker,
            // the wheel can need a tighter turn than the row's cruise speed allows.
            let [vx, _, vz, _] = previous.vector_a_bits.map(f32::from_bits);
            corner_limit = corner_limit.max(vx.hypot(vz) - 28.0 * seconds);
        }
    }
    let desired = travel.abs().min(seconds * corner_limit);
    // The intended victim is not a free lane behind a reversing chassis.
    let skip = if direction > 0.0 { victim } else { None };
    let (ahead, hazard, wall) = room_in(dir, look.max(desired), clearance, skip);
    let (dir, length) = if let Some(tangent) = wall {
        // A static wall cancels inward motion at impact, not the whole throttle.
        // Re-sweep the actual broadcast chord: the slide must clear the next
        // segment at a joint and must not slip through a third car.
        if ahead < desired {
            let (slide, length) = barriers::slide(dir, desired, ahead, tangent);
            let (free, _, joint) = room_in(slide, length, clearance, skip);
            if let Some(face) = joint.filter(|_| ahead == 0.0 && free == 0.0) {
                // Both faces touch now: the first tangent may lead into the
                // second face even though its own tangent leads out of the bend.
                let (slide, length) = barriers::slide(dir, desired, 0.0, face);
                (slide, room_in(slide, length, clearance, skip).0)
            } else { (slide, free) }
        } else { (dir, desired) }
    } else if hazard.is_some() {
        // Reserve the distance the wheel needs to turn away from a moving bumper.
        let turn_time = (2.0 * error.abs() / (STEER_RISE * yaw_limit)).sqrt() + YAW_RESPONSE_S;
        (dir, desired.min(ahead * (seconds / turn_time).min(1.0)))
    } else { (dir, desired) };
    // Both the drive and its slide may be blocked at a joint. Locking the
    // wheels still changes their input, not the angle of a stationary chassis.
    let turn = if wall.is_some() && length == 0.0 { 0.0 } else { turn };
    ([from[0] + length * dir[0], from[1], from[2] + length * dir[1]],
        turn, steering, direction * length / seconds)
}

/// Metres per second over the last step; a car placed this step has none yet.
fn velocity(from: [f32; 3], to: [f32; 3], elapsed_ms: u64) -> [f32; 3] {
    if elapsed_ms == 0 {
        return [0.0; 3];
    }
    let seconds = elapsed_ms as f32 / 1_000.0;
    std::array::from_fn(|i| (to[i] - from[i]) / seconds)
}


/// Synthetic 34/5: row-major chassis basis, world motion, controls, flags and native sequence.
fn npc_pose(
    key: ParticipantKey,
    matrix: [f32; 16],
    velocity: [f32; 3],
    angular: [f32; 3],
    forward_speed: f32,
    steering: f32,
    flags: [u8; 4],
    sequence: u64,
) -> VehiclePose {
    VehiclePose {
        key,
        transform_bits: matrix.map(f32::to_bits),
        vector_a_bits: [velocity[0], velocity[1], velocity[2], 1.0].map(f32::to_bits),
        vector_b_bits: [angular[0], angular[1], angular[2], 1.0].map(f32::to_bits),
        controls_bits: [
            if forward_speed > 0.0 { 1_f32.to_bits() } else { 0 },
            if forward_speed < 0.0 { 1_f32.to_bits() } else { 0 },
            steering.to_bits(),
        ],
        flags,
        sequence,
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn bytes(&mut self, count: usize) -> Result<&'a [u8], DerbyError> {
        let end = self.offset.checked_add(count).ok_or(DerbyError::TooShort)?;
        let value = self
            .bytes
            .get(self.offset..end)
            .ok_or(DerbyError::TooShort)?;
        self.offset = end;
        Ok(value)
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.offset
    }

    fn remaining_bytes(&self) -> &'a [u8] {
        &self.bytes[self.offset..]
    }

    fn u8(&mut self) -> Result<u8, DerbyError> {
        Ok(self.bytes(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, DerbyError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, DerbyError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, DerbyError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn key(&mut self) -> Result<ParticipantKey, DerbyError> {
        Ok(ParticipantKey(self.u64()?))
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DerbyError> {
        self.bytes(N)?
            .first_chunk()
            .copied()
            .ok_or(DerbyError::TooShort)
    }

    fn words<const N: usize>(&mut self) -> Result<[u32; N], DerbyError> {
        let mut result = [0; N];
        for word in &mut result {
            *word = self.u32()?;
        }
        Ok(result)
    }

    fn finish(&self, subtype: u16, length: usize) -> Result<(), DerbyError> {
        if self.remaining() != 0 {
            return Err(DerbyError::UnknownSubtypeLength { subtype, length });
        }
        Ok(())
    }
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn put_i32(out: &mut Vec<u8>, value: i32) {
    out.extend(value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend(value.to_le_bytes());
}

fn put_key(out: &mut Vec<u8>, value: ParticipantKey) {
    put_u64(out, value.0);
}

fn put_words<const N: usize>(out: &mut Vec<u8>, values: &[u32; N]) {
    for value in values {
        put_u32(out, *value);
    }
}

/// L959: the AddNpc (35/2) body for an AI car's driver, standing at the car's start slot.
fn driver_npc(key: ParticipantKey, driver: &DerbyDriver, vehicle: &DerbyVehicleTemplate) -> Vec<u8> {
    let at = |i: usize| f32::from_bits(vehicle.start_transform_bits[i]);
    let npc = crate::startup_world::NpcSpawn {
        actor_id: key.0,
        name_string_id: driver.name_string_id,
        model_id: driver.model_id,
        scale: 1.0,
        position: [at(12), at(13), at(14), 1.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        ..Default::default()
    };
    // The writer frames the body as an application tunnel (`5, 0, 1`, length); the action carries
    // the body alone, as every derby message does.
    crate::startup_world::build_add_npc(&npc)[7..].to_vec()
}

fn read_i32(packet: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        packet[offset],
        packet[offset + 1],
        packet[offset + 2],
        packet[offset + 3],
    ])
}
