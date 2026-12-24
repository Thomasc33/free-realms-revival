//! One local character and zone, using private reference initialization data.
//! Rust owns the session, reliable transport, application dispatch and snapshot.
use osfr_tools::trace;

use osfr_tools::account_store::AccountStore;
use osfr_tools::bundle_budget::BundleBudget;
use osfr_tools::character_store::CharacterState;
use osfr_tools::fotomat;
use osfr_tools::game_rules::{GameRuleSet, MembershipState};
use osfr_tools::game_store::load_or_create;
use osfr_tools::gameplay::Gameplay;
use osfr_tools::gateway::{Gateway, GatewayOutcome};
use osfr_tools::mods::named;
use osfr_tools::jump_relay::{RELAY_BURST, RELAY_RATE_PER_SECOND};
use osfr_tools::login;
use osfr_tools::mounts::{MountTail, RidePose, RideView};
use osfr_tools::net_policy::{Admission, Bucket, IpLimiter, KeyedBuckets};
use osfr_tools::pets::{PetPresence, pet_removal_packet};
use osfr_tools::player_radial::{Chosen, MenuOffer, PlayerRadial, PublicLook};
use osfr_tools::players::{InterestPolicy, PlayerRegistry, SessionId, ZoneInstance};
use osfr_tools::security_log::{EventKind, SecurityEvent, SecurityLog};
#[cfg(test)]
use osfr_tools::session::CRC_SEED;
use osfr_tools::session::{SessionRequest, clock_reflect, decode_controls};
use osfr_tools::social_chat::{
    self, AccountChatPermissions, ChatChannel, ChatSession, NameData,
    QuickChatCatalog, QuickChatRequest, SpamGate,
};
use osfr_tools::social_lists::{
    CharacterIdentity as SocialIdentity, CharacterLookup, LocationRequest, MapSpot, SocialLists,
    SocialMessage, SocialName, SocialService, parse_location_request,
};
use osfr_tools::soe::{
    CUMULATIVE_ACK, Codec, RELIABLE_DATA, RELIABLE_FRAGMENT, ReliableReceiver, SELECTIVE_ACK,
};
use osfr_tools::soe_send::{ReliableSender, SendError, SenderConfig};
use osfr_tools::studio;
use osfr_tools::trade::{TradeMessage, TradeService, TradeSettlement};
use osfr_tools::world::{NpcVisibility, PassiveDraws, World, WorldPose};

#[path = "osfr_gateway/admin_http.rs"]
mod admin_http;
#[cfg(test)]
#[path = "osfr_gateway/test_access.rs"]
mod test_access;
#[path = "osfr_gateway/admin_move.rs"]
mod admin_move;
#[path = "osfr_gateway/ambient.rs"]
mod ambient;
#[path = "osfr_gateway/delivery.rs"]
mod delivery;
#[path = "osfr_gateway/save_failure.rs"]
mod save_failure;
use save_failure::save;
#[path = "osfr_gateway/direct_packets.rs"]
mod direct_packets;
#[path = "osfr_gateway/encounter_invites.rs"]
mod encounter_invites;
#[path = "osfr_gateway/friends_routing.rs"]
mod friends_routing;
#[path = "osfr_gateway/gm_menu_routing.rs"]
mod gm_menu_routing;
#[path = "osfr_gateway/gm_powers_routing.rs"]
mod gm_powers_routing;
#[path = "osfr_gateway/group_arena.rs"]
mod group_arena;
#[path = "osfr_gateway/house_visits.rs"]
mod house_visits;
#[path = "osfr_gateway/housing_directory.rs"]
mod housing_directory;
use delivery::{
    chat_error_delivery, field_packet, field_packets_for, field_recipient_matches, queue_delivery,
    refresh_public_look, refresh_trade_player, rider_event, trade_deliveries, wrap_application,
};
#[path = "osfr_gateway/boombox_routing.rs"]
mod boombox_routing;
#[path = "osfr_gateway/cake_routing.rs"]
mod cake_routing;
#[path = "osfr_gateway/card_listener.rs"]
mod card_listener;
#[path = "osfr_gateway/portrait_http.rs"]
mod portrait_http;
#[path = "osfr_gateway/gm_panel_routing.rs"]
mod gm_panel_routing;
#[path = "osfr_gateway/client_area_routing.rs"]
mod client_area_routing;
#[path = "osfr_gateway/control.rs"]
pub mod control;
#[path = "osfr_gateway/moderation.rs"]
mod moderation;
#[path = "osfr_gateway/offer_routing.rs"]
mod offer_routing;
#[path = "osfr_gateway/quick_chat_routing.rs"]
mod quick_chat_routing;
#[path = "osfr_gateway/paths.rs"]
mod paths;
#[path = "osfr_gateway/player_menu_routing.rs"]
mod player_menu_routing;
#[path = "osfr_gateway/startup_source.rs"]
mod startup_source;
#[path = "osfr_gateway/t006_guilds.rs"]
mod t006_guilds;
#[path = "osfr_gateway/travel_routing.rs"]
mod travel_routing;
#[path = "osfr_gateway/loop_pace.rs"]
mod loop_pace;
#[path = "osfr_gateway/tick_stats.rs"]
mod tick_stats;
#[path = "osfr_gateway/room_routing.rs"]
mod room_routing;
#[path = "osfr_gateway/world_event_routing.rs"]
mod world_event_routing;
#[path = "osfr_gateway/report_routing.rs"]
mod report_routing;
#[path = "osfr_gateway/mail_routing.rs"]
mod mail_routing;
#[path = "osfr_gateway/party_routing.rs"]
mod party_routing;
use paths::{character_state_path, chat_settings_path, savestate_dir, social_path};

/// Percent-decoding for Studio query strings and paths.
fn studio_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(
                    std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                    16,
                ) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every .json file under `dir`, as paths relative to `root` with '/'.
fn collect_json_files(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            collect_json_files(root, &path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Ok(relative) = path.strip_prefix(root) {
                out.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

/// The Studio page (notes/Design/Studio Toolkit.md).
const STUDIO_PAGE: &str = include_str!("../../studio/index.html");

// The battlemap and raw editor must pass the same checks as the director before replacing
// a playable fight. The optional revision protects a long edit from an intervening save.
fn studio_check_fight(
    dir: &std::path::Path,
    name: &str,
    bytes: &[u8],
    base: &str,
) -> Result<(), String> {
    use osfr_tools::encounter::{director::{Catalogue, Fight, fight}, pacing::PacingTable};
    use sha2::{Digest, Sha256};

    if bytes.len() as u64 > fight::MAX_FILE_BYTES {
        return Err(format!("{name}: file too large"));
    }
    if !base.is_empty() {
        let old = fs::read(dir.join(name)).map_err(|e| e.to_string())?;
        if format!("{:x}", Sha256::digest(&old)) != base {
            return Err("Fight changed on disk. Export your draft, then reopen the fight.".into());
        }
    }
    let catalogue = Catalogue::load(dir).map_err(|e| e.to_string())?;
    let pacing = PacingTable::load(dir).map_err(|e| e.to_string())?;
    let fight = Fight::parse_paced(bytes, &catalogue, name, &pacing).map_err(|e| e.to_string())?;
    if name != format!("fights/{}.json", fight.id) {
        return Err(format!("{name}: file name must match the fight ID"));
    }
    Ok(())
}
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    net::{SocketAddr, TcpListener, UdpSocket},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_MESSAGE: usize = 16 * 1024 * 1024;

fn event(value: serde_json::Value) {
    println!("{value}");
}

fn trace_transport(
    trace: &trace::Trace,
    session: Option<u64>,
    peer: SocketAddr,
    direction: &str,
    opcode: u16,
    payload: &[u8],
    completed_messages: Option<usize>,
    outcome: &str,
    reason: Option<&str>,
) -> io::Result<()> {
    let reliable = matches!(opcode, RELIABLE_DATA | RELIABLE_FRAGMENT);
    let sequence = reliable
        .then(|| payload.get(..2))
        .flatten()
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]));
    let message = if reliable && payload.len() >= 2 {
        &payload[2..]
    } else {
        payload
    };
    let decoded = if opcode == RELIABLE_DATA {
        Some(trace::protocol_summary(message))
    } else {
        None
    };
    let combined = decoded.as_ref().is_some_and(|summary| summary.combined)
        || completed_messages.is_some_and(|count| count > 1);
    let mode = if opcode == RELIABLE_FRAGMENT {
        "fragment"
    } else if combined {
        "combined"
    } else if reliable {
        "complete"
    } else {
        "control"
    };
    let summary = decoded;
    let mut value = json!({
        "event":"packet",
        "session":session,
        "peer":peer.to_string(),
        "direction":direction,
        "transport":{
            "soe_opcode":opcode,
            "soe_name":trace::transport_name(opcode),
            "reliable_seq":sequence,
            "mode":mode
        },
        "outcome":outcome,
        "reason":reason
    });
    if let Some(object) = value.as_object_mut() {
        if let Some(summary) = summary {
            object.insert(
                "tunnel_outer_opcode".into(),
                json!(summary.tunnel_outer_opcode),
            );
            object.insert("family".into(), json!(summary.family));
            object.insert("subtype".into(), json!(summary.subtype));
            object.insert("family_name".into(), json!(summary.family_name));
            object.insert("body_len".into(), json!(summary.body.len()));
            object.insert(
                "body_head_hex".into(),
                json!(trace::hex_prefix(
                    summary.body,
                    summary.sensitive || summary.combined || opcode == RELIABLE_FRAGMENT
                )),
            );
        } else {
            object.insert(
                "body_len".into(),
                json!(if reliable {
                    message.len()
                } else {
                    payload.len()
                }),
            );
            object.insert("body_head_hex".into(), json!(None::<String>));
        }
    }
    trace.record(value)
}

fn trace_gateway_message(
    trace: &trace::Trace,
    session: u64,
    peer: SocketAddr,
    transport: Option<(u16, Option<u16>, &'static str, bool)>,
    detail: &osfr_tools::gateway::GatewayTraceEvent,
) -> io::Result<()> {
    trace.record(json!({
        "event":detail.event,
        "session":session,
        "peer":peer.to_string(),
        "direction":"in",
        "transport":transport.map(|(opcode, sequence, mode, _)| json!({
            "soe_opcode":opcode,
            "soe_name":trace::transport_name(opcode),
            "reliable_seq":sequence,
            "mode":if detail.combined { "combined" } else { mode }
        })),
        "tunnel_outer_opcode":detail.tunnel_outer_opcode,
        "family":detail.family,
        "subtype":detail.subtype,
        "family_name":detail.family.zip(detail.subtype).and_then(|(f,s)| trace::family_subtype_name(f,s)),
        "body_len":detail.body_len,
        "body_head_hex":detail.body_head_hex,
        "handler":detail.handler,
        "outcome":detail.outcome,
        "reason":detail.reason,
        "movement":detail.movement
    }))
}

fn trace_application_out(
    trace: &trace::Trace,
    session: u64,
    peer: SocketAddr,
    message: &[u8],
    cause: &[serde_json::Value],
    recipient: Option<u64>,
) -> io::Result<()> {
    let summary = trace::protocol_summary(message);
    trace.record(json!({
        "event":"app_out",
        "session":session,
        "peer":peer.to_string(),
        "direction":"out",
        "recipient":recipient,
        "tunnel_outer_opcode":summary.tunnel_outer_opcode,
        "family":summary.family,
        "subtype":summary.subtype,
        "family_name":summary.family.zip(summary.subtype).and_then(|(f,s)| trace::family_subtype_name(f,s)),
        "body_len":summary.body.len(),
        "body_head_hex":trace::hex_prefix(summary.body, summary.sensitive),
        "cause":cause,
        "outcome":"queued"
    }))
}

fn trace_gateway_rejected(
    trace: &trace::Trace,
    session: u64,
    peer: SocketAddr,
    transport: Option<(u16, Option<u16>, &'static str, bool)>,
    message: &[u8],
    handler: &str,
    reason: &str,
) -> io::Result<()> {
    let summary = trace::protocol_summary(message);
    trace.record(json!({
        "event":"packet","session":session,"peer":peer.to_string(),"direction":"in",
        "transport":transport.map(|(opcode, sequence, mode, _)| json!({
            "soe_opcode":opcode,"soe_name":trace::transport_name(opcode),"reliable_seq":sequence,"mode":mode
        })),
        "tunnel_outer_opcode":summary.tunnel_outer_opcode,
        "family":summary.family,"subtype":summary.subtype,
        "family_name":summary.family.zip(summary.subtype).and_then(|(f,s)| trace::family_subtype_name(f,s)),
        "body_len":summary.body.len(),
        "body_head_hex":trace::hex_prefix(summary.body, summary.sensitive || summary.combined),
        "handler":handler,"outcome":"rejected","reason":reason
    }))
}

pub struct Options {
    pub bind: SocketAddr,
    /// Empty without `--reference`: the startup comes from `<content>/startup/` (`startup_source`).
    pub reference: PathBuf,
    pub state: PathBuf,
    pub content: Option<PathBuf>,
    pub identity: Option<PathBuf>,
    pub account_store: Option<PathBuf>,
    pub gateway_ticket: String,
    pub handoff_key: Vec<u8>,
    pub seconds: u64,
    pub dev_tools: bool,
    /// Studio tooling port on 127.0.0.1 (dev tools only; 0 disables).
    pub studio_port: u16,
    /// The game client's Logs folder, shown in Studio's client log panel.
    pub client_logs: Option<PathBuf>,
    /// Ground-height grids (`zone_<id>.hgt` from osfr-terrain).
    pub terrain: Option<Arc<osfr_tools::terrain::Terrain>>,
    /// Client `Resources` tables a style card resolves through (`--resources`); off without them.
    pub resources: Option<Arc<osfr_tools::style_cards::ClientTables>>,
    /// World Builder live layer: placed NPCs, marks, authored content.
    pub world: Option<PathBuf>,
    /// Row keys of the stock client locale, so authored text ids avoid them.
    pub stock_text: Option<Arc<std::collections::HashSet<u32>>>,
    /// Accept a private-network bind and peers (Security Model L1).
    pub allow_lan: bool,
    /// Bounded refusal log (Security Model L9) in a host-protected folder.
    pub security_log: Option<PathBuf>,
    /// (R) Pending group invitations expire after this bounded monotonic duration.
    pub group_invite_ttl_ms: u64,
    /// (R) Pending guild invitations expire after this bounded monotonic duration.
    pub guild_invite_ttl_ms: u64,
    /// The host's rules: cheats, a new character's start, rates.
    pub rules: osfr_tools::server_rules::ServerRules,
}

#[path = "osfr_gateway/launch.rs"]
mod launch;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct SessionKey {
    peer: SocketAddr,
    connection_id: u32,
}

type SessionMap = BTreeMap<SessionKey, Session>;

struct Session {
    id: SessionId,
    peer: SocketAddr,
    request: SessionRequest,
    response: Vec<u8>,
    codec: Codec,
    receiver: ReliableReceiver,
    sender: ReliableSender,
    gateway: Box<Gateway>, // boxed: sessions move by value (stack_room.rs)
    // (R) Directed shared-field view cache (W106): unchanged inputs retain the
    // known set; publish the view only after a successful delivery.
    known_npcs: BTreeSet<u64>,
    greetings: ambient::Greetings,
    passive_draws: PassiveDraws,
    npc_visibility_revision: Option<u64>,
    /// T499: the quest revision this view last sent markers for (`Gameplay::quest_marker_revision`).
    quest_marker_revision: u64,
    npc_view_position: Option<[f32; 3]>,
    npc_view_fields: Vec<osfr_tools::world::NpcInterest>,
    state_path: PathBuf,
    // Studio packet inspector: the most recent application messages.
    recent: std::collections::VecDeque<serde_json::Value>,
    recent_on: bool,
    /// System chat lines queued while the admin panel runs a command, so it can show the answer.
    heard: Option<Vec<String>>,
    social_path: Option<PathBuf>,
    account_guid: u64,
    character_guid: u64,
    social_identity: Option<SocialIdentity>,
    chat_permissions: AccountChatPermissions,
    is_member: bool,
    quick_chat: QuickChatCatalog,
    /// (R) Emote actor state, refreshed from the committed gateway before routing.
    emote: social_chat::piece_093::EmoteContext,
    /// Open player radial menu / inspect for this session (W143).
    radial: PlayerRadial,
    selected_character: bool,
    spam_gate: SpamGate,
    last_housing_search_ms: Option<u64>,
    session_start: Instant,
    /// (R) Movement-only changes are saved at most every `POSITION_SAVE_MS`:
    /// time of this session's last save (None: none yet, so the next is written
    /// at once), and whether a newer pose is unsaved.
    position_saved_ms: Option<u64>,
    position_dirty: bool,
    last_activity: Instant,
    /// A checked login that waits for its account's silent session to be ended (`silent_owner`).
    held_login: Option<(SessionKey, Vec<u8>)>,
    packets: Bucket,
    refusals: Bucket,
    /// L965: direct (unreliable) datagrams draw on their own budget, so a fast client's
    /// per-frame reports never crowd out its reliable traffic.
    direct: Bucket,
    bytes: Bucket,
    /// Latest direct vehicle report (ship, derby or race). Dispatch once per tick or
    /// immediately before a dependent reliable action.

    ship_report: Option<Vec<u8>>,
    secure: Box<osfr_tools::secure_channel::SecureChannel>, // sealed client messages, opened
    sent: u64,
    received: u64,
    trace: Option<trace::Trace>,
    bundle_budget: BundleBudget,
    /// L042: a moderator's kick or ban; `Server::step` ends the session through `end_session`.
    kicked: bool,
    /// A save of this character failed outside its own turn (`fail_save`); ended like `kicked`.
    save_error: Option<io::Error>,
    /// L1177 (security): the CRC-32 this session's client announced in its 115 just before a
    /// portrait upload (`00b4fd60`). `portrait_http` takes an upload only when it matches.
    portrait_crc: Option<u32>,
}

#[derive(Clone, Debug)]
struct SharedWorld {
    max_sessions: usize,
    players: PlayerRegistry,
    /// What a stranger may see of each joined character, keyed by character guid (W143).
    /// Filled at join and on profile/equipment change; empty means no Inspect entry (R).
    public_looks: BTreeMap<u64, PublicLook>,
    /// Player trade sessions (W163). Staged with the world, so a message that is rolled back
    /// leaves no trade behind.
    trades: TradeService,
    /// Settlements produced while staging. They are committed only after the staged world is
    /// installed (`settle_trades`), never inside the staging step (R).
    trade_settlements: Vec<TradeSettlement>,
    /// A published trade whose two saves have not both completed. Neither owner may play.
    trade_recovery: BTreeMap<u64, PathBuf>,
    // Failed final writes retain a pose, never a copy of the owner's inventory.
    pending_placements: BTreeMap<PathBuf, CharacterState>,
    lost_placements: usize,
    /// W162: each mounted or ride-summoning character's ride, keyed by character guid.
    rides: BTreeMap<u64, RideView>,
    /// W177: each summoned pet, keyed by its owner's character guid.
    pets: BTreeMap<u64, PetPresence>,
    /// (R) Rolling-hour fishing payout timestamps keyed by character. Server-owned and shared
    /// across reconnects; durable persistence is a save-schema decision for the lead.
    fishing_hours: BTreeMap<u64, Vec<u64>>,
    social: SocialService,
    identities: BTreeMap<u64, SocialIdentity>,
    social_paths: BTreeMap<u64, PathBuf>,
    /// Friends: where a character who is not logged in is found (account-store mode only).
    friend_store: Option<friends_routing::OfflineStore>,
    session_keys: BTreeMap<SessionId, SessionKey>,
    active_sessions: BTreeMap<u64, SessionId>,
    /// Lockstep: `joined` ⇔ player registry row ⇔ chat member; `join_player`/`leave_player` keep all three.
    joined: BTreeSet<SessionId>,
    chat_sessions: BTreeMap<SessionId, ChatMember>,
    reports: report_routing::Reports,
    /// W173: each joined character's channel switches and bubble colour (26/32, 26/33, 26/18).
    chat_settings: social_chat::ChatSettingsBook,
    guilds: t006_guilds::GuildWorld,
    /// T457: opcode-89 client areas (always-on, seasons, event toggles); never saved.
    client_areas: osfr_tools::client_areas::ClientAreas,
    security: Arc<Mutex<Security>>,
    /// T458: live world-event runs; changed only after a commit and by the 20 Hz tick.
    world_events: osfr_tools::world_events::WorldEvents,
    /// The game lobby's rooms. Session-only: a restart ends every open game.
    rooms: osfr_tools::game_room::Rooms,
    /// Each running lobby game's table, by room id.
    tables: BTreeMap<u32, osfr_tools::hosted_table::HostedTable>,
    /// When each running game last moved, for the idle limit.
    table_moved: BTreeMap<u32, u64>,
    pirate_queue: osfr_tools::ship_combat::Queue,
    /// T461: the boxes pressed from the item bar; session-only.
    boomboxes: osfr_tools::boombox::Boomboxes,
    /// T557: the placed cakes; session-only.
    cakes: cake_routing::Cakes,
    /// L071: the uploaded portraits folder (`portrait_http.rs`); 156/2 answers with its images.
    portraits: Option<Arc<Path>>,
    gm: Box<osfr_tools::gm_powers::GmPowers>, // G5: staff powers, never inside a commit.
}

/// Live chat identity for one session. Zone, position and group are derived from the player
/// registry and social at routing time and must never be cached here.
#[derive(Clone, Debug)]
struct ChatMember {
    account: u64,
    name: NameData,
    is_member: bool,
}

/// Security Model L6/L9 state. Every staged clone of the world shares it, so a
/// rolled-back message neither duplicates nor refunds an account's budget.
struct Security {
    budgets: social_chat::ActionBudgets,
    combat: KeyedBuckets<u64>,
    // (R) Per-character opcode-164 relay budget on the wall clock; extras drop only the relay.
    jump_relays: KeyedBuckets<u64>,
    log: Option<SecurityLog>,
}

impl Default for Security {
    fn default() -> Self {
        Self::with_limit(MAX_SESSIONS)
    }
}

impl Security {
    fn with_limit(max_sessions: usize) -> Self {
        Self {
            budgets: social_chat::ActionBudgets::default(),
            // (R) Shared, nonrefundable account budget, 10/s burst 20; bounded keys.
            combat: KeyedBuckets::new(10., 20., max_sessions),
            jump_relays: KeyedBuckets::new(RELAY_RATE_PER_SECOND, RELAY_BURST, max_sessions),
            log: None,
        }
    }
}

impl std::fmt::Debug for Security {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Security")
    }
}

impl Security {
    fn allow_combat(&mut self, account: u64, now: Instant) -> bool {
        self.combat.allow(account, now)
    }

    /// The log batches and throttles its own I/O; a log error never drops a peer.
    fn record(&mut self, kind: EventKind, account_id: Option<u64>, session_id: Option<u64>) {
        let Some(log) = &mut self.log else { return };
        if let Err(error) = log.record(SecurityEvent {
            kind,
            account_id,
            session_id,
        }) {
            eprintln!("security log: {error}");
        }
    }
}

impl SharedWorld {
    fn new() -> Self {
        Self::with_limit(MAX_SESSIONS)
    }

    fn with_limit(max_sessions: usize) -> Self {
        // (R) Local runner defaults; native visibility radius and group cap are unknown.
        Self {
            max_sessions,
            trades: TradeService::new(),
            trade_settlements: Vec::new(),
            trade_recovery: BTreeMap::new(),
            pending_placements: BTreeMap::new(),
            lost_placements: 0,
            players: PlayerRegistry::new(InterestPolicy::new(100.0, 64).unwrap()),
            public_looks: BTreeMap::new(),
            rides: BTreeMap::new(),
            pets: BTreeMap::new(),
            fishing_hours: BTreeMap::new(),
            social: SocialService::new(17).unwrap(),
            identities: BTreeMap::new(),
            social_paths: BTreeMap::new(),
            friend_store: None,
            session_keys: BTreeMap::new(),
            active_sessions: BTreeMap::new(),
            joined: BTreeSet::new(),
            chat_sessions: BTreeMap::new(),
            reports: None,
            chat_settings: social_chat::ChatSettingsBook::default(),
            guilds: Default::default(),
            client_areas: Default::default(),
            security: Arc::new(Mutex::new(Security::with_limit(max_sessions))),
            world_events: Default::default(),
            rooms: Default::default(),
            tables: BTreeMap::new(),
            table_moved: BTreeMap::new(),
            pirate_queue: Default::default(),
            boomboxes: Default::default(),
            cakes: Default::default(),
            portraits: None,
            gm: Default::default(),
        }
    }

    // A login retries only its own pending write, before loading a new owner.
    // A failed retry leaves the pose pending and refuses the handoff.
    fn recover_placement(&mut self, path: &Path) -> io::Result<()> {
        if let Some(pose) = self.pending_placements.get(path) {
            retry_placement(path, pose)?;
            self.pending_placements.remove(path);
        }
        Ok(())
    }

    fn social_profile(&mut self, identity: &SocialIdentity, path: &Path) -> io::Result<bool> {
        let guid = identity.character_guid;
        self.identities.insert(guid, identity.clone());
        self.social_paths.insert(guid, path.to_owned());
        if self.social.profile(guid).is_some() {
            return Ok(false);
        }
        let profile = match SocialLists::load(path, identity.account_id, guid) {
            Ok(profile) => profile,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                SocialLists::new(identity.clone()).map_err(invalid_io)?
            }
            Err(error) => return Err(error),
        };
        self.social.register(profile).map_err(invalid_io)?;
        Ok(true)
    }

    fn join_player(
        &mut self,
        session: &Session,
        state: &CharacterState,
        look: osfr_tools::players::PlayerPresentation,
        zone: ZoneInstance,
    ) -> io::Result<Vec<Delivery>> {
        let messages = self
            .players
            .join_with_presentation(
                session.id,
                session.account_guid,
                session.character_guid,
                zone,
                state.position,
                heading(state.rotation),
                look,
            )
            .map_err(invalid_io)?;
        self.joined.insert(session.id);
        self.active_sessions
            .insert(session.character_guid, session.id);
        let mut deliveries = messages
            .into_iter()
            .map(|message| Delivery {
                recipient: message.recipient,
                bytes: message.bytes,
            })
            .collect::<Vec<_>>();
        let chat_name = session
            .social_identity
            .as_ref()
            .map(|identity| NameData {
                fields: [0; 3], // (R) NameData metadata is not supplied by character identity.
                first: identity.name.first.clone(),
                last: identity.name.last.clone(),
            })
            .unwrap_or_default();
        self.chat_sessions.insert(
            session.id,
            ChatMember {
                account: session.account_guid,
                name: chat_name,
                is_member: session.is_member,
            },
        );
        // W173: reload this character's chat switches and bubble from the file beside the
        // social list; no identity means in-memory only.
        self.chat_settings.join(
            session.character_guid,
            session
                .social_path
                .as_deref()
                .map(chat_settings_path)
                .as_deref(),
        );
        if let (Some(identity), Some(path)) = (&session.social_identity, &session.social_path) {
            self.social_profile(identity, path)?;
            for message in self
                .social
                .login(session.character_guid)
                .map_err(invalid_io)?
            {
                if let Some(delivery) = self.social_delivery(message) {
                    deliveries.push(delivery);
                }
            }
        }
        deliveries.extend(self.guild_login(session));
        Ok(deliveries)
    }

    fn leave_player(&mut self, session_id: SessionId) -> Vec<Delivery> {
        let mut deliveries = Vec::new();
        if let Some(player) = self.players.get(session_id) {
            self.public_looks.remove(&player.character_guid);
            if let Some(view) = self.rides.remove(&player.character_guid) {
                deliveries = self.ride_fanout(session_id, &[view.removal_packet()]);
            }
            if let Some(pet) = self.pets.remove(&player.character_guid) {
                deliveries
                    .extend(self.ride_fanout(session_id, &[pet_removal_packet(pet.actor_guid)]));
            }
            // Leaving (disconnect or zoning) ends any trade the character is in (W163).
            deliveries.extend(trade_deliveries(
                self.trades.unregister_player(player.character_guid),
            ));
        }
        self.joined.remove(&session_id);
        self.chat_sessions.remove(&session_id);
        deliveries.extend(
            self.players
                .leave(session_id)
                .into_iter()
                .map(|message| Delivery {
                    recipient: message.recipient,
                    bytes: message.bytes,
                }),
        );
        deliveries
    }

    /// W162: whoever is told about a mounted player (AddPc, 35/1) also gets the ride actor and
    /// the rider's attachment, and whoever loses the player (RemovePlayer, 35/3) loses the ride.
    fn with_rides(&self, deliveries: Vec<Delivery>) -> Vec<Delivery> {
        if self.rides.is_empty() {
            return deliveries;
        }
        let mut out = Vec::with_capacity(deliveries.len());
        for delivery in deliveries {
            let recipient = delivery.recipient;
            let extra = rider_event(&delivery.bytes).and_then(|(guid, added)| {
                let view = self.rides.get(&guid)?;
                if !added {
                    return Some(vec![view.removal_packet()]);
                }
                let player = self.players.get(*self.active_sessions.get(&guid)?)?;
                Some(view.packets(RidePose {
                    position: player.position,
                    heading: player.heading,
                }))
            });
            // W167 (R): a seated rider's 125 is followed by the ride's copy (see `RideView::follow`).
            let extra = extra.or_else(|| self.ride_follow(&delivery.bytes));
            out.push(delivery);
            out.extend(extra.into_iter().flatten().map(|packet| Delivery {
                recipient,
                bytes: wrap_application(&packet),
            }));
        }
        out
    }

    /// W167: the ride's copy of a seated rider's 125 position update (tunnel frame in, inner
    /// packets out); `None` for every other frame.
    fn ride_follow(&self, frame: &[u8]) -> Option<Vec<Vec<u8>>> {
        let inner = frame.get(7..)?;
        let rider = u64::from_le_bytes(inner.get(2..10)?.try_into().ok()?);
        Some(vec![self.rides.get(&rider)?.follow(inner)?])
    }

    /// W177: replay a summoned pet's actor to whoever is told that its owner entered, and
    /// remove it from whoever loses the owner. This mirrors the W162 ride late-viewer path.
    fn with_pets(&self, deliveries: Vec<Delivery>) -> Vec<Delivery> {
        if self.pets.is_empty() {
            return deliveries;
        }
        let mut out = Vec::with_capacity(deliveries.len());
        for delivery in deliveries {
            let recipient = delivery.recipient;
            let extra = rider_event(&delivery.bytes).and_then(|(guid, added)| {
                let pet = self.pets.get(&guid)?;
                if !added {
                    return Some(vec![pet_removal_packet(pet.actor_guid)]);
                }
                // T455: the pet's own (followed) position, not its owner's.
                pet.spawn_packets()
            });
            out.push(delivery);
            out.extend(extra.into_iter().flatten().map(|packet| Delivery {
                recipient,
                bytes: wrap_application(&packet),
            }));
        }
        out
    }

    fn social_delivery(&self, message: SocialMessage) -> Option<Delivery> {
        let recipient = self.active_sessions.get(&message.recipient_guid)?;
        Some(Delivery {
            recipient: *recipient,
            bytes: wrap_application(&message.bytes),
        })
    }

    /// Drop a disconnected character's volatile group state. Chat scope is derived from the
    /// current social service when a message is routed, so survivors need no refresh.
    fn social_disconnect(&mut self, guid: u64) -> io::Result<Vec<Delivery>> {
        let messages = self.social.disconnect(guid).map_err(invalid_io)?;
        Ok(messages
            .into_iter()
            .filter_map(|message| self.social_delivery(message))
            .collect())
    }

    /// Client PacketChat reader 0x00b140c0 -> 0x00b11600 consumes channel, sender/target
    /// identity, message and position; the live player record owns the spatial fields.
    fn chat_session(&self, session_id: SessionId) -> Option<ChatSession> {
        let player = self.players.get(session_id)?;
        let member = self.chat_sessions.get(&session_id)?;
        Some(ChatSession {
            session_id: session_id.0,
            character_guid: player.character_guid,
            name: member.name.clone(),
            zone_id: player.zone.zone_id,
            position: player.position,
            // (R) Area is not tracked; guild membership comes from T006's server-wide store.
            chat_area_id: None,
            group_id: self.social.group_of(player.character_guid).map(u64::from),
            guild_id: self.guilds.store().guild_guid_for(player.character_guid),
            is_member: member.is_member,
        })
    }

    fn chat_candidates(
        &self,
        sender: SessionId,
        channel: social_chat::ChatChannel,
    ) -> Vec<ChatSession> {
        // (R) Spatial channels stay in the sender's instance; tells and party chat cross.
        let local = matches!(
            channel,
            ChatChannel::Say | ChatChannel::Yell | ChatChannel::Area
        );
        let zone = self.players.get(sender).map(|player| player.zone);
        self.chat_sessions
            .keys()
            .filter(|id| {
                !local
                    || zone.is_some_and(|zone| {
                        self.players
                            .get(**id)
                            .is_some_and(|player| player.zone == zone)
                    })
            })
            .filter_map(|id| self.chat_session(*id))
            .collect()
    }
}

#[derive(Clone, Debug)]
struct Delivery {
    recipient: SessionId,
    bytes: Vec<u8>,
}

struct IdentityLookup<'a>(&'a BTreeMap<u64, SocialIdentity>);

impl CharacterLookup for IdentityLookup<'_> {
    fn find_by_name(&self, name: &SocialName) -> Option<SocialIdentity> {
        self.0
            .values()
            // PB2: the social window sends one display string ("First Last"), as friends do.
            .find(|identity| identity.name.display().eq_ignore_ascii_case(&name.display()))
            .cloned()
    }
}

fn invalid_io(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn heading(rotation: [f32; 3]) -> f32 {
    rotation[0].atan2(rotation[2])
}

fn load_gateway_from(
    options: &Options,
    state_path: &Path,
    initial: CharacterState,
) -> Result<Gateway, Box<dyn std::error::Error>> {
    if let Some(parent) = state_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut initial = initial;
    let _pass = options.content.as_deref().map(osfr_tools::content_cache::pass);
    if let Some(content) = &options.content {
        initial = Gameplay::initial_character(content, initial)?;
    }
    let mut snapshot = load_or_create(state_path, initial.clone())?;
    if snapshot.character.guid != initial.guid {
        return Err("character save belongs to another character".into());
    }
    // Never played: an old save can hold only pets or houses. The store's template is nobody's.
    let fresh = snapshot.gameplay.is_none()
        && snapshot.pets.is_none()
        && osfr_tools::game_store::load_housing_state::<serde_json::Value>(state_path)?.is_none()
        && !(options.account_store.is_some() && state_path == options.state);
    let pets = snapshot.pets.take(); // S17: before the partial moves below.
    let gateway = if let Some(content) = &options.content {
        if content.join("opening.json").is_file()
            && snapshot
                .gameplay
                .as_ref()
                .is_none_or(|game| game.opening.is_none())
        {
            snapshot.character = initial;
        }
        startup_source::load_gameplay(options, snapshot.character, content, snapshot.gameplay)?
    } else if snapshot.gameplay.is_some() {
        return Err("a gameplay snapshot requires --content; refusing to discard progress".into());
    } else {
        Gateway::load(&options.reference, snapshot.character)?
    };
    let mut gateway = gateway;
    gateway.adopt_pets(pets)?;
    if fresh && gateway.start_with(&options.rules)? {
        // Coins and progress land in one atomic save, so no crash or relog gives them twice.
        save(state_path, &gateway.snapshot())?;
    }
    gateway.take_shared_fields();
    gateway.set_dev_tools(options.dev_tools);
    // Decision 1: account-store roles are server-owned, so builder/admin
    // `realm` commands run by role without --dev-tools (Studio stays off).
    gateway.set_role_commands(options.account_store.is_some());
    if let Some(store) = &options.account_store {
        osfr_tools::redeem_codes::set_store(store.with_file_name("redeem-codes.json"));
    }
    gateway.set_terrain(options.terrain.clone());
    gateway.set_style_tables(options.resources.clone());
    // L039: every save load passes here; a recovered pose is saved at once (atomic replace).
    if let Some((from, reason)) = gateway.recover_login_pose() {
        save(state_path, &gateway.snapshot())?;
        let (guid, to) = (gateway.state().guid, gateway.state().position);
        event(json!({"event":"pose_recovered","guid":guid,"reason":reason,"from":from,"to":to}));
    }
    gateway.set_world_dir(options.world.clone())?;
    gateway.set_stock_text(options.stock_text.clone());
    // (R) Without an account store the gateway can only bind loopback (checked
    // at startup), so this is the host's own solo dev session: admin only when
    // --dev-tools is on. Account-store sessions get their stored role at
    // character binding and default to player.
    gateway.set_role(if options.account_store.is_none() && options.dev_tools {
        osfr_tools::account_store::AccountRole::Admin
    } else {
        osfr_tools::account_store::AccountRole::Player
    });
    Ok(gateway)
}

fn load_gateway(options: &Options) -> Result<Gateway, Box<dyn std::error::Error>> {
    let initial = startup_source::initial_state(options)?;
    load_gateway_from(options, &options.state, initial)
}

fn load_gateway_template(options: &Options) -> Result<Gateway, Box<dyn std::error::Error>> {
    let initial = startup_source::initial_state(options)?;
    if let Some(content) = &options.content {
        let initial = Gameplay::initial_character(content, initial)?;
        Ok(startup_source::load_gameplay(
            options, initial, content, None,
        )?)
    } else {
        Ok(Gateway::load(&options.reference, initial)?)
    }
}

impl Session {
    /// L1177 (security): whether this session plays `guid`. With an account store (`local`
    /// false) an unbound handshake still carries the startup template's guid (1), so only a
    /// session that selected its character counts.
    fn plays(&self, guid: u64, local: bool) -> bool {
        self.character_guid == guid && (self.selected_character || local)
    }

    fn new(
        id: SessionId,
        peer: SocketAddr,
        request: SessionRequest,
        options: &Options,
        seed: u32,
        trace: Option<trace::Trace>,
        template: Option<&Gateway>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if request.crc_length == 0 {
            return Err("gateway requires a nonzero CRC trailer".into());
        }
        // An account-store session is a placeholder until login binds the
        // character (which loads current content then). Cloning the startup
        // template keeps an unauthenticated handshake from re-parsing all game
        // content on the event loop (Security Model S05).
        let mut gateway = if options.account_store.is_some() {
            match template {
                Some(template) => template.clone(),
                None => load_gateway_template(options)?,
            }
        } else {
            load_gateway(options)?
        };
        gateway.take_shared_fields();
        gateway.set_trace_enabled(trace.is_some());
        let mut social_identity = None;
        let mut account_guid = gateway.state().guid;
        let selected_character = options.account_store.is_none();
        let mut is_member = false;
        if selected_character {
            // Solo loopback skips account binding. Apply the same local rules the client
            // sees to the shop as well, rather than charging the unbound regular price.
            let rules = GameRuleSet::new(MembershipState::default(), options.rules.policy());
            is_member = rules.membership.is_member;
            gateway.set_game_rules(rules);
            if let Some(path) = &options.identity {
                let identity = osfr_tools::identity::load(path)?
                    .ok_or("create a character before entering the gateway")?;
                if gateway.set_identity(identity.clone())? {
                    save(&options.state, &gateway.snapshot())?;
                }
                account_guid = gateway.state().guid; // (R) No account ID reaches this local path.
                social_identity = Some(SocialIdentity {
                    account_id: account_guid,
                    character_guid: gateway.state().guid,
                    name: SocialName::new(identity.first_name.clone(), identity.last_name.clone())
                        .map_err(invalid_io)?,
                });
            }
        }
        let quick_chat = gateway.quick_chat_catalog();
        let response = request.response_with_seed(seed);
        let character_guid = gateway.state().guid;
        let codec = Codec::new(seed, request.crc_length, true, MAX_MESSAGE)?;
        let sender = ReliableSender::new(
            codec.clone(),
            SenderConfig {
                datagram_limit: request.buffer_size,
                window: 32,
                max_message: MAX_MESSAGE,
                max_queued_bytes: 32 * 1024 * 1024,
                retry_ms: 250,
                // One minute without progress, like the idle limit: a PC that stands still behind a
                // loading screen answers nothing for a while.
                max_retries: 33,
            },
        )?;
        Ok(Self {
            id,
            peer,
            request,
            response,
            codec,
            receiver: ReliableReceiver::new(0, 1024, MAX_MESSAGE, 2 * 1024 * 1024)?,
            sender,
            gateway: Box::new(gateway),
            state_path: options.state.clone(),
            recent: std::collections::VecDeque::new(),
            recent_on: options.dev_tools,
            heard: None,
            known_npcs: BTreeSet::new(),
            greetings: ambient::Greetings::default(),
            passive_draws: PassiveDraws::default(),
            npc_visibility_revision: None,
            quest_marker_revision: 0,
            npc_view_position: None,
            npc_view_fields: Vec::new(),
            social_path: social_identity
                .as_ref()
                .map(|_| social_path(&options.state)),
            account_guid,
            character_guid,
            social_identity,
            // (R) Identity-file sessions have no account flags; use permissive local chat.
            chat_permissions: AccountChatPermissions::new(false, true),
            is_member,
            quick_chat,
            emote: social_chat::piece_093::EmoteContext::standing(),
            radial: PlayerRadial::default(),
            selected_character,
            spam_gate: SpamGate::default(),
            last_housing_search_ms: None,
            session_start: Instant::now(),
            position_saved_ms: None,
            position_dirty: false,
            last_activity: Instant::now(),
            held_login: None,
            packets: Bucket::full(PACKET_BUDGET.1, Instant::now()),
            refusals: Bucket::full(50.0, Instant::now()),
            direct: Bucket::full(DIRECT_BUDGET.1, Instant::now()),
            bytes: Bucket::full(BYTE_BUDGET.1, Instant::now()),
            ship_report: None,
            secure: Box::default(),
            sent: 0,
            received: 0,
            trace,
            bundle_budget: BundleBudget::outside(),
            kicked: false,
            save_error: None,
            portrait_crc: None,
        })
    }

    /// The session a valid new login may replace: the account's own, once it has been silent for
    /// `SILENT_OWNER`. A client that crashed never says goodbye, and its session lives on for a
    /// minute; without this its player could not come back until then.
    fn silent_owner(
        &self,
        options: &Options,
        message: &[u8],
        sessions: &SessionMap,
    ) -> Result<Option<SessionKey>, Box<dyn std::error::Error>> {
        let (false, Some(store)) = (self.selected_character, &options.account_store) else {
            return Ok(None);
        };
        let Some((guid, ticket)) = login_character_binding(message)? else {
            return Ok(None);
        };
        let store = AccountStore::load(store)?;
        let Some(account) =
            store.character(guid).and_then(|record| store.account(record.owner_account_id))
        else {
            return Ok(None);
        };
        // Only checked here: the login claims its ticket when it is handled.
        if !login::verify_gateway_binding_ticket(&options.handoff_key, account, guid, &ticket) {
            return Ok(None);
        }
        Ok(owning_session(sessions, account.id, guid).filter(|key| {
            sessions.get(key).is_some_and(|s| s.last_activity.elapsed() >= SILENT_OWNER)
        }))
    }

    fn select_character_from_login(
        &mut self,
        options: &Options,
        message: &[u8],
        sessions: &SessionMap,
        world: &mut SharedWorld,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if self.selected_character || options.account_store.is_none() {
            return Ok(());
        }
        let Some((guid, ticket)) = login_character_binding(message)? else {
            return Ok(());
        };
        let store = AccountStore::load(options.account_store.as_ref().unwrap())?;
        let record = store
            .character(guid)
            .ok_or("login selected a character absent from the account store")?;
        let account = store
            .account(record.owner_account_id)
            .ok_or("character account is missing")?;
        // L023: with an account store only the HMAC binding ticket enters, for 1/1 too (the fixed
        // ticket is public). The refusal is logged without ticket bytes.
        // L1177: a ticket expires (`GATEWAY_TICKET_TTL_SECS`) and admits one session only, so a
        // captured one cannot be replayed once its client has used it or logged out.
        if !login::verify_gateway_binding_ticket(&options.handoff_key, account, guid, &ticket)
            || !login::claim_gateway_ticket(guid, &ticket)
        {
            let mut security = world.security.lock().unwrap_or_else(|e| e.into_inner());
            security.record(EventKind::AuthFailure, Some(account.id), Some(self.id.0));
            return Err("gateway character binding ticket is invalid".into());
        }
        // L042: checked after the ticket, so an unverified peer learns nothing about bans.
        moderation::refuse_banned(&store, account.id)?;
        // (R) First selected session owns the account and character, including
        // before Ready/Loaded. Reject duplicates before reading or writing a
        // save; a snapshot loaded here could otherwise outlive its active owner
        // and overwrite later progress on disconnect or shutdown.
        if owning_session(sessions, account.id, guid).is_some() {
            return Err("account or character already has a selected session".into());
        }
        if let Some(journal) = world.trade_recovery.get(&guid) {
            let entries = read_trade_journal(journal)?;
            if entries.iter().any(|entry| {
                let owner = entry.snapshot.character.guid;
                world.trade_recovery.get(&owner) != Some(journal)
                    || world.active_sessions.contains_key(&owner)
            }) {
                return Err("trade recovery is still pending".into());
            }
            finish_trade_journal(journal, &entries)?;
            for entry in entries {
                world.trade_recovery.remove(&entry.snapshot.character.guid);
                world.pending_placements.remove(&entry.path);
            }
        }
        let mut identity = record.identity.clone();
        identity.guid = guid;
        let mut initial = record
            .world_state
            .clone()
            .unwrap_or(startup_source::initial_state(options)?);
        initial.guid = guid;
        let path = character_state_path(&options.state, guid);
        world.recover_placement(&path)?;
        // AccountStore's migration stores CharacterState only, not gameplay.
        if let Some(legacy) = osfr_tools::game_store::adopt_legacy(&options.state, &path, guid)? {
            initial = legacy;
        }
        self.gateway = Box::new(load_gateway_from(options, &path, initial)?);
        self.gateway.bind_account_role(
            options.account_store.as_ref().unwrap(),
            record.owner_account_id,
        );
        self.gateway.set_trace_enabled(self.trace.is_some());
        self.gateway.set_game_rules(GameRuleSet::new(
            MembershipState::new(account.flags.membership, None),
            options.rules.policy(),
        ));
        let store_path = options.account_store.as_deref();
        self.gateway.set_packs(store_path.map(|store| named::read(store, record.owner_account_id)).unwrap_or_default());
        if self.gateway.set_identity(identity.clone())? {
            save(&path, &self.gateway.snapshot())?;
        }
        self.state_path = path.clone();
        self.social_path = Some(social_path(&path));
        self.account_guid = record.owner_account_id;
        self.character_guid = guid;
        self.social_identity = Some(SocialIdentity {
            account_id: record.owner_account_id,
            character_guid: guid,
            name: SocialName::new(identity.first_name.clone(), identity.last_name.clone())
                .map_err(invalid_io)?,
        });
        self.chat_permissions =
            AccountChatPermissions::new(account.flags.underage, account.flags.open_chat);
        self.is_member = account.flags.membership;
        self.quick_chat = self.gateway.quick_chat_catalog();
        self.selected_character = true;
        Ok(())
    }

    fn send(&mut self, socket: &UdpSocket, wire: &[u8]) -> io::Result<()> {
        socket.send_to(wire, self.peer)?;
        self.sent += 1;
        if let Some(trace) = &self.trace {
            match self.codec.decode(wire) {
                Ok(packet) => trace_transport(
                    trace,
                    Some(self.id.0),
                    self.peer,
                    "out",
                    packet.opcode,
                    &packet.payload,
                    None,
                    "sent",
                    None,
                )?,
                Err(_) => trace.record(json!({
                    "event":"packet",
                    "session":self.id.0,
                    "peer":self.peer.to_string(),
                    "direction":"out",
                    "transport":{"soe_opcode":wire.get(..2).map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))},
                    "body_len":wire.len(),
                    "body_head_hex":null,
                    "outcome":"sent"
                }))?,
            }
        }
        Ok(())
    }

    fn handle(
        &mut self,
        socket: &UdpSocket,
        wire: &[u8],
        options: &Options,
        now_ms: u64,
        world: &mut SharedWorld,
        membership: &mut World,
        sessions: &mut SessionMap,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        if wire.first() == Some(&5) {
            let message = match self.codec.decode_direct_datagram(wire) {
                Ok(message) => message,
                Err(error) => {
                    if let Some(trace) = &self.trace {
                        trace.record(json!({
                            "event":"packet","session":self.id.0,"peer":self.peer.to_string(),
                            "direction":"in","transport":{"soe_opcode":5,"soe_name":"DirectApplication","mode":"direct"},
                            "body_len":wire.len(),"body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                        }))?;
                    }
                    return Ok(false);
                }
            };
            self.last_activity = Instant::now();
            self.received += 1;
            self.take_direct(message, options, now_ms, world, membership, sessions)?;
            return Ok(false);
        }
        let packets = match decode_controls(&self.codec, wire) {
            Ok(packets) => packets,
            Err(error) => {
                if let Some(trace) = &self.trace {
                    trace.record(json!({
                        "event":"packet","session":self.id.0,"peer":self.peer.to_string(),
                        "direction":"in","transport":{"soe_opcode":wire.get(..2).map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))},
                        "body_len":wire.len(),"body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                    }))?;
                }
                return Ok(false);
            }
        };
        self.last_activity = Instant::now();
        self.received += 1;
        for packet in packets {
            match packet.opcode {
                RELIABLE_DATA | RELIABLE_FRAGMENT => {
                    let outcome = match self.receiver.receive(&packet) {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            if let Some(trace) = &self.trace {
                                trace_transport(
                                    trace,
                                    Some(self.id.0),
                                    self.peer,
                                    "in",
                                    packet.opcode,
                                    &packet.payload,
                                    None,
                                    "rejected",
                                    Some(&error.to_string()),
                                )?;
                            }
                            return Err(error.into());
                        }
                    };
                    let rejected_reason = outcome
                        .rejected_buffered
                        .as_ref()
                        .map(|(sequence, error)| format!("seq={sequence}: {error}"));
                    if let Some(trace) = &self.trace {
                        trace_transport(
                            trace,
                            Some(self.id.0),
                            self.peer,
                            "in",
                            packet.opcode,
                            &packet.payload,
                            Some(outcome.messages.len()),
                            if outcome.rejected_buffered.is_some() {
                                "rejected"
                            } else {
                                "received"
                            },
                            rejected_reason.as_deref(),
                        )?;
                    }
                    if outcome.rejected_buffered.is_some() {
                        return Err("invalid queued reliable packet".into());
                    }
                    if let Some(ack) = outcome.acknowledgement {
                        let ack = ack.packet();
                        self.send(socket, &self.codec.encode(ack.opcode, &ack.payload)?)?;
                    }
                    let count = outcome.messages.len();
                    let sequence = (count == 1)
                        .then(|| packet.payload.get(..2))
                        .flatten()
                        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]));
                    self.flush_before_hit(
                        &outcome.messages, options, now_ms, world, membership, sessions,
                    )?;
                    for message in outcome.messages {
                        self.dispatch_message(
                            &message,
                            options,
                            now_ms,
                            world,
                            membership,
                            sessions,
                            Some((
                                packet.opcode,
                                sequence,
                                if packet.opcode == RELIABLE_FRAGMENT {
                                    "fragment"
                                } else if count > 1 {
                                    "combined"
                                } else {
                                    "complete"
                                },
                                packet.opcode == RELIABLE_FRAGMENT,
                            )),
                        )?;
                    }
                }
                CUMULATIVE_ACK | SELECTIVE_ACK => match self.sender.acknowledge(&packet) {
                    Ok(()) => {
                        if let Some(trace) = &self.trace {
                            trace_transport(
                                trace,
                                Some(self.id.0),
                                self.peer,
                                "in",
                                packet.opcode,
                                &packet.payload,
                                None,
                                "handled",
                                None,
                            )?;
                        }
                    }
                    Err(SendError::InvalidAcknowledgement) => {
                        if let Some(trace) = &self.trace {
                            trace_transport(
                                trace,
                                Some(self.id.0),
                                self.peer,
                                "in",
                                packet.opcode,
                                &packet.payload,
                                None,
                                "ignored",
                                Some("invalid acknowledgement"),
                            )?;
                        }
                    }
                    Err(error) => {
                        if let Some(trace) = &self.trace {
                            trace_transport(
                                trace,
                                Some(self.id.0),
                                self.peer,
                                "in",
                                packet.opcode,
                                &packet.payload,
                                None,
                                "rejected",
                                Some(&error.to_string()),
                            )?;
                        }
                        return Err(error.into());
                    }
                },
                6 => {
                    if let Some(trace) = &self.trace {
                        trace_transport(
                            trace,
                            Some(self.id.0),
                            self.peer,
                            "in",
                            packet.opcode,
                            &packet.payload,
                            None,
                            "handled",
                            None,
                        )?;
                    }
                    self.send(socket, &[0, 6])?
                }
                7 => {
                    if let Some(trace) = &self.trace {
                        trace_transport(
                            trace,
                            Some(self.id.0),
                            self.peer,
                            "in",
                            packet.opcode,
                            &packet.payload,
                            None,
                            "handled",
                            None,
                        )?;
                    }
                    if let Some(reply) = clock_reflect(&packet, now_ms, self.sent, self.received) {
                        self.send(socket, &self.codec.encode(reply.opcode, &reply.payload)?)?;
                    }
                }
                5 => {
                    if let Some(trace) = &self.trace {
                        trace_transport(
                            trace,
                            Some(self.id.0),
                            self.peer,
                            "in",
                            packet.opcode,
                            &packet.payload,
                            None,
                            "handled",
                            None,
                        )?;
                    }
                    if packet.payload.len() == 6
                        && packet.payload[..4] == self.request.id.to_be_bytes()
                    {
                        return Ok(true);
                    }
                }
                opcode if opcode >> 8 == 5 => {
                    self.multi_direct(&packet, options, now_ms, world, membership, sessions)?;
                }
                _ => {
                    if let Some(trace) = &self.trace {
                        trace_transport(
                            trace,
                            Some(self.id.0),
                            self.peer,
                            "in",
                            packet.opcode,
                            &packet.payload,
                            None,
                            "ignored",
                            Some("unsupported SOE opcode"),
                        )?;
                    }
                }
            }
        }
        Ok(false)
    }

    /// Keep a system chat line for the admin panel's command box, while one is listening.
    fn note_heard(&mut self, message: &[u8]) {
        if let Some(heard) = &mut self.heard
            && let Some(line) = message.get(7..).and_then(osfr_tools::chat::system_text)
        {
            heard.push(line);
        }
    }

    /// Remember an application message for the Studio packet inspector.
    fn note_packet(&mut self, direction: &str, message: &[u8]) {
        let summary = trace::protocol_summary(message);
        let name = summary
            .family
            .zip(summary.subtype)
            .and_then(|(f, s)| trace::family_subtype_name(f, s));
        // The one redaction rule; a bundle can hide a chat child, so bundles stay hidden too.
        let hex = trace::hex_prefix_len(summary.body, summary.sensitive || summary.combined, 96);
        if self.recent.len() >= 400 {
            self.recent.pop_front();
        }
        self.recent.push_back(json!({
            "t": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
            "dir": direction,
            "family": summary.family,
            "sub": summary.subtype,
            "name": name,
            "len": summary.body.len(),
            "hex": hex
        }));
    }

    fn dispatch_message(
        &mut self,
        message: &[u8],
        options: &Options,
        now_ms: u64,
        world: &mut SharedWorld,
        membership: &mut World,
        sessions: &mut SessionMap,
        transport: Option<(u16, Option<u16>, &'static str, bool)>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if self.kicked || self.save_error.is_some() {
            return Ok(()); // L042: dropped unread until `step` ends the session.
        }
        // One reply budget for the whole client message: `commit_outcome` charges the replies it
        // is about to queue, which covers both the combat split and the shared-field/ride/pet
        // replies `handle_at` did not count (F179).
        let message: &[u8] = &self.secure.take(message); // rc-0137: sealed Marketplace requests
        self.bundle_budget = BundleBudget::message(message);
        let result = self.dispatch_message_inner(
            message, options, now_ms, world, membership, sessions, transport, false,
        );
        self.bundle_budget = BundleBudget::outside();
        result
    }

    fn dispatch_message_inner(
        &mut self,
        message: &[u8],
        options: &Options,
        now_ms: u64,
        world: &mut SharedWorld,
        membership: &mut World,
        sessions: &mut SessionMap,
        transport: Option<(u16, Option<u16>, &'static str, bool)>,
        budget_checked: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if self.recent_on {
            self.note_packet("in", message);
        }
        if options.account_store.is_some()
            && !self.selected_character
            && login_character_binding(message)?.is_none()
        {
            if let Some(trace) = &self.trace {
                trace_gateway_rejected(
                    trace,
                    self.id.0,
                    self.peer,
                    transport,
                    message,
                    "gateway.character_selection",
                    "account character selection is required before gateway use",
                )?;
            }
            return Err("account character selection is required before gateway use".into());
        }
        if let Some(owner) = self.silent_owner(options, message, sessions)? {
            self.held_login = Some((owner, message.to_vec()));
            return Ok(());
        }
        if let Err(error) = self.select_character_from_login(options, message, sessions, world)
        {
            if let Some(trace) = &self.trace {
                trace_gateway_rejected(
                    trace,
                    self.id.0,
                    self.peer,
                    transport,
                    message,
                    "gateway.character_selection",
                    &error.to_string(),
                )?;
            }
            return Err(error);
        }
        let children = self.gateway.ordered_messages(message)?;
        if !budget_checked {
            // Account-wide action budget runs before the gateway clones gameplay
            // or stages a bundle. Every application child is charged once; one
            // refusal drops the whole bundle without mutations or replies (R).
            let budget_requests = self.gateway.application_requests(message)?;
            let now = Instant::now();
            let mut security = world.security.lock().unwrap_or_else(|e| e.into_inner());
            let mut refused = false;
            for request in &budget_requests {
                if !security.budgets.allow(self.account_guid, request, now) {
                    refused = true;
                    break;
                }
            }
            if refused {
                security.record(
                    EventKind::BudgetRefusal,
                    Some(self.account_guid),
                    Some(self.id.0),
                );
                return Ok(());
            }
            drop(security);
        }
        let hours = world.fishing_hours.get(&self.character_guid).cloned();
        self.gateway
            .restore_fishing_hours(hours.unwrap_or_default())?;
        let combat = children.iter().try_fold(false, |seen, child| {
            self.gateway
                .is_combat_request(child)
                .map(|is_combat| seen || is_combat)
        })?;
        // (R) Shared combat uses ordered World commits (W116). Other bundles
        // keep Gateway's staged character/inventory transaction intact.
        if children.len() > 1 && combat {
            for child in children {
                self.dispatch_message_inner(
                    &child, options, now_ms, world, membership, sessions, transport, true,
                )?;
            }
            return Ok(());
        }
        if combat {
            let mut security = world.security.lock().unwrap_or_else(|e| e.into_inner());
            if !security.allow_combat(self.account_guid, Instant::now()) {
                security.record(
                    EventKind::BudgetRefusal,
                    Some(self.account_guid),
                    Some(self.id.0),
                );
                return Ok(());
            }
        }
        // Combat bundles have been split above, so the current binding and view are authoritative.
        if combat
            && let Some(inner) = children[0].get(7..)
            && cake_routing::refuse_unseen_target(self, inner, world, now_ms)
        {
            return Ok(());
        }
        if let [child] = children.as_slice()
            && housing_directory::route(self, child, options, world, sessions, now_ms)?
        {
            return Ok(());
        }
        if party_routing::route(self, message, now_ms, world, membership, sessions)
            || gm_powers_routing::chat(self, message, options, now_ms, world, membership, sessions)?
        {
            return Ok(());
        }
        let previous = self.gateway.state().clone();
        let mut staged_gateway = self.gateway.clone();
        let mut held =
            group_arena::Held::enter(&mut staged_gateway, membership, self.character_guid);
        room_routing::lend(&mut staged_gateway, world);
        house_visits::admit(&mut staged_gateway, sessions, world, message, options);
        travel_routing::lend(&mut staged_gateway, sessions, world, membership, message);
        let mut outcome = match staged_gateway.handle_at(message, now_ms) {
            Ok(outcome) => outcome,
            Err(error) => {
                if let Some(trace) = &self.trace {
                    trace_gateway_rejected(
                        trace,
                        self.id.0,
                        self.peer,
                        transport,
                        message,
                        "gateway.handle_at",
                        &error.to_string(),
                    )?;
                }
                // A refused message is dropped whole (nothing staged commits), never the session
                // (DONT-DO 5; owner 2026-11-13: an item-window equip ended the session).
                let reason = error.to_string();
                // A player can send hundreds a second; the log is a file on the host's disk.
                if self.refusals.take(1.0, 1.0, 50.0, Instant::now()) {
                    event(json!({"event":"message_refused","peer":self.peer.to_string(),"reason":reason}));
                }
                return Ok(());
            }
        };
        held.leave(&mut staged_gateway, &outcome, combat);
        let chess_table = staged_gateway.reclaim_table();
        house_visits::settle(&mut staged_gateway);
        housing_directory::project(self, options, world, sessions, &mut outcome.replies)?;
        if let Some(trace) = &self.trace {
            for detail in &outcome.trace {
                trace_gateway_message(trace, self.id.0, self.peer, transport, detail)?;
            }
        }
        // T199: the notice is staged with the transaction, then fanned out only after
        // `commit_outcome` succeeds. Nothing is queued for a refused or failed transaction.
        let broadcast = outcome.broadcast.take();
        let admin_move = outcome.admin_move.take();
        let world_event = outcome.world_event.take();
        let lobby = outcome.open_lobby.take();
        let boombox = outcome.boombox.take();
        let Ok(cake) = cake_routing::stage(self, &mut staged_gateway, &mut outcome, world, now_ms)
        else { return Ok(()) };
        let house_broadcast = outcome.house_broadcast.take();
        let staged = std::mem::take(&mut outcome.moderation);
        // T008: the jump body is built from this request's final pose; fan it out
        // only after the commit, like the notice above.
        let jump = staged_gateway.take_jump_relay();
        let invites = encounter_invites::Staged::new(&self.gateway, &outcome);
        let committed = self.commit_outcome(
            staged_gateway,
            previous,
            outcome,
            world,
            membership,
            sessions,
            now_ms,
        )?;
        if committed {
            held.publish(self, sessions, world, membership);
            room_routing::publish(self, sessions, world, chess_table, now_ms);
            delivery::post_commit(self, sessions, world, broadcast, jump)?;
            if let Some(definition) = boombox {
                boombox_routing::place(self, sessions, world, now_ms, definition);
            }
            cake_routing::apply(self, sessions, world, now_ms, cake);
            house_visits::fan_out(sessions, self.character_guid, house_broadcast, world, options);
            if let Some(request) = admin_move {
                admin_move::run(self, options, sessions, world, membership, now_ms, request)?;
            }
            if let Some(command) = world_event {
                world_event_routing::apply(self, world, now_ms, command)?;
            }
            room_routing::commit_requests(self, world, lobby, now_ms);
            moderation::run_staged(self, sessions, world, options, staged)?;
            gm_menu_routing::run(self, options, sessions, world, membership, now_ms, message)?;
            encounter_invites::run(self, sessions, world, membership, now_ms, invites)?;
        }
        Ok(())
    }

    fn commit_outcome(
        &mut self,
        mut staged_gateway: Box<Gateway>,
        previous: CharacterState,
        mut outcome: GatewayOutcome,
        world: &mut SharedWorld,
        membership: &mut World,
        sessions: &mut SessionMap,
        now_ms: u64,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let mut staged_field = None;
        let mut field_packets = Vec::new();
        if let Some(action) = outcome.shared_field.take() {
            if let Some((instance, field)) = membership
                .field_for_player(self.character_guid, staged_gateway.state().zone_id)
                .filter(|_| staged_gateway.is_world_loaded())
            {
                let target = action.target();
                // A kit group heal can be aimed at a party member, not just an NPC.
                // The kit still judges the slot; membership never grants NPC visibility.
                let ally = matches!(action, osfr_tools::encounter::SharedFieldAction::Ability { slot, .. } if slot > 0)
                    && world.social.group_of(self.character_guid).is_some_and(|group| {
                        world.social.group_of(target) == Some(group)
                            && membership.player_location(target).is_some_and(|p| p.ready && p.instance_id == instance)
                    });
                if target == self.character_guid || target == 0 || self.known_npcs.contains(&target) || ally
                {
                    // ponytail: at most 64 rows in one instance; no World clone.
                    let mut field = field.clone();
                    let result = staged_gateway.handle_shared_field(
                        &action,
                        &mut field,
                        &self.known_npcs,
                        now_ms,
                    )?;
                    delivery::stage_field_replies(&mut outcome, &mut field_packets, result);
                    staged_field = Some((instance, field));
                }
            }
            if staged_field.is_none() && matches!(action, osfr_tools::encounter::SharedFieldAction::Item { .. }) {
                outcome.replies.push(wrap_application(&osfr_tools::abilities::unsupported_cast_failure()));
            }
        }
        // W162: rides end with zoning, a fight or minigame, or a knockout (R).
        let zoned = outcome.began_zoning || previous.zone_id != staged_gateway.state().zone_id;
        let ended = staged_gateway.settle_rides(zoned);
        outcome.replies.extend(ended.replies);
        outcome.nearby.extend(ended.nearby);
        let ended = staged_gateway.settle_pets(zoned, now_ms)?;
        outcome.state_changed |= ended.state_changed;
        outcome.gameplay_changed |= ended.gameplay_changed;
        outcome.replies.extend(ended.replies);
        outcome.nearby.extend(ended.nearby);
        client_area_routing::world_ready(&mut outcome, &staged_gateway, world);
        offer_routing::dress(&mut outcome, &mut staged_gateway);
        // A49: every reply passes here, so the recipe rows follow every bag change.
        if let (Some(after), Some(before)) = (staged_gateway.gameplay(), self.gateway.gameplay()) {
            let updates = after.recipe_key_updates(before);
            outcome.replies.extend(updates.iter().map(|packet| wrap_application(packet)));
        }
        self.bundle_budget.stage(&outcome.replies)?;
        let current = staged_gateway.state().clone();
        let transfer = outcome.began_zoning || previous.zone_id != current.zone_id;
        let mut writing = false;
        let prepared = (|| -> Result<_, Box<dyn std::error::Error>> {
            let pending = staged_gateway.take_pending_transfer();
            let old_instance = membership
                .player_location(self.character_guid)
                .map(|row| row.instance_id);
            let change = if staged_gateway.is_logged_in() {
                if pending.is_none() {
                    membership.register_runtime_zone(staged_gateway.runtime_zone()?)?;
                }
                let target = pending
                    .map(ZoneInstance::world_instance_id)
                    .transpose()?
                    .or_else(|| if transfer {
                        room_routing::soccer_instance(&staged_gateway, world, membership, current.zone_id)
                    } else {
                        old_instance
                    });
                let [x, y, z] = current.position;
                let [rx, ry, rz] = current.rotation;
                let pose = WorldPose {
                    position: [x, y, z, 1.0],
                    rotation: [rx, ry, rz, 1.0],
                };
                let (guid, zone, loaded) = (
                    self.character_guid,
                    current.zone_id,
                    staged_gateway.is_world_loaded(),
                );
                // T872: entering a lot joins that house's one instance (owner and visitors).
                Some(match (target, staged_gateway.visiting_house()) {
                    (None, Some(house)) => membership
                        .prepare_house_membership(guid, zone, house, pose, loaded, now_ms)?,
                    _ => membership.prepare_membership(guid, zone, target, pose, loaded, now_ms)?,
                })
            } else {
                None
            };
            let instance = ZoneInstance::from_world(
                current.zone_id,
                change
                    .as_ref()
                    .map(|change| change.instance_id())
                    .or(old_instance)
                    .unwrap_or(0),
            )?;
            // W111 gap: bind the existing solo run before Ready can emit 41/*.
            // A begin-zoning reload also drops the old scene's ground pickups.
            let bound = staged_gateway
                .bind_run_instance(instance.world_instance_id()?, outcome.began_zoning)?;
            outcome.state_changed |= bound;
            let mut staged_world = world.clone();
            let cutoff = now_ms.saturating_sub(osfr_tools::fishing_service::HOUR_WINDOW_MS);
            staged_world.fishing_hours.retain(|_, hours| {
                hours.retain(|at| *at > cutoff);
                !hours.is_empty()
            });
            // Lead (security): only an owning session publishes a non-empty history; the retain
            // above expires it. A handshake session's template guid must not erase an hour cap.
            let owns_character = self.selected_character
                && staged_gateway.state().guid == self.character_guid
                && staged_world.active_sessions.get(&self.character_guid) == Some(&self.id);
            // L008: the session's own history is not swept, so filter it by the same cutoff;
            // otherwise an idle owner republishes a timestamp the retain above just expired.
            if owns_character
                && let Some(hours) = staged_gateway.fishing_hour_history().map(|hours| {
                    hours
                        .into_iter()
                        .filter(|at| *at > cutoff)
                        .collect::<Vec<_>>()
                })
                && !hours.is_empty()
            {
                staged_world
                    .fishing_hours
                    .insert(self.character_guid, hours);
            }
            let mut deliveries = staged_world.ride_fanout(self.id, &outcome.nearby);
            if transfer && staged_world.joined.contains(&self.id) {
                deliveries.extend(delivery::zone_out(&mut staged_world, self.id));
            }
            // A state-only change (e.g. jump or crouch flags) is relayed like a move.
            let (state, unknown) = staged_gateway.movement_bytes();
            let moved = previous.position != current.position
                || previous.rotation != current.rotation
                || (state, unknown) != self.gateway.movement_bytes();
            // W143: what strangers may see on Inspect. Refreshed on any gameplay
            // change (equipment, job) and published at join; removed on leave.
            // T027: the same snapshot feeds AddPc, so a viewer who arrives after
            // the change sees the new outfit and job. Current viewers were told
            // by the gameplay 35/6 or 35/7 fanout.
            if outcome.gameplay_changed && staged_world.joined.contains(&self.id) {
                deliveries.extend(staged_world.guild_eligibility(self, &staged_gateway));
                refresh_public_look(&mut staged_world, current.guid, &staged_gateway);
                let presentation = staged_gateway.player_presentation(self.is_member)?;
                staged_world
                    .players
                    .set_presentation(self.id, presentation)?;
                deliveries.extend(refresh_trade_player(
                    &mut staged_world,
                    self.id,
                    &staged_gateway,
                ));
            }
            if outcome.entered_world
                && staged_gateway.is_world_loaded()
                && !staged_world.joined.contains(&self.id)
            {
                let look = staged_gateway.player_presentation(self.is_member)?;
                deliveries.extend(staged_world.join_player(self, &current, look, instance)?);
                refresh_public_look(&mut staged_world, current.guid, &staged_gateway);
                deliveries.extend(refresh_trade_player(
                    &mut staged_world,
                    self.id,
                    &staged_gateway,
                ));
            } else if moved && staged_world.joined.contains(&self.id) {
                let messages = staged_world
                    .players
                    .update_pose_with_state(
                        self.id,
                        instance,
                        current.position,
                        heading(current.rotation),
                        state,
                        unknown,
                    )
                    .map_err(invalid_io)?;
                deliveries.extend(messages.into_iter().map(|message| Delivery {
                    recipient: message.recipient,
                    bytes: message.bytes,
                }));
            }
            if staged_world.joined.contains(&self.id) {
                self.emote = staged_gateway.emote_context(now_ms);
                match staged_gateway.ride_view() {
                    Some(view) => {
                        staged_world.players.set_mount(self.id, view.tail());
                        staged_world.rides.insert(current.guid, view);
                    }
                    None => {
                        staged_world.players.set_mount(self.id, MountTail::NONE);
                        staged_world.rides.remove(&current.guid);
                    }
                }
                match staged_gateway.pet_view() {
                    Some(view) => {
                        staged_world.pets.insert(current.guid, view);
                    }
                    None => {
                        staged_world.pets.remove(&current.guid);
                    }
                }
                for application in &outcome.applications {
                    if osfr_tools::chat::request(application, self.character_guid)
                        .ok()
                        .flatten()
                        .is_some_and(|text| text.trim().to_ascii_lowercase().starts_with("realm "))
                    {
                        continue; // Gameplay's developer command path ran first.
                    }
                    if matches!(application.as_slice(), [67, 0, 2 | 3, 0, ..]) {
                        let (chat, action) = self.route_quick_chat(application, &staged_world);
                        deliveries.extend(chat);
                        if let Some(phrase) = action
                            && owns_character && !transfer && pending.is_none()
                            && staged_gateway.is_world_loaded() && staged_gateway.visiting_house().is_none()
                            && let Some(game) = staged_gateway.gameplay_mut()
                        {
                            let result = game.on_local_emote(&current, phrase)?;
                            outcome.state_changed |= result.changed;
                            outcome.gameplay_changed |= result.changed;
                            let start = outcome.replies.len();
                            outcome.replies.extend(result.replies.iter().map(|p| wrap_application(p)));
                            self.bundle_budget.stage(&outcome.replies[start..])?;
                        }
                        continue;
                    }
                    // Atlas queries need committed membership as well as the staged registry.
                    // Never use the previous scene's permissions during a transfer.
                    if let Some(replies) = friends_routing::route_location(
                        self,
                        application,
                        &mut staged_world,
                        membership,
                        sessions,
                        || {
                            (owns_character
                                && !transfer
                                && pending.is_none()
                                && staged_gateway.is_world_loaded()
                                && staged_gateway.visiting_house().is_none())
                            .then_some(instance)
                        },
                    ) {
                        deliveries.extend(replies);
                    } else {
                        deliveries.extend(self.route_application(
                            application,
                            &mut staged_world,
                            now_ms,
                        ));
                    }
                }
            }
            // W163: a trade ends when a player walks out of reach, changes zone instance (a
            // battle runs in its own), leaves, or lets it run out.
            deliveries.extend(trade_deliveries(staged_world.trades.maintain(
                &staged_world.players,
                &staged_world.social,
                now_ms,
            )));

            // (R) A pose-only change (no gameplay change, zone transfer or run binding) is
            // written at most every POSITION_SAVE_MS; `tick` and logout flush it. One save per
            // accepted pose would be thousands of file writes a second at 1,000 players.
            let deferred = outcome.state_changed
                && !outcome.gameplay_changed
                && !outcome.entered_world
                && !transfer
                && !bound
                && self
                    .position_saved_ms
                    .is_some_and(|saved| now_ms < saved.saturating_add(POSITION_SAVE_MS));
            let gift = staged_gateway.gameplay_mut().and_then(|game| game.take_gift_settlement());
            writing = true;
            if outcome.state_changed && !deferred && gift.is_none() {
                // S17: the snapshot carries the pet roster, so an adoption's spent item and its
                // new pet land in this ONE atomic write or not at all.
                save(&self.state_path, &staged_gateway.snapshot())?;
            }
            persist_social_changes(world, &staged_world)?;
            staged_world
                .chat_settings
                .save_changed(&world.chat_settings)?;
            staged_world.guilds.save_changed()?;
            // No later pre-commit failure may abandon a character whose claim was debited.
            if let Some(settlement) = gift {
                settlement.commit(&self.state_path, &staged_gateway.snapshot())?;
            }
            let deliveries = staged_world.with_rides(deliveries);
            let deliveries = staged_world.with_pets(deliveries);
            Ok((staged_world, deliveries, change, deferred))
        })();
        let (staged_world, deliveries, change, deferred) = match prepared {
            Ok(staged) => staged,
            // (R) A precommit transfer refusal keeps the live session/location/members, except
            // when a save failed: that ends the session like any other failed save. The next
            // position save would end it seconds later, and a tick would retry the move forever.
            // Postcommit queue errors below still disconnect; they cannot roll back saves.
            Err(_) if transfer && !writing => return Ok(false),
            Err(error) if writing => return Err(save_failure::mark(error)),
            Err(error) => return Err(error),
        };
        if let Some(change) = change {
            membership.commit_membership(change);
        }
        if let Some((instance, field)) = staged_field {
            membership.install_field(instance, field);
            membership.queue_field_packets(instance, field_packets);
        }
        if transfer {
            self.known_npcs.clear();
            self.greetings = ambient::Greetings::default();
            self.passive_draws = PassiveDraws::default();
            self.npc_visibility_revision = None;
            self.npc_view_position = None;
            self.npc_view_fields.clear();
            self.radial.reset();
        }
        self.gateway = staged_gateway;
        *world = staged_world;
        self.character_guid = self.gateway.state().guid;
        if outcome.state_changed {
            self.position_dirty = deferred;
            if !deferred {
                self.position_saved_ms = Some(now_ms);
            }
        }

        // One `app_out` line per application message, before SOE packing, so
        // combined/fragmented replies (e.g. the 120-byte 49/1) stay visible, with
        // the inbound message(s) that caused them.
        let cause: Vec<serde_json::Value> = outcome
            .trace
            .iter()
            .map(|detail| json!({"family":detail.family,"subtype":detail.subtype,"handler":detail.handler}))
            .collect();
        for reply in outcome.replies {
            if let Some(trace) = &self.trace {
                trace_application_out(trace, self.id.0, self.peer, &reply, &cause, None)?;
            }
            if self.recent_on {
                self.note_packet("out", &reply);
            }
            self.note_heard(&reply);
            self.sender.queue_message(&reply)?;
        }
        for delivery in deliveries {
            if let Some(trace) = &self.trace {
                trace_application_out(
                    trace,
                    self.id.0,
                    self.peer,
                    &delivery.bytes,
                    &cause,
                    Some(delivery.recipient.0),
                )?;
            }
            queue_delivery(self, sessions, world, delivery)?;
        }
        for delivery in settle_trades(self, sessions, world)? {
            queue_delivery(self, sessions, world, delivery)?;
        }
        if outcome.state_changed && !deferred {
            if let Some(trace) = &self.trace {
                trace.record(json!({
                    "event":"character_saved","session":self.id.0,"peer":self.peer.to_string(),
                    "direction":"local","zone_id":self.gateway.state().zone_id
                }))?;
            }
            event(json!({"event":"character_saved","state":self.gateway.state()}));
        }
        if outcome.gameplay_changed {
            if let Some(trace) = &self.trace {
                trace.record(json!({
                    "event":"gameplay_saved","session":self.id.0,"peer":self.peer.to_string(),
                    "direction":"local"
                }))?;
            }
            event(json!({"event":"gameplay_saved","progress":self.gateway.gameplay_summary()}));
        }
        if outcome.entered_world {
            if let Some(trace) = &self.trace {
                trace.record(json!({
                    "event":"world_ready","session":self.id.0,"peer":self.peer.to_string(),
                    "direction":"local","zone_id":self.gateway.state().zone_id
                }))?;
            }
            event(json!({"event":"world_ready","state":self.gateway.state()}));
        }
        if let Some(heal) = outcome.group_heal {
            world.heal_group(self.character_guid, self.gateway.state().zone_id, heal, membership, sessions);
        }
        Ok(true)
    }

    /// The six client trade requests (59/3, 6, 7, 8, 9, 10). The actor is `self.character_guid`;
    /// the body never names anyone. A settlement is queued for `settle_trades`, not committed here.
    fn route_trade(&mut self, inner: &[u8], world: &mut SharedWorld, now_ms: u64) -> Vec<Delivery> {
        let Ok(outcome) = world.trades.handle(
            &world.players,
            &world.social,
            self.character_guid,
            inner,
            now_ms,
        ) else {
            return Vec::new(); // dropped without a reply (R)
        };
        world.trade_settlements.extend(outcome.settlement);
        trade_deliveries(outcome.messages)
    }

    fn route_application(
        &mut self,
        inner: &[u8],
        world: &mut SharedWorld,
        now_ms: u64,
    ) -> Vec<Delivery> {
        // T538: an event actor's guid is the bin's route (like a player guid in the radial
        // menu); a content NPC, player menu or NPC dialogue answer falls through.
        if let Some(deliveries) = world_event_routing::application(self, inner, world) {
            return deliveries;
        }
        if let Some(deliveries) = room_routing::application(self, inner, world, now_ms) {
            return deliveries;
        }
        // T519: 156/2 is answered from the target's live presentation; 115 is checked and
        // dropped. A refusal sends nothing and stores nothing.
        // L1177 (security): the 115's CRC arms this session's next portrait upload.
        if world.portraits.is_some() && self.selected_character
            && let &[_, _, a, b, c, d] = inner
            && fotomat::is_upload(inner)
        {
            self.portrait_crc = Some(u32::from_le_bytes([a, b, c, d]));
        }
        if fotomat::handles(inner) {
            return delivery::fotomat_reply(self, inner, world).unwrap_or_default();
        }
        if inner.starts_with(&[26, 0, 19, 0])
            || inner == [149, 0, 2]
            || (inner.starts_with(&[26, 0, 10, 0]) && self.radial.menu_target().is_some())
        {
            return self.route_player_radial(inner, world, now_ms);
        }
        if inner.starts_with(&[59, 0]) {
            return self.route_trade(inner, world, now_ms);
        }
        if matches!(inner, [26, 0, 18 | 32 | 33, 0, ..]) {
            // W173: the client's channel switches and bubble colour. Keyed by the
            // server-bound character; a refusal is a silent drop with no reply (R).
            let _ = world.chat_settings.handle(self.character_guid, inner);
            return Vec::new();
        }
        // W178: the per-character Gameplay stage owns titles and the claim window;
        // no shared-world delivery is composed here.
        if matches!(inner, [108, 0, 1 | 3 | 5, 0, ..]) || matches!(inner, [152, 0, 4 | 5, 0, ..]) {
            return Vec::new();
        }
        // L072/L081: referee panel lines are never chat, and run before the mute check.
        if let Some(deliveries) = gm_panel_routing::route(self, inner, world, now_ms) {
            return deliveries;
        }
        if let Some(deliveries) = report_routing::route(self, inner, world) {
            return deliveries;
        }
        if let Some(refusal) = moderation::muted_chat(self, inner) {
            return refusal;
        }
        if inner.starts_with(&[129, 0]) || osfr_tools::guilds::is_guild_name_request(inner) {
            return self.route_guild(inner, world, now_ms);
        }
        if inner.starts_with(&[15, 0, 1, 0]) {
            return self.route_typed_chat(inner, world);
        }
        if let Some(deliveries) = friends_routing::route(self, inner, world) {
            return deliveries;
        }
        let Ok(Some(request)) = parse_social_request(inner) else {
            return Vec::new();
        };
        let lookup = IdentityLookup(&world.identities);
        let messages = match request {
            SocialRequest::GroupInvite(name) => {
                world
                    .social
                    .invite_to_group(self.character_guid, &name, &lookup, now_ms)
            }
            SocialRequest::GroupLeave => world.social.leave_group(self.character_guid),
            SocialRequest::GroupResponse { token_id, accepted } => world
                .social
                .respond_group_invite(self.character_guid, token_id, accepted, now_ms),
            SocialRequest::GroupKick(guid) => {
                world.social.kick_from_group(self.character_guid, guid)
            }
        };
        messages
            .unwrap_or_default()
            .into_iter()
            .filter_map(|message| world.social_delivery(message))
            .collect()
    }

    fn route_typed_chat(&mut self, inner: &[u8], world: &mut SharedWorld) -> Vec<Delivery> {
        let request = match social_chat::parse_client_chat(inner) {
            Ok(request) => request,
            Err(error) => return chat_error_delivery(error, self.id),
        };
        if self
            .chat_permissions
            .authorize_free_text(&request.message)
            .is_err()
            || !self.spam_gate.allow(
                self.session_start.elapsed().as_millis() as u64,
                &request.message,
            )
        {
            return Vec::new();
        }
        let sessions = world.chat_candidates(self.id, request.channel);
        let ignores = world.social.chat_ignore_lists();
        let recipients =
            match social_chat::resolve_recipients(&request, self.id.0, &sessions, &ignores) {
                Ok(recipients) => recipients,
                Err(error) => return chat_error_delivery(error, self.id),
            };
        let Some(sender) = world.chat_session(self.id) else {
            return Vec::new();
        };
        // W173: drop listeners that switched this channel off (never the sender's echo).
        let recipients =
            world
                .chat_settings
                .listeners(request.channel, self.id.0, &sessions, recipients);
        let target = recipients
            .first()
            .and_then(|id| sessions.iter().find(|session| session.session_id == *id));
        let Ok(mut packet) = social_chat::server_chat_message(&request, &sender, target) else {
            return Vec::new();
        };
        report_routing::heard(world, self.account_guid, &sender, request.channel, &request.message, &recipients);
        // Everyone gets it starred; a report keeps what was written.
        packet.message = osfr_tools::name_filter::star(&packet.message);
        let Ok(bytes) = social_chat::encode_packet_chat(&packet) else {
            return Vec::new();
        };
        recipients
            .into_iter()
            .map(|id| Delivery {
                recipient: SessionId(id),
                bytes: wrap_application(&bytes),
            })
            .collect()
    }

    fn flush(&mut self, socket: &UdpSocket, now_ms: u64) -> Result<(), Box<dyn std::error::Error>> {
        for wire in self.sender.poll(now_ms)? {
            self.send(socket, &wire)?;
        }
        Ok(())
    }

    fn queue_shared_message(&mut self, message: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(trace) = &self.trace {
            trace_application_out(trace, self.id.0, self.peer, message, &[], Some(self.id.0))?;
        }
        if self.recent_on {
            self.note_packet("out", message);
        }
        self.note_heard(message);
        self.sender.queue_message(message)?;
        Ok(())
    }

    fn tick(
        &mut self,
        options: &Options,
        now_ms: u64,
        world: &mut SharedWorld,
        membership: &mut World,
        sessions: &mut SessionMap,
    ) -> Result<(), Box<dyn std::error::Error>> {
        #[cfg(test)]
        if isolation::PANIC_IN_TICK.get() == Some(self.id) {
            panic!("isolation probe");
        }
        self.dispatch_held(options, now_ms, world, membership, sessions)?;
        let previous = self.gateway.state().clone();
        let mut staged_gateway = self.gateway.clone();
        let mut held =
            group_arena::Held::enter(&mut staged_gateway, membership, self.character_guid);
        room_routing::lend(&mut staged_gateway, world);
        let outcome = staged_gateway.tick_at(now_ms)?;
        held.leave(&mut staged_gateway, &outcome, true);
        let table = staged_gateway.reclaim_table();
        let committed = self.commit_outcome(
            staged_gateway,
            previous,
            outcome,
            world,
            membership,
            sessions,
            now_ms,
        )?;
        committed.then(|| held.publish(self, sessions, world, membership));
        committed.then(|| room_routing::publish(self, sessions, world, table, now_ms));
        gm_powers_routing::tick(self, sessions, world, membership, now_ms)?;
        self.flush_position(now_ms)
    }

    /// Write a deferred pose once `POSITION_SAVE_MS` has passed since the last save.
    fn flush_position(&mut self, now_ms: u64) -> Result<(), Box<dyn std::error::Error>> {
        let due = self
            .position_saved_ms
            .is_none_or(|saved| now_ms >= saved.saturating_add(POSITION_SAVE_MS));
        if self.position_dirty && due {
            save(&self.state_path, &self.gateway.snapshot())?;
            self.position_dirty = false;
            self.position_saved_ms = Some(now_ms);
        }
        Ok(())
    }
}

/// (R) Longest a pose-only change waits before it is written (crash loss bound).
const POSITION_SAVE_MS: u64 = 5_000;

/// Use the current document, not the disconnecting session's old gameplay. A pose from another zone
/// is dropped: a zone change was saved, then a later write failed, and the file is the newer truth.
fn retry_placement(path: &Path, pose: &CharacterState) -> io::Result<()> {
    let mut current = osfr_tools::game_store::read_snapshot(path)?;
    if current.character.guid != pose.guid || current.character.zone_id != pose.zone_id {
        return Ok(());
    }
    current.character = pose.clone();
    save(path, &current)
}

/// One side of a trade journal: a character save path and the complete snapshot to write.
#[derive(serde::Serialize, serde::Deserialize)]
struct TradeJournalEntry {
    path: PathBuf,
    snapshot: osfr_tools::game_store::Snapshot,
}

const TRADE_JOURNAL_EXTENSION: &str = "trade-journal";

// None cancels before publication. After publication only full replay may release the pair.
type TradeCommit = Result<Option<Vec<Delivery>>, (PathBuf, io::Error)>;

/// The live session playing `guid`: the session being dispatched, or one taken out of the map.
fn trade_party<'a>(
    guid: u64,
    me: &'a mut Session,
    taken: &'a mut [(SessionKey, Session)],
) -> Option<&'a mut Session> {
    if me.character_guid == guid {
        return Some(me);
    }
    // L1177: an unbound handshake carries guid 1 too; trade needs the selected session.
    taken
        .iter_mut()
        .map(|(_, session)| session)
        .find(|session| session.plays(guid, false))
}

/// Lead (security): the all-or-nothing commit of a settled trade (W163 settlement).
///
/// 1. Both players must be live in this gateway and their inventories must still equal the
///    settlement's `before` exactly; otherwise nothing moves (the trade cancels).
/// 2. Each side's `after` is adopted on a staged copy of its gateway, which validates it.
/// 3. A journal holding both complete snapshots is written to a temporary file, synced and
///    renamed into place, so it is either whole or absent.
/// 4. Both character saves are written, then the journal is removed. A crash or write error in
///    between leaves the journal. Startup or either owner's next login finishes both saves.
/// 5. Both live sessions adopt their staged gateways and are sent their inventory updates.
fn commit_trade(
    settlement: &TradeSettlement,
    me: &mut Session,
    sessions: &mut SessionMap,
    world: &SharedWorld,
) -> TradeCommit {
    if !settlement.sides.iter().any(|side| side.guid == me.character_guid)
        || world.active_sessions.get(&me.character_guid) != Some(&me.id)
    {
        return Ok(None);
    }
    let mut taken: Vec<(SessionKey, Session)> = Vec::new();
    for side in &settlement.sides {
        if side.guid == me.character_guid {
            continue;
        }
        let key = world
            .active_sessions
            .get(&side.guid)
            .and_then(|id| world.session_keys.get(id))
            .copied();
        match key.and_then(|key| sessions.remove(&key).map(|session| (key, session))) {
            Some(pair) => taken.push(pair),
            None => {
                sessions.extend(taken);
                return Ok(None);
            }
        }
    }
    let result = commit_trade_parties(settlement, me, &mut taken);
    sessions.extend(taken);
    result
}

fn commit_trade_parties(
    settlement: &TradeSettlement,
    me: &mut Session,
    taken: &mut [(SessionKey, Session)],
) -> TradeCommit {
    let [first, second] = &settlement.sides;
    if first.guid == second.guid {
        return Ok(None);
    }
    // 1-2. Still exactly what was agreed, and the result validates.
    let mut staged = Vec::with_capacity(2);
    for side in &settlement.sides {
        let Some(party) = trade_party(side.guid, me, taken) else {
            return Ok(None);
        };
        if !party.selected_character
            || party.gateway.state().guid != side.guid
            || party.gateway.inventory_state() != Some(&side.before)
            || (!side.gave.is_empty()
                && party.gateway.trade_inventory().is_none_or(|live| {
                    side.gave.iter().any(|offer| !live.permits(offer))
                }))
        {
            return Ok(None);
        }
        let mut gateway = party.gateway.clone();
        let Ok(replies) = gateway.adopt_trade_inventory(side.after.clone()) else {
            return Ok(None);
        };
        staged.push((
            side.guid,
            party.id,
            party.state_path.clone(),
            gateway,
            replies,
        ));
    }
    // 3. The journal: whole or absent.
    let Some(directory) = staged[0].2.parent() else {
        return Ok(None);
    };
    let journal = directory.join(format!(
        "trade-{}-{}-{}.{TRADE_JOURNAL_EXTENSION}",
        settlement.session_id, first.guid, second.guid
    ));
    let entries: Vec<_> = staged.iter().map(|(_, _, path, gateway, _)| TradeJournalEntry {
        path: path.clone(),
        snapshot: gateway.snapshot(),
    }).collect();
    if !trade_paths_match(&journal, &entries) {
        return Ok(None);
    }
    if let Err(error) = serde_json::to_vec(&entries)
        .map_err(io::Error::from)
        .and_then(|bytes| osfr_tools::character_store::replace_bytes(&journal, &bytes))
    {
        event(json!({"event":"trade_journal_refused","kind":format!("{:?}", error.kind())}));
        return Ok(None);
    }
    // 4. This journal is now the authority, even if only one save can be replaced.
    finish_trade_journal(&journal, &entries).map_err(|error| (journal, error))?;
    // 5. Install and tell each player.
    let mut deliveries = Vec::new();
    for (guid, id, _, gateway, replies) in staged {
        if let Some(party) = trade_party(guid, me, taken) {
            party.gateway = gateway;
        }
        deliveries.extend(replies.iter().map(|reply| Delivery {
            recipient: id,
            bytes: wrap_application(reply),
        }));
    }
    Ok(Some(deliveries))
}

fn trade_paths_match(journal: &Path, entries: &[TradeJournalEntry]) -> bool {
    entries.len() == 2 && entries[0].path != entries[1].path && entries.iter().all(|entry| {
        let guid = entry.snapshot.character.guid;
        entry.path == journal.with_file_name(format!("{guid}.json"))
    })
}

fn read_trade_journal(path: &Path) -> io::Result<Vec<TradeJournalEntry>> {
    let entries: Vec<_> = serde_json::from_slice(&fs::read(path)?).map_err(invalid_io)?;
    if !trade_paths_match(path, &entries) {
        return Err(invalid_io("trade journal does not name two distinct character saves"));
    }
    Ok(entries)
}

fn finish_trade_journal(journal: &Path, entries: &[TradeJournalEntry]) -> io::Result<()> {
    for entry in entries {
        save(&entry.path, &entry.snapshot)?;
        // The normal last-good copy predates this exchange. A later single-save restore
        // must not resurrect an item or balance which now belongs to the partner.
        let backup = entry.path.with_extension("json.last-good");
        osfr_tools::character_store::replace_bytes(&backup, &fs::read(&entry.path)?)?;
    }
    fs::remove_file(journal)
}

/// Finish any trade a crash interrupted: write every save a complete journal names, then
/// remove the journal. Rewriting a save that already holds the same snapshot is harmless.
/// A `.tmp` journal was never completed, so that trade never started writing: delete it.
fn recover_trade_journals(
    directory: &Path,
    pending: &mut BTreeMap<u64, PathBuf>,
) -> Result<usize, Box<dyn std::error::Error>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let mut recovered = 0;
    for entry in entries {
        let path = entry?.path();
        let is_trade = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("trade-"));
        if !is_trade {
            continue;
        }
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("tmp") => fs::remove_file(&path)?,
            Some(TRADE_JOURNAL_EXTENSION) => {
                let journal = read_trade_journal(&path)?;
                if let Err(error) = finish_trade_journal(&path, &journal) {
                    for side in &journal {
                        pending.insert(side.snapshot.character.guid, path.clone());
                    }
                    event(json!({"event":"trade_recovery_pending","kind":format!("{:?}", error.kind())}));
                    continue;
                }
                event(json!({"event":"trade_journal_recovered","sides":journal.len()}));
                recovered += 1;
            }
            _ => {}
        }
    }
    Ok(recovered)
}

/// Commit the settlements queued while staging, now that the staged world is installed, and
/// tell the trade service and both players how each went.
fn settle_trades(
    me: &mut Session,
    sessions: &mut SessionMap,
    world: &mut SharedWorld,
) -> Result<Vec<Delivery>, Box<dyn std::error::Error>> {
    let mut deliveries = Vec::new();
    for settlement in std::mem::take(&mut world.trade_settlements) {
        let committed = match commit_trade(&settlement, me, sessions, world) {
            Ok(result) => result,
            Err((journal, error)) => {
                // Suppress both completion and cancellation packets. Disconnect both stale
                // sessions without saving; the published exchange will finish on reconnect.
                for side in &settlement.sides {
                    world.trade_recovery.insert(side.guid, journal.clone());
                }
                let _ = world.trades.settled(settlement.session_id, false);
                event(json!({"event":"trade_recovery_pending","kind":format!("{:?}", error.kind())}));
                return Err("trade recovery pending".into());
            }
        };
        let ok = committed.is_some();
        deliveries.extend(committed.unwrap_or_default());
        deliveries.extend(trade_deliveries(
            world
                .trades
                .settled(settlement.session_id, ok)
                .unwrap_or_default(),
        ));
    }
    Ok(deliveries)
}

fn persist_social_changes(before: &SharedWorld, after: &SharedWorld) -> io::Result<()> {
    for (guid, path) in &after.social_paths {
        let profile = after.social.profile(*guid);
        if profile != before.social.profile(*guid) {
            if let Some(profile) = profile {
                profile.save(path)?;
            }
        }
    }
    Ok(())
}

/// The selected session that owns `account` or `character`. Login refuses a second selection
/// while one exists, and an admin move (L043) takes the same rule before it touches a save.
fn owning_session(sessions: &SessionMap, account: u64, character: u64) -> Option<SessionKey> {
    sessions
        .iter()
        .find(|(_, s)| {
            s.selected_character && (s.account_guid == account || s.character_guid == character)
        })
        .map(|(key, _)| *key)
}

fn login_character_binding(message: &[u8]) -> io::Result<Option<(u64, String)>> {
    if message.get(..2) != Some(&[1, 0]) {
        return Ok(None);
    }
    let mut reader = WireReader::new(message);
    reader.u16()?;
    let ticket = reader.string(256)?;
    let guid = reader.u64()?;
    Ok(Some((guid, ticket)))
}

struct WireReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> WireReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, size: usize) -> io::Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(size)
            .ok_or_else(|| invalid_io("wire overflow"))?;
        let part = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| invalid_io("short wire packet"))?;
        self.at = end;
        Ok(part)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self, max: usize) -> io::Result<String> {
        let size = usize::try_from(self.u32()?).map_err(invalid_io)?;
        if size > max {
            return Err(invalid_io("wire string exceeds bound"));
        }
        String::from_utf8(self.take(size)?.to_vec()).map_err(invalid_io)
    }
    fn social_name(&mut self) -> io::Result<SocialName> {
        for _ in 0..3 {
            self.i32()?;
        }
        SocialName::new(self.string(128)?, self.string(128)?).map_err(invalid_io)
    }
    fn end(&self) -> io::Result<()> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(invalid_io("trailing social packet data"))
        }
    }
}

/// Group requests (40/x). The friend and ignore commands (26/14, 15, 17, 30) are
/// `friends_routing`'s.
enum SocialRequest {
    GroupInvite(SocialName),
    GroupLeave,
    GroupResponse {
        /// (R) The historical group-id slot carries the per-invitation generation the client
        /// stores from the 40/1 pop-up (+0x120, `0093dc0b`) and echoes here (`00a8b640`).
        /// Only the service may compare it; it is not a live group id.
        token_id: u32,
        accepted: bool,
    },
    GroupKick(u64),
}

fn parse_social_request(bytes: &[u8]) -> io::Result<Option<SocialRequest>> {
    if bytes.len() < 4 {
        return Ok(None);
    }
    let family = u16::from_le_bytes(bytes[..2].try_into().unwrap());
    let sub = u16::from_le_bytes(bytes[2..4].try_into().unwrap());
    let mut r = WireReader::new(bytes);
    r.u16()?;
    r.u16()?;
    let request = match (family, sub) {
        // 40/1 client reader `00912090`: the family/sub header, then `008fca60`.
        (40, 1) => {
            // PB2: the inviter pair is unread; `SendGroupInvite` 00c24d20 leaves it empty.
            let _inviter = (r.u64()?, r.i32()?, r.i32()?, r.i32()?, r.string(128)?, r.string(128)?);
            r.u64()?;
            let target = r.social_name()?;
            r.u32()?;
            for _ in 0..5 {
                r.u32()?;
            }
            SocialRequest::GroupInvite(target)
        }
        (40, 3) => {
            r.u64()?;
            r.social_name()?;
            SocialRequest::GroupLeave
        }
        // 40/4 client reader `009121e0`: the header, then `008fca60`, one byte and five dwords.
        (40, 4) => {
            r.u64()?;
            r.social_name()?;
            r.u64()?;
            r.social_name()?;
            let token_id = r.u32()?;
            let accepted = r.u8()? != 0;
            for _ in 0..5 {
                r.u32()?;
            }
            SocialRequest::GroupResponse { token_id, accepted }
        }
        (40, 6) => {
            let guid = r.u64()?;
            r.social_name()?;
            SocialRequest::GroupKick(guid)
        }
        _ => return Ok(None),
    };
    r.end()?;
    Ok(Some(request))
}

// Admission and budgets (Security Model L6). (R) starting values: the native
// client peaked at 41 datagrams/s and 4.4 KB/s in run 20261016T045046Z.
// Loopback (the host's own bots and client) is exempt from the per-IP limits.
const MAX_SESSIONS: usize = 16;
const MAX_SESSIONS_PER_IP: usize = 4;
const HANDSHAKES_PER_IP: (f64, f64) = (5.0, 10.0); // per second, burst
/// (R) A running client is never this quiet: it answers the clock and the packets it is sent.
const SILENT_OWNER: Duration = Duration::from_secs(5);
const LOGIN_DEADLINE: Duration = Duration::from_secs(5);
const PACKET_BUDGET: (f64, f64) = (200.0, 400.0);
/// (R) L965: direct datagrams per second and burst, as for reliable ones, so neither crowds out the
/// other. The client sends its ship report and kart pose every frame (244 in the busiest second of
/// run 143224Z); past this only direct datagrams drop. A dropped ship report costs nothing (the
/// session keeps the newest); a dropped kart pose is lost, as it was under the shared budget.
const DIRECT_BUDGET: (f64, f64) = PACKET_BUDGET;
/// L965: Pirate's Plunder's UpdateShipPhysics head (94/16), held per session for the tick.
const SHIP_REPORT: [u8; 4] = [94, 0, 16, 0];
const BYTE_BUDGET: (f64, f64) = (256.0 * 1024.0, 1024.0 * 1024.0);

pub struct Server {
    options: Options,
    _save_leases: Vec<fs::File>,
    /// Account-store mode: the pre-login gateway each handshake clones (S05).
    template: Option<Box<Gateway>>,
    handshakes: IpLimiter,
    refused: u64,
    refusal_logged: Option<Instant>,
    security_flushed: Instant,
    next_tick_ms: u64,
    pace: loop_pace::LoopPace,
    retired_handshakes: BTreeMap<SessionKey, Instant>,
    socket: UdpSocket,
    sessions: SessionMap,
    world: SharedWorld,
    // (R) Single writer, deliberately outside SharedWorld staging.
    membership: World,
    /// Shared fields whose tick faulted: frozen until the instance empties and is collected.
    faulted_fields: BTreeSet<i32>,
    /// Shared fields with nobody in them that already settled: not ticked until someone enters.
    dormant_fields: BTreeSet<i32>,
    /// (T507) Start of the last ambient pass: the next window is `(npc_ambient_ms, now]`.
    npc_ambient_ms: u64,
    start: Instant,
    generation: u32,
    trace: Option<trace::Trace>,
    tick_stats: tick_stats::TickStats,
    studio: Option<TcpListener>,
    card: Option<card_listener::CardListener>,
    portraits: Option<portrait_http::PortraitHttp>,
    admin: Option<Box<admin_http::AdminHttp>>,
    // Studio asset browser: index files loaded on first search.
    studio_assets: BTreeMap<String, Vec<serde_json::Value>>,
}

impl Server {
    /// A field whose tick panics or errors is frozen (logged once) until it empties and is
    /// collected; the server and every other field keep running.
    ///
    /// Dormant by default: a field nobody is in (at any readiness) ticks once more, which drops
    /// departed casters' DoTs and expired kill credits, then sleeps until someone enters. Its
    /// clocks are absolute and motion clamps the first elapsed step, so waking needs no catch-up.
    fn tick_shared_fields(&mut self, now_ms: u64) {
        let instances = self.membership.field_instances();
        self.faulted_fields
            .retain(|instance| instances.contains(instance));
        self.dormant_fields
            .retain(|instance| instances.contains(instance));
        for instance in instances {
            if self.faulted_fields.contains(&instance) {
                continue;
            }
            let occupied = self.sessions.values().any(|session| {
                self.membership
                    .player_location(session.character_guid)
                    .is_some_and(|l| l.instance_id == instance)
            });
            if occupied {
                self.dormant_fields.remove(&instance);
            } else if !self.dormant_fields.insert(instance) {
                // Already settled; drop stale deltas so a later arrival never replays them.
                self.membership.take_field_packets(instance);
                continue;
            }
            if let Err(error) = contain(|| self.tick_shared_instance(instance, now_ms)) {
                self.faulted_fields.insert(instance);
                event(
                    json!({"event":"field_faulted","instance":instance,"reason":error.to_string()}),
                );
            }
        }
        // (T507) One ambient window per tick, shared by every instance's viewers.
        self.npc_ambient_ms = now_ms;
    }

    fn tick_shared_instance(
        &mut self,
        instance: i32,
        now_ms: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Some(mut field) = self.membership.field(instance).cloned() else {
            return Ok(());
        };
        let mut active = Vec::new();
        let mut quests = BTreeSet::new();
        for (key, session) in &self.sessions {
            if self
                .membership
                .player_location(session.character_guid)
                .is_some_and(|l| l.instance_id == instance && l.ready)
                && session.gateway.is_world_loaded()
            {
                if let Some(player) = session.gateway.field_participant() {
                    if let Some(game) = session.gateway.gameplay() {
                        quests.extend(game.active_field_quests());
                    }
                    active.push((*key, player));
                }
            }
        }
        field.retain_casters(&active.iter().map(|(_, p)| p.guid).collect(), now_ms);
        field.set_active_quests(&quests, &client_area_routing::running_events(&self.world));
        // (R) Current poses/caps first. Hold only already-known corpses through
        // lethal HP delivery, then remove once. New observers get current HP,
        // never a replay of action deltas committed before their AddNpc.
        let previous: BTreeMap<_, _> = self
            .sessions
            .values()
            .map(|s| (s.id, s.known_npcs.clone()))
            .collect();
        self.sync_field_views(instance, &field, true, now_ms)?;
        for (key, player) in &mut active {
            player.known_npcs = Some(self.sessions[key].known_npcs.clone());
        }
        let committed = self.membership.take_field_packets(instance);
        // (R) Only a lethal committed HP update needs the held corpse removed.
        // Idle ticks already reconciled poses/readiness above; do not rank the
        // entire passive population twice when simulation changes nothing.
        let mut resync = committed.iter().any(|packet| {
            // 35/5: the actor, percent, max, current (`encounter::wire::enemy_hp`).
            packet.starts_with(&[35, 0, 5, 0])
                && packet.get(20..24) == Some(0_u32.to_le_bytes().as_slice())
        });
        let deliveries = self
            .sessions
            .values()
            .flat_map(|recipient| {
                let retained = recipient
                    .known_npcs
                    .intersection(&previous[&recipient.id])
                    .copied()
                    .collect();
                field_packets_for(
                    recipient,
                    &self.membership,
                    &self.world.players,
                    instance,
                    &committed,
                    &retained,
                )
            })
            .collect::<Vec<_>>();
        self.queue_field_deliveries(deliveries);
        let Some(elapsed) = field.due(now_ms) else {
            self.membership.install_field(instance, field.clone());
            if resync {
                self.sync_field_views(instance, &field, false, now_ms)?;
            }
            return Ok(());
        };
        let mut staged = BTreeMap::new();
        let mut changed = BTreeSet::new();
        let mut private = BTreeMap::<SessionKey, Vec<Vec<u8>>>::new();
        let mut packets = Vec::new();
        let mut heals = Vec::new();
        for (key, player) in &active {
            let mut gateway = self.sessions[key].gateway.clone();
            let out = gateway.tick_shared_effects(&mut field, now_ms)?;
            if let Some(heal) = out.group_heal {
                heals.push((player.guid, gateway.state().zone_id, heal));
            }
            resync |= out.changed;
            if out.changed {
                changed.insert(*key);
            }
            for reply in out.replies {
                if field_packet(&reply) {
                    packets.push(reply);
                } else {
                    private.entry(*key).or_default().push(reply);
                }
            }
            staged.insert(*key, gateway);
        }
        if let Some((driver, _)) = active.first() {
            let players = active.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>();
            let (out, hits) = staged
                .get_mut(driver)
                .unwrap()
                .tick_shared_motion(&mut field, &players, now_ms, elapsed)?;
            resync |= out.changed;
            packets.extend(out.replies.into_iter().filter(|p| field_packet(p)));
            for (key, player) in &active {
                let damage = hits
                    .iter()
                    .filter(|(guid, _)| *guid == player.guid)
                    .map(|(_, damage)| *damage)
                    .fold(0_u32, u32::saturating_add);
                let engaged = field.enemies_targeting(player.guid);
                let gateway = staged.get_mut(key).unwrap();
                let damage = gateway.receive_field_damage(damage, now_ms, engaged)?;
                // Evaluate the personal escort against this frame's canonical enemies,
                // after the owner has taken damage. Neither actor nor progress is shared.
                let escort = gateway.tick_harley_shared(&field, now_ms)?;
                if damage.changed || escort.changed {
                    changed.insert(*key);
                }
                let replies = private.entry(*key).or_default();
                replies.extend(damage.replies);
                replies.extend(escort.replies);
            }
        }
        // NPC/resource changes and packets publish only after affected saves. A player whose save
        // fails keeps the state on disk, gets nothing of this tick and leaves; the field goes on.
        for key in &changed {
            let Some(session) = self.sessions.get_mut(key) else { continue };
            if let Err(error) = save(&session.state_path, &staged[key].snapshot()) {
                session.fail_save(error);
                staged.remove(key);
                private.remove(key);
                heals.retain(|(caster, ..)| *caster != session.character_guid);
            }
        }
        for (key, gateway) in staged {
            self.sessions.get_mut(&key).unwrap().gateway = gateway;
        }
        self.membership.install_field(instance, field.clone());
        for (key, replies) in private {
            let Some(session) = self.sessions.get_mut(&key) else {
                continue;
            };
            for reply in replies {
                if let Err(error) = session.queue_shared_message(&wrap_application(&reply)) {
                    Self::refuse_field_delivery(session, error);
                    break;
                }
            }
        }
        let deliveries = self
            .sessions
            .values()
            .flat_map(|recipient| {
                field_packets_for(
                    recipient,
                    &self.membership,
                    &self.world.players,
                    instance,
                    &packets,
                    &recipient.known_npcs,
                )
            })
            .collect::<Vec<_>>();
        self.queue_field_deliveries(deliveries);
        if resync {
            self.sync_field_views(instance, &field, false, now_ms)?;
        }
        // Relay only after the tick commits, so staged gateways cannot overwrite a heal.
        for (caster, zone, heal) in heals {
            self.world.heal_group(caster, zone, heal, &mut self.membership, &mut self.sessions);
        }
        Ok(())
    }

    fn sync_field_views(
        &mut self,
        instance: i32,
        field: &osfr_tools::encounter::SharedFieldState,
        hold_deaths: bool,
        now_ms: u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let candidates = field.interest_candidates(hold_deaths);
        let Some(row) = self.membership.instance(instance) else {
            return Ok(());
        };
        let zone = ZoneInstance::from_world(row.zone_id, instance)?;
        // Reuse W96's grid for candidates, never the capped PC observer sets.
        let nearby: BTreeSet<_> = candidates
            .iter()
            .flat_map(|npc| self.world.players.nearby_sessions(zone, npc.position))
            .collect();
        let ambient_from = self.npc_ambient_ms;
        let ambient_world = (&self.world.players, &self.membership, zone, instance);
        for session in self.sessions.values_mut() {
            let Some((location_instance, ready)) = self
                .membership
                .player_location(session.character_guid)
                .map(|l| (l.instance_id, l.ready))
            else {
                continue;
            };
            if location_instance != instance {
                continue;
            }
            // Same tested predicate as field delivery: readiness and a loaded
            // world must both hold before this viewer may keep actors.
            let valid = field_recipient_matches(
                session.gateway.is_world_loaded(),
                Some((location_instance, ready)),
                instance,
            );
            // (T507) Ambient before the unchanged-view skip so idle NPCs animate
            // every tick. `hold_deaths` marks the first pass of this instance;
            // later resync passes in the same tick must not repeat the window.
            if valid && hold_deaths {
                ambient::queue_due(session, ambient_world, ambient_from, now_ms);
            }
            let fields: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|npc| {
                    nearby.contains(&session.id)
                        && (field.health(npc.guid) != Some(0)
                            || session.known_npcs.contains(&npc.guid))
                })
                .collect();
            let revision = session
                .gateway
                .gameplay()
                .map_or(0, |game| game.npc_visibility_revision());
            let quest_revision = session
                .gateway
                .gameplay()
                .map_or(0, |game| game.quest_marker_revision());
            if valid
                && session.npc_visibility_revision == Some(revision)
                && session.quest_marker_revision == quest_revision
                && session.npc_view_position == Some(session.gateway.state().position)
                && session.npc_view_fields == fields
            {
                continue;
            }
            // A session that loses readiness or its loaded world remains in this
            // instance until re-entry. Remove actors it still knows through the
            // original 35/3 path (client dispatcher 0x00930714, reader 0x008d69f0).
            // Sessions in another instance keep their own view and are reconciled
            // by that instance.
            let game = session.gateway.gameplay().filter(|_| valid);
            let state = session.gateway.state();
            let zone_id = state.zone_id;
            let (known, mut outgoing) = match game.and_then(Gameplay::npc_table) {
                Some(table) if session.npc_visibility_revision != Some(revision) => {
                    session
                        .passive_draws
                        .reconcile(table, zone_id, &session.known_npcs)
                }
                _ => (std::borrow::Cow::Borrowed(&session.known_npcs), Vec::new()),
            };
            let wanted = if let Some(game) = game {
                let (wanted, packets) = game.shared_npc_view(state, &fields, &known)?;
                outgoing.extend(packets);
                if session.quest_marker_revision != quest_revision {
                    let kept = known.intersection(&wanted).copied().collect();
                    outgoing.extend(game.quest_marker_packets(&kept));
                }
                wanted
            } else {
                let (wanted, packets) = NpcVisibility::hidden_view(&known);
                outgoing.extend(packets);
                wanted
            };
            let added: Vec<_> = wanted.difference(&known).copied().collect();
            for &guid in &added {
                if !session.known_npcs.contains(&guid) {
                    outgoing.extend(field.initialization(guid)?);
                }
            }
            if let Err(error) = outgoing
                .iter()
                .try_for_each(|reply| session.queue_shared_message(&wrap_application(reply)))
            {
                Self::refuse_field_delivery(session, error);
                continue;
            }
            if !added.is_empty() || wanted.len() != session.known_npcs.len() {
                let table = session.gateway.gameplay().and_then(Gameplay::npc_table);
                session.passive_draws.commit(table, zone_id, &wanted, &added);
            }
            session.npc_visibility_revision = Some(revision);
            session.quest_marker_revision = quest_revision;
            session.known_npcs = wanted;
            session.npc_view_position = valid.then_some(session.gateway.state().position);
            session.npc_view_fields = fields;
        }
        Ok(())
    }

    pub fn new(options: Options) -> Result<Self, Box<dyn std::error::Error>> {
        Self::with_limit(options, MAX_SESSIONS)
    }

    fn with_limit(options: Options, max_sessions: usize) -> Result<Self, Box<dyn std::error::Error>> {
        Self::with_leases(options, max_sessions, None, true)
    }

    /// `leases`: from `osfr_tools::save_lease`, when the caller already holds this save.
    fn with_leases(
        options: Options,
        max_sessions: usize,
        leases: Option<Vec<fs::File>>,
        card_game: bool,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if !osfr_tools::net_policy::bind_allowed(options.bind.ip(), options.allow_lan, true) {
            return Err("gateway binds loopback, or a private-network IP with --allow-lan".into());
        }
        let leases = leases
            .map_or_else(|| osfr_tools::save_lease::take(&options.state, options.account_store.is_some()), Ok)
            .map_err(|error| format!("gateway save lease: {error}"))?;
        osfr_tools::name_filter::set_realm(options.account_store.as_deref().unwrap_or(&options.state));
        // Only now: in an unfinished transfer (`Unfinished`) nothing may be made in `state/`.
        if options.rules.cheats {
            osfr_tools::server_rules::remember_cheats(options.state.parent().unwrap_or(Path::new("")))?;
        }
        if let Some(account_store) = &options.account_store {
            // On first use the login server creates the store by migrating the
            // legacy save; sessions load it after login, so it may not exist yet.
            if account_store.exists() {
                AccountStore::load(account_store)?;
            }
            osfr_tools::gifts::claim::recover(account_store, |guid| character_state_path(&options.state, guid))?;
            // Placing the shared content on the terrain now keeps it out of the first login.
            load_gateway_template(&options)?.set_terrain(options.terrain.clone());
        } else {
            let checked = load_gateway(&options)?;
            save(&options.state, &checked.snapshot())?;
        }
        let mut world = SharedWorld::with_limit(max_sessions);
        if options.account_store.is_some() {
            // Finish any trade a crash interrupted before a player can load either save.
            let saves = character_state_path(&options.state, 0);
            if let Some(directory) = saves.parent() {
                recover_trade_journals(directory, &mut world.trade_recovery)?;
            }
        }
        let socket = UdpSocket::bind(options.bind)?;
        socket.set_read_timeout(Some(Duration::from_millis(10)))?;
        // Studio developer tooling: loopback only, and only with --dev-tools.
        let studio_at = SocketAddr::from(([127, 0, 0, 1], options.studio_port));
        let studio = (options.dev_tools && options.studio_port != 0)
            .then(|| admin_http::bind_logged(studio_at, "studio", true))
            .flatten();
        let card = if card_game { card_listener::open(&options)? } else { None };
        world
            .social
            .set_group_invite_ttl(options.group_invite_ttl_ms)?;
        world.friend_store = options.account_store.as_ref().map(|accounts| {
            friends_routing::OfflineStore::new(accounts.clone(), options.state.clone())
        });
        world.guilds = t006_guilds::GuildWorld::load(&options.state, options.guild_invite_ttl_ms)?;
        world.client_areas = client_area_routing::load(&options)?;
        world_event_routing::schedule(&mut world, &options);
        world.boomboxes = boombox_routing::load(&options)?;
        world.cakes = cake_routing::load(&options)?;
        if let Some(path) = &options.security_log {
            // Logging is best effort: an unusable file disables it, never the server.
            match SecurityLog::open(path) {
                Ok(log) => world.security.lock().unwrap().log = Some(log),
                Err(error) => {
                    event(json!({"event":"security_log_unavailable","reason":error.to_string()}))
                }
            }
        }
        let mut membership = World::runtime();
        let mut seed = load_gateway_template(&options)?;
        if let Some(fields) = seed.take_shared_fields() {
            membership.install_field_seed(0, fields);
        }
        let template = options.account_store.is_some().then(|| Box::new(seed));
        Ok(Self {
            template,
            options,
            _save_leases: leases,
            socket,
            sessions: BTreeMap::new(),
            next_tick_ms: 0,
            pace: loop_pace::LoopPace::new(),
            retired_handshakes: BTreeMap::new(),
            world,
            membership,
            start: Instant::now(),
            generation: SystemTime::now().duration_since(UNIX_EPOCH)?.subsec_nanos(),
            trace: None,
            tick_stats: tick_stats::TickStats::new(Duration::ZERO),
            studio,
            card,
            portraits: None,
            admin: None,
            studio_assets: BTreeMap::new(),
            faulted_fields: BTreeSet::new(),
            dormant_fields: BTreeSet::new(),
            npc_ambient_ms: 0,
            handshakes: IpLimiter::new(HANDSHAKES_PER_IP.0, HANDSHAKES_PER_IP.1, 1024),
            refused: 0,
            refusal_logged: None,
            security_flushed: Instant::now(),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Count refused traffic and log a summary at most every 10 s, so a flood cannot grow the log.
    fn refuse(&mut self, reason: &'static str) {
        self.refused += 1;
        if let Some(totals) = &mut self.tick_stats.sessions {
            totals.refused += 1;
        }
        self.world
            .security
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record(EventKind::AdmissionRefusal, None, None);
        if self
            .refusal_logged
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(10))
        {
            event(json!({"event":"admission_refused","reason":reason,"count":self.refused}));
            self.refused = 0;
            self.refusal_logged = Some(Instant::now());
        }
    }

    /// Write any batched security counts (timer and shutdown).
    pub fn flush_security(&mut self) {
        let mut security = self
            .world
            .security
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(Err(error)) = security.log.as_mut().map(SecurityLog::flush) {
            eprintln!("security log: {error}");
        }
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Close sessions through the same persistence path as disconnects.
    pub fn shutdown(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let keys = self.sessions.keys().copied().collect::<Vec<_>>();
        for key in keys {
            if let Some(session) = self.sessions.remove(&key) {
                self.end_session(key, session, "server_shutdown");
            }
        }
        self.flush_security();
        if let Some(totals) = self.tick_stats.sessions.take() {
            event(totals.report());
        }
        // One last attempt for every owner, even if another path is still blocked.
        self.world
            .pending_placements
            .retain(|path, pose| retry_placement(path, pose).is_err());
        let failed = self.world.pending_placements.len() + self.world.lost_placements;
        if failed != 0 {
            return Err(format!("{failed} character placements could not be saved").into());
        }
        Ok(())
    }

    fn drain_input(
        &mut self,
        mut recv: impl FnMut(&UdpSocket, &mut [u8], bool) -> tick_stats::DatagramRead,
        mut clock_ms: impl FnMut() -> u64,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (mut buffer, bind, lan) = ([0; 65_535], self.options.bind.ip(), self.options.allow_lan);
        let (can_wait, yield_at) = tick_stats::receive_window(clock_ms(), self.next_tick_ms);
        for index in 0..tick_stats::INPUT_BATCH {
            let read = recv(&self.socket, &mut buffer, index == 0 && can_wait)?;
            let began = Instant::now();
            match read {
                Some((length, peer)) if osfr_tools::net_policy::admits(bind, peer.ip(), lan) => {
                    let wire = &buffer[..length];
                    if wire.starts_with(&[0, 1])
                        && !peer.ip().is_loopback()
                        && !self.handshakes.allow(peer.ip(), Instant::now())
                    {
                        self.refuse("handshake_rate");
                    } else if wire.starts_with(&[0, 1]) {
                        match SessionRequest::parse(wire) {
                            Ok(request) => {
                                if let Some(trace) = &self.trace {
                                    trace.record(json!({
                                    "event":"packet","peer":peer.to_string(),"direction":"in",
                                    "transport":{"soe_opcode":1,"soe_name":"SessionRequest","mode":"handshake"},
                                    "body_len":wire.len(),"body_head_hex":null,"outcome":"accepted"
                                }))?;
                                }
                                if let Err(error) = contain(|| self.accept_handshake(peer, request))
                                {
                                    event(
                                        json!({"event":"handshake_failed","peer":peer.to_string(),"reason":error.to_string()}),
                                    );
                                }
                            }
                            Err(error) => {
                                if let Some(trace) = &self.trace {
                                    trace.record(json!({
                                    "event":"packet","peer":peer.to_string(),"direction":"in",
                                    "transport":{"soe_opcode":1,"soe_name":"SessionRequest","mode":"handshake"},
                                    "body_len":wire.len(),"body_head_hex":null,"outcome":"rejected","reason":error.to_string()
                                }))?;
                                }
                            }
                        }
                    } else if let Some(key) = self.session_key_for_peer(peer) {
                        if let Some(mut current) = self.sessions.remove(&key) {
                            let now = Instant::now();
                            // L965: direct datagrams draw on their own budget.
                            let (packets, budget) = if wire.first() == Some(&5) {
                                (&mut current.direct, DIRECT_BUDGET)
                            } else {
                                (&mut current.packets, PACKET_BUDGET)
                            };
                            let over_budget = !packets.take(1.0, budget.0, budget.1, now)
                                || !current.bytes.take(
                                    wire.len() as f64,
                                    BYTE_BUDGET.0,
                                    BYTE_BUDGET.1,
                                    now,
                                );
                            if over_budget {
                                // Dropped unread; the session and everyone else keep running.
                                self.sessions.insert(key, current);
                                self.refuse("packet_budget");
                            } else {
                                let result = contain(|| {
                                    current.handle(
                                        &self.socket,
                                        wire,
                                        &self.options,
                                        self.start.elapsed().as_millis() as u64,
                                        &mut self.world,
                                        &mut self.membership,
                                        &mut self.sessions,
                                    )
                                })
                                .and_then(|done| {
                                    self.admit_held_login(&mut current)?;
                                    Ok(done)
                                });
                                match result {
                                    Ok(false) => {
                                        self.sessions.insert(key, current);
                                    }
                                    Ok(true) => self.end_session(key, current, "client_disconnect"),
                                    Err(error) => self.end_failed(key, current, &*error),
                                }
                            }
                        }
                    }
                }
                Some(_) => {}
                None => break,
            }
            if clock_ms() >= yield_at || began.elapsed() >= loop_pace::SLOW_DATAGRAM { break; }
        }
        Ok(())
    }

    pub fn step(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.step_receiving(tick_stats::recv_datagram)
    }

    fn step_receiving(
        &mut self,
        recv: impl FnMut(&UdpSocket, &mut [u8], bool) -> tick_stats::DatagramRead,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let step_started = Instant::now();
        // One event loop serializes all shared world mutations; session state stays per entry.
        let now_ms = self.start.elapsed().as_millis() as u64;
        self.membership.collect_empty_instances(now_ms);
        self.poll_studio(now_ms);
        self.poll_card(now_ms);
        self.poll_portraits(now_ms);
        self.poll_admin();
        if self.security_flushed.elapsed() >= Duration::from_secs(5) {
            self.flush_security();
            self.security_flushed = Instant::now();
        }
        let start = self.start;
        self.drain_input(recv, || start.elapsed().as_millis() as u64)?;
        // One reading for both clocks: a freeze between two would set the peers' clock back.
        let read = Instant::now();
        let now_ms = read.duration_since(self.start).as_millis() as u64;
        let peer_ms = self.settle_stall(step_started, read, now_ms);
        // (R) 20 Hz simulation; ACK/retry flushing still runs every step.
        let tick_due = now_ms >= self.next_tick_ms;
        let tick_started = tick_due.then(Instant::now);
        if tick_due {
            self.next_tick_ms = now_ms.saturating_add(50);
            self.tick_shared_fields(now_ms);
            group_arena::tick(self, now_ms);
            room_routing::tick(self, now_ms);
            party_routing::tick(self, now_ms);
            let unix_ms = osfr_tools::client_areas::unix_now_ms();
            client_area_routing::season_tick(&mut self.world, &mut self.sessions, unix_ms);
            client_area_routing::banner_tick(&mut self.world, &mut self.sessions, now_ms);
            world_event_routing::tick(&mut self.world, &mut self.sessions, now_ms, unix_ms);
            boombox_routing::tick(&mut self.world, &mut self.sessions, now_ms);
            cake_routing::tick(&mut self.world, &mut self.sessions, now_ms);
            mail_routing::tick(&mut self.sessions, &self.options);
            report_routing::tick(&self.world);
        }
        let keys = self.sessions.keys().copied().collect::<Vec<_>>();
        for key in keys {
            let Some(mut current) = self.sessions.remove(&key) else {
                continue;
            };
            let result = contain(|| {
                if let Some(error) = current.save_error.take() {
                    return Err(error.into());
                }
                if tick_due {
                    current.tick(
                        &self.options,
                        now_ms,
                        &mut self.world,
                        &mut self.membership,
                        &mut self.sessions,
                    )?;
                }
                current.flush(&self.socket, peer_ms)
            });
            if let Err(error) = result {
                self.end_failed(key, current, &*error);
            } else if current.receiver.expire_reassembly(Instant::now()) {
                // A fragmented message left incomplete past its fixed deadline
                // (KeepAlive cannot extend it; Security Model L7).
                self.end_session(key, current, "reassembly_timeout");
            } else if self.login_overdue(&current) {
                // Not logged in yet: KeepAlive does not extend this (Security Model L6).
                self.end_session(key, current, "login_deadline");
            } else if current.last_activity.elapsed() > Duration::from_secs(60) {
                self.end_session(key, current, "idle_timeout");
            } else if current.kicked {
                self.end_session(key, current, "moderation");
            } else {
                self.sessions.insert(key, current);
            }
        }
        self.pace.pass_ended();
        self.tick_stats
            .record(step_started, tick_started, self.sessions.len());
        Ok(())
    }

    /// Serve pending Studio requests (a few per step; loopback peers only).
    fn poll_studio(&mut self, now_ms: u64) {
        let Some(listener) = &self.studio else {
            return;
        };
        let mut streams = Vec::new();
        for _ in 0..4 {
            match listener.accept() {
                Ok((stream, peer)) if peer.ip().is_loopback() => streams.push(stream),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        for mut stream in streams {
            let (status, kind, body) = match studio::read_request(&mut stream) {
                Ok(request) => self.studio_route(&request, now_ms),
                Err(error) => (
                    400,
                    "application/json",
                    json!({"error": error.to_string()}).to_string().into_bytes(),
                ),
            };
            let _ = studio::write_response(&mut stream, status, kind, &body);
        }
    }

    /// Where authored content lives: the live gameplay's directory, else the bundled data/content.
    fn studio_content_dir(&self) -> PathBuf {
        self.studio_session()
            .and_then(|key| {
                self.sessions[&key]
                    .gateway
                    .gameplay()
                    .map(|g| g.content_dir().to_path_buf())
            })
            .unwrap_or_else(osfr_tools::content::bundled_content)
    }

    /// (R) Studio acts only as a verified admin, never the first arbitrary player.
    fn studio_session(&self) -> Option<SessionKey> {
        self.sessions
            .iter()
            .find(|(_, s)| {
                s.gateway.gameplay().is_some()
                    && s.selected_character
                    && s.gateway.role() == osfr_tools::account_store::AccountRole::Admin
            })
            .map(|(key, _)| *key)
    }

    fn studio_route(
        &mut self,
        request: &studio::Request,
        now_ms: u64,
    ) -> (u16, &'static str, Vec<u8>) {
        let json_reply = |status: u16, value: serde_json::Value| {
            (status, "application/json", value.to_string().into_bytes())
        };
        for session in self.sessions.values_mut() {
            session.gateway.refresh_role();
        }
        if !self.options.dev_tools || self.studio_session().is_none() {
            self.world
                .security
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record(EventKind::DevCommandDenial, None, None);
            return json_reply(
                403,
                json!({"error": "admin account with --dev-tools required"}),
            );
        }
        let (path, query) = request
            .path
            .split_once('?')
            .unwrap_or((request.path.as_str(), ""));
        let param = |name: &str| -> String {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| studio_decode(value))
                .unwrap_or_default()
        };
        let body_json =
            || serde_json::from_slice::<serde_json::Value>(&request.body).unwrap_or_default();
        let studio_dir = osfr_tools::content::shipped_folder("studio", "studio");
        match (request.method.as_str(), path) {
            ("GET", "/api/packets") => {
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let recent: Vec<_> = self.sessions[&key].recent.iter().cloned().collect();
                json_reply(200, json!({"packets": recent}))
            }
            ("POST", "/api/send") => {
                // Poke: send a hand-written game message (hex of the inner
                // message, e.g. "23000500...") to the client as-is.
                let hex: String = body_json()
                    .get("hex")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let Some(inner) = trace::parse_hex(&hex).filter(|b| b.len() <= 64 * 1024) else {
                    return json_reply(
                        400,
                        json!({"error": "expected {\"hex\": \"<inner message hex>\"}"}),
                    );
                };
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let mut message = vec![5, 0, 1];
                message.extend((inner.len() as u32).to_le_bytes());
                message.extend(&inner);
                let session = self.sessions.get_mut(&key).unwrap();
                session.note_packet("poke", &message);
                match session.sender.queue_message(&message) {
                    Ok(()) => json_reply(200, json!({"ok": true, "bytes": inner.len()})),
                    Err(error) => json_reply(400, json!({"error": format!("{error:?}")})),
                }
            }
            ("GET", "/api/fightlog") => {
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let log = self.sessions[&key].gateway.gameplay().unwrap().fight_log();
                json_reply(200, json!({"events": log}))
            }
            ("GET", "/api/savestates") => {
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let dir = savestate_dir(&self.sessions[&key].state_path);
                let mut names: Vec<String> = fs::read_dir(&dir)
                    .map(|entries| {
                        entries
                            .filter_map(Result::ok)
                            .filter_map(|e| {
                                e.file_name()
                                    .to_str()
                                    .and_then(|n| n.strip_suffix(".json"))
                                    .map(str::to_owned)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                names.sort();
                json_reply(200, json!({"savestates": names}))
            }
            ("POST", "/api/savestate") => {
                let body = body_json();
                let name = |field: &str| {
                    body.get(field)
                        .and_then(|v| v.as_str())
                        .filter(|n| {
                            !n.is_empty()
                                && n.len() <= 48
                                && n.chars()
                                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                        })
                        .map(str::to_owned)
                };
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let state_path = self.sessions[&key].state_path.clone();
                let dir = savestate_dir(&state_path);
                if let Some(name) = name("save") {
                    let session = &self.sessions[&key];
                    let result = save(&state_path, &session.gateway.snapshot())
                        .and_then(|_| fs::create_dir_all(&dir))
                        .and_then(|_| {
                            fs::copy(&state_path, dir.join(format!("{name}.json"))).map(|_| ())
                        });
                    return match result {
                        Ok(()) => json_reply(200, json!({"ok": true, "saved": name})),
                        Err(error) => json_reply(400, json!({"error": error.to_string()})),
                    };
                }
                if let Some(name) = name("load") {
                    let source = dir.join(format!("{name}.json"));
                    if !source.is_file() {
                        return json_reply(404, json!({"error": format!("no savestate {name}")}));
                    }
                    // End the session (it saves first), then restore the file:
                    // the client reconnects into the saved state.
                    let session = self.sessions.remove(&key).unwrap();
                    self.end_session(key, session, "studio_savestate_load");
                    return match fs::copy(&source, &state_path) {
                        Ok(_) => {
                            self.world.pending_placements.remove(&state_path);
                            json_reply(
                                200,
                                json!({"ok": true, "loaded": name, "note": "log in again to enter the saved state"}),
                            )
                        }
                        Err(error) => json_reply(400, json!({"error": error.to_string()})),
                    };
                }
                json_reply(
                    400,
                    json!({"error": "expected {\"save\": name} or {\"load\": name} (letters, digits, - and _)"}),
                )
            }
            ("GET", "/api/clientlog") => {
                let Some(dir) = &self.options.client_logs else {
                    return json_reply(
                        200,
                        json!({"lines": [], "note": "start the gateway with --client-logs <client>/Logs"}),
                    );
                };
                let mut lines = Vec::new();
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.filter_map(Result::ok) {
                        let path = entry.path();
                        if path.extension().and_then(|e| e.to_str()) != Some("log") {
                            continue;
                        }
                        let file = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_owned();
                        let text = fs::read(&path)
                            .map(|b| String::from_utf8_lossy(&b).into_owned())
                            .unwrap_or_default();
                        for line in text.lines().rev().take(400) {
                            let lower = line.to_ascii_lowercase();
                            if lower.contains("error")
                                || lower.contains("fail")
                                || lower.contains("missing")
                                || lower.contains("warn")
                            {
                                lines.push(json!({"file": file, "line": line}));
                            }
                        }
                    }
                }
                lines.truncate(300);
                json_reply(200, json!({"lines": lines}))
            }
            ("GET", "/api/content") => {
                let dir = self.studio_content_dir();
                let mut files = Vec::new();
                collect_json_files(&dir, &dir, &mut files);
                files.sort();
                json_reply(200, json!({"files": files}))
            }
            ("GET" | "POST", p) if p.starts_with("/api/content/") => {
                let relative = studio_decode(&p["/api/content/".len()..]);
                let safe = relative.ends_with(".json")
                    && !relative.contains("..")
                    && !relative.starts_with(['/', '\\'])
                    && relative
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c));
                if !safe {
                    return json_reply(400, json!({"error": "bad content path"}));
                }
                let path = self.studio_content_dir().join(&relative);
                if request.method == "GET" {
                    return match fs::read(&path) {
                        Ok(bytes) => (200, "application/json", bytes),
                        Err(error) => json_reply(404, json!({"error": error.to_string()})),
                    };
                }
                if relative.starts_with("fights/") {
                    if let Err(error) = studio_check_fight(
                        &self.studio_content_dir(), &relative, &request.body, &param("base"),
                    ) {
                        return json_reply(400, json!({"error": error}));
                    }
                    if param("validate") == "1" {
                        return json_reply(200, json!({"ok": true, "validated": relative}));
                    }
                } else if serde_json::from_slice::<serde_json::Value>(&request.body).is_err() {
                    return json_reply(400, json!({"error": "not valid JSON; nothing written"}));
                }
                if let Err(error) = osfr_tools::character_store::replace_bytes(&path, &request.body)
                {
                    return json_reply(400, json!({"error": error.to_string()}));
                }
                json_reply(
                    200,
                    json!({"ok": true, "written": relative, "hint": "run 'reload' to apply battles, enemies or abilities"}),
                )
            }
            ("GET", p) if p.starts_with("/api/asset-file/") => {
                // Studio inspector: the browser loads index files (e.g. the
                // 40+ MB graph.json) once and walks them itself, so the game
                // loop never holds or searches them.
                let name = &p["/api/asset-file/".len()..];
                let safe = name.ends_with(".json")
                    && name.chars().all(|c| {
                        c.is_ascii_lowercase()
                            || c.is_ascii_digit()
                            || c == '_'
                            || c == '.'
                            || c == '-'
                    })
                    && !name.contains("..");
                if !safe {
                    return json_reply(400, json!({"error": "bad asset file name"}));
                }
                match fs::read(studio_dir.join("assets").join(name)) {
                    Ok(bytes) => (200, "application/json", bytes),
                    Err(_) => json_reply(
                        404,
                        json!({"error": format!("{name} missing: run python -I project/scripts/build_asset_graph.py")}),
                    ),
                }
            }
            ("GET", "/api/report") => match fs::read(studio_dir.join("report.json")) {
                Ok(bytes) => (200, "application/json", bytes),
                Err(_) => json_reply(
                    404,
                    json!({"error": "no report yet: run python -I project/scripts/content_check.py"}),
                ),
            },
            ("GET", "/api/assets") => {
                let kind = param("kind");
                let q = param("q").to_ascii_lowercase();
                if !["images", "models", "text", "animations", "effects"].contains(&kind.as_str()) {
                    return json_reply(
                        400,
                        json!({"error": "kind is one of images, models, text, animations, effects"}),
                    );
                }
                if !self.studio_assets.contains_key(&kind) {
                    let rows = fs::read(studio_dir.join("assets").join(format!("{kind}.json")))
                        .ok()
                        .and_then(|b| serde_json::from_slice::<Vec<serde_json::Value>>(&b).ok());
                    let Some(rows) = rows else {
                        return json_reply(
                            404,
                            json!({"error": "no asset index: run python -I project/scripts/build_asset_index.py"}),
                        );
                    };
                    self.studio_assets.insert(kind.clone(), rows);
                }
                let rows = &self.studio_assets[&kind];
                let words: Vec<&str> = q.split_whitespace().collect();
                let matches: Vec<_> = rows
                    .iter()
                    .filter(|row| {
                        let text = row.to_string().to_ascii_lowercase();
                        words.iter().all(|w| text.contains(w))
                    })
                    .take(200)
                    .cloned()
                    .collect();
                json_reply(
                    200,
                    json!({"kind": kind, "count": matches.len(), "rows": matches}),
                )
            }
            ("GET", p) if p.starts_with("/api/world/") => {
                // Live-world files (placed NPCs, marks) for the Studio map.
                let name = &p["/api/world/".len()..];
                if !name.ends_with(".json")
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.')
                {
                    return json_reply(400, json!({"error": "bad world file name"}));
                }
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let dir = self.sessions[&key].gateway.gameplay().unwrap().live_dir();
                match fs::read(dir.join(name)) {
                    Ok(bytes) => (200, "application/json", bytes),
                    Err(_) => json_reply(404, json!({"error": format!("no {name} yet")})),
                }
            }
            ("GET", "/api/terrain") => {
                // Studio map: which zones have ground heights, and their grids.
                let zones: Vec<_> = self
                    .options
                    .terrain
                    .iter()
                    .flat_map(|t| {
                        t.zone_ids()
                            .into_iter()
                            .filter_map(|id| Some((id, t.grid(id)?)))
                    })
                    .map(|(id, g)| {
                        json!({"zone": id, "min_x": g.min_x, "min_z": g.min_z, "cell": g.cell,
                               "cols": g.cols, "rows": g.rows})
                    })
                    .collect();
                json_reply(200, json!({"zones": zones}))
            }
            ("GET", p) if p.starts_with("/api/terrain/") => {
                // The raw grid (OSFRHGT1); the browser draws the map itself.
                let file = p["/api/terrain/".len()..]
                    .parse::<u32>()
                    .ok()
                    .and_then(|zone| self.options.terrain.as_ref()?.file(zone));
                match file.map(fs::read) {
                    Some(Ok(bytes)) => (200, "application/octet-stream", bytes),
                    _ => json_reply(
                        404,
                        json!({"error": "no terrain for that zone: run osfr-terrain and start with --terrain"}),
                    ),
                }
            }
            ("GET", "/api/height") => {
                let number = |name: &str| param(name).parse::<f32>().ok();
                let zone = param("zone").parse::<u32>().unwrap_or(0);
                let height = match (number("x"), number("z"), &self.options.terrain) {
                    (Some(x), Some(z), Some(terrain)) => terrain.height_at(zone, x, z),
                    _ => None,
                };
                json_reply(200, json!({"zone": zone, "height": height}))
            }
            ("GET", "/") => (
                200,
                "text/html; charset=utf-8",
                STUDIO_PAGE.as_bytes().to_vec(),
            ),
            ("GET", "/templates.js") => (
                200, "text/javascript; charset=utf-8", include_bytes!("../../studio/templates.js").to_vec(),
            ),
            ("GET", "/dungeon.js") => (
                200, "text/javascript; charset=utf-8", include_bytes!("../../studio/dungeon.js").to_vec(),
            ),
            ("GET", "/api/state") => {
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                let session = &self.sessions[&key];
                let character = session.gateway.state();
                let gameplay = session.gateway.gameplay().unwrap();
                let p = character.position;
                let mut actors: Vec<_> = gameplay
                    .known_actors(character)
                    .into_iter()
                    .map(|t| {
                        let d = ((t.position[0] - p[0]).powi(2) + (t.position[2] - p[2]).powi(2))
                            .sqrt();
                        (d, t)
                    })
                    .collect();
                actors.sort_by(|a, b| a.0.total_cmp(&b.0));
                let actors: Vec<_> = actors
                    .into_iter()
                    .take(60)
                    .map(|(d, t)| {
                        json!({"guid": t.guid.to_string(), "name": t.name, "kind": t.kind,
                               "position": t.position, "distance": d})
                    })
                    .collect();
                json_reply(
                    200,
                    json!({"character": character, "summary": gameplay.summary(), "actors": actors}),
                )
            }
            ("POST", "/api/command") => {
                let text = serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(str::to_owned))
                    .unwrap_or_default();
                let text = text.trim().to_owned();
                if text.is_empty() || text.len() > 400 || text.contains(['\r', '\n']) {
                    return json_reply(
                        400,
                        json!({"error": "expected {\"text\": \"<realm command>\"}"}),
                    );
                }
                let Some(key) = self.studio_session() else {
                    return json_reply(409, json!({"error": "no character in the world"}));
                };
                if text == "exit" && body_json()["rehearsal_only"] == true
                    && !self.sessions[&key].gateway.gameplay().is_some_and(|g| g.in_rehearsal())
                {
                    return json_reply(409, json!({"error": "No rehearsal is active."}));
                }
                let rehearsal = text.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("rehearsal"));
                let before = if rehearsal {
                    let session = &self.sessions[&key];
                    if self.world.social.group_of(session.character_guid).is_some() {
                        return json_reply(409, json!({"error": "Leave the group before rehearsing."}));
                    }
                    session.gateway.gameplay().map(|g| g.rehearsal_generation())
                } else {
                    None
                };
                // Run it exactly as if typed in chat: the reply shows in the client.
                let inner = osfr_tools::chat::local_request(&format!("realm {text}"));
                let mut message = vec![5, 0, 1];
                message.extend((inner.len() as u32).to_le_bytes());
                message.extend(inner);
                let mut current = self.sessions.remove(&key).unwrap();
                let result = current.dispatch_message(
                    &message,
                    &self.options,
                    now_ms,
                    &mut self.world,
                    &mut self.membership,
                    &mut self.sessions,
                    None,
                );
                let refused = before.is_some_and(|old| {
                    !current.gateway.gameplay().is_some_and(|g| g.rehearsal_generation() != old)
                });
                self.sessions.insert(key, current);
                match result {
                    Ok(()) if refused => json_reply(409, json!({"error": "Rehearsal refused. Check game chat for details."})),
                    Ok(()) => {
                        json_reply(200, json!({"ok": true, "command": format!("realm {text}")}))
                    }
                    Err(error) => json_reply(400, json!({"error": error.to_string()})),
                }
            }
            _ => json_reply(404, json!({"error": "unknown studio route"})),
        }
    }

    fn session_key_for_peer(&self, peer: SocketAddr) -> Option<SessionKey> {
        self.sessions.keys().find(|key| key.peer == peer).copied()
    }

    fn accept_handshake(
        &mut self,
        peer: SocketAddr,
        request: SessionRequest,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let key = SessionKey {
            peer,
            connection_id: request.id,
        };
        // (R) Retain a bounded 60-second retired-id window. A queued request
        // must not revive an expired connection with a different CRC seed.
        let now = Instant::now();
        self.retired_handshakes.retain(|_, until| *until > now);
        if self.retired_handshakes.contains_key(&key) {
            return Ok(());
        }
        if let Some(existing) = self.sessions.get_mut(&key) {
            let response = existing.response.clone();
            existing.send(&self.socket, &response)?;
            return Ok(());
        }
        if let Some(old_key) = self.session_key_for_peer(peer) {
            let old = self.sessions.remove(&old_key).unwrap();
            self.end_session(old_key, old, "connection_replaced");
        }
        let held = self.sessions.iter().map(|(key, session)| {
            let waiting = (!session.selected_character).then_some(session.session_start);
            (*key, key.peer.ip(), waiting)
        });
        let caps = (self.world.max_sessions, MAX_SESSIONS_PER_IP);
        match osfr_tools::net_policy::admission(held, caps, peer.ip(), now) {
            Admission::Free => {}
            Admission::Evict(idle) => {
                let old = self.sessions.remove(&idle).unwrap();
                self.end_session(idle, old, "slot_needed");
            }
            Admission::Full => {
                self.refuse("session_cap");
                return Ok(());
            }
        }
        // (R) Without account-store character selection, the configured save is exclusive.
        if self.options.account_store.is_none() && !self.sessions.is_empty() {
            if let Some(trace) = &self.trace {
                trace.record(json!({
                    "event":"session_rejected","peer":peer.to_string(),"direction":"local",
                    "outcome":"rejected","reason":"single configured character state is already in use"
                }))?;
            }
            event(
                json!({"event":"session_rejected","reason":"single configured character state is already in use"}),
            );
            return Ok(());
        }
        if self.options.account_store.is_none()
            && self.world.recover_placement(&self.options.state).is_err()
        {
            self.refuse("placement_recovery_pending");
            return Ok(());
        }
        self.generation = self.generation.wrapping_add(1);
        // Unpredictable: whoever forges a player's address must not know their checksum seed.
        let mut seed = [0; 4];
        getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
        let seed = u32::from_le_bytes(seed);
        let id = SessionId(u64::from(self.generation));
        match Session::new(
            id,
            peer,
            request.clone(),
            &self.options,
            seed,
            self.trace.clone(),
            self.template.as_deref(),
        ) {
            Ok(mut session) => {
                if let Some(trace) = &session.trace {
                    trace.record(json!({
                        "event":"session_started","session":session.id.0,"peer":peer.to_string(),
                        "direction":"local","crc_length":request.crc_length,
                        "buffer_size":request.buffer_size,"outcome":"accepted"
                    }))?;
                }
                let response = session.response.clone();
                session.send(&self.socket, &response)?;
                self.world.session_keys.insert(id, key);
                self.sessions.insert(key, session);
                if let Some(totals) = &mut self.tick_stats.sessions {
                    totals.started += 1;
                    totals.peak = totals.peak.max(self.sessions.len());
                }
                event(json!({"event":"session_started","crc_length":request.crc_length,"buffer_size":request.buffer_size}));
            }
            Err(error) => {
                if let Some(trace) = &self.trace {
                    trace.record(json!({
                        "event":"session_rejected","peer":peer.to_string(),"direction":"local",
                        "outcome":"rejected","reason":error.to_string()
                    }))?;
                }
                self.refuse("session_rejected");
            }
        }
        Ok(())
    }

    /// Never fails: a stage that errors is logged and the rest still run, so a failed save
    /// cannot leave a ghost player in the world or stop the server.
    /// Ends (and saves) the silent session a held login replaces, then handles that login.
    fn admit_held_login(&mut self, current: &mut Session) -> Result<(), Box<dyn std::error::Error>> {
        while let Some((owner, message)) = current.held_login.take() {
            if let Some(silent) = self.sessions.remove(&owner) {
                self.end_session(owner, silent, "replaced_by_a_new_login");
            }
            let now_ms = self.start.elapsed().as_millis() as u64;
            contain(|| {
                current.dispatch_message(
                    &message, &self.options, now_ms, &mut self.world, &mut self.membership,
                    &mut self.sessions, None,
                )
            })?;
        }
        Ok(())
    }

    fn end_session(&mut self, key: SessionKey, mut session: Session, reason: &str) {
        if let Some(totals) = &mut self.tick_stats.sessions {
            totals.ended += 1;
            totals.sent += session.sent;
            totals.received += session.received;
        }
        let mut fault = |stage: &str| {
            if let Some(totals) = &mut self.tick_stats.sessions {
                totals.faults += 1;
            }
            event(json!({"event":"session_end_fault","stage":stage}));
        };
        if reason == "login_deadline" {
            if self.retired_handshakes.len() >= self.world.max_sessions * 4 {
                if let Some(oldest) = self
                    .retired_handshakes
                    .iter()
                    .min_by_key(|(_, until)| **until)
                    .map(|(key, _)| *key)
                {
                    self.retired_handshakes.remove(&oldest);
                }
            }
            self.retired_handshakes
                .insert(key, Instant::now() + Duration::from_secs(60));
        }
        // A duplicate login of a character that another session already owns
        // must not save its stale copy over the live one (10-15 audit).
        let another_owns = self
            .world
            .active_sessions
            .get(&session.character_guid)
            .is_some_and(|owner| *owner != session.id);
        gm_powers_routing::end(&mut self.world, &mut session);
        if session.selected_character && !another_owns
            && !self.world.trade_recovery.contains_key(&session.character_guid)
        {
            let mut failed_pose = None;
            let saved = contain(|| {
                let snapshot = session.gateway.snapshot();
                if let Err(error) = save(&session.state_path, &snapshot) {
                    failed_pose = Some(snapshot.character);
                    session.save_error.get_or_insert(error.kind().into());
                    return Err(error.into());
                }
                Ok(())
            });
            if saved.is_err() {
                fault("save");
                // A broken disk must not grow a retry queue without bound or
                // strand other owners in the world. Report any overflow at shutdown.
                if let Some(pose) = failed_pose
                    && self.world.pending_placements.len() < self.world.max_sessions
                {
                    self.world
                        .pending_placements
                        .insert(session.state_path.clone(), pose);
                } else {
                    self.world.lost_placements += 1;
                }
            }
        }
        let mut deliveries = self.world.leave_player(session.id);
        let owns_active =
            self.world.active_sessions.get(&session.character_guid) == Some(&session.id);
        if owns_active {
            // Only the end of the character's own session gives up a lobby seat; zoning does not.
            deliveries.extend(self.world.leave_rooms(session.character_guid));
        }
        if owns_active && self.world.social.profile(session.character_guid).is_some() {
            match self.world.social_disconnect(session.character_guid) {
                Ok(more) => deliveries.extend(more),
                Err(_) => fault("social"),
            }
        }
        if owns_active {
            deliveries.extend(self.world.guild_logout(session.character_guid));
            self.membership.leave(
                session.character_guid,
                self.start.elapsed().as_millis() as u64,
            );
            self.world.active_sessions.remove(&session.character_guid);
            delivery::forget_jump_relay(&self.world, session.character_guid);
        }
        self.world.session_keys.remove(&session.id);
        for delivery in deliveries {
            if delivery.recipient != session.id
                && queue_delivery(&mut session, &mut self.sessions, &self.world, delivery).is_err()
            {
                fault("delivery");
            }
        }
        if let Some(error) = &session.save_error {
            event(save_failure::lost_changes(&session, error.kind()));
        }
        event(json!({"event":"session_ended","reason":reason}));
        if let Some(trace) = &session.trace
            && trace.record(json!({
                "event":"session_ended","session":session.id.0,"peer":key.peer.to_string(),
                "direction":"local","outcome":"closed","reason":reason
            })).is_err()
        {
            fault("trace");
        }
        // Close the partner synchronously, before another packet or tick can spend stale value.
        if owns_active
            && let Some(journal) = self.world.trade_recovery.get(&session.character_guid)
            && let Some(key) = self.world.trade_recovery.iter().find_map(|(guid, pending)| {
                if pending != journal {
                    return None;
                }
                self.world.session_keys.get(self.world.active_sessions.get(guid)?).copied()
            })
            && let Some(partner) = self.sessions.remove(&key)
        {
            self.end_session(key, partner, "trade recovery pending");
        }
    }
}

/// The isolation boundary: a panic in `work` becomes an "internal_error" for its caller, which
/// ends that session (saved as it stands) or freezes that field. The panic text still reaches
/// stderr through the default hook.
// ponytail: a panic part-way through a cross-session handler (trade, group) can drop a partner
// session it had taken out of the map; reconcile `world.session_keys` if that is ever seen.
fn contain<T>(
    work: impl FnOnce() -> Result<T, Box<dyn std::error::Error>>,
) -> Result<T, Box<dyn std::error::Error>> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("internal_error".into()))
}

/// Serve with these command-line options until the time is up, standard input ends
/// (`--stop-with-stdin`) or `control` stops it; every player is saved on the way out, also after a
/// fault. `ready` gets the bound address. `main` is this call; a phone makes it on a thread.
pub fn run(
    args: &[String],
    mut control: Option<control::Control>,
    ready: impl FnOnce(SocketAddr),
) -> Result<(), Box<dyn std::error::Error>> {
    let args = || args.iter().cloned();
    let trace_path = args().skip_while(|arg| arg != "--trace").nth(1).map(PathBuf::from);
    let tick_window = tick_stats::TickStats::window_from_args(args())?;
    let mut launch = launch::Launch::parse(args())?;
    report_routing::keep_numbers(&launch);
    launch.apply_mods()?;
    let stop = launch.stop_with_stdin.then(osfr_tools::supervised::stop_with_stdin).transpose()?;
    let leases = control.as_mut().and_then(|control| control.leases.take());
    let card_game = control.as_ref().is_none_or(|control| control.card_game);
    let mut server = Server::with_leases(launch.options, launch.max_sessions, leases, card_game)?;
    if let Some(file) = &launch.player_reports {
        server.world.reports = report_routing::open(file);
    }
    if launch.portrait_uploads {
        server.enable_portraits()?;
    }
    server.trace = trace_path.as_deref().map(trace::Trace::open).transpose()?;
    server.tick_stats = tick_stats::TickStats::new(tick_window);
    server.admin = admin_http::open_from_args(args(), &server.options)?;
    event(
        json!({"event":"listening","address":server.local_addr()?.to_string(),"max_sessions":server.world.max_sessions,"dev_tools":server.options.dev_tools}),
    );
    ready(server.local_addr()?);
    while (server.options.seconds == 0
        || server.start.elapsed() < Duration::from_secs(server.options.seconds))
        && !stop.as_ref().is_some_and(|stop| stop.load(std::sync::atomic::Ordering::Relaxed))
        && !control.as_ref().is_some_and(control::Control::stopped)
    {
        if let Err(error) = server.step() {
            // A phone's system can take the socket away while the app sleeps.
            match server.shutdown() {
                Ok(()) => control.iter().for_each(control::Control::saved),
                Err(unsaved) => eprintln!("osfr-gateway: {unsaved}"),
            }
            return Err(error);
        }
        if let Some(control) = &control {
            control.serve(&mut server);
        }
    }
    server.shutdown()?;
    control.iter().for_each(control::Control::saved);
    event(json!({"event":"stopped"}));
    Ok(())
}

fn main() {
    if let Err(error) = run(&env::args().skip(1).collect::<Vec<_>>(), None, |_| {}) {
        eprintln!("osfr-gateway: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
#[path = "osfr_gateway/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "osfr_gateway/f120_fishing_hour_reconnect.rs"]
mod f120_fishing_hour_reconnect;

#[cfg(test)]
#[path = "osfr_gateway/t199_world_notice.rs"]
mod t199_world_notice;

#[cfg(test)]
#[path = "osfr_gateway/isolation.rs"]
mod isolation;

/// F160: shared-field view reconciliation for readiness/load loss, and the
/// per-recipient delivery isolation regression behind it.
#[cfg(test)]
#[path = "osfr_gateway/f160_field_views.rs"]
mod f160_field_views;

#[cfg(test)]
#[path = "osfr_gateway/dormant_fields.rs"]
mod dormant_fields;

/// T507: passive NPCs play per-model ambient animations through the shared tick.
#[cfg(test)]
#[path = "osfr_gateway/t507_npc_ambient.rs"]
mod t507_npc_ambient;

/// W173: the chat channel switches and bubble colour (26/32, 26/33, 26/18) through
/// `Session::route_application` with three sessions and no sockets.
#[cfg(test)]
#[path = "osfr_gateway/w173_chat_settings_routing.rs"]
mod w173_chat_settings_routing;

/// T020: family-40 grouping and group chat through `Session::route_application` with three
/// sessions and no sockets. The two clients that form the party are the gate; the third session
/// proves that group chat and roster events stay inside the authenticated group.
#[cfg(test)]
#[path = "osfr_gateway/t020_group_routing.rs"]
mod t020_group_routing;

/// W163: the binary's trade glue, driven through `Session::route_application` exactly as
/// `commit_outcome` does, with two sessions and no sockets. The commit is the lead's: with the
/// fail-closed `commit_trade` a finished trade must cancel and move nothing.
#[cfg(test)]
#[path = "osfr_gateway/w163_trade_routing.rs"]
mod w163_trade_routing;

/// Lead (security): the journaled two-character trade commit on real gateways.
#[cfg(test)]
#[path = "osfr_gateway/lead_trade_commit.rs"]
mod lead_trade_commit;

/// W127 directed-field and shared combat-budget pins. The bodies live outside the hub, but
/// these crate-root test names are part of the protected test list (F179).
#[cfg(test)]
#[path = "osfr_gateway/spine_pins.rs"]
mod spine_pins;

#[cfg(test)]
#[test]
fn w127_other_instance_recipient_canary() {
    spine_pins::w127_other_instance_recipient_canary();
}

#[cfg(test)]
#[test]
fn shared_combat_budget_cannot_be_refunded_by_staging() {
    spine_pins::shared_combat_budget_cannot_be_refunded_by_staging();
}

#[cfg(test)]
#[test]
fn shared_combat_budget_pins_rate_burst_and_session_cap() {
    spine_pins::shared_combat_budget_pins_rate_burst_and_session_cap();
}

/// T006: family-129 guild routing through `Session::route_application`, with sessions and
/// no sockets. The tests drive the same dispatch path the gateway uses.
#[cfg(test)]
#[path = "osfr_gateway/t006_guild_routing.rs"]
mod t006_guild_routing;

/// T519: Fotomat 156/2/115 through `Session::route_application` with no sockets. The 156/3
/// is rebuilt from the target's live presentation and enforced by the directory view.
#[cfg(test)]
#[path = "osfr_gateway/fotomat_routing.rs"]
mod fotomat_routing;
