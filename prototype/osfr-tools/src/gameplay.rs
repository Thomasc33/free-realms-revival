//! Local gameplay integration. Content and wire templates remain private.
//! Domain transitions stage on a clone so rewards and quest claims commit together.
use crate::{
    character_store::CharacterState,
    chat,
    chess_service::{ChessActivityOutcome, ChessService},
    combat::{Combat, CombatOutcome, CombatState},
    cooking::{Cooking, CookingState},
    dev_teleport,
    encounter::{EncounterEngine, EncounterOutcome, EncounterState, ZoneTransition},
    forging::{Forging, ForgingState},
    game_rules::GameRuleSet,
    content_cache::{self, cloned},
    harvest_nodes::{Gather, apply_node_changes},
    harvesting,
    identity::CharacterIdentity,
    inventory::{Inventory, InventoryState},
    item_categories::ItemCategories,
    kart_lobby_native, le,
    mining::{self, Type8Engine, Type8Outcome, Type8State},
    mystery_chest,
    mystery_chest_loot::MysteryChests,
    npc_interaction::{self, DialogueContext, MerchantWindow, NpcInteraction, NpcSelection},
    opening::{OpeningEngine, OpeningEvent, OpeningOutcome, OpeningState, OpeningTrigger},
    opening_abilities::OpeningAbilities,
    opening_journal::OpeningJournal,
    opening_world::OpeningWorld,
    profiles::{ProfileState, Profiles},
    quests::{QuestEngine, QuestOutcome, QuestState},
    recipe_book::CraftOutcome,
    recipes::CraftingJob,
    rewards::RewardState,
    smelting::{Smelting, SmeltingState},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

mod achievement_events;
mod admin_move;
mod areas;
pub use admin_move::{AdminMove, MoveTarget};
mod card_launch;
mod checkers_table;
mod hosted_chess;
mod music_table;
mod outcome_merge;
mod own_cheats;
mod spot_table;
mod treasure_war_table;
mod sword_table;
mod identity;
mod kart_garage;
mod pirates_arena;
mod coin_authoring;
mod combat_sim;
mod developer_chat;
mod collection_pickup;
mod content_presence;
mod content_reload;
mod shared_content;
mod crafting;
mod daily_wheel;
mod dance_off;
mod derby_rows;
mod derby_room;
mod derby_session;
mod encounter_rewards;
mod field_battle;
mod fishing_scene;
mod group_arena;
mod housing;
mod item_requests;
mod item_use;
mod jobs;
mod kart_rows;
mod knockout;
mod live_events;
mod matchmaking_route;
mod minigame_credit;
mod movie;
mod harley;
mod mitch;
mod noggle_pads;
mod npc;
mod npc_quests;
mod opening_quests;
mod npc_turnin;
mod occupation;
mod offer_extras;
/// T788: an accepted 53/7 pet trick credits the owner's `perform_pet_trick` objective.
mod pet_quest;
/// Warpstone definitions, attunement and validated travel (W142).
#[path = "restoration/piece_077.rs"]
#[allow(dead_code)]
mod piece_077;
mod placement_watch;
mod portal_games;
mod power_up_use;
mod profile_outfit;
mod quest_combat;
/// Progress-driven achievement observation over authoritative gameplay state.
mod progression;
/// T786: a Talk step that hands items over, atomically with the quest credit.
mod quest_delivery;
mod quest_pickups;
/// T789: an accepted job-ability cast or a spent single-use item credits a `use_*` objective.
mod quest_use;
mod redeem;
mod rides;
/// Station Cash earned by server-verified activity completions (T229).
mod sc_earnings;
mod soccer_session;
/// Test and offline-fixture clock and shuffle seams; the gateway never calls them.
mod seeds;
mod startup_health;
mod style_card_use;
mod tower_defense_table;
mod travel;
pub use travel::{FriendLend, Presence};
mod world_challenge;
use self::coin_authoring::unloaded;
use self::npc::{dialogue_packet, quest_offer_packet_with};
use crate::station_cash::EarnSource;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DisappearBinding {
    actor_guid: u64,
    stage_id: u32,
    objective_id: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameplayState {
    pub inventory: InventoryState,
    pub quests: QuestState,
    pub combat: CombatState,
    /// Regional quest progress is separate from the byte-parity opening quest state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc_quests: Option<crate::quest_engine::QuestState>,
    /// Trina's current run and its settled challenges. Old saves have no receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twelve_days: Option<live_events::Presents>,
    /// Time of Fenwink's last starter batch, independent of abandonment and trading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truffle_batch_ms: Option<u64>,
    /// Harvested dressing actor GUID to regrowth time (Unix milliseconds) for this character.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plant_regrowth_ms: BTreeMap<u64, u64>,
    /// Numeric client recipe ids accepted/learned by this character.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub learned_recipes: BTreeSet<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<ProfileState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<OpeningState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounter: Option<EncounterState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smelting: Option<SmeltingState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forging: Option<ForgingState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooking: Option<CookingState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mining: Option<Type8State>,
    /// Opt-in Harvesting111 candidate; absent unless `harvesting.json` is
    /// loaded. Older saves without the field stay byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harvesting: Option<Type8State>,
    /// L103: Mail Sorting (Postman); absent unless `mail_sorting.json` is loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_sorting: Option<Type8State>,
    /// Absent unless `artifact_hunt.json` is loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_hunt: Option<Type8State>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kart_entry: Option<crate::kart_gateway::KartGatewayState>,
    /// The derby completion ledger (see `DerbyGatewayState`); predecessor-only saves may also
    /// carry `previous_job`/`last_paid_unix`, which are not written back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derby: Option<crate::derby_gateway::DerbyGatewayState>,
    /// Chess's daily coin ledger; absent until the first paid win.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chess: Option<crate::chess_service::ChessRewardLedger>,
    /// Attuned warpstones (W142). Absent until the first attunement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warpstones: Option<piece_077::WarpState>,
    /// The four-slot item bar (W146). Absent until something is bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_bar: Option<crate::item_bar::ItemBar>,
    /// W178 title ownership and durable claim history. Pending claims and
    /// in-flight definition trackers are session-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progression_extras: Option<crate::progression_extras::ProgressionExtrasState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sc_wallet: Option<crate::station_cash::Wallet>, // T230: save form; live value is in CoinShop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub housing: Option<crate::housing_service::HousingServiceState>, // Lead housing slice 1.
    /// The look after style cards (`style_cards::Look`); `None` is the identity's look. Persisted
    /// here, never in `CharacterIdentity`; compared for "changed"; sent in self-data, AddPc and 35/39.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<crate::style_cards::Look>,
    /// T527: inventory instance ids of rides trained to glide (per owned ride, not per ride
    /// definition). Pruned to owned rows on save; absent when empty so older saves stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub upgraded_rides: BTreeSet<i32>,
    /// Cards earned beyond the starter set; absent when empty so older saves stay byte-identical.
    #[serde(default, skip_serializing_if = "crate::card_game::EarnedCards::is_empty")]
    pub earned_cards: crate::card_game::EarnedCards,
    /// The Daily Wheel's last free-spin day, mirrored from `wheel_spins` (written, never read).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_spin_day: Option<u64>,
    /// Every wheel's spins (day, extra spins, streak); absent until a wheel is spun.
    #[serde(default, skip_serializing_if = "crate::daily_wheel::Ledger::is_empty")]
    pub wheel_spins: crate::daily_wheel::Ledger,
    /// A cheat changed this character (`own_cheats.rs`); never cleared, absent until then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cheats_used: bool,
}

/// Opt-in Harvesting candidate bound by this gateway integration: Farnum's
/// Farm (MiniGameData 111) under the recovered Chef job (45).
const HARVESTING_GAME_ID: i32 = 111;
const NO_NAMES_SOLD: &str =
    "New names are not sold here. A pet and a house can be renamed for free.";
/// (R) Minimum gap between answered activity-portal refreshes (167/1/4).
const PORTAL_REFRESH_MS: u64 = 250;

#[derive(Clone)]
pub struct Gameplay {
    inventory: Inventory,
    /// T852: `None` when the content set has no `categories.json`; no list is sent.
    categories: Option<ItemCategories>,
    quests: QuestEngine,
    combat: Combat,
    profiles: Option<Profiles>,
    identity_fingerprint: Option<String>,
    /// Character gender (1 boy, 2 girl) from `apply_identity`; 0 until then (gender not checked).
    gender: i32,
    /// The identity's creation clothes (definition, tint) from `apply_identity`: the Adventurer's
    /// outfit, which `profiles.json` has no starter kit for.
    creation_clothes: Vec<(i32, i32)>,
    /// The packs whose files this player's client has (`crate::mods::named`).
    packs: BTreeSet<String>,
    opening: Option<OpeningEngine>,
    encounter: Option<EncounterEngine>,
    world: Option<OpeningWorld>,
    journal: Option<OpeningJournal>,
    abilities: Option<OpeningAbilities>,
    smelting: Option<Smelting>,
    forging: Option<Forging>,
    cooking: Option<Cooking>,
    mining: Option<Type8Engine>,
    harvesting: Option<Type8Engine>,
    mail_sorting: Option<Type8Engine>,
    artifact_hunt: Option<Type8Engine>,
    forging_tick_ms: Option<u64>,
    /// L098 (R): the running craft came from its Games window row, so it completes anywhere.
    games_window_craft: bool,
    type8_tick_ms: Option<u64>,
    disappearing_actors: BTreeSet<u64>,
    /// Campaign actors drawn by the world (`opening_world::share_world_npcs`).
    opening_twins: BTreeSet<u64>,
    /// Developer-only chat commands stay off unless the launcher opts in.
    dev_tools: bool,
    terrain: Option<std::sync::Arc<crate::terrain::Terrain>>,
    /// 98/1 path-request budget for this session (W164); staged copies share it.
    pathing: crate::pathing::SessionPathing,
    /// The content set's road graph for 98/1 breadcrumbs (T554); `None` keeps straight lines.
    road_graph: Option<Arc<crate::road_graph::RoadGraph>>,
    // World Builder live layer (`--world`); None keeps building in content_dir.
    world_dir: Option<PathBuf>,
    // Who may run developer `realm` commands (Build Plan 1.5). Player until
    // the gateway sets it from the account store (or admin for local solo).
    role: crate::account_store::AccountRole,
    // Security Model decision 1: with an account store the role is
    // server-owned, so role-checked commands run without --dev-tools.
    role_commands: bool,
    // Stock locale row keys, so authored text ids never collide with them.
    stock_text: Option<Arc<HashSet<u32>>>,
    /// Optional native five-table test catalogue. Not character progression.
    kart_lobby_reply: Option<Arc<[u8]>>,
    /// W150 (R): battles published in the activity portal (167/1/1). Not persisted.
    activities: crate::activity_portal::Catalogue,
    /// Soccer content and one live session-only match; neither is saved (a reconnect drops it).
    soccer_content: Option<Arc<crate::soccer_entry::Content>>,
    /// Boxed, as the Tower Defense run is: `Gameplay` is cloned on the stack per packet.
    soccer: Option<Box<crate::soccer_entry::Session>>,
    soccer_room: Option<Box<soccer_session::SoccerRoom>>,
    /// T022 (R): single-player chess rows and this session's table. The table
    /// is session-only, but its daily reward ledger is restored from
    /// `GameplayState::chess`, so a reconnect cannot reset the cap.
    chess: Option<ChessService>,
    /// L104: this session's checkers table (session-local, like chess).
    checkers: crate::checkers::CheckersTable,
    /// L961: this session's Feeling the Beat! run (session-local); `None` without its content.
    music: Option<crate::music_game::MusicGame>,
    sword: Option<Box<crate::sword_game::SwordGame>>,
    spot: Option<Box<crate::spot_game::SpotGame>>,
    /// This session's Treasure War table (session-local); `None` without its content.
    treasure_war: Option<Box<crate::treasure_war_table::TreasureWarTable>>,
    /// L962: this session's Tower Defense run (session-local); `None` without its content. Boxed:
    /// `Gameplay` is cloned on the stack per packet, and inline it overflowed a deep test's 2 MB stack.
    tower_defense: Option<Box<crate::tower_defense::TowerDefense>>,
    /// L963: Pirate's Plunder's arenas and values (`ship_combat.json`); `None` without the file.
    ship_combat: Option<Arc<crate::ship_combat::Content>>,
    /// L963: the open Pirate's Plunder match (session-local); boxed like the Tower Defense run.
    pirates: Option<Box<pirates_arena::PirateArena>>,
    pirates_link: Box<pirates_arena::PiratesLink>, // the World's queued matches; never saved
    garage: Option<Box<kart_garage::Garage>>,
    character_name: String,
    /// T765: the session's Trading Card Game launches (type-16 runs and one-time tickets).
    card_launches: Option<crate::card_game::Launches>,
    earned_cards: crate::card_game::EarnedCards,
    /// T560: the daily wheel (`gameplay/daily_wheel.rs`); only its day stamp is saved.
    daily_wheel: crate::daily_wheel::DailyWheel,
    /// Last answered 167/1/4 refresh: a 4-byte request returns up to ~6.7 KB,
    /// so refreshes are answered at most once per `PORTAL_REFRESH_MS` (R).
    portal_refreshed_ms: Option<u64>,
    /// `portal_basis` when the last 167/1/1 was built; `None` before the first.
    portal_listed: Option<portal_games::Basis>,
    /// Boxed: `Gameplay` is moved by value on threads near their stack limit (the gateway unit
    /// tests), and the race package, its service and its saved state are hundreds of bytes.
    kart_entry: Option<Box<crate::kart_gateway::KartGateway>>,
    /// Opt-in demolition derby package. A match is connection-local; a reconnect drops it.
    derby: Option<crate::derby_gateway::DerbyGateway>,
    /// W160 (R): the guide NPCs that offer fishing (`fishing_spots.json`). Not persisted.
    fishing_spots: Option<Arc<crate::fishing_service::FishingSpots>>,
    /// The player's fishing round, if any. Ephemeral by design: a reconnect releases it.
    fishing: crate::fishing_service::FishingService,
    /// W171/T524 (R): this player's ore, mushroom, quest and collection nodes; never saved.
    gathering_nodes: Option<crate::harvest_nodes::GatheringNodes>,
    harley: Option<Box<harley::Escort>>,
    mitch: Option<Box<mitch::Disguise>>,
    quest_escort: Option<Box<quest_pickups::QuestEscort>>,
    grexan: Option<Box<quest_pickups::grexan::Rescues>>,
    noggle_flight: Option<noggle_pads::Flight>,
    /// (R) World-model station rules. Opening actors and current placements are
    /// resolved at use so a placement reload cannot leave stale coordinates.
    world_station_rules: Vec<crate::recipe_book::WorldStationRule>,
    /// The authored content directory (data/content), for developer reloads.
    content_dir: PathBuf,
    /// Derby loads from the session's package, not the NPC catalogue fallback.
    derby_content_dir: PathBuf,
    mystery_chests: Option<Arc<MysteryChests>>,
    pending_chest: Option<crate::mystery_chest_loot::Confirmation>,
    /// T538: the world tick's queued dance-off join hook; transient, never saved.
    dance_off: dance_off::TickState,
    npc_visibility: Option<crate::world::NpcVisibility>,
    // Keep absolute deadlines until the first scene supplies the new session clock.
    pending_plant_regrowth: BTreeMap<u64, u64>,
    /// T507: per-model ambient animation rows; immutable content loaded at
    /// start. Not in `realm reload`'s commit list, so a table edit needs a restart.
    npc_ambient: Option<std::sync::Arc<crate::npc_ambient::NpcAmbient>>,
    placement_watch: placement_watch::PlacementWatch, // live stat; never saved
    coin_edits_watch: placement_watch::PlacementWatch, // T525 coin overlay; never saved
    event_watch: live_events::EventWatch, // T418 events.json and the event calendar; never saved
    twelve_days: Option<live_events::Presents>,
    truffle_batch_ms: Option<u64>,
    npc_interaction: Option<NpcInteraction>,
    /// Last NPC Talk packet, retained only for the opt-in offer experiment.
    last_npc_dialogue: Option<(u32, u64, u64, Vec<u8>)>,
    /// Quest offered as a dialog choice: (runtime guid, content key, quest id).
    pending_quest_choice: Option<(u64, u64, u32)>,
    direct_quests: bool,
    /// T543: this session's open quest conversation, if a Talk started one. Never saved:
    /// a reconnect restarts the step's conversation at its first line.
    quest_conversation: Option<crate::quest_dialogue::OpenConversation>,
    /// Packets sent when the pending quest row is chosen. Empty means "send the
    /// 49/1 offer"; a turn-in holds its 49/13 end screen here.
    pending_choice_packets: Vec<Vec<u8>>,
    /// Open storage in this scene only: the banker's content key or a placed vault's actor guid.
    bank_target: Option<u64>,
    /// Inline rather than shared: purchases follow the gateway's staged Gameplay commit.
    npc_coin_shop: Option<crate::coin_shop::CoinShop>,
    npc_quests: Option<crate::quest_engine::QuestEngine>,
    saved_npc_quests: Option<crate::quest_engine::QuestState>,
    /// Quests a player may start remotely with 49/15 (R), each with its giver NPC.
    breadcrumb_quests: std::collections::BTreeMap<u32, u64>,
    /// Original breadcrumb quest id -> regional quest (`data/content/breadcrumb_quests.json`).
    breadcrumb_crosswalk: crate::quest_journal::Crosswalk,
    /// The 147/1 Jobs-window list (`data/content/job_browser.json`), built at bind; empty = none.
    job_browser_packet: Vec<u8>,
    /// Client-reported goals the client has been told to watch; not saved.
    client_objectives: crate::quest_engine::ClientObjectives,
    /// T499 quest-marker content and the per-player render revision; not saved.
    quest_markers: crate::quest_markers::MarkerView,
    /// The "Take Me There" pin (47/14) the client currently shows; not saved.
    tracked_pin: crate::quest_journal::Tracker,
    /// Regional quest state is sent once per network session, not after every zone load.
    npc_quests_synced: bool,
    /// The encounter holds the job's max health (`startup_health.rs`); not saved.
    health_synced: bool,
    game_rules: GameRuleSet,
    cheats_used: bool,
    profile_content_directory: Option<PathBuf>,
    recipe_catalog: Arc<crate::recipes::RecipeCatalog>,
    learned_recipes: BTreeSet<u32>,
    /// Warpstone attunement and travel cooldowns (W142).
    warp: Box<piece_077::WarpRegistry>,
    lent_friend: Option<Box<FriendLend>>,
    zone_rescued: bool,
    item_bar: crate::item_bar::ItemBar,
    /// W162: the summoned ride and mount state. Session-only (the ride actor does not survive a
    /// disconnect); absent when the content set has no `mounts.json`.
    mounts: Option<crate::mounts::MountService>,
    /// W162: a field enemy is chasing this player (from the last `receive_field_damage`). This is
    /// the "combat start" signal for rides; set by the shared field tick and never saved.
    field_engaged: bool,
    /// W177: the saved pet roster and session-only active actor. The roster stays in the
    /// canonical save's top-level `pets` payload; only the actor is reset on reconnect.
    pets: crate::pets::PetService,
    /// W178 titles and claim history, staged with the rest of this character.
    progression_extras: crate::progression_extras::ProgressionExtras,
    /// Staged with this request only; the host settles it alongside the character save.
    pub(crate) gift_settlement: Option<crate::gifts::claim::Settlement>,
    /// Data-driven achievement counters and exact title-name bindings.
    achievement_bindings: Arc<crate::progression_extras::AchievementBindings>,
    /// The last overworld region the player stood in (`gameplay/progression.rs`); never saved.
    achievement_session: Box<progression::AchievementSession>,
    /// The paid name-change window was opened, and nothing else was ordered since; never saved.
    name_window: bool,
    /// T450 exploration coins and their catalogue; `None` unless both files exist.
    collections: Option<Arc<collection_pickup::CollectionWorld>>,
    /// Player housing (`gameplay/housing.rs`); `None` when the content has no `houses.json`.
    housing: Option<housing::HousingSession>,
    areas: Arc<crate::areas::Areas>,
    area_visit: Option<Box<areas::Visit>>,
    /// T514: the fishing hole the player is in (`gameplay/fishing_scene.rs`). Session-only.
    fishing_hole: Option<fishing_scene::FishingHole>,
    /// T852: the save's state for every module this content set skips; `state()` writes it back.
    dormant: Arc<content_presence::Dormant>,
    /// T852: the `gameplay_module_skipped` records this load wrote, for tests and diagnostics.
    presence: Arc<content_presence::Presence>,
    /// Style-card look and tables (`gameplay/style_card_use.rs`).
    style_cards: style_card_use::StyleCards,
    game_clock: crate::game_clock::GameClock, // T469 game_clock.json; never saved
    group_credit: Option<Box<quest_combat::group_credit::Ledger>>, // PB2; never saved
    /// T474 live treat, cake and transformation effects (`gameplay/item_use.rs`); session-only, never saved.
    consumable_effects: Box<crate::consumable_effects::EffectStack>, // boxed: B1 grew it
    world_challenge: Box<world_challenge::State>,
    offer_extras: Box<offer_extras::Extras>,
}

#[derive(Default)]
pub struct Outcome {
    pub dev_command_denied: bool,
    pub shared_field: Option<crate::encounter::SharedFieldAction>,
    pub replies: Vec<Vec<u8>>,
    pub changed: bool,
    /// T772: inventory stacks this outcome granted, as `(instance id, units)`. The NPC dispatch
    /// boundary and `realm give` settle them into pets; a refusal grants nothing.
    pub granted_items: Vec<(i32, u32)>,
    pub zoning: Option<ZoneTransition>,
    /// Complete native scene transition. Vehicle scenes need the captured
    /// quaternion's fourth component, which the legacy encounter writer omits.
    pub scene_zoning: Option<crate::zone_transition::ZoneTransition>,
    /// A developer relocation to apply to the staged character state. The
    /// gateway owns the packet so bytes and saved position cannot diverge.
    pub relocation: Option<dev_teleport::Relocation>,
    /// Effects to relay to eligible party members after commit.
    pub group_heal: Option<crate::encounter::GroupHeal>,
    /// Inner packets that nearby players must also receive: W162's ride actor, the rider's
    /// attachment and their removal, and T027's live 35/6 equip change / 35/7 job switch. The
    /// gateway fans them out through the player registry's interest set.
    pub nearby: Vec<Vec<u8>>,
    /// T199: a `realm broadcast` notice set by `realm broadcast <text>`. Session-only:
    /// the gateway fans it out once after a successful commit and never saves it.
    pub broadcast: Option<String>,
    /// L043: an admin `realm move` the host runs once after a successful commit, like `broadcast`.
    pub admin_move: Option<AdminMove>,
    /// T458: an admin `realm event start|stop`, run by the host once after a successful commit.
    pub world_event: Option<crate::world_events::WorldEventCommand>,
    /// T461: the definition of a boombox the host places once after a successful commit.
    pub boombox: Option<i32>,
    /// T557: a cake press or click the host answers from the shared registry after the commit.
    pub shared_cake: Option<crate::placed_cakes::Action>,
    /// T872: an owner's lot edit the host sends to the lot's visitors after the commit.
    pub house_broadcast: Option<crate::housing_service::HouseBroadcast>,
    /// A table's lobby option: this lobby's list, opened by the session after the commit.
    pub open_lobby: Option<u32>,
}

/// Horizontal distance in metres.
fn flat_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// A named developer waypoint (`realm mark <name>`).
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Mark {
    name: String,
    zone: u32,
    position: [f32; 3],
    /// Hand-added fields (notes) survive rewrites.
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
struct MarkFile {
    schema_version: u32,
    marks: Vec<Mark>,
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn npc_event(value: serde_json::Value) {
    println!("{value}");
}

impl Gameplay {
    pub fn take_shared_fields(&mut self) -> Option<crate::encounter::SharedFieldState> {
        let engine = self.encounter.as_mut()?;
        let runtime = engine.take_shared_fields()?;
        if let Some(visibility) = self.npc_visibility.as_mut() {
            visibility.exclude_actor_guids(engine.shared_field_guids().collect::<Vec<_>>());
            visibility.enable_shared_interest();
        }
        Some(runtime)
    }

    pub fn bind_run_instance(&mut self, instance: i32, scene_reload: bool) -> io::Result<bool> {
        self.encounter
            .as_mut()
            .map_or(Ok(false), |e| e.bind_run_instance(instance, scene_reload))
    }
    pub fn field_participant(
        &self,
        character: &CharacterState,
    ) -> Option<crate::encounter::FieldParticipant> {
        let profile = self.profiles.as_ref()?.active();
        Some(self.encounter.as_ref()?.field_participant(
            character.guid,
            character.position,
            self.abilities.as_ref()?.supports_basic(profile),
        ))
    }
    pub fn active_field_quests(&self) -> BTreeSet<u32> {
        self.npc_quests
            .as_ref()
            .map(|q| {
                q.state()
                    .quests
                    .iter()
                    .filter(|(_, p)| p.status == crate::quest_engine::QuestStatus::Active)
                    .map(|(id, _)| *id)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn handle_shared_field(
        &mut self,
        action: &crate::encounter::SharedFieldAction,
        field: &mut crate::encounter::SharedFieldState,
        known: &BTreeSet<u64>,
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        use crate::encounter::SharedFieldAction;
        if matches!(action, SharedFieldAction::Item { .. }) {
            return self.throw_battle_item(action, field, known, character, now_ms);
        }
        let mut out = Outcome::default();
        let Some(profile) = self
            .profiles
            .as_ref()
            .map(crate::profiles::Profiles::active)
        else {
            return Ok(out);
        };
        let slot = match *action {
            SharedFieldAction::Ability { slot, .. } => Some(slot),
            SharedFieldAction::Select { choice: 103, .. } => Some(0),
            _ => None,
        };
        // T222: the held power-up owns its key slot on the shared field too,
        // under the same interest restriction as a job ability.
        if slot == Some(crate::power_ups::SLOT) && self.held_power_up().is_some() {
            let presence = field.restrict_to(known);
            let result =
                self.use_power_up_request(crate::power_ups::SLOT, character, now_ms, Some(field));
            field.restore_presence(presence);
            if let Some(outcome) = result? {
                return Ok(outcome);
            }
        }
        let Some(abilities) = &self.abilities else {
            return Ok(out);
        };
        if let Some(slot) = slot {
            if !abilities.supports_basic(profile) {
                // T889: the solo path's refusal, not silence (a click on a wolf from a job
                // without a basic attack used to do nothing at all).
                let from_menu = matches!(action, SharedFieldAction::Select { .. });
                out.replies
                    .push(crate::abilities::non_combat_refusal(from_menu));
                return Ok(out);
            }
            if !abilities.weapon_matches(&self.inventory, profile, slot, self.job_level(profile)) {
                self.encounter_mut()?.refuse_weapon(profile, slot, now_ms);
                return Ok(out);
            }
        }
        let skill = match *action {
            SharedFieldAction::Ability { slot, .. } if slot > 0 => abilities
                .job_slot(profile, slot, self.job_level(profile))
                .cloned(),
            _ => None,
        };
        let engine = self
            .encounter
            .as_mut()
            .ok_or_else(|| invalid("shared combat requires an encounter engine"))?;
        if engine.active() || character.zone_id != engine.world().zone_id {
            return Ok(out);
        }
        let presence = field.restrict_to(known);
        let result: io::Result<EncounterOutcome> = (|| {
            Ok(match *action {
                SharedFieldAction::Ability { slot, target } if slot > 0 => match skill {
                    Some(ref ability) => engine.shared_job_ability(
                        field,
                        character.guid,
                        ability,
                        target,
                        character.position,
                        profile,
                        now_ms,
                    )?,
                    None => return Ok(EncounterOutcome::default()),
                },
                _ => engine.with_shared_fields(field, character.guid, |engine| {
                    engine.handle(
                        &action.request(),
                        character.guid,
                        character.position,
                        profile,
                        now_ms,
                    )
                })?,
            })
        })();
        field.restore_presence(presence);
        self.apply_encounter(result?, &mut out)?;
        self.sync_tracked_target(character, &mut out);
        Ok(out)
    }
    pub fn tick_shared_effects(
        &mut self,
        field: &mut crate::encounter::SharedFieldState,
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if let Some(engine) = &mut self.encounter {
            let mut result = engine.shared_effects(field, character.guid, now_ms)?;
            // A helper may crit after its caster has moved away from the cast position.
            if let Some(heal) = &mut result.group_heal {
                heal.center_on(character.position);
            }
            self.apply_encounter(result, &mut out)?;
        }
        self.sync_tracked_target(character, &mut out);
        Ok(out)
    }
    pub fn tick_shared_motion(
        &mut self,
        field: &mut crate::encounter::SharedFieldState,
        players: &[crate::encounter::FieldParticipant],
        now_ms: u64,
        elapsed: u64,
    ) -> io::Result<(crate::encounter::EncounterOutcome, Vec<(u64, u32)>)> {
        self.encounter
            .as_mut()
            .ok_or_else(|| invalid("shared motion requires encounter context"))?
            .shared_motion(field, players, now_ms, elapsed)
    }
    /// How many ground pickups this session still holds (tests and diagnostics).
    pub fn pickup_count(&self) -> usize {
        self.encounter
            .as_ref()
            .map_or(0, crate::encounter::EncounterEngine::pickup_count)
    }

    pub fn receive_group_heal(&mut self, effect: &crate::encounter::GroupHeal) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if let Some(engine) = &mut self.encounter {
            let result = engine.receive_party_effect(effect);
            self.apply_encounter(result, &mut out)?;
        }
        Ok(out)
    }

    pub fn load(directory: &Path, state: Option<GameplayState>) -> io::Result<Self> {
        let _pass = content_cache::pass(directory);
        let bundled_npc_content = crate::content::bundled_content();
        let npc_content = crate::content::npc_content(directory);
        let npc_content = npc_content.as_path();
        let mut presence = content_presence::Presence::default();
        let mut dormant = content_presence::Dormant::default();
        let saved_upgrades = state
            .as_ref()
            .map(|s| s.upgraded_rides.clone())
            .unwrap_or_default();
        let earned_cards = state.as_ref().map(|s| s.earned_cards.clone()).unwrap_or_default();
        let mut warp = Box::new(cloned(directory, "travel", || travel::registry(directory))?);
        let cheats_used = state.as_ref().is_some_and(|s| s.cheats_used);
        let saved_derby = state.as_ref().and_then(|s| s.derby.clone());
        let saved_hunt = state.as_ref().and_then(|s| s.artifact_hunt.clone());
        let saved_chess = state.as_ref().and_then(|s| s.chess);
        let saved_wheel_spins = state.as_ref().map(|s| s.wheel_spins.clone()).unwrap_or_default();
        let saved_sc_wallet = state.as_ref().and_then(|s| s.sc_wallet.clone());
        let twelve_days = state.as_ref().and_then(|s| s.twelve_days);
        let truffle_batch_ms = state.as_ref().and_then(|s| s.truffle_batch_ms);
        let saved_housing = state.as_ref().and_then(|s| s.housing.clone());
        let saved_item_bar = state.as_ref().and_then(|s| s.item_bar.clone());
        let saved_look = state.as_ref().and_then(|s| s.appearance.clone());
        if let Some(saved) = state.as_ref().and_then(|s| s.warpstones.as_ref()) {
            warp.restore(saved);
        }
        let progression_extras = crate::progression_extras::ProgressionExtras::load(
            state.as_ref().and_then(|s| s.progression_extras.clone()),
        )?;
        let achievement_bindings = cloned(directory, "achievements", || {
            crate::progression_extras::AchievementBindings::load(directory).map(Arc::new)
        })?;
        let (
            inventory,
            quests,
            combat,
            profiles,
            identity_fingerprint,
            opening,
            encounter,
            smelting,
            forging,
            cooking,
            mining,
            harvesting,
            mail_sorting,
            kart_entry,
            saved_npc_quests,
            mut learned_recipes,
            pending_plant_regrowth,
        ) = match state {
            Some(state) => (
                Some(state.inventory),
                Some(state.quests),
                Some(state.combat),
                state.profiles,
                state.identity_fingerprint,
                state.opening,
                state.encounter,
                state.smelting,
                state.forging,
                state.cooking,
                state.mining,
                state.harvesting,
                state.mail_sorting,
                state.kart_entry,
                state.npc_quests,
                state.learned_recipes,
                state.plant_regrowth_ms,
            ),
            None => (
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                BTreeSet::new(),
                BTreeMap::new(),
            ),
        };
        let mut profiles = if presence.has(directory, "profiles", content_presence::PROFILES) {
            let retired = saved_derby.as_ref().and_then(|derby| derby.previous_job);
            Some(Profiles::load_with_retired_job(
                directory, profiles, retired,
            )?)
        } else {
            dormant.profiles = profiles;
            None
        };
        let campaign = if presence.has(directory, "opening", content_presence::OPENING) {
            Some(shared_content::campaign(directory, npc_content)?)
        } else {
            None
        };
        let (mut opening, encounter, world, journal, abilities) = if let Some(shared) = &campaign {
            (
                Some(shared.opening.restore(opening)?),
                Some(shared.encounter.restore(encounter)?),
                Some(shared.world.clone()),
                Some(shared.journal.clone()),
                Some(shared.abilities.clone()),
            )
        } else {
            dormant.opening = opening;
            dormant.encounter = encounter;
            (None, None, None, None, None)
        };
        let smelting =
            if presence.minigame(directory, "smelting", "smelting.json", opening.is_some()) {
                Some(Smelting::load(directory, smelting)?)
            } else {
                dormant.smelting = smelting;
                None
            };
        // The isolated preparer does not silently enable139 in older campaigns.
        // Only an explicitly versioned, hash-bound campaign enables the new
        // original hammer objective and once-only tutorial material grants.
        let enabled = directory.join("forging-campaign.json");
        let (forging, mut disappearing_actors) = if presence.minigame(
            directory,
            "forging",
            "forging-campaign.json",
            opening.is_some(),
        ) {
            let campaign = campaign.as_ref().ok_or_else(|| unloaded("opening"))?;
            let seen = cloned(directory, "forging_campaign", || {
                shared_content::disappearing_actors(&enabled, directory, &campaign.opening)
            })?;
            (Some(Forging::load(directory, forging)?), seen)
        } else {
            dormant.forging = forging;
            (None, BTreeSet::new())
        };
        // Cooking changes future gathering requirements. An explicit campaign
        // marker binds that compatibility transition to the new opening hash.
        let cooking_marker = directory.join("cooking-campaign.json");
        let cooking = if presence.minigame(
            directory,
            "cooking",
            "cooking-campaign.json",
            opening.is_some(),
        ) {
            if std::fs::metadata(&cooking_marker)?.len() > 4096 {
                return Err(invalid("cooking campaign marker too large"));
            }
            let bytes = std::fs::read(&cooking_marker)?;
            if bytes.len() > 4096 {
                return Err(invalid("cooking campaign marker too large"));
            }
            let marker: serde_json::Value = serde_json::from_slice(&bytes).map_err(invalid)?;
            let recipe = directory.join("cooking.json");
            if std::fs::metadata(&recipe)?.len() > 32_768 {
                return Err(invalid("cooking content too large"));
            }
            if marker["schema_version"] != 1
                || marker["opening_sha256"].as_str()
                    != opening.as_ref().map(|o| o.state().content_sha256.as_str())
                || marker["cooking_sha256"].as_str()
                    != Some(format!("{:x}", Sha256::digest(std::fs::read(recipe)?)).as_str())
            {
                return Err(invalid("cooking campaign marker does not match content"));
            }
            Some(Cooking::load(directory, cooking)?)
        } else {
            dormant.cooking = cooking;
            None
        };
        // Mining18 is opt-in through `mining.json` and binds only the accepted Miner job. A set
        // without the opening campaign skips it and keeps a saved run in the save (T852).
        let mining =
            if presence.minigame(directory, "mining", mining::CONTENT_FILE, opening.is_some()) {
                let engine = cloned(directory, mining::CONTENT_FILE, || {
                    Type8Engine::load_content(
                        directory,
                        mining::CONTENT_FILE,
                        mining::MINING_GAME_ID,
                        mining::FIRST_MINING_INSTANCE,
                    )
                })?;
                let engine = engine.restore(mining)?;
                if engine.profile_id() != mining::MINER_PROFILE_ID {
                    return Err(invalid("mining content does not bind the Miner job"));
                }
                Some(engine)
            } else {
                dormant.mining = mining;
                None
            };
        // Load the item catalogue once here so content bindings can be checked
        // against the definitions this save actually has.
        let inventory = content_presence::inventory(directory, &mut presence, inventory)?;
        if let Some(saved) = &saved_derby {
            derby_session::restore_saved_derby_job(saved, &mut profiles);
        }
        let recipe_catalog = cloned(directory, "recipes", || {
            crate::recipes::RecipeCatalog::load_runtime(directory).map(Arc::new)
        })?;
        recipe_catalog.restore_pattern_ids(&mut learned_recipes);
        // (R) The opening campaign historically has no recovered recipe-learn
        // packet sequence. Seed its two supplied starter patterns, the client
        // Copper Bar recipe (row 4) and the opening station's synthetic smelting
        // id so W61's cooking/smelting/forging flow remains usable.
        if opening.is_some() {
            learned_recipes.extend([11, 70, 4, 2002]);
        }
        let boomboxes = cloned(directory, "boomboxes", || {
            crate::boombox::Catalogue::load(npc_content).map(Arc::new)
        })?;
        let item_bar = crate::item_bar::ItemBar::load(npc_content, boomboxes, saved_item_bar)?;
        // W162: the ride catalogue ships with the bundled content; a set without it has no rides.
        let mounts = if npc_content.join("mounts.json").is_file() {
            let path = npc_content.join("mounts.json");
            let service = cloned(directory, "mounts", || {
                crate::mounts::MountService::load(&path, &inventory)
            })?;
            Some(service.with_upgraded(saved_upgrades))
        } else {
            None
        };
        let population = shared_content::population(directory, npc_content, campaign.as_deref())?;
        let mut npc_visibility = population.visibility.clone();
        let opening_twins = opening.as_mut().map_or_else(BTreeSet::new, |opening| {
            crate::opening_world::share_twins(opening, &population.twins)
        });
        // Only the local copper prop is tutorial scenery (-zp-94_-ImE 02:24,
        // A_LhgXB7bS4 13:12). The Chef plants are wild even in a campaign
        // package that does not include the regional spawn tables.
        if let Some(engine) = &opening {
            for actor in engine.actors() {
                if matches!(actor.action, Some(crate::opening::OpeningTrigger::Gather { resource_id: 1003 }))
                    && !opening_twins.contains(&actor.guid)
                {
                    disappearing_actors.insert(actor.guid);
                }
            }
        }
        let collections =
            collection_pickup::load(directory, npc_content, &progression_extras, &mut npc_visibility, |id| {
                inventory.has_definition(id)
            })?;
        let npc_ambient = population.ambient_for(npc_content, npc_visibility.as_ref())?;
        let battle_file = npc_content.join("field_battles.json");
        // T022: optional chess rows; an absent file publishes none.
        let chess_path = npc_content.join(crate::chess_service::CONTENT_FILE);
        let chess = if chess_path.is_file() {
            Some(ChessService::with_state(
                cloned(directory, "chess", || {
                    crate::chess_service::ChessContent::load(&chess_path)
                })?,
                saved_chess,
            )?)
        } else {
            None
        };
        let soccer_path = [directory, bundled_npc_content.as_path()]
            .into_iter()
            .map(|base| base.join(crate::soccer_entry::CONTENT_FILE))
            .find(|path| path.is_file());
        let soccer_content = match soccer_path {
            Some(path) => Some(cloned(directory, "soccer", || {
                crate::soccer_entry::Content::load(&path).map(Arc::new)
            })?),
            None => None,
        };
        let cards =
            cloned(directory, "cards", || crate::card_game::Content::load_optional(npc_content))?;
        let daily_wheel = crate::daily_wheel::DailyWheel::load(npc_content, saved_wheel_spins)?;
        let activities = crate::activity_portal::Catalogue::assemble(
            content_presence::battle_rows(&battle_file, encounter.as_ref()),
            chess.as_ref(),
            soccer_content.as_ref(),
            cards.as_ref(),
        )?;
        let card_launches = (activities.cards().and_then(|cards| cards.launch()))
            .map(crate::card_game::Launches::new)
            .transpose()?;
        let mut npc_interaction = if crate::content::npc_shop_enabled(npc_content) {
            Some(cloned(directory, "npc_interaction", || {
                NpcInteraction::load(
                    &npc_content.join("npcs"),
                    &npc_content.join("stores.json"),
                )
            })?)
        } else {
            None
        };
        let npc_coin_shop = crate::coin_shop::CoinShop::load(
            directory,
            &npc_content,
            npc_interaction.is_some(),
            inventory.clone(),
            profiles.as_ref(),
            saved_sc_wallet.clone(),
        )?;
        // Harvesting111 is a separate opt-in candidate bound to Chef45 and the recovered
        // farming assets. Without the opening campaign it is skipped; its save is kept (T852).
        let harvesting = if presence.minigame(
            directory,
            "harvesting",
            harvesting::CONTENT_FILE,
            opening.is_some(),
        ) {
            let engine = cloned(directory, harvesting::CONTENT_FILE, || {
                Type8Engine::load_content(
                    directory,
                    harvesting::CONTENT_FILE,
                    HARVESTING_GAME_ID,
                    harvesting::FIRST_INSTANCE_ID,
                )
            })?;
            let engine = engine.restore(harvesting)?;
            harvesting::validate_engine(&engine, &inventory).map_err(invalid)?;
            Some(engine)
        } else {
            dormant.harvesting = harvesting;
            None
        };
        // L103: Mail Sorting is a third Type8 engine (Postman), skipped like Harvesting.
        let file = crate::mail_sorting::CONTENT_FILE;
        let mail_sorting = if presence.minigame(directory, "mail_sorting", file, opening.is_some())
        {
            let engine = cloned(directory, file, || crate::mail_sorting::load(directory, None))?;
            Some(engine.restore(mail_sorting)?)
        } else {
            dormant.mail_sorting = mail_sorting;
            None
        };
        let file = crate::artifact_hunt::CONTENT_FILE;
        let artifact_hunt = if presence.minigame(directory, "artifact_hunt", file, opening.is_some())
        {
            let engine = cloned(directory, file, || crate::artifact_hunt::load(directory, None))?;
            Some(engine.restore(saved_hunt)?)
        } else {
            dormant.artifact_hunt = saved_hunt;
            None
        };
        let type8 = |engine: &Option<Type8Engine>| engine.as_ref().is_some_and(Type8Engine::active);
        if [
            forging.as_ref().is_some_and(Forging::active),
            smelting.as_ref().is_some_and(Smelting::active),
            cooking.as_ref().is_some_and(Cooking::active),
            type8(&mining),
            type8(&harvesting),
            type8(&mail_sorting),
            type8(&artifact_hunt),
        ]
        .into_iter()
        .filter(|active| *active)
        .count()
            > 1
        {
            return Err(invalid("multiple active minigames in snapshot"));
        }
        let lobby_path = [directory, bundled_npc_content.as_path()]
            .map(|folder| folder.join("kart_lobby.json"))
            .into_iter()
            .find(|path| std::fs::symlink_metadata(path).is_ok())
            .unwrap_or_else(|| directory.join("kart_lobby.json"));
        let kart_lobby_reply = match std::fs::symlink_metadata(&lobby_path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
            Ok(metadata) => {
                const MAX_LOBBY_CONTENT: usize = 256 * 1024;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    return Err(invalid("kart lobby content must be a regular file"));
                }
                let mut bytes = Vec::new();
                std::fs::File::open(&lobby_path)?
                    .take((MAX_LOBBY_CONTENT + 1) as u64)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > MAX_LOBBY_CONTENT {
                    return Err(invalid("kart lobby content exceeds 256 KiB"));
                }
                let body = serde_json::from_slice(&bytes).map_err(invalid)?;
                Some(Arc::from(
                    kart_lobby_native::encode_inner(&body).map_err(invalid)?,
                ))
            }
        };
        let mystery_chests = cloned(directory, "mystery_chests", || {
            Ok(MysteryChests::load(directory, &inventory)?.map(Arc::new))
        })?;
        let kart_entry = crate::kart_gateway::KartGateway::load(directory, kart_entry)?.map(Box::new);
        if let (Some(kart), Some(interaction)) = (&kart_entry, &mut npc_interaction) {
            let unknown = interaction.set_race_gates(kart.gate_npcs(), kart.menu_string_id());
            for npc in unknown {
                npc_event(
                    serde_json::json!({"event": "kart_gate_unknown_npc", "content_key": npc}),
                );
            }
            if let Some(garage) = kart.garage_content() {
                let unknown = interaction.set_garage_gates(&garage.gate_ids(), garage.menu_string_id);
                for npc in unknown {
                    npc_event(
                        serde_json::json!({"event": "garage_gate_unknown_npc", "content_key": npc}),
                    );
                }
            }
        }
        let derby = crate::derby_gateway::DerbyGateway::load(directory, saved_derby.as_ref())?;
        if let (Some(derby), Some(interaction)) = (&derby, &mut npc_interaction) {
            let unknown = interaction.set_derby_gates(derby.gate_npcs(), derby.menu_string_id());
            if let Some(l) = derby.lobby() { interaction.set_derby_lobby(l.lobby_type, l.menu_string_id, l.solo_menu_string_id); }
            for npc in unknown {
                npc_event(
                    serde_json::json!({"event": "derby_gate_unknown_npc", "content_key": npc}),
                );
            }
        }
        if let (Some(soccer), Some(interaction)) = (&soccer_content, &mut npc_interaction) {
            for npc in interaction.set_soccer_gates(soccer.gate_npcs(), soccer.gate_rows()) {
                npc_event(
                    serde_json::json!({"event": "soccer_gate_unknown_npc", "content_key": npc}),
                );
            }
        }
        // (R) Each deck's own NPC offers it (`card_game.json` `npc_decks`).
        if let Some(interaction) = &mut npc_interaction {
            let packs = cards.as_ref().map_or_else(Vec::new, |c| c.pack_sales());
            for npc in interaction.set_card_duels(cards.map_or_else(Vec::new, |c| c.npc_decks())) {
                npc_event(serde_json::json!({"event": "card_duel_unknown_npc", "content_key": npc}));
            }
            for npc in interaction.set_card_packs(packs) {
                npc_event(serde_json::json!({"event": "card_pack_unknown_npc", "content_key": npc}));
            }
            let mut sites = crate::artifact_hunt::load_dig_sites(npc_content)?;
            // A site whose game the hunt does not offer could start nothing: it gets no row.
            let offered = |game: u32| {
                let hunt = artifact_hunt.as_ref();
                i32::try_from(game).is_ok_and(|g| hunt.is_some_and(|h| h.spec_for(Some(g)).is_some()))
            };
            sites.retain(|site| offered(site.game_id));
            for npc in interaction.set_dig_sites(&sites, npc_visibility.as_ref()) {
                npc_event(serde_json::json!({"event": "dig_site_unknown_npc", "content_key": npc}));
            }
        }
        let folders = [directory, bundled_npc_content.as_path()];
        let (kart, derby_ref) = (kart_entry.as_deref(), derby.as_ref());
        let hunt = artifact_hunt.as_ref();
        let type8 = [mining.as_ref(), harvesting.as_ref(), mail_sorting.as_ref(), hunt];
        let fishing_spots = cloned(directory, "fishing", || {
            Ok(crate::fishing_service::FishingSpots::load(directory)?.map(Arc::new))
        })?;
        let fishing = fishing_spots.as_deref();
        let music = cloned(directory, "music", || music_table::load_music(npc_content))?;
        let sword = cloned(directory, "sword", || sword_table::load_sword(npc_content))?;
        let spot = cloned(directory, "spot", || spot_table::load_spot(npc_content))?;
        let tower_defense =
            cloned(directory, "tower_defense", || tower_defense_table::load_tower_defense(npc_content))?;
        let treasure_war = treasure_war_table::load_treasure_war(npc_content)?;
        let ship_combat = cloned(directory, "ship_combat", || {
            Ok(crate::ship_combat::Content::load(npc_content)?.map(Arc::new))
        })?;
        let (menus, drawn) = (&mut npc_interaction, &mut npc_visibility);
        let bound = (&tower_defense, &ship_combat, &sword, &spot, &music, &treasure_war);
        tower_defense_table::bind_tables(npc_content, bound, menus, drawn)?;
        let games = portal_games::games(
            kart,
            derby_ref,
            &recipe_catalog,
            type8,
            fishing,
            music.as_ref(),
            (sword.as_deref(), spot.as_deref()),
            tower_defense.as_deref(),
            ship_combat.is_some(),
        );
        let activities = portal_games::with_live(activities, folders, &daily_wheel, games)?
            .with_treasure_war(treasure_war_table::is_open(&treasure_war));
        if let (Some(spots), Some(interaction)) = (&fishing_spots, &mut npc_interaction) {
            let unknown = interaction.set_fish_gates(&spots.gate_npcs(), spots.menu_string_id());
            for npc in unknown {
                npc_event(
                    serde_json::json!({"event": "fishing_gate_unknown_npc", "content_key": npc}),
                );
            }
        }
        let gathering_nodes =
            population.nodes.as_ref().map(|nodes| nodes.for_player()).transpose()?;
        if let (Some(profiles), Some(interaction)) = (&profiles, &mut npc_interaction) {
            let trainers = profiles.load_trainers(directory)?;
            let unknown = interaction.set_job_trainers(trainers);
            for npc in unknown {
                npc_event(
                    serde_json::json!({"event": "job_trainer_unknown_npc", "content_key": npc}),
                );
            }
        }
        let housing =
            housing::HousingSession::load(directory, saved_housing.as_ref(), inventory.state())?;
        dormant.housing = saved_housing.filter(|_| housing.is_none());
        let (categories, quests, combat) =
            content_presence::core(directory, &mut presence, quests, combat)?;
        Ok(Self {
            world_challenge: world_challenge::State::load(npc_content, npc_interaction.as_mut())?,
            offer_extras: Box::new(offer_extras::Extras::load(npc_content)?),
            mystery_chests,
            pending_chest: None,
            dance_off: dance_off::TickState::default(),
            npc_visibility,
            npc_ambient,
            placement_watch: placement_watch::PlacementWatch::default(),
            coin_edits_watch: placement_watch::PlacementWatch::default(),
            event_watch: Default::default(),
            twelve_days,
            truffle_batch_ms,
            pending_plant_regrowth,
            npc_interaction,
            last_npc_dialogue: None,
            pending_quest_choice: None,
            direct_quests: false,
            quest_conversation: None,
            pending_choice_packets: Vec::new(),
            bank_target: None,
            npc_coin_shop,
            npc_quests: None,
            saved_npc_quests,
            breadcrumb_quests: std::collections::BTreeMap::new(),
            breadcrumb_crosswalk: Default::default(),
            job_browser_packet: Vec::new(),
            client_objectives: Default::default(),
            quest_markers: Default::default(),
            tracked_pin: crate::quest_journal::Tracker::default(),
            npc_quests_synced: false,
            health_synced: false,
            game_rules: GameRuleSet::default(),
            cheats_used,
            profile_content_directory: directory
                .join("profiles.json")
                .is_file()
                .then(|| directory.to_path_buf()),
            recipe_catalog,
            learned_recipes,
            warp,
            lent_friend: None,
            zone_rescued: false,
            item_bar,
            mounts,
            field_engaged: false,
            pets: content_cache::cloned(directory, "pets", || {
                let content = crate::pets::PetService::bundled_content()?;
                Ok(crate::pets::PetService::new(content)?.with_earn_rules_in(directory))
            })?
            .for_document(None)?,
            progression_extras,
            gift_settlement: None,
            achievement_bindings,
            achievement_session: Box::default(),
            name_window: false,
            collections,
            housing,
            dormant: Arc::new(dormant),
            presence: Arc::new(presence),
            areas: areas::load(directory, npc_content)?,
            area_visit: None,
            fishing_hole: None,
            style_cards: style_card_use::StyleCards::saved(saved_look),
            inventory,
            categories,
            quests,
            combat,
            profiles,
            identity_fingerprint,
            gender: 0,
            creation_clothes: Vec::new(),
            packs: BTreeSet::new(),
            opening,
            encounter,
            world,
            journal,
            abilities,
            smelting,
            forging,
            cooking,
            mining,
            harvesting,
            mail_sorting,
            artifact_hunt,
            forging_tick_ms: None,
            games_window_craft: false,
            type8_tick_ms: None,
            disappearing_actors,
            opening_twins,
            dev_tools: false,
            terrain: None,
            pathing: Default::default(),
            road_graph: cloned(directory, "roads", || {
                Ok(crate::road_graph::RoadGraph::load(npc_content)?.map(Arc::new))
            })?,
            world_dir: None,
            stock_text: None,
            role: crate::account_store::AccountRole::Player,
            role_commands: false,
            kart_lobby_reply,
            activities,
            soccer_content,
            soccer: None,
            soccer_room: None,
            chess,
            checkers: crate::checkers::CheckersTable::fresh()?.with_rewards(cloned(
                directory,
                "minigame_rewards",
                || crate::minigame::MinigameRewards::load(npc_content),
            )?),
            music,
            sword,
            spot,
            treasure_war,
            tower_defense,
            ship_combat,
            pirates: None,
            pirates_link: Box::default(),
            garage: None,
            character_name: String::new(),
            card_launches,
            earned_cards,
            daily_wheel,
            portal_refreshed_ms: None,
            portal_listed: None,
            kart_entry,
            derby,
            fishing_spots,
            fishing: Default::default(),
            gathering_nodes,
            harley: None,
            mitch: None,
            quest_escort: None,
            grexan: None,
            noggle_flight: None,
            world_station_rules: population.station_rules.clone(),
            game_clock: crate::game_clock::GameClock::load(npc_content)?,
            group_credit: None,
            consumable_effects: Default::default(),
            content_dir: npc_content.to_path_buf(),
            derby_content_dir: directory.to_path_buf(),
        })
    }

    /// Enable the developer-only chat commands. Off by default; the local
    /// launcher exposes it only through its explicit `--dev-tools` flag.
    pub fn set_dev_tools(&mut self, enabled: bool) {
        self.dev_tools = enabled;
    }

    /// Trust the account-store role for `realm` commands (decision 1).
    /// Diagnostics and wire experiments still need `--dev-tools`.
    pub fn set_role_commands(&mut self, enabled: bool) {
        self.role_commands = enabled;
    }

    pub(crate) fn pathing(&self) -> &crate::pathing::SessionPathing {
        &self.pathing
    }

    /// A clone that becomes another player's session must not share this one's budget.
    pub(crate) fn own_path_budget(&mut self) {
        self.pathing = Default::default();
    }

    pub fn set_terrain(&mut self, terrain: Option<std::sync::Arc<crate::terrain::Terrain>>) {
        self.encounter.iter_mut().for_each(|e| e.set_terrain(terrain.clone()));
        self.npc_visibility.iter_mut().for_each(|v| v.set_floor(terrain.clone()));
        self.terrain = terrain;
    }

    /// Ground height under (x, z) in a zone, when terrain data is loaded.
    pub fn ground_height(&self, zone: u32, x: f32, z: f32) -> Option<f32> {
        self.terrain.as_ref()?.height_at(zone, x, z)
    }

    /// The job others see in AddPc, when profiles are loaded: a worn staff job or the active job.
    pub fn active_profile(&self) -> Option<i32> {
        self.profiles.as_ref().map(Profiles::shown)
    }

    /// (R) Client locale: any unlocked job at rank 15 or higher may create a guild.
    pub fn guild_eligible(&self) -> bool {
        self.profiles.as_ref().is_some_and(|p| p.has_job_rank(15))
    }

    /// What other players may see on Inspect (W143): unlocked jobs with their
    /// ranks, the active job's worn items and the selected title. Coins,
    /// quests, stats and other owned titles are never included (R).
    pub fn public_look(&self) -> Option<crate::player_radial::PublicLook> {
        let profiles = self.profiles.as_ref()?;
        let active = profiles.state().active;
        // What waits in the save is not shown; what the player wears on the screen instead is.
        let state = self.inventory.client_visible_state();
        let items = state
            .equipment
            .iter()
            .filter(|worn| worn.profile_id == active && worn.item_id != 0)
            .filter_map(|worn| {
                let item = state.items.iter().find(|item| item.id == worn.item_id)?;
                Some(crate::player_radial::PublicItem {
                    slot: worn.slot,
                    definition_id: item.definition_id,
                    tint: item.tint,
                    definition_record: self.inventory.record_as_it_is(item.definition_id)?.to_vec(),
                })
            })
            .collect();
        Some(crate::player_radial::PublicLook {
            profiles: profiles
                .state()
                .unlocked
                .iter()
                .map(|&id| (id, self.job_level(id) as i32))
                .collect(),
            active_profile: active,
            active_title: self.progression_extras.titles().active().unwrap_or(0),
            items,
        })
    }

    /// A battle or dungeon run is under way, so the player is busy elsewhere (W163 trade).
    pub fn in_encounter(&self) -> bool {
        self.encounter
            .as_ref()
            .is_some_and(|encounter| encounter.active())
    }

    /// The inventory a trade validates offers against (W163): this character's items and
    /// coins plus the trade flags of the definitions it owns. `None` when the inventory does
    /// not validate, so such a character cannot trade. (R) The bag holds 100 stacks like the
    /// reward bag (see `RewardState` below); T530 blocks items a pet wears from being offered.
    /// The live inventory a trade commit compares with the settlement's `before` (lead).
    pub fn inventory_state(&self) -> &crate::inventory::InventoryState {
        self.inventory.state()
    }

    /// The inventory as the client may see it: things of a mod that is off stay in the save only.
    pub fn shown_inventory(&self) -> crate::inventory::InventoryState {
        self.inventory.client_visible_state()
    }

    /// Adopt a settled trade's validated inventory; returns the client updates (lead).
    pub fn adopt_trade_inventory(
        &mut self,
        after: crate::inventory::InventoryState,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut replies = self.inventory.adopt_state(after)?;
        if let Some(engine) = &mut self.npc_quests {
            engine.sync_inventory_turnins(self.inventory.state(), &mut replies);
        }
        Ok(replies)
    }

    pub fn trade_inventory(&self) -> Option<crate::trade::TradeInventory> {
        let state = self.inventory.state();
        let definitions = state
            .items
            .iter()
            .filter_map(|item| {
                let (no_trade, max_stack) = self.inventory.trade_flags(item.definition_id)?;
                // (R) Type 7 belongs to card exchange, not the character trade window.
                let definition = crate::trade::TradeItemDefinition {
                    no_trade: no_trade || self.inventory.presentation(item.definition_id)
                        .is_ok_and(|shown| shown.item_type == 7),
                    max_stack,
                };
                Some((item.definition_id, definition))
            })
            .collect();
        let mut inventory = crate::trade::TradeInventory::new(
            state.clone(),
            definitions,
            self.pets.equipped_instances(state),
            state.bag_capacity(),
        )
        .ok()?;
        for binding in self.item_bar.bindings() {
            if state.items.iter().any(|item| {
                item.id == binding.item_instance_id && item.definition_id == binding.definition_id
            }) {
                inventory.on_item_bar.insert(binding.item_instance_id);
            }
        }
        Some(inventory)
    }

    /// T027: whether an equip names an inactive job (whose 35/6 must not reach
    /// the owner or neighbours), and the 35/6 a neighbour needs for an active
    /// change.
    fn inventory_visibility(
        &self,
        inner: &[u8],
        guid: u64,
        changed: bool,
        replies: &[Vec<u8>],
    ) -> (bool, Option<Vec<u8>>) {
        let target_profile = if inner.starts_with(&[42, 0, 2, 0]) && inner.len() == 12 {
            le::i32(inner, 8)
        } else if inner.starts_with(&[42, 0, 3, 0]) && inner.len() == 16 {
            le::i32(inner, 8)
        } else if inner.starts_with(&[42, 0, 8, 0]) && inner.len() == 20 {
            le::i32(inner, 12)
        } else {
            None
        };
        let active = self.profiles.as_ref().map(|profiles| profiles.active());
        let inactive = active
            .zip(target_profile)
            .is_some_and(|(active, target)| active != target);
        let packet = (changed && target_profile.is_some() && !inactive)
            .then(|| item_requests::item_change_packet(inner, guid, replies))
            .flatten()
            .map(|packet| self.inventory.change_as_it_is(packet));
        (inactive, packet)
    }

    pub fn state(&self) -> GameplayState {
        let progression_extras =
            (!self.progression_extras.is_empty()).then(|| self.progression_extras.state());
        let mut plant_regrowth_ms = self.pending_plant_regrowth.clone();
        if let Some(view) = &self.npc_visibility {
            plant_regrowth_ms.extend(view.plant_regrowth());
        }
        let mut state = GameplayState {
            inventory: self.inventory.state().clone(),
            quests: self.quests.state().clone(),
            combat: self.combat.state(),
            npc_quests: self.npc_quest_state(),
            twelve_days: self.twelve_days,
            truffle_batch_ms: self.truffle_batch_ms,
            plant_regrowth_ms,
            learned_recipes: self.learned_recipes.clone(),
            profiles: self.saved_profile_state(),
            identity_fingerprint: self.identity_fingerprint.clone(),
            opening: self.opening.as_ref().map(|o| o.state().clone()),
            encounter: self.encounter.as_ref().map(EncounterEngine::saved_encounter),
            smelting: self.smelting.as_ref().map(|s| s.state().clone()),
            forging: self.forging.as_ref().map(|s| s.state().clone()),
            cooking: self.cooking.as_ref().map(|s| s.state().clone()),
            mining: self.mining.as_ref().map(|m| m.state().clone()),
            harvesting: self.harvesting.as_ref().map(|h| h.state().clone()),
            mail_sorting: self.mail_sorting.as_ref().map(|m| m.state().clone()),
            artifact_hunt: self.artifact_hunt.as_ref().map(|m| m.state().clone()),
            kart_entry: self.kart_entry.as_ref().map(|k| k.state().clone()),
            derby: self
                .derby
                .as_ref()
                .and_then(crate::derby_gateway::DerbyGateway::saved_state),
            chess: self.chess.as_ref().and_then(ChessService::ledger),
            warpstones: Some(self.warp.state()).filter(|s| !s.is_empty()),
            item_bar: Some(self.item_bar.clone()).filter(|b| !b.is_empty()),
            progression_extras,
            sc_wallet: self
                .npc_coin_shop
                .as_ref()
                .and_then(crate::coin_shop::CoinShop::saved_wallet),
            housing: self.housing.as_ref().and_then(|h| h.state()),
            appearance: self.style_cards.saved_look(),
            upgraded_rides: self.mounts.as_ref().map_or_else(BTreeSet::new, |mounts| {
                mounts.saved_upgrades(self.inventory.state())
            }),
            last_spin_day: self.daily_wheel.last_spin_day(),
            wheel_spins: self.daily_wheel.ledger().clone(),
            earned_cards: self.earned_cards.clone(),
            cheats_used: self.cheats_used,
        };
        content_presence::restore_skipped(&mut state, &self.dormant);
        state
    }

    /// Restore the character's rolling-hour fishing cap ledger after a reconnect. This is
    /// host-owned state, deliberately outside `GameplayState` until the save schema is extended.
    pub fn restore_fishing_hours(&mut self, guid: u64, hours: Vec<u64>) -> io::Result<()> {
        self.fishing
            .restore_hour_history(guid, hours)
            .map_err(|error| invalid(error.to_string()))
    }

    pub fn fishing_hour_history(&self, guid: u64) -> Vec<u64> {
        self.fishing.hour_history(guid)
    }

    /// W178: trusted store/event code queues a server-owned claim. No client
    /// request reaches this method or supplies its reward payload.
    pub fn issue_claim(
        &mut self,
        claim_id: u64,
        grant: crate::rewards::RewardGrant,
    ) -> io::Result<()> {
        self.progression_extras.issue_server_grant(claim_id, grant)
    }

    /// W178: award titles only for achievements completed by the existing
    /// achievement engine during this transition.
    pub fn award_achievement_titles(
        &mut self,
        newly_completed: &[String],
        bindings: &[crate::progression_extras::AchievementTitleBinding],
    ) -> io::Result<Vec<Vec<u8>>> {
        self.progression_extras
            .award_completed_achievement_titles(newly_completed, bindings)
    }

    fn recipe_replace_all_packet(&self) -> io::Result<Vec<u8>> {
        let learned: HashSet<u32> = self.learned_recipes.iter().copied().collect();
        let rows = self
            .recipe_catalog
            .wire_rows(&learned, &self.inventory)
            .map_err(invalid)?;
        crate::recipes::encode_recipe_replace_all(&rows).map_err(invalid)
    }

    fn learned_recipe_for_key(&self, key: &str) -> bool {
        self.recipe_catalog
            .by_key(key)
            .and_then(|recipe| recipe.recipe_id)
            .is_some_and(|id| self.learned_recipes.contains(&id))
            // (R) The opening tutorial's synthetic smelting id also unlocks the Copper Bar sample.
            || (key == "miner.copper_bar.sample" && self.learned_recipes.contains(&2002))
    }

    fn recipe_rank(&self, profile_id: i32) -> u8 {
        self.profiles
            .as_ref()
            .and_then(|profiles| profiles.state().experience.get(&profile_id))
            .map_or(1, |_| self.job_level(profile_id) as u8)
    }

    fn available_ingredients(&self) -> Vec<(i32, u32)> {
        let mut available = std::collections::BTreeMap::<i32, u32>::new();
        for item in &self.inventory.state().items {
            if item.rental.is_none() {
                let count = available.entry(item.definition_id).or_default();
                *count = count.saturating_add(item.spendable());
            }
        }
        available.into_iter().collect()
    }

    pub fn reset_session(&mut self) {
        self.harley = None;
        if self.mitch.is_some() {
            self.end_mitch(&mut Outcome::default());
        }
        self.quest_escort = None;
        self.grexan = None;
        self.noggle_flight = None;
        self.pending_chest = None;
        self.forging_tick_ms = None;
        self.type8_tick_ms = None;
        self.quests.reset_session();
        self.field_engaged = false;
        if let Some(mounts) = &mut self.mounts {
            mounts.reset();
        }
        self.pets.reset_session();
        if let Some(opening) = &mut self.opening {
            opening.reset_session();
        }
        if let Some(encounter) = &mut self.encounter {
            encounter.reset_session();
        }
        // A derby match belongs to one connection (R): drop it and restore the job it replaced.
        self.retire_derby_for_reset();
        // W160: a fishing round belongs to one connection. Paid catches are already saved;
        // only the cast in flight is dropped.
        self.fishing.reset_all();
        self.world_challenge.reset();
        if let Some(view) = &mut self.npc_visibility {
            view.set_challenge_giver_hidden(None);
        }
        self.offer_extras.boosts.reset();
    }

    /// L012: saves carry the pre-match pose while a soccer match is active.
    pub fn soccer_return(&self, character: &CharacterState) -> Option<CharacterState> {
        Some(self.soccer.as_ref()?.return_character(character))
    }

    /// L012: a reconnect drops the match (no result, no reward) and returns to that pose.
    pub fn abandon_soccer_for_reconnect(&mut self, c: &CharacterState) -> Option<CharacterState> {
        self.soccer_room = None;
        Some(self.soccer.take()?.return_character(c))
    }

    /// Race clocks belong to one connection. A reconnect returns to the saved
    /// world pose rather than resuming a race against a restarted clock.
    pub fn abandon_kart_for_reconnect(&mut self) -> Option<CharacterState> {
        let kart = self.kart_entry.as_mut()?;
        let previous = kart.previous_job();
        let location = kart.exit();
        if let (Some(job), Some(profiles)) = (previous, self.profiles.as_mut()) {
            // Self data at login carries the job, so the activation reply is not needed.
            let _ = profiles.activate(job);
        }
        location
    }

    /// A save taken inside a battle arena loads with the battle dropped (the
    /// reward was already granted on the win); this is where it started.
    pub fn abandon_battle_for_reconnect(&mut self) -> Option<CharacterState> {
        self.encounter
            .as_mut()
            .and_then(EncounterEngine::take_dropped_return)
    }

    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({"coins": self.inventory.state().coins, "inventory_instances": self.inventory.state().items.len(), "quests":self.quests.state(), "combat":self.combat.state(), "profiles":self.profiles.as_ref().map(Profiles::state),"identity":self.identity_fingerprint,"opening":self.opening.as_ref().map(OpeningEngine::state),"encounter":self.encounter.as_ref().map(EncounterEngine::state),"smelting":self.smelting.as_ref().map(Smelting::state),"forging":self.forging.as_ref().map(Forging::state),"cooking":self.cooking.as_ref().map(Cooking::state),"mining":self.mining.as_ref().map(Type8Engine::state), "mail_sorting":self.mail_sorting.as_ref().map(Type8Engine::state),"harvesting":self.harvesting.as_ref().map(Type8Engine::state)})
    }

    pub fn patch_self(&self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        // The quest span follows inventory in the original self payload. Apply
        // the later splice first so inventory's original offsets stay valid.
        let bytes = match &self.profiles {
            Some(profiles) => profiles.patch_self(bytes)?,
            None => bytes.to_vec(),
        };
        let bytes = match &self.journal {
            Some(journal) => journal.patch_self(&bytes, &self.opening()?.journal_entries())?,
            None => self.quests.patch_self_template(&bytes)?,
        };
        self.inventory.initialization_patch(&bytes)
    }

    pub fn definitions_packet(&self) -> Option<Vec<u8>> {
        self.profiles
            .as_ref()
            .map(|_| self.inventory.definitions_packet())
    }

    pub(crate) fn needs_personal_tick(&self) -> bool {
        self.mitch.is_some() || self.harley.is_some() || self.npc_quests.as_ref().is_some_and(|quests| {
            [3_958_628, 3_958_631].into_iter().any(|id| quests.progress(id)
                .is_some_and(|p| p.status == crate::quest_engine::QuestStatus::Active))
        })
    }

    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// True while a session-local soccer match owns the character.
    pub fn is_soccer_active(&self) -> bool {
        self.soccer.is_some()
    }

    pub fn soccer_score(&self) -> Option<[u32; 2]> {
        self.soccer.as_deref().map(crate::soccer_entry::Session::score)
    }

    pub fn soccer_phase(&self) -> Option<crate::soccer_match::MatchPhase> {
        self.soccer.as_deref().map(crate::soccer_entry::Session::phase)
    }

    /// True while a demolition derby match or its results screen belongs to this session.
    pub fn derby_active(&self) -> bool {
        self.derby
            .as_ref()
            .is_some_and(crate::derby_gateway::DerbyGateway::active)
    }

    pub fn initial_character(
        directory: &Path,
        mut reference: CharacterState,
    ) -> io::Result<CharacterState> {
        if directory.join("opening.json").is_file() {
            let start = cloned(directory, "start", || {
                let encounter = EncounterEngine::load(directory, None)?;
                let world = encounter.world();
                Ok((world.zone_id, world.position, world.rotation))
            })?;
            (reference.zone_id, reference.position, reference.rotation) = start;
        }
        Ok(reference)
    }

    pub fn supports_location(&self, character: &CharacterState) -> bool {
        if self.soccer.is_some() || self.in_minigame_scene(character) {
            return true;
        }
        if let Some(kart) = self.kart_entry.as_ref().filter(|k| k.active()) {
            return kart.supports_location(character);
        }
        self.encounter
            .as_ref()
            .map(|e| e.supports_location(character))
            .unwrap_or(character.zone_id == 0)
    }

    pub fn current_zone(&self) -> Option<ZoneTransition> {
        if let Some(zone) = self.house_zone() {
            return Some(zone);
        }
        // (R) A match, a race or a fishing hole owns its own scene; the public overworld zone
        // must not stand in for it, or other players share its instance.
        let scene = (self.soccer.as_ref().map(|soccer| soccer.scene()))
            .or_else(|| self.kart_entry.as_ref().and_then(|kart| kart.scene()))
            .or_else(|| self.minigame_scene());
        if let Some(scene) = scene {
            return housing::scene_zone(scene);
        }
        self.encounter
            .as_ref()
            .map(|e| e.zone().unwrap_or_else(|| e.world().clone()))
    }

    pub fn patch_gender(&self, template: &[u8], gender: i32) -> io::Result<Vec<u8>> {
        self.inventory.patch_gender(template, gender)
    }

    pub fn initialize_world(
        &mut self,
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        self.bank_target = None;
        if !self.pending_plant_regrowth.is_empty() && let Some(view) = &mut self.npc_visibility {
            view.resume_plants(std::mem::take(&mut self.pending_plant_regrowth), now_ms);
        }
        if let Some(encounter) = &mut self.encounter {
            encounter.set_player_guid(character.guid);
        }
        self.noggle_flight = None;
        self.harley = None;
        // Login catch-up is not a new in-world celebration.
        self.achievement_session.player = None;
        if let Some(replies) = self.housing_loaded().or_else(|| self.minigame_scene_loaded()) {
            return Ok(Outcome {
                replies,
                ..Outcome::default()
            });
        }
        if let Some(soccer) = self.soccer.as_mut() {
            let replies = match &self.soccer_room {
                Some(room) if !room.lost && room.lent.is_some() => soccer.hosted_loaded()?,
                Some(_) => Vec::new(),
                None => soccer.loaded_replies(),
            };
            return Ok(Outcome { replies, ..Outcome::default() });
        }
        if let Some(kart) = self.kart_entry.as_ref().filter(|k| k.active()) {
            return Ok(Outcome {
                replies: kart.loaded()?,
                ..Outcome::default()
            });
        }
        let Some(before) = self.opening.as_ref().map(OpeningEngine::journal_entries) else {
            let mut out = self.initialization(character.position)?;
            self.end_mitch(&mut out);
            self.tick_mitch(character, now_ms, &mut out)?;
            self.tick_harley(character, now_ms, &mut out)?;
            out.replies.extend(self.customization_data());
            self.append_npc_quest_login_sync(&mut out)?;
            self.npc_location_event(character, &mut out)?;
            self.sync_tracked_target(character, &mut out);
            self.append_warp_definitions(character, &mut out);
            self.append_games_lists(&mut out);
            self.append_item_bar(character.guid, now_ms, &mut out)?;
            self.enter_world(character, now_ms, &mut out);
            self.sync_client_objectives(&mut out);
            self.append_achievement_definitions(&mut out);
            self.sync_achievement_at_login(&mut out)?;
            return Ok(out);
        };
        let mut out = Outcome::default();
        // A fresh movie cannot reuse data_sent from a disconnected movie.
        // Keep attempt IDs/completions, cancel without consuming or awarding.
        if let Some(smelting) = &mut self.smelting {
            let cancelled = smelting.cancel();
            out.changed |= cancelled.changed;
            out.replies.extend(cancelled.replies);
        }
        if let Some(cooking) = &mut self.cooking {
            let cancelled = cooking.cancel();
            out.changed |= cancelled.changed;
            out.replies.extend(cancelled.replies);
        }
        if let Some(forging) = &mut self.forging {
            let cancelled = forging.cancel();
            out.changed |= cancelled.changed;
            out.replies.extend(cancelled.replies);
        }
        // (R) Same rule for the Type8 movies: a reconnecting client has no board or tile queue,
        // so an unfinished Mining/Harvesting run (even a paid Won run waiting for results Close)
        // is released here instead of blocking jobs, equipment and interaction forever.
        for engine in [
            &mut self.mining,
            &mut self.harvesting,
            &mut self.mail_sorting,
            &mut self.artifact_hunt,
        ]
        .into_iter()
        .flatten()
        {
            let cancelled = engine.cancel();
            out.changed |= cancelled.changed;
            out.replies.extend(cancelled.replies);
        }
        self.type8_tick_ms = None;
        self.forging_tick_ms = None;
        out.replies
            .extend(self.categories.as_ref().map(ItemCategories::initialization));
        let profile = self.profiles()?.shown();
        out.replies
            .push(self.profiles()?.activation(profile, &self.inventory)?);
        out.replies.extend(self.customization_data());
        out.replies.extend(self.ability_activation_for(profile)?);
        if !self.in_rehearsal() {
            let result = self.opening_mut()?.on_position(character.zone_id, character.position)?;
            self.apply_opening(result, &mut out)?;
            self.opening_equipment_events(&mut out)?;
        }
        let result = self.opening()?.initialization(self.dev_tools);
        self.apply_opening(result, &mut out)?;
        if !self.encounter()?.active() {
            let visible: Vec<_> = self
                .opening()?
                .actors()
                .iter()
                .filter(|a| !self.actor_hidden(a.guid) && !self.opening_twins.contains(&a.guid))
                .cloned()
                .collect();
            let world = self.world.as_ref().ok_or_else(|| unloaded("world"))?;
            out.replies
                .extend(world.initialization(&visible, character.zone_id));
        }
        self.sync_world_stage(&mut out)?;
        self.sync_field_quests(&mut out)?;
        self.sync_player_level(&mut out);
        let mut result = self.encounter_mut()?.on_zone_ready(profile, now_ms)?;
        if !self.in_rehearsal() {
            for (id, required) in [(3958551, 1), (3958563, 4), (3958644, 1)] {
                if self.npc_quests.as_ref().and_then(|q| q.progress(id)).is_some_and(|p| {
                    p.status == crate::quest_engine::QuestStatus::Active
                        && p.counts.iter().take(required).any(|&n| n == 0)
                }) {
                    self.encounter_mut()?.enter_quest_fight(id, now_ms, &mut result);
                }
            }
        }
        self.apply_encounter(result, &mut out)?;
        self.tick_quest_escort(character, now_ms, &mut out)?;
        self.end_mitch(&mut out);
        self.tick_mitch(character, now_ms, &mut out)?;
        self.tick_harley(character, now_ms, &mut out)?;
        self.append_journal_updates(&before, &mut out)?;
        self.append_npc_quest_login_sync(&mut out)?;
        self.npc_location_event(character, &mut out)?;
        self.sync_tracked_target(character, &mut out);
        self.append_warp_definitions(character, &mut out);
        self.append_games_lists(&mut out);
        self.append_item_bar(character.guid, now_ms, &mut out)?;
        self.teach_quest_recipes(&mut out)?;
        out.replies.push(self.recipe_replace_all_packet()?);
        self.enter_world(character, now_ms, &mut out);
        self.sync_client_objectives(&mut out);
        self.append_achievement_definitions(&mut out);
        self.sync_achievement_at_login(&mut out)?;
        Ok(out)
    }

    pub fn on_location(&mut self, character: &CharacterState, now_ms: u64) -> io::Result<Outcome> {
        self.check_bank_reach(character);
        if self.in_rehearsal() || self.blocks(|gates| gates.location) {
            return Ok(Outcome::default());
        }
        let mut out = Outcome::default();
        self.sync_activity_list(&mut out);
        self.achievement_session.player = Some(character.guid);
        self.step_on_noggle_pad(character, now_ms, &mut out);
        self.step_mitch(character, now_ms, &mut out)?;
        self.visit_warpstones(&self.warp_context(character), &mut out);
        self.visit_collection_places(character, &mut out)?;
        // gateway.rs calls this only after movement validation accepted/clamped
        // the pose. Engine checks active objectives indexed by current zone.
        self.npc_location_event(character, &mut out)?;
        self.follow_pet(character, now_ms, &mut out);
        self.note_escort_step(character);
        let Some(before) = self.opening.as_ref().map(OpeningEngine::journal_entries) else {
            let result = self.on_position(character.position, now_ms)?;
            out.changed |= result.changed;
            out.replies.extend(result.replies);
            self.sync_tracked_target(character, &mut out);
            return Ok(out);
        };
        let result = self
            .opening_mut()?
            .on_position(character.zone_id, character.position)?;
        self.apply_opening(result, &mut out)?;
        self.append_journal_updates(&before, &mut out)?;
        self.sync_tracked_target(character, &mut out);
        Ok(out)
    }

    /// The native racing capture registers the kart between Ready13 and
    /// Loaded10. Sending entry after Loaded creates a circular wait.
    pub fn kart_ready_stream(&self) -> io::Result<Option<Vec<Vec<u8>>>> {
        self.kart_entry
            .as_ref()
            .filter(|k| k.active())
            .map(|k| {
                let mut replies = k.initialize()?;
                // Same recovered preload-complete message as the normal Ready
                // stream; the client resets this latch on every scene transition.
                replies.push(vec![38, 0, 26, 0, 0]);
                replies.push(vec![14, 0]);
                Ok(replies)
            })
            .transpose()
    }

    pub fn accepts_kart_loading_application(&self, inner: &[u8]) -> bool {
        // The client asks for the lobby catalogue while a zone loads, on every zone.
        inner == [102, 0, 1, 0]
            || self.garage.is_some() && inner.starts_with(&[139, 0])
            || self.kart_entry.as_ref().is_some_and(|k| k.active())
                && (inner.starts_with(&[33, 0]) || inner.starts_with(&[102, 0]))
    }

    pub fn tick(&mut self, character: &CharacterState, now_ms: u64) -> io::Result<Outcome> {
        let counters_before = self.achievement_counters();
        self.note_achievement_region(character);
        let fishing = self.supervise_fishing(character, now_ms)?;
        let fishing = self.supervise_pirates(fishing, character, now_ms)?;
        let mut out = self.tick_world(character, now_ms)?;
        // A cooldown expiring on the same tick as an event ends must not resurrect a pickup.
        if self.tick_live_events(now_ms, Some((character.zone_id, &mut out)))
            && let Some(view) = self.npc_visibility.as_mut()
        {
            out.replies.extend(view.refresh()?);
        }
        self.tick_snowman(now_ms, &mut out)?;
        self.tick_gathering_nodes(now_ms, &mut out)?;
        self.tick_live_placements(now_ms, &mut out); // world visibility only, never saved
        self.tick_live_coin_edits(now_ms, &mut out); // T525 coin overlay; never saved
        self.tick_consumable_effects(character.guid, now_ms, &mut out);
        self.tick_area(character, now_ms, &mut out);
        out.replies.splice(0..0, fishing.replies);
        out.scene_zoning = fishing.scene_zoning.or(out.scene_zoning.take());
        out.changed |= fishing.changed; // a match's pay on the clock must save now
        self.sync_activity_list(&mut out);
        self.raise_achievement_events(character, &mut out);
        self.settle_achievement_counters(&counters_before, &mut out)?;
        Ok(out)
    }

    fn tick_world(&mut self, character: &CharacterState, now_ms: u64) -> io::Result<Outcome> {
        if let Some(out) = self.hosted_soccer_step(character)? {
            return Ok(out);
        }
        if self.soccer.is_some() {
            let mut staged = self.clone();
            let result = staged.soccer_mut()?.tick(now_ms)?;
            // The match is session-local; periodic clock ticks must not force
            // a character save. Only an adopted reward marks a persisted change.
            let mut out = Outcome {
                replies: result.replies,
                ..Outcome::default()
            };
            if result.settlement_due {
                // Settle on the live bag and profiles, never the entry snapshot:
                // a claim or trade made during the match must survive the payout.
                let live = staged.reward_snapshot();
                let settled = staged.soccer_mut()?.settle(character.guid, &live)?;
                out.replies.extend(settled.replies.iter().cloned());
                if let Some(rewards) = settled.reward_state {
                    staged.adopt_reward_state(rewards, &mut out)?;
                }
                // T259: the settled server result credits FinishMinigame once per match.
                // L932: unless the row's win condition (`max_conceded`) failed.
                if settled.credit {
                    staged.npc_minigame_win(&settled.replies, &mut out)?;
                }
                if settled.finished {
                    // T229: one completed match pays once; `settle` accepts once per match.
                    staged.pay_earned_station_cash(EarnSource::SoccerMatch, &mut out)?;
                }
            }
            *self = staged;
            return Ok(out);
        }
        if self.derby_active() {
            return self.tick_derby(character, now_ms);
        }
        if self.kart_entry.as_ref().is_some_and(|k| k.active()) {
            let mut staged = self.clone();
            let boost = staged.payout_boost();
            let level = staged.active_job_level();
            let kart = staged.kart_entry.as_mut().ok_or_else(|| unloaded("kart"))?;
            let before = kart.state().clone();
            let mut replies = kart.tick(now_ms)?;
            if kart
                .state()
                .race
                .as_ref()
                .is_some_and(|race| race.phase == crate::kart_service::RacePhase::Aborted)
            {
                // Reuse ordinary race return so a timed-out kart cannot strand the player.
                let mut returned =
                    staged.handle_kart_entry(&[], Some("realm exit"), character, now_ms)?;
                replies.append(&mut returned.replies);
                returned.replies = replies;
                *self = staged;
                return Ok(returned);
            }
            let claim = if let Some(profiles) = &mut staged.profiles {
                kart.claim_reward_with_event(
                    &mut staged.inventory,
                    profiles,
                    boost,
                )?
            } else {
                crate::kart_gateway::KartRewardClaim::default()
            };
            let result = claim.result();
            replies.extend(claim.replies);
            // The save decision is the type's: a clock-only racing tick writes nothing.
            let changed = before.changed_for_save(kart.state());
            let mut out = Outcome {
                replies,
                changed,
                ..Default::default()
            };
            if let Some(minigame_id) = claim.minigame_id {
                staged.credit_minigame(
                    minigame_id,
                    result,
                    &mut out,
                )?;
                staged.settle_new_job_level(level, &mut out)?;
                staged.npc_quest_profiles_changed(&mut out)?;
                // T229: the paid finish is the one-shot completion record.
                staged.pay_earned_station_cash(EarnSource::KartRace, &mut out)?;
            }
            *self = staged;
            return Ok(out);
        }
        let mut out = Outcome::default();
        // Any running movie replaces the world tick. Cooking and smelting run on
        // client input alone, so `movie_tick` has nothing due for them.
        if let Some(movie) = self.running_movie() {
            self.movie_tick(movie, character, now_ms, &mut out)?;
            return Ok(out);
        }
        self.sync_field_quests(&mut out)?;
        let held = self
            .encounter
            .as_ref()
            .and_then(|e| e.held_power_up().map(str::to_owned));
        if let Some(encounter) = &mut self.encounter {
            // W158: pickups left in another zone are already gone from the client.
            encounter.enter_zone(character.zone_id);
            let profiles = self.profiles.as_ref().ok_or_else(|| unloaded("profiles"))?;
            encounter.set_player_guid(character.guid);
            let result = encounter.tick(character.position, profiles.active(), now_ms)?;
            self.apply_encounter(result, &mut out)?;
            self.tick_quest_escort(character, now_ms, &mut out)?;
        }
        self.tick_mitch(character, now_ms, &mut out)?;
        self.tick_harley(character, now_ms, &mut out)?;
        self.refresh_power_up_slot(held.as_deref(), &mut out)?;
        self.sync_tracked_target(character, &mut out);
        Ok(out)
    }

    /// Quest-gated overworld enemies follow the player's active NPC quests.
    fn sync_field_quests(&mut self, out: &mut Outcome) -> io::Result<()> {
        let Some(quests) = &self.npc_quests else {
            return Ok(());
        };
        let active: BTreeSet<u32> = quests
            .state()
            .quests
            .iter()
            .filter(|(_, progress)| progress.status == crate::quest_engine::QuestStatus::Active)
            .map(|(id, _)| *id)
            .collect();
        if let Some(encounter) = &mut self.encounter {
            let result = encounter.set_active_quests(&active);
            self.apply_encounter(result, out)?;
        }
        Ok(())
    }

    pub fn handle_in_world(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        if let Some(encounter) = &mut self.encounter {
            encounter.set_player_guid(character.guid);
        }
        let counters_before = self.achievement_counters();
        self.note_achievement_region(character);
        self.offer_extras.boosts.inbound(inner);
        let lesson = self.active_lesson();
        let mut out = if crate::activity_portal::is_play(inner) {
            self.handle_play(inner, character, now_ms)?
        } else {
            self.handle_in_world_inner(inner, character, now_ms)?
        };
        if out.zoning.is_some() || out.scene_zoning.is_some() || out.relocation.is_some() {
            self.end_mitch(&mut out);
        }
        if let Some(quest) = lesson && out.zoning.is_some() && self.active_lesson() != lesson {
            self.clear_training_bar(quest, &mut out)?;
        }
        self.sync_activity_list(&mut out);
        self.sync_tracked_target(character, &mut out);
        self.sync_client_objectives(&mut out);
        self.append_quest_markers(&mut out.replies);
        self.raise_achievement_events(character, &mut out);
        self.settle_achievement_counters(&counters_before, &mut out)?;
        Ok(out)
    }

    /// Tell the client to watch the client-reported goals that just opened: 45/6, 45/10 or
    /// 45/11 once per session, 45/9 when a goal opens again (W175, R; rules in
    /// `quest_engine::ClientObjectives`).
    fn sync_client_objectives(&mut self, out: &mut Outcome) {
        if let Some(engine) = &self.npc_quests {
            out.replies.extend(self.client_objectives.update(engine));
        }
    }

    /// Send the "Take Me There" pin (47/14) when the target of the character's own
    /// selected quest changed: after selecting, progress, a zone change or login (R trigger
    /// rules in `quest_journal::Tracker`). No place known means nothing is sent.
    fn sync_tracked_target(&mut self, character: &CharacterState, out: &mut Outcome) {
        let Some(engine) = &self.npc_quests else {
            return;
        };
        let npc = |id: u64| {
            self.npc_interaction
                .as_ref()
                .and_then(|npcs| npcs.location(id).map(|(_, position)| position))
                .or_else(|| {
                    // A station can be a terrain binding with no regional NPC record.
                    self.clicked_station(id)
                        .filter(|station| station.zone_id == crate::world::OPEN_WORLD_ZONE)
                        .map(|station| station.position)
                })
        };
        let enemy = |kind: u32, starter| self.encounter.as_ref()?.field_enemy_site(kind, starter);
        let poi = |id: u32| engine.poi_location(id);
        let battle = |id: u32| self.encounter.as_ref()?.battle_marker(id);
        let battle_enemy = |kind: u32| self.encounter.as_ref()?.battle_marker_for_enemy(kind);
        let places = crate::quest_journal::Places {
            npc: &npc,
            enemy: &enemy,
            poi: &poi,
            battle: &battle,
            battle_enemy: &battle_enemy,
        };
        let selected = engine.state().selected_quest_id;
        let open = selected.map_or_else(Vec::new, |id| engine.current_objectives(id));
        let mut wanted = crate::quest_journal::tracked_pin(selected, &open, character.zone_id, &places);
        self.pin_harley(&mut wanted);
        if let Some(pin) = &mut wanted && pin.quest_id == 3_958_628
            && self.mitch_needs_disguise() && let Some(position) = npc(mitch::MITCH)
        {
            pin.guid = mitch::MITCH;
            pin.position = position;
        }
        out.replies.extend(self.tracked_pin.update(wanted));
    }

    fn handle_in_world_inner(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        if let Some(out) = self.handle_effect_strip(inner, character.guid)? {
            return Ok(out);
        }
        if let Some(out) = self.event_command(inner, character.guid)? {
            return Ok(out);
        }
        if let Some(out) = self.admin_move_request(inner, character.guid)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_progression_extras(inner, character.guid)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_card_game(inner, character, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_open_world_games(inner, character, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_chess(inner, character, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_checkers(inner, character.guid, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_table_games(inner, character.guid, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_pirates(inner, now_ms)? {
            return Ok(out);
        }
        if self.chess.as_ref().is_some_and(ChessService::is_active)
            && (inner.starts_with(&[26, 0, 8, 0]) || inner.starts_with(&[26, 0, 10, 0]))
        {
            return Ok(Outcome {
                replies: vec![chat::system("Finish the chess game before interacting.")],
                ..Outcome::default()
            });
        }
        if let Some(out) = self.handle_housing(inner, character)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_mounts(inner, character, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_matchmaking(inner)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_soccer(inner, character, now_ms)? {
            return Ok(out);
        }
        if let Some(out) = self.handle_pets(inner, character, now_ms)? {
            return Ok(out);
        }
        // 98/1 "Take Me There" path request (W164).
        if let Some(answer) = self.pathing.answer(
            inner,
            character.zone_id,
            character.position,
            self.terrain.as_deref(),
            self.road_graph.as_deref(),
            now_ms,
        ) {
            return Ok(Outcome {
                replies: answer.into_iter().collect(),
                ..Outcome::default()
            });
        }
        if self.derby_active() {
            if let Some(out) = self.derby_reload_command(inner, character, now_ms)? {
                return Ok(out);
            }
            let mut staged = self.clone();
            let out = staged.handle_derby(inner, character, now_ms)?;
            *self = staged;
            return Ok(out);
        }
        if let Some(active) = self.kart_entry.as_ref().map(|kart| kart.active()) {
            let command = chat::request(inner, character.guid)?;
            let start = command
                .as_deref()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("realm race"));
            if active || (start && self.dev_tools) {
                let mut staged = self.clone();
                let out = staged.handle_kart_entry(inner, command.as_deref(), character, now_ms)?;
                *self = staged;
                return Ok(out);
            }
        }
        if !self.fishing.is_empty() {
            if let Some(out) = self.handle_fishing(inner, character, now_ms)? {
                return Ok(out);
            }
        }
        if let Some(encounter) = &self.encounter {
            if let Some(action) = encounter.shared_action(inner, character)? {
                return Ok(Outcome {
                    shared_field: Some(action),
                    ..Default::default()
                });
            }
        }
        // ORIGINAL request: opcode102/sub1 has no payload. The client's lobby option tables stay
        // empty without this catalogue, so every player gets it; it changes no state.
        if let (true, Some(reply)) = (inner == [102, 0, 1, 0], &self.kart_lobby_reply) {
            return Ok(Outcome {
                replies: vec![reply.to_vec()],
                ..Outcome::default()
            });
        }
        if let Some(outcome) = self.handle_activity_portal(inner, character, now_ms)? {
            return Ok(outcome);
        }
        if let Some(outcome) = self.handle_warp(inner, character, now_ms)? {
            return Ok(outcome);
        }
        if let Some(outcome) = self.handle_gathering_node(inner, character, now_ms)? {
            return Ok(outcome);
        }
        if let Some(outcome) = self.handle_collection_coin(inner, character)? {
            return Ok(outcome);
        }
        if let Some(outcome) = self.handle_npc_packet(inner, character, now_ms)? {
            return Ok(outcome);
        }
        let Some(before) = self.opening.as_ref().map(OpeningEngine::journal_entries) else {
            if let Some(result) = self.handle_item_bar(inner, character, now_ms, None)? {
                return Ok(result);
            }
            if let Some(result) = self.developer_chat(inner, character, now_ms)? {
                return Ok(result);
            }
            return self.handle(inner, character.guid, character.position, now_ms);
        };
        let accepted = |g: &Self, id: u32| {
            let stage = g.opening.as_ref().and_then(|o| o.state().stages.get(&id));
            stage.is_some_and(|s| s.accepted)
        };
        let mut staged = self.clone();
        let accepted_before: Vec<_> = [910004, 910006, 910013, 910015]
            .into_iter()
            .filter(|id| accepted(&staged, *id))
            .collect();
        let mut out = staged.handle_opening_inner(inner, character, now_ms)?;
        if staged.forging.is_some() {
            for id in [910006, 910015] {
                if !accepted_before.contains(&id) && accepted(&staged, id) {
                    let forging = staged.forging.as_ref().ok_or_else(|| unloaded("forging"))?;
                    let mut supplies = forging.opening_requirements().to_vec();
                    if id == 910015 {
                        // The reinforcement step first requires smelting.
                        // Give its inputs, rather than free bars that would
                        // bypass that native movie. This repeat grant is local.
                        supplies.retain(|(definition, _)| *definition != 21785);
                        supplies.extend(
                            staged
                                .smelting
                                .as_ref()
                                .ok_or_else(|| invalid("reinforcement requires smelting content"))?
                                .opening_requirements()
                                .iter()
                                .copied(),
                        );
                    }
                    staged.grant_reward(0, &supplies, &mut out)?;
                }
            }
        }
        if staged.cooking.is_some() {
            for id in [910004, 910013] {
                if !accepted_before.contains(&id) && accepted(&staged, id) {
                    // Explicit local bounded supplies for each untouched Chef
                    // step. Harvested leaf/fruit are earned through counted goals.
                    staged.grant_reward(0, &[(2862, 4), (2900, 4)], &mut out)?;
                    out.replies.push(chat::system(
                        "Mae supplies Bat Meat and Spice for this recipe.",
                    ));
                }
            }
        }
        staged.refresh_opening_pickups(self, character.zone_id, &mut out)?;
        staged.append_journal_updates(&before, &mut out)?;
        *self = staged;
        Ok(out)
    }

    /// W178: title list/select and claim list/apply/definition requests. Claim
    /// rewards are server-owned; request ids only choose queued rows.
    fn handle_progression_extras(&mut self, inner: &[u8], guid: u64) -> io::Result<Option<Outcome>> {
        if let Some(answer) = self.title_command(inner, guid)? {
            return match answer {
                Ok(id) => {
                    let select = crate::progression_extras::title_select_request(id);
                    let mut out = self.handle_progression_extras(&select, guid)?.unwrap_or_default();
                    out.replies.push(chat::system(&self.worn_title_line()));
                    Ok(Some(out))
                }
                Err(line) => Ok(Some(Outcome { replies: vec![chat::system(&line)], ..Outcome::default() })),
            };
        }
        if let Some((reply, entered)) = crate::guilds::refuse_name_request(inner) {
            self.name_window = true;
            let line = entered.then(|| chat::system(NO_NAMES_SOLD));
            let replies = std::iter::once(reply).chain(line).collect();
            return Ok(Some(Outcome { replies, ..Outcome::default() }));
        }
        if !inner.starts_with(&[108, 0]) && !inner.starts_with(&[152, 0]) {
            return Ok(None);
        }
        let capacity = self.reward_bag_capacity();
        let rewards = RewardState::new(self.inventory.clone(), self.reward_profiles(), capacity)
            .with_boost(self.payout_boost())
            .with_curves(self.reward_curves());
        let mut staged = self.progression_extras.clone();
        let change = staged.handle(inner, &rewards, &self.achievement_bindings)?;
        if !change.handled {
            return Ok(None);
        }
        let mut out = Outcome {
            replies: change.replies,
            changed: change.changed,
            ..Outcome::default()
        };
        if staged.titles().active() != self.progression_extras.titles().active() {
            let update = staged.titles().actor_update(guid);
            out.nearby.push(update.clone());
            out.replies.push(update);
        }
        if let Some(next) = change.reward_state {
            let before = self.inventory.state().clone();
            let next_profiles = if let Some(profiles) = &self.profiles
                && next.profiles != *profiles.state()
            {
                let directory = self
                    .profile_content_directory
                    .as_deref()
                    .ok_or_else(|| invalid("claim XP needs profile content"))?;
                Some(Profiles::adopt(&self.profiles, directory, next.profiles)?)
            } else {
                None
            };
            // Commit the claim ledger before adopting the bag/wallet snapshot.
            self.progression_extras = staged;
            self.inventory = next.inventory;
            if let Some(profiles) = next_profiles {
                let level = self.active_job_level();
                self.profiles = Some(profiles);
                self.settle_new_job_level(level, &mut out)?;
                self.npc_quest_profiles_changed(&mut out)?;
            }
            self.npc_inventory_events(&before, &mut out)?;
        } else {
            self.progression_extras = staged;
        }
        Ok(Some(out))
    }

    /// W171: hide paid nodes once their run closed, bring back grown-back ones. A change marks
    /// the state changed so the staged clone (which holds the node timers) is kept.
    fn tick_gathering_nodes(&mut self, now_ms: u64, out: &mut Outcome) -> io::Result<()> {
        let busy = self.activity_busy();
        let Some(visibility) = self.npc_visibility.as_mut() else {
            return Ok(());
        };
        let spent = self.encounter.as_ref()
            .and_then(|e| e.state().active.as_ref())
            .map(|run| &run.material_nodes);
        let released = self.npc_quests.as_ref().map_or(&[][..], |q| q.state().rescues.as_slice());
        let job = self.profiles.as_ref().map(Profiles::active);
        let changes = self.gathering_nodes.as_mut()
            .map(|nodes| {
                nodes.set_job(job);
                nodes.sync_with_spent(now_ms, busy, spent, released)
            })
            .unwrap_or_default();
        if !visibility.regrow_plants(now_ms) && changes.is_empty() {
            return Ok(());
        }
        apply_node_changes(visibility, changes);
        out.replies.extend(visibility.refresh()?);
        out.changed = true;
        Ok(())
    }

    /// W171 (R): the ordinary way into mining and harvesting. A click (26/8) on one of this
    /// player's node actors starts the node's Type8 game through [`Self::begin_gather`] on a
    /// staged copy, so a refusal changes nothing. Anything that is not a node falls through to
    /// the NPC menu path.
    fn handle_gathering_node(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        use crate::harvest_nodes::{Visitor, payout_fits};
        let (true, Some(target)) = (inner.starts_with(&[26, 0, 8, 0]), le::u64(inner, 4)) else {
            return Ok(None);
        };
        // T524: a sparkling collection node grants an item instead of starting a run. Its
        // handler lives in the pickup module with the shared collection ledger.
        if self
            .gathering_nodes
            .as_ref()
            .is_some_and(|nodes| nodes.is_collect(target))
        {
            npc_interaction::decode_npc_interact_26_8(inner)
                .map_err(|_| invalid("invalid node interaction request"))?;
            return self
                .handle_collection_node(character, target, now_ms)
                .map(Some);
        }
        if let Some(outcome) = self.pick_up_quest_node(
            quest_pickups::NodeAction::Interact(inner), character, target, now_ms,
        )? {
            return Ok(Some(outcome));
        }
        let Some(nodes) = self.gathering_nodes.as_ref().filter(|n| n.is_node(target)) else {
            return Ok(None);
        };
        npc_interaction::decode_npc_interact_26_8(inner)
            .map_err(|_| invalid("invalid node interaction request"))?;
        let mut out = Outcome::default();
        let Some(profiles) = self.profiles.as_ref() else {
            return Ok(None);
        };
        let visitor = Visitor {
            zone: character.zone_id,
            position: character.position,
            busy: self.activity_busy(),
            unlocked_jobs: &profiles.state().unlocked,
        };
        let gather = match nodes.admit(target, &visitor) {
            Ok(gather) => gather,
            Err(denied) => {
                out.replies.push(chat::system(&denied.message()));
                return Ok(Some(out));
            }
        };
        let game = nodes.game_id(target);
        // P-quest-games: a vein's row asks its ore's rank, as the Games window row does
        // (`portal_games`). The rich veins (92-100) start only from their nodes, so this is their
        // one rank gate; the file's own game (no row named) asks none.
        if game.is_some_and(|game| self.job_level(gather.job()) < gather.rank_floor(game)) {
            out.replies.push(chat::system(&gather.rank_refusal(game.unwrap_or(0))));
            return Ok(Some(out));
        }
        let Some(spec) = self.type8(gather).and_then(|e| e.spec_for(game)) else {
            out.replies
                .push(chat::system("Gathering is not available in this campaign."));
            return Ok(Some(out));
        };
        if !payout_fits(&self.inventory, spec) {
            out.replies.push(chat::system(
                "Your bag is full. Make room before gathering.",
            ));
            return Ok(Some(out));
        }
        let mut staged = self.clone();
        if let Some(nodes) = staged.gathering_nodes.as_mut() {
            nodes.begin(target);
        }
        // L936: the node switches the player into its job before the run's reward snapshot.
        staged.begin_gather_in_job(gather, game, character.guid, now_ms, &mut out)?;
        if out.changed {
            *self = staged;
        }
        Ok(Some(out))
    }

    /// W160: a packet while a fishing round exists. Hostile or out-of-order frames change
    /// nothing and never end the connection; only a paid catch changes saved state.
    fn handle_fishing(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        let profiles = self.reward_profiles();
        let change =
            match self
                .fishing
                .route(character.guid, inner, now_ms, &self.inventory, &profiles)
            {
                Ok(Some(change)) => change,
                Ok(None) => return Ok(None),
                Err(error) => {
                    npc_event(serde_json::json!({
                        "event": "fishing_refused",
                        "reason": error.to_string()
                    }));
                    return Ok(Some(Outcome::default()));
                }
            };
        // Collect is derived from the adopted inventory diff below. The
        // service's own CollectItem is intentionally skipped to avoid counting
        // the catch twice; its minigame completion has no other source.
        let minigame_events: Vec<_> = if change.paid {
            change
                .quest_events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        crate::quest_engine::QuestEvent::FinishMinigame { .. }
                    )
                })
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let mut out = Outcome {
            replies: change.replies,
            ..Outcome::default()
        };
        out.replies
            .extend(change.notices.iter().map(|line| chat::system(line)));
        if change.paid {
            // The service paid on its staged copy of the player's inventory and profiles;
            // adopt it, then let the inventory diff raise the collect event.
            if let Some(next) = self.fishing.reward_state(character.guid).cloned() {
                self.adopt_reward_state(next, &mut out)?;
                // A level-up unlocks fish and refreshes the client's Fish Finder.
                let level = self.job_level(crate::fishing_service::FISHERMAN_PROFILE);
                if let Ok(update) = self.fishing.update_fisherman_level(character.guid, level) {
                    out.replies.extend(update.replies);
                }
            }
            // With the pay, not after the display: a new cast or leaving cuts that short.
            if let Some(caught) = change.caught {
                self.record_catch(caught, character.guid, &mut out)?;
            }
        }
        for event in minigame_events {
            self.npc_quest_event(event, &mut out)?;
        }
        self.leave_fishing_hole(&mut out)?;
        Ok(Some(out))
    }

    fn handle_kart_entry(
        &mut self,
        inner: &[u8],
        command: Option<&str>,
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        let boost = self.payout_boost();
        let level = self.active_job_level();
        let kart = self.kart_entry.as_mut().ok_or_else(|| unloaded("kart"))?;
        if !kart.active() {
            if self.activity_busy() {
                out.replies.push(chat::system(
                    crate::kart_gateway::EntryDenied::Busy.message(),
                ));
                return Ok(out);
            }
            return self.begin_kart_race(character);
        }
        // T392: the client's mid-race quit (41/109) is answered with 41/121, then the same exit.
        // So is a start window closed before Go.
        let quit = kart.quit_reply(inner)?.or_else(|| kart.close_offer(inner));
        let exit = command.is_some_and(|c| c.trim().eq_ignore_ascii_case("realm exit"))
            || inner == [26, 0, 42, 0]
            || quit.is_some()
            || kart.accepts_close(inner)?;
        if exit {
            out.replies.extend(quit);
            let previous_job = kart.previous_job();
            let return_location = kart.exit().ok_or_else(|| invalid("no kart race"))?;
            self.leave_activity_job(previous_job, character.guid, &mut out)?;
            // Captured return frame44446 clears racing bit10 (0x401 ->1).
            out.replies
                .push(crate::kart_gateway::player_status(return_location.guid, 1));
            out.scene_zoning = Some(self.world_zoning(&return_location)?);
            out.changed = true;
            return Ok(out);
        }
        if inner.starts_with(&[33, 0]) || inner.starts_with(&[41, 0, 108, 0]) {
            let before = kart.state().clone();
            out.replies = kart.handle(inner, now_ms)?;
            let mut minigame = None;
            if let Some(profiles) = &mut self.profiles {
                let claim = kart.claim_reward_with_event(
                    &mut self.inventory,
                    profiles,
                    boost,
                )?;
                minigame = claim.minigame_id.map(|id| (id, claim.result()));
                out.replies.extend(claim.replies);
            }
            out.changed = before.changed_for_save(kart.state());
            if let Some((minigame_id, result)) = minigame {
                self.credit_minigame(minigame_id, result, &mut out)?;
                self.settle_new_job_level(level, &mut out)?;
                self.npc_quest_profiles_changed(&mut out)?;
                // T229: the paid finish is the one-shot completion record.
                self.pay_earned_station_cash(EarnSource::KartRace, &mut out)?;
            }
            return Ok(out);
        }
        if inner == [102, 0, 1, 0] {
            if let Some(reply) = &self.kart_lobby_reply {
                out.replies.push(reply.to_vec());
            }
            return Ok(out);
        }
        if inner.starts_with(&[26, 0, 13, 0]) || inner.starts_with(&[42, 0]) || command.is_some() {
            out.replies.push(chat::system(
                "Exit the race before changing jobs or starting another activity.",
            ));
        }
        Ok(out)
    }

    /// Developer-only `realm goto`. Returns whether the command was a `goto`.
    /// The relocation itself moves the position and refused states leave every
    /// gameplay counter untouched.
    /// Every actor the developer tools know in the character's zone (opening
    /// actors, visible NPCs, field enemies, battle markers, arena enemies).
    pub fn known_actors(&self, character: &CharacterState) -> Vec<dev_teleport::Target> {
        let mut targets: Vec<_> = self
            .opening
            .as_ref()
            .map(|o| o.actors().iter().map(dev_teleport::Target::from).collect())
            .unwrap_or_default();
        if let Some(visibility) = &self.npc_visibility {
            targets.extend(visibility.teleport_targets(character.zone_id));
        }
        if let Some(encounter) = &self.encounter {
            targets.extend(encounter.field_teleport_targets());
        }
        // (R) Runtime GUID owns identity; keep the opening descriptor first if
        // both indexes include the same actor.
        let mut seen = HashSet::new();
        targets.retain(|target| seen.insert(target.guid) && target.zone_id == character.zone_id);
        targets
    }

    /// Developer cheat console (Studio toolkit). Returns whether `command`
    /// was one of these: place, unplace, placements, mark, unmark, marks,
    /// reload, level, heal, god, give, coins, battle, win, duel, sim, fightlog.
    fn developer_cheat(
        &mut self,
        command: &str,
        raw: &str,
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        let words: Vec<&str> = command.split_whitespace().collect();
        let raw_words: Vec<&str> = raw.split_whitespace().collect();
        let say = |out: &mut Outcome, text: String| out.replies.push(chat::system(&text));
        match words.as_slice() {
            ["mark", name @ ..] if !name.is_empty() => {
                let name = name.join(" ");
                let mut marks = self.load_marks();
                marks.retain(|m| m.name != name);
                let p = character.position;
                marks.push(Mark {
                    name: name.clone(),
                    zone: character.zone_id,
                    position: p,
                    extra: serde_json::Map::new(),
                });
                marks.sort_by(|a, b| a.name.cmp(&b.name));
                let text = match self.save_marks(marks) {
                    Ok(()) => format!(
                        "Marked {name}: zone {}, x {:.1}, y {:.2}, z {:.1}. realm goto mark {name} returns here.",
                        character.zone_id, p[0], p[1], p[2]
                    ),
                    Err(error) => format!("Could not save the mark: {error}."),
                };
                say(out, text);
            }
            ["unmark", name @ ..] if !name.is_empty() => {
                let name = name.join(" ");
                let mut marks = self.load_marks();
                let before = marks.len();
                marks.retain(|m| m.name != name);
                let text = if marks.len() == before {
                    format!("No mark named {name}.")
                } else {
                    match self.save_marks(marks) {
                        Ok(()) => format!("Removed mark {name}."),
                        Err(error) => format!("Could not save the marks: {error}."),
                    }
                };
                say(out, text);
            }
            ["place", model, rest @ ..] => {
                let raw_rest = raw_words.get(2..).unwrap_or_default();
                let text = self.place_npc(model, rest, raw_rest, character, out)?;
                say(out, text);
            }
            ["unplace", which] => {
                let text = self.unplace_npc(which, character, out)?;
                say(out, text);
            }
            ["placements"] => say(out, self.placements_listing(character)),
            ["coin", rest @ ..] => {
                let text = self.realm_coin(rest, character, now_ms, out)?;
                say(out, text);
            }
            ["text", ..] if raw_words.len() > 1 => {
                let literal = raw_words[1..].join(" ");
                let mut pool = crate::world_text::TextPool::load(&self.live_dir())?;
                let text = match pool.add(&literal, None, self.stock_text.as_deref()) {
                    Ok(id) => format!(
                        "Text {id}: \"{literal}\". Use the id in quests and NPC names; players see it after their client restarts with the rebuilt locale."
                    ),
                    Err(error) => format!("Text not saved: {error}."),
                };
                say(out, text);
            }
            ["texts"] => {
                let pool = crate::world_text::TextPool::load(&self.live_dir())?;
                let recent: Vec<String> = pool
                    .entries
                    .iter()
                    .rev()
                    .take(8)
                    .map(|e| format!("{} \"{}\"", e.id, e.text))
                    .collect();
                let text = if recent.is_empty() {
                    "No authored text yet; realm text <words> adds some.".to_owned()
                } else {
                    format!(
                        "{} texts, newest: {}.",
                        pool.entries.len(),
                        recent.join("; ")
                    )
                };
                say(out, text);
            }
            ["marks"] => {
                let marks = self.load_marks();
                let text = if marks.is_empty() {
                    "No marks yet; realm mark <name> saves where you stand.".to_owned()
                } else {
                    let list: Vec<String> = marks
                        .iter()
                        .map(|m| {
                            format!(
                                "{} (zone {}, {:.0}, {:.0})",
                                m.name, m.zone, m.position[0], m.position[2]
                            )
                        })
                        .collect();
                    format!("Marks: {}.", list.join("; "))
                };
                say(out, text);
            }
            ["event", rest @ ..] => self.realm_event(rest, out)?,
            ["reload", rest @ ..] => {
                let what = rest.first().copied().unwrap_or("all");
                let text = match self.reload_content(what, out) {
                    Ok(done) => format!("Reloaded: {done}."),
                    Err(error) => format!("Reload failed: {error}. Nothing changed."),
                };
                say(out, text);
            }
            ["level", n] => self.developer_level(n, out)?,
            ["heal"] => {
                if let Some(encounter) = self.encounter.as_mut() {
                    out.replies.extend(encounter.heal_full());
                }
                say(out, "Health and energy restored.".into());
            }
            ["god"] => {
                let on = self.encounter.as_mut().is_some_and(|e| e.toggle_god());
                say(out, format!("God mode {}.", if on { "on" } else { "off" }));
            }
            ["give", item, rest @ ..] => return self.realm_give(item, rest, now_ms, out),
            ["code", ..] => return self.realm_code(&raw_words, out),
            ["sc", n] => return self.realm_sc(n, out),
            ["coins", n] => {
                let Ok(coins) = n.parse::<u32>() else {
                    say(out, "Usage: realm coins <amount>".into());
                    return Ok(true);
                };
                let coins = coins.min(1_000_000);
                let line = match self.grant_reward(coins, &[], out) {
                    Ok(()) => format!("Gave {coins} coins."),
                    Err(error) => format!("Could not give coins: {error}"),
                };
                say(out, line);
            }
            ["battle", id] => {
                let Ok(battle) = id.parse::<u32>() else {
                    say(out, "Usage: realm battle <battle id>".into());
                    return Ok(true);
                };
                match self.begin_field_battle(battle, character, out)? {
                    field_battle::BattleStart::Started => {}
                    field_battle::BattleStart::Unavailable => {
                        say(out, field_battle::UNAVAILABLE_BATTLE_PRIZE.into())
                    }
                    field_battle::BattleStart::Closed(line) => say(out, line),
                    field_battle::BattleStart::Refused(error) => {
                        say(out, format!("Cannot start battle {battle}: {error}"));
                    }
                }
            }
            ["rehearsal", args @ ..] => self.developer_rehearsal(args, character, out),
            ["win"] => self.developer_win(now_ms, out)?,
            ["pirates", rest @ ..] => self.developer_pirates(rest, character, out)?,
            ["area", rest @ ..] => self.developer_area(rest, character, out)?,
            ["garage"] => self.begin_garage(character, out)?,
            ["duel", rest @ ..] => {
                let id = match rest {
                    [id] => id.parse::<u32>().ok().filter(|id| *id > 0),
                    _ => None,
                };
                let text = match id {
                    Some(id) => self.credit_card_duel(id, out)?,
                    None => "Usage: realm duel <minigame_id>".to_owned(),
                };
                say(out, text);
            }
            ["sim", rest @ ..] => self.developer_sim(rest, character, out)?,
            ["fightlog"] => self.developer_fightlog(out),
            _ => return Ok(false),
        }
        Ok(true)
    }
    pub fn game_clock(&self) -> crate::game_clock::GameClock {
        self.game_clock
    }
    /// The authored content directory (Studio content editor).
    pub fn content_dir(&self) -> &Path {
        &self.content_dir
    }

    /// Developer fight log of the current or last fight (Studio).
    pub fn fight_log(&self) -> Vec<crate::encounter::FightEvent> {
        self.encounter
            .as_ref()
            .map(|e| e.fight_log().to_vec())
            .unwrap_or_default()
    }

    /// `realm here`: where the character stands and what is near.
    fn developer_here(&self, character: &CharacterState) -> String {
        let p = character.position;
        let mut near: Vec<_> = self
            .known_actors(character)
            .into_iter()
            .map(|t| {
                let d = ((t.position[0] - p[0]).powi(2) + (t.position[2] - p[2]).powi(2)).sqrt();
                (d, t)
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut text = format!(
            "Zone {} at x {:.1}, y {:.2}, z {:.1}.",
            character.zone_id, p[0], p[1], p[2]
        );
        if let Some(ground) = self.ground_height(character.zone_id, p[0], p[2]) {
            text.push_str(&format!(" Ground {ground:.2} ({:+.2} m).", p[1] - ground));
        }
        for (d, t) in near.iter().take(5) {
            text.push_str(&format!(" {} ({:.0} m, {});", t.name, d, t.kind));
        }
        text
    }

    fn developer_teleport(
        &mut self,
        command: &str,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        let argument = command
            .strip_prefix("goto")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map(str::trim);
        if let Some(target) = argument.and_then(|a| self.goto_place(a, character)) {
            match target {
                Ok((position, reply)) => {
                    let relocation = dev_teleport::Relocation {
                        position,
                        rotation: character.rotation,
                    };
                    self.relocate(relocation, reply, character, out)?;
                }
                Err(text) => out.replies.push(chat::system(&text)),
            }
            return Ok(true);
        }
        let targets = self.known_actors(character);
        let Some(result) = dev_teleport::handle(command, &targets, character) else {
            return Ok(false);
        };
        match result {
            dev_teleport::Command::Reply(text) => out.replies.push(chat::system(&text)),
            dev_teleport::Command::Relocate { reply, relocation } => {
                let relocation = relocation.on_ground(self.terrain.as_deref(), character.zone_id);
                self.relocate(relocation, reply, character, out)?;
            }
        }
        Ok(true)
    }

    fn relocate(
        &mut self,
        relocation: dev_teleport::Relocation,
        reply: String,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if let Some(reason) = self.relocation_block() {
            out.replies.push(chat::system(&reason));
            return Ok(());
        }
        self.apply_relocation(relocation, character, out)?;
        out.replies.push(chat::system(&reply));
        Ok(())
    }

    /// Moves the staged character in the zone; the gateway owns the 38/12 packet and the save.
    fn apply_relocation(
        &mut self,
        relocation: dev_teleport::Relocation,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        self.bank_target = None;
        if let Some(opening) = self.opening.as_mut() {
            opening.set_location_without_events(character.zone_id, relocation.position)?;
        }
        if let Some(visibility) = &mut self.npc_visibility {
            out.replies
                .extend(visibility.update(character.zone_id, relocation.position)?);
        }
        self.end_mitch(out);
        out.relocation = Some(relocation);
        Ok(())
    }

    fn warp_context(&self, character: &CharacterState) -> piece_077::TravelContext {
        piece_077::TravelContext {
            guid: character.guid,
            zone_id: character.zone_id,
            position: character.position,
            rotation: character.rotation,
            blocked: self.warp_blocker(),
        }
    }

    /// L039: `c` at the nearest warpstone when its saved pose is off the map or deep under the
    /// terrain (`WarpRegistry::recover_login_pose`); `None` when no terrain is loaded for the zone.
    pub fn recover_login_pose(&self, c: &CharacterState) -> Option<(CharacterState, &'static str)> {
        if self.zone_rescued {
            return Some((c.clone(), "unclaimed_zone"));
        }
        let grid = self.terrain.as_ref()?.grid(c.zone_id)?;
        let (ctx, ground) = (self.warp_context(c), |x, z| grid.height_at(x, z));
        let (to, reason) = self.warp.recover_login_pose(&ctx, &ground)?;
        let mut moved = c.clone();
        (moved.position, moved.rotation) = (to.position, to.rotation);
        Some((moved, reason))
    }

    /// (R) Warpstones never interrupt a fight, a knockout or a running
    /// crafting/gathering movie; those states own the character.
    fn warp_blocker(&self) -> Option<piece_077::Blocker> {
        if self
            .encounter
            .as_ref()
            .is_some_and(|e| e.state().player_health == 0)
        {
            return Some(piece_077::Blocker::KnockedOut);
        }
        if self.encounter.as_ref().is_some_and(EncounterEngine::active) {
            return Some(piece_077::Blocker::Encounter);
        }
        let busy = self.blocks(|gates| gates.warp);
        busy.then_some(piece_077::Blocker::Busy)
    }

    /// While a soccer match owns the character, family-76 input and the shared
    /// lifecycle controls are consumed here. Unknown families still pass
    /// through; job/equipment changes are refused with a chat line.
    fn handle_soccer(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        let Some(soccer) = self.soccer.as_mut() else {
            return Ok(None);
        };
        if inner.starts_with(&[76, 0]) {
            let replies = match &mut self.soccer_room {
                Some(room) if room.lent.is_some() && !room.lost && character.guid == soccer.human => {
                    soccer.play_hosted(inner, now_ms, &mut room.relay)?
                }
                Some(_) => Vec::new(),
                None => soccer.handle_client(character.guid, inner, now_ms)?,
            };
            return Ok(Some(Outcome {
                replies,
                ..Outcome::default()
            }));
        }
        if inner.starts_with(&[39, 0])
            || inner.starts_with(&[41, 0, 109, 0])
            || inner.starts_with(&[26, 0, 42, 0])
        {
            if self.soccer_room.as_ref().is_some_and(|room| room.entering || room.lost || room.lent.is_none()) {
                return Ok(Some(Outcome::default()));
            }
            let result = soccer.handle_lifecycle(character.guid, inner, now_ms)?;
            let mut out = Outcome {
                replies: result.replies,
                ..Outcome::default()
            };
            if matches!(
                result.state,
                Some(crate::minigame::RunState::Cancelled)
                    | Some(crate::minigame::RunState::Closed)
            ) {
                self.exit_soccer(character, &mut out)?;
            }
            return Ok(Some(out));
        }
        if inner.starts_with(&[26, 0, 13, 0])
            || inner.starts_with(&[42, 0])
            || inner.starts_with(&[36, 0, 10, 0])
        {
            return Ok(Some(Outcome {
                replies: vec![chat::system(
                    "Finish the soccer match before changing jobs or using equipment.",
                )],
                ..Outcome::default()
            }));
        }
        Ok(None)
    }

    /// Return to the pre-match world after a leave or results Close, by the shared world return
    /// (the saved position and the op31 frame always agree).
    fn exit_soccer(&mut self, character: &CharacterState, out: &mut Outcome) -> io::Result<()> {
        let Some(session) = self.soccer.take() else {
            return Ok(());
        };
        if self.soccer_room.is_some() {
            self.leave_activity_job(None, character.guid, out)?;
        }
        if self.encounter.is_none() {
            return Ok(());
        }
        out.scene_zoning = Some(self.world_zoning(&session.return_character(character))?);
        out.changed = true;
        Ok(())
    }

    /// W150 (R): 167/1/4 re-sends the list; 167/1/2 Play starts the published battle through the
    /// same `begin()` as the battle start screen's Go. Unknown ids, a busy player, a non-combat
    /// job or a low level get a chat line and change nothing; only the battle itself awards.
    fn handle_activity_portal(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        use crate::activity_portal::Request;
        let Some(request) = crate::activity_portal::parse(inner)? else {
            return Ok(None);
        };
        let mut out = Outcome::default();
        match request {
            Request::Refresh => {
                // (R) Amplification bound: the client asks on job-level and
                // membership changes, never in a burst.
                if self
                    .portal_refreshed_ms
                    .is_none_or(|last| now_ms >= last.saturating_add(PORTAL_REFRESH_MS))
                {
                    self.portal_refreshed_ms = Some(now_ms);
                    self.append_activity_list(&mut out);
                }
            }
            Request::Play { activity } => {
                // A missing battle engine keeps the old Busy answer for battle
                // rows; chess rows never need it.
                let missing_battle = matches!(
                    self.activities.kind(activity),
                    Some(crate::activity_portal::Kind::Battle)
                ) && self.encounter.is_none();
                let busy = self.warp_blocker().is_some() || missing_battle;
                match self
                    .activities
                    .admit(activity, self.activity_viewer(), busy)
                    .map(|a| (a.id, a.kind))
                {
                    Err(refusal) => out.replies.push(chat::system(&refusal.message())),
                    Ok((_, crate::activity_portal::Kind::Chess { row_id })) => {
                        self.begin_chess(row_id, character.guid, &mut out)?;
                    }
                    Ok((soccer, crate::activity_portal::Kind::Soccer)) => {
                        self.begin_soccer(soccer, character, &mut out)?;
                    }
                    // T765: `admit` lets a Trading Card Game row through only with a launch block.
                    Ok((card, crate::activity_portal::Kind::CardGame { .. })) => {
                        self.begin_card_game(card, &mut out)?;
                    }
                    Ok((battle, crate::activity_portal::Kind::Battle)) => {
                        let start = self.begin_field_battle(battle, character, &mut out)?;
                        if let Some(line) = start.portal_refusal() {
                            out.replies.push(chat::system(line));
                        }
                    }
                    // L097: the kart race and derby rows; L098 recipes; L100 gather; L102 fishing.
                    Ok((id, kind)) => out = self.begin_portal_game(id, kind, character, now_ms)?,
                }
            }
        }
        Ok(Some(out))
    }

    /// T022: chess movie and lifecycle packets while this character's chess run exists.
    /// The packet is staged on a clone; a refusal or a structural error leaves the table
    /// (and the wallet) unchanged. `None` leaves the packet to the other handlers.
    fn handle_chess(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Option<Outcome>> {
        if !self.chess.as_ref().is_some_and(ChessService::is_active) {
            return Ok(None);
        }
        let mut staged = self.clone();
        let rewards = staged.reward_snapshot();
        let Some(change) = staged
            .chess
            .as_mut()
            .ok_or_else(|| unloaded("chess"))?
            .route(character.guid, inner, now_ms, &rewards)?
        else {
            return Ok(None);
        };
        let mut out = Outcome::default();
        staged.apply_chess(change, &mut out)?;
        *self = staged;
        Ok(Some(out))
    }

    /// T022: a portal Play of a published chess row publishes the 39/16 offer.
    fn begin_chess(&mut self, row_id: u32, player_id: u64, out: &mut Outcome) -> io::Result<()> {
        let Some(chess) = self.chess.as_mut() else {
            out.replies.push(chat::system(
                crate::chess_service::EntryDenied::Unavailable.message(),
            ));
            return Ok(());
        };
        match chess.begin(row_id, player_id) {
            Ok(change) => self.apply_chess(change, out),
            Err(denied) => {
                out.replies.push(chat::system(denied.message()));
                Ok(())
            }
        }
    }

    /// T022: stage a routed chess change. Payout packets follow the result packets,
    /// and the wallet/profile snapshot is adopted before anything is sent.
    fn apply_chess(&mut self, change: ChessActivityOutcome, out: &mut Outcome) -> io::Result<()> {
        let lifecycle = change.replies.clone();
        out.changed |= change.changed;
        out.replies.extend(change.replies);
        if let Some(next) = change.reward_state {
            self.adopt_reward_state(next, out)?;
        }
        out.replies.extend(change.reward_packets);
        if let Some(game) = change.completed {
            // T229: a settled game pays once (`settle` accepts once) if the earn table counts it.
            self.pay_earned_station_cash(game, out)?;
        }
        // Only the lifecycle result (39/18) advances quests. A checkmate movie
        // message alone is not a payout: the client still has to acknowledge it.
        if lifecycle
            .iter()
            .any(|packet| packet.starts_with(&[39, 0, 18]))
        {
            self.npc_minigame_win(&lifecycle, out)?;
        }
        Ok(())
    }

    /// `goto x z` (onto the ground), `goto x y z` or `goto mark <name>`;
    /// `None` leaves the argument to the actor-name teleport.
    fn goto_place(
        &self,
        argument: &str,
        character: &CharacterState,
    ) -> Option<Result<([f32; 3], String), String>> {
        let zone = character.zone_id;
        if let Some(name) = argument.strip_prefix("mark ").map(str::trim) {
            let marks = self.load_marks();
            return Some(match marks.iter().find(|m| m.name == name) {
                Some(m) if m.zone == zone => {
                    Ok((m.position, format!("Developer teleport: mark {name}.")))
                }
                Some(m) => Err(format!(
                    "Mark {name} is in zone {}; you are in zone {zone}. Nothing changed.",
                    m.zone
                )),
                None => Err(format!("No mark named {name}; realm marks lists them.")),
            });
        }
        let numbers: Vec<f32> = argument
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|w| !w.is_empty())
            .map(|w| w.parse::<f32>().ok().filter(|v| v.is_finite()))
            .collect::<Option<_>>()?;
        Some(match numbers.as_slice() {
            [x, z] => match self.ground_height(zone, *x, *z) {
                // (R) Half a metre up: the client grounds from Y+2 downwards.
                Some(ground) => Ok((
                    [*x, ground + 0.5, *z],
                    format!("Developer teleport: x {x:.1}, z {z:.1}, ground {ground:.2}."),
                )),
                None => Err(format!(
                    "No terrain heights for zone {zone} at x {x:.0}, z {z:.0}; give a height: realm goto x y z."
                )),
            },
            [x, y, z] => Ok((
                [*x, *y, *z],
                format!("Developer teleport: x {x:.1}, y {y:.2}, z {z:.1}."),
            )),
            _ => return None,
        })
    }

    /// Where in-game building is saved: the live world (`--world`), or the
    /// content folder when none is set.
    pub fn live_dir(&self) -> PathBuf {
        self.world_dir
            .clone()
            .unwrap_or_else(|| self.content_dir.clone())
    }

    pub fn set_role(&mut self, role: crate::account_store::AccountRole) {
        self.role = role;
    }

    /// Developer commands need `--dev-tools` or a server-owned role
    /// (account store), plus a role that may run this command (`reload` is keyed with its target, e.g. `reload battles`).
    /// Where the host turned cheats on, a player's own few cheats too (`own_cheats.rs`).
    pub fn may_run(&self, command: &str) -> bool {
        self.staff_may_run(command) || self.may_cheat(command)
    }

    pub(crate) fn staff_may_run(&self, command: &str) -> bool {
        let mut words = command.split_whitespace();
        let first = words.next().unwrap_or_default();
        let key = if first == "reload" {
            format!("reload {}", words.next().unwrap_or("all"))
        } else {
            first.to_owned()
        };
        (self.dev_tools || (self.role_commands && first != "rehearsal"))
            && crate::account_store::can_run_realm_command(self.role, &key)
    }

    /// (R) Ordinary play remains available to every role. All other realm routes
    /// fail closed, including diagnostics and future developer commands.
    pub(crate) fn developer_command_denied(&self, inner: &[u8], guid: u64) -> io::Result<bool> {
        let Some(text) = chat::request(inner, guid)? else {
            return Ok(false);
        };
        let lower = text.trim().to_ascii_lowercase();
        // An event toggle, however it is typed, is the realm command `season` (live_events.rs).
        let season = self.season_args(&lower).map(|_| "season");
        let Some(command) = season.or(lower.strip_prefix("realm ")) else { return Ok(false) };
        let first = command.split_whitespace().next().unwrap_or_default();
        let ordinary = matches!(
            first,
            "help"
                | "status"
                | "quest"
                | "quests"
                | "attack"
                | "respawn"
                | "inventory"
                | "exit"
                | "retry"
                | "accept"
                | "turnin"
                | "redeem"
                | "title"
                | "titles"
        ) || (first == "race" && self.kart_entry.is_none()) || crate::mail::chat::is_reader(command);
        Ok(!ordinary && !self.may_run(command))
    }

    fn command_refusal(&self, inner: &[u8], guid: u64) -> io::Result<Option<Outcome>> {
        if !self.developer_command_denied(inner, guid)? {
            return Ok(None);
        }
        let mut message = if self.game_rules.policy.cheats {
            crate::server_rules::OWN_CHEATS_HELP
        } else if self.role_commands {
            "Cannot do that: your account role does not allow this command."
        } else {
            "Cannot do that: developer command requires --dev-tools and an authorized account role."
        };
        let text = chat::request(inner, guid)?.unwrap_or_default();
        if own_cheats::is_shop_button(&text) {
            message = own_cheats::SHOP_BUTTON_REFUSED;
        } else if !self.dev_tools && !self.role_commands {
            // Preserve the existing feature-disabled feedback, while recording
            // the same refusal as other authorization failures (R).
            message = match text.trim().to_ascii_lowercase().as_str() {
                "realm mine" => {
                    "Developer mining is disabled; start the gateway with --dev-tools to test it."
                }
                "realm harvest" => {
                    "Developer harvesting is disabled; start the gateway with --dev-tools to test it."
                }
                _ => message,
            };
        }
        Ok(Some(Outcome {
            dev_command_denied: true,
            replies: vec![chat::system(message)],
            ..Default::default()
        }))
    }

    /// Stock locale row keys (`--client-locale`) for authored text ids.
    pub fn set_stock_text(&mut self, hashes: Option<Arc<HashSet<u32>>>) {
        self.stock_text = hashes;
    }

    /// Use a live-world folder (World Builder layer 2) and load its placed NPCs.
    pub fn set_world_dir(&mut self, dir: Option<PathBuf>) -> io::Result<()> {
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir)?;
        }
        self.world_dir = dir;
        let records = self.load_placements()?;
        if let Some(visibility) = self.npc_visibility.as_mut() {
            visibility.replace_placements(&records)?;
        }
        self.placement_watch.observe(&self.placements_path());
        self.load_live_events();
        self.reload_coin_edits()?;
        Ok(())
    }

    fn marks_path(&self) -> PathBuf {
        self.live_dir().join("marks.json")
    }

    /// Named developer waypoints (`marks.json` beside the NPC content).
    fn load_marks(&self) -> Vec<Mark> {
        std::fs::read(self.marks_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<MarkFile>(&bytes).ok())
            .map(|file| file.marks)
            .unwrap_or_default()
    }

    fn save_marks(&self, marks: Vec<Mark>) -> io::Result<()> {
        let file = MarkFile {
            schema_version: 1,
            marks,
        };
        let text = serde_json::to_string_pretty(&file).map_err(invalid)?;
        crate::character_store::replace_bytes(&self.marks_path(), (text + "\n").as_bytes())
    }

    /// (R) Diagnostic only: use the native 41/2 clear byte to test the client
    /// tutorial guard. The client also starts its current minigame state and
    /// disposes the tutorial manager, so refuse this while an encounter runs.
    fn developer_npx_off(&self, command: &str, out: &mut Outcome) -> bool {
        if command != "npx off" {
            return false;
        }
        if !self.dev_tools {
            out.replies.push(chat::system(
                "The NPX diagnostic is disabled; start the gateway with --dev-tools.",
            ));
            return true;
        }
        if self.encounter.as_ref().is_some_and(EncounterEngine::active) {
            out.replies.push(chat::system(
                "Run realm npx off outside an encounter; the client starts encounter state for 41/2.",
            ));
            return true;
        }

        // ORIGINAL wire shape: u16 family 41, u16 subtype 2, two i32 header
        // values, u64 player value, trailing byte. (R) Zero identity fields
        // keep this diagnostic detached from a live encounter roster.
        let mut packet = Vec::with_capacity(21);
        packet.extend_from_slice(&[41, 0, 2, 0]);
        packet.extend_from_slice(&0_i32.to_le_bytes());
        packet.extend_from_slice(&0_i32.to_le_bytes());
        packet.extend_from_slice(&0_u64.to_le_bytes());
        packet.push(0);
        out.replies.push(packet);
        true
    }

    /// Developer-only wire experiment. It sends 49/1 packets without changing quest state.
    fn developer_quest_offer(
        &mut self,
        command: &str,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        if command != "offer" && !command.starts_with("offer ") {
            return Ok(false);
        }
        if !self.dev_tools {
            out.replies.push(chat::system(
                "Quest offer experiments are disabled; start the gateway with --dev-tools.",
            ));
            return Ok(true);
        }
        let mut args = command.split_whitespace();
        let _ = args.next();
        let Some(quest_id) = args.next().and_then(|value| value.parse::<u32>().ok()) else {
            out.replies.push(chat::system(
                "Usage: realm offer <quest_id> v0|v1|v2|v3|v4|v5|v6.",
            ));
            return Ok(true);
        };
        let Some(variant) = args.next() else {
            out.replies.push(chat::system(
                "Usage: realm offer <quest_id> v0|v1|v2|v3|v4|v5|v6.",
            ));
            return Ok(true);
        };
        if quest_id == 0
            || args.next().is_some()
            || !matches!(variant, "v0" | "v1" | "v2" | "v3" | "v4" | "v5" | "v6")
        {
            out.replies.push(chat::system(
                "Usage: realm offer <quest_id> v0|v1|v2|v3|v4|v5|v6.",
            ));
            return Ok(true);
        }

        let targets = self
            .npc_visibility
            .as_ref()
            .map(|visibility| visibility.teleport_targets(character.zone_id))
            .unwrap_or_default();
        let distance_squared = |target: &dev_teleport::Target| {
            target
                .position
                .iter()
                .zip(character.position)
                .map(|(target, player)| (target - player).powi(2))
                .sum::<f32>()
        };
        // (R) Keep the diagnostic target inside the existing reconstructed 12 m NPC range.
        let current =
            self.last_npc_dialogue
                .as_ref()
                .and_then(|(zone_id, runtime_guid, content_key, _)| {
                    (*zone_id == character.zone_id)
                        .then(|| {
                            targets.iter().find(|target| {
                                target.guid == *runtime_guid
                                    && self.content_npc_key(target.guid) == Some(*content_key)
                                    && distance_squared(target) <= 144.0
                            })
                        })
                        .flatten()
                        .map(|target| (target, *content_key))
                });
        let nearest = || {
            targets
                .iter()
                .filter(|target| target.kind == "npc")
                .filter_map(|target| {
                    let content_key = self.content_npc_key(target.guid)?;
                    let distance = distance_squared(target);
                    (distance.is_finite() && distance <= 144.0).then_some((
                        target,
                        content_key,
                        distance,
                    ))
                })
                .min_by(|left, right| left.2.total_cmp(&right.2))
                .map(|(target, content_key, _)| (target, content_key))
        };
        let Some((target, content_key)) = current.or_else(nearest) else {
            out.replies.push(chat::system(
                "No nearby content NPC is available for the quest offer experiment.",
            ));
            return Ok(true);
        };
        let Some(engine) = self.npc_quests.as_ref() else {
            out.replies.push(chat::system(
                "Quest data is unavailable for the offer experiment.",
            ));
            return Ok(true);
        };

        if !engine.is_enabled(quest_id) {
            out.replies
                .push(chat::system("This quest is disabled or has no objectives."));
            return Ok(true);
        }
        let normal_intro = engine.intro_text_string_id(quest_id).unwrap_or(0);
        let title_id = engine.title_string_id(quest_id).unwrap_or(0);
        let (send_dialogue, blank_dialogue, offers): (bool, bool, Vec<(u16, Option<u32>)>) =
            match variant {
                "v0" => (true, false, vec![(0, None)]),
                "v1" => (false, false, vec![(0, None)]),
                "v2" => (false, false, vec![(0, Some(0))]),
                "v3" => (false, false, vec![(0, Some(title_id))]),
                "v4" => (true, true, vec![(0, None)]),
                "v5" => (false, false, vec![(1, None)]),
                // Prime UIProcessor+0x1c with intro 0, then send the original intro.
                "v6" => (false, false, vec![(0, Some(0)), (0, None)]),
                _ => return Err(invalid("unknown quest offer variant")),
            };

        let dialogue = if send_dialogue {
            let cached_dialogue = if blank_dialogue {
                None
            } else {
                self.last_npc_dialogue
                    .as_ref()
                    .filter(|(zone, guid, key, _)| {
                        *zone == character.zone_id && *guid == target.guid && *key == content_key
                    })
                    .map(|(_, _, _, packet)| packet.clone())
            };
            Some(match cached_dialogue {
                Some(packet) => packet,
                None => dialogue_packet(&DialogueContext::default())
                    .map_err(|_| invalid("NPC dialogue could not be encoded"))?,
            })
        } else {
            None
        };
        if let Some(dialogue) = dialogue {
            out.replies.push(dialogue);
        }

        let prefixes: Vec<u16> = offers.iter().map(|(prefix, _)| *prefix).collect();
        let intros: Vec<u32> = offers
            .iter()
            .map(|(_, intro)| intro.unwrap_or(normal_intro))
            .collect();
        for (_prefix, intro) in &offers {
            out.replies.push(
                // The u16 "prefix" variants (W72 v5) are gone: the client header
                // has no such field (native run 142216).
                quest_offer_packet_with(engine, quest_id, *intro)
                    .map_err(|_| invalid("NPC quest offer could not be encoded"))?,
            );
        }
        let mut packet_types = Vec::with_capacity(offers.len() + usize::from(send_dialogue));
        if send_dialogue {
            packet_types.push("26/3");
        }
        for _ in &offers {
            packet_types.push("49/1");
        }
        // Accepting a developer offer goes through the normal 49/2 path.
        if let Some(engine) = self.npc_quests.as_mut() {
            engine.dev_mark_offered(quest_id);
        }
        npc_event(serde_json::json!({
            "event": "offer_variant",
            "variant": variant,
            "quest_id": quest_id,
            "npc_guid": target.guid,
            "npc_content_id": content_key,
            "packet_types": packet_types,
            "prefix_u16": prefixes,
            "intro_string_ids": intros
        }));
        out.replies.push(chat::system(&format!(
            "Sent quest {quest_id} offer variant {variant} to {}.",
            target.name
        )));
        Ok(true)
    }

    /// States that must not be relocated out of. Crafting movies are refused
    /// by their own earlier gates; this covers live combat and knockout.
    fn relocation_block(&self) -> Option<String> {
        let encounter = self.encounter.as_ref()?;
        if encounter.state().player_health == 0 {
            return Some(
                "Developer teleport is refused while the character is knocked out.".into(),
            );
        }
        // Inside a battle arena the only targets are that arena's enemies, so
        // a relocation stays in the instance.
        if encounter.active() && !encounter.in_battle_arena() {
            return Some(
                "Developer teleport is refused during an encounter; finish or exit first.".into(),
            );
        }
        None
    }

    fn append_journal_updates(
        &self,
        before: &[crate::opening::OpeningJournalEntry],
        out: &mut Outcome,
    ) -> io::Result<()> {
        let journal = self.journal.as_ref().ok_or_else(|| unloaded("journal"))?;
        out.replies
            .extend(journal.updates(before, &self.opening()?.journal_entries())?);
        Ok(())
    }

    fn handle_opening_inner(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if let Some(movie) = self.running_movie() {
            if inner.starts_with(&[26, 0, 42, 0]) {
                if inner.len() != 4 {
                    return Err(invalid(movie.leave_error()));
                }
                self.cancel_movie(movie, character, &mut out)?;
                return Ok(out);
            }
            if inner.starts_with(&[39, 0]) {
                self.route_movie(movie, inner, character, now_ms, &mut out)?;
                return Ok(out);
            }
            if inner.starts_with(&[26, 0, 13, 0])
                || inner.starts_with(&[26, 0, 8, 0])
                || inner.starts_with(&[26, 0, 10, 0])
                || inner.starts_with(&[36, 0, 10, 0])
                || inner.starts_with(&[42, 0])
            {
                out.replies.push(chat::system(movie.blocked_message()));
                return Ok(out);
            }
            if let Some(text) = chat::request(inner, character.guid)? {
                if text.trim().eq_ignore_ascii_case("realm exit") {
                    self.cancel_movie(movie, character, &mut out)?;
                } else if text.trim().to_ascii_lowercase().starts_with("realm ") {
                    out.replies.push(chat::system(movie.realm_message()));
                }
                return Ok(out);
            }
        }
        if let Some(text) = chat::request(inner, character.guid)? {
            if let Some(command) = text.trim().to_ascii_lowercase().strip_prefix("realm ") {
                if self.developer_realm(&text, command, character, now_ms, &mut out)? {
                    return Ok(out);
                }
                match command {
                    // Inside a lot it is the client's own 127/10, so both ways out are one.
                    "exit" if self.is_occupied(occupation::Occupation::Housing) => {
                        if let Some(left) = self.handle_housing(&travel::LEAVE_HOUSE, character)? {
                            out.absorb(left);
                        }
                    }
                    "exit" => self.developer_exit(&mut out)?,
                    "retry" => self.developer_retry(now_ms, &mut out)?,
                    "mine" => {
                        if !self.dev_tools {
                            out.replies.push(chat::system(
                                "Developer mining is disabled; start the gateway with --dev-tools to test it.",
                            ));
                        } else {
                            self.developer_gather(Gather::Mining, now_ms, &mut out)?;
                        }
                    }
                    "harvest" => {
                        if !self.dev_tools {
                            out.replies.push(chat::system(
                                "Developer harvesting is disabled; start the gateway with --dev-tools to test it.",
                            ));
                        } else {
                            self.developer_gather(Gather::Harvesting, now_ms, &mut out)?;
                        }
                    }
                    _ => {
                        let result = self.opening_mut()?.handle_command(command);
                        self.apply_opening(result, &mut out)?;
                    }
                }
            }
            return Ok(out);
        }
        if inner.starts_with(&[26, 0, 13, 0]) {
            let (8, Some(id)) = (inner.len(), le::i32(inner, 4)) else {
                return Err(invalid("invalid class selection request"));
            };
            let outfit_before = self.profile_attachments(self.profiles()?.shown())?;
            if let Some(changed) = self.stage_job_selection(id, &mut out)? {
                out.replies.extend(self.ability_activation_for(id)?);
                self.sync_player_level(&mut out);
                self.opening_equipment_events(&mut out)?;
                self.sync_world_stage(&mut out)?;
                self.announce_profile_outfit(character.guid, &outfit_before, changed, &mut out)?;
            }
            return Ok(out);
        }
        // Recipe-book start (client 26/24) at a station: `crafting::start_recipe`.
        if let Some(recipe_id) = crate::recipe_book::decode(inner)? {
            self.start_recipe(recipe_id, false, character, now_ms, &mut out)?;
            return Ok(out);
        }
        if let Some(result) = self.handle_item_bar(inner, character, now_ms, None)? {
            return Ok(result);
        }
        if let Some(result) = self.handle_style_card(inner, character.guid)? {
            return Ok(result);
        }
        if let Some(result) = self.handle_mystery_chest(inner, character.guid)? {
            return Ok(result);
        }
        if inner.len() >= 4 && (inner[..2] == [42, 0] || inner[..4] == [35, 0, 34, 0]) {
            let inventory_before = self.inventory.state().clone();
            let result = self.handle_inventory(inner)?;
            out.changed |= result.changed;
            // T027: only a change a stranger can see goes to neighbours; an alt
            // job's outfit and a no-op replay stay local.
            let (inactive, broadcast) =
                self.inventory_visibility(&inner, character.guid, result.changed, &result.replies);
            out.replies.extend(
                result
                    .replies
                    .into_iter()
                    .filter(|r| !(inactive && r.starts_with(&[35, 0, 6, 0]))),
            );
            out.nearby.extend(broadcast);
            if result.changed {
                self.npc_inventory_events(&inventory_before, &mut out)?;
                self.opening_equipment_events(&mut out)?;
                self.sync_world_stage(&mut out)?;
                // T521: a committed slot-7 change relabels or empties the bar.
                self.resend_bar_after_weapon_change(&inventory_before, &mut out)?;
                if inventory_before.equipment != self.inventory.state().equipment {
                    self.sync_player_level(&mut out);
                }
            }
            return Ok(out);
        }
        let interaction = if inner.starts_with(&[26, 0, 8, 0]) {
            if inner.len() != 13 || inner[12] > 1 {
                return Err(invalid("malformed opening interaction"));
            }
            le::u64(inner, 4).map(|guid| (guid, false))
        } else if inner.starts_with(&[26, 0, 10, 0]) {
            if inner.len() != 16 {
                return Err(invalid("malformed opening interaction selection"));
            }
            le::u64(inner, 4).map(|guid| (guid, true))
        } else {
            None
        };
        if let Some((guid, selection)) = interaction {
            if self.actor_hidden(guid) {
                return Ok(out);
            }
            if !self.encounter()?.active() {
                let actor = self
                    .opening()?
                    .actors()
                    .iter()
                    .find(|a| a.guid == guid && a.kind != "enemy")
                    .cloned();
                if let Some(actor) = actor {
                    let distance_squared: f32 = actor
                        .position
                        .iter()
                        .zip(character.position)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum();
                    if actor.zone_id != character.zone_id
                        || distance_squared > actor.interaction_radius.powi(2)
                    {
                        out.replies.push(chat::system("Move closer to interact."));
                        return Ok(out);
                    }
                    if selection && inner[12..16] != 1i32.to_le_bytes() {
                        return Ok(out);
                    }
                    // One actual menu choice performs one talk/gather/craft
                    // action. OpeningEngine independently checks job and range.
                    if !selection {
                        out.replies.push(OpeningWorld::menu(&actor));
                        return Ok(out);
                    }
                    // Old checkpoints returned to the cave's original world
                    // location. The recovered story sends the hero onward to
                    // Farnum through Darkthorne's magic door instead.
                    if let Some(zone) = self.opening_dungeon_destination(Some(guid)) {
                        out.zoning = Some(zone);
                        out.replies.push(chat::system(
                            "Darkthorne's magic door takes you to Farnum's Farmstead.",
                        ));
                        return Ok(out);
                    }
                    let tutorial = match actor.action {
                        Some(OpeningTrigger::Craft { recipe_id }) => match recipe_id {
                            2001 if self.cooking.is_some() => Some(CraftingJob::Chef),
                            2003 if self.forging.is_some() => Some(CraftingJob::Blacksmith),
                            2002 if self.smelting.is_some() => Some(CraftingJob::Miner),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(job) = tutorial {
                        self.start_tutorial_craft(job, character, now_ms, &mut out)?;
                        return Ok(out);
                    }
                    let gather_before = match actor.action {
                        Some(OpeningTrigger::Gather { resource_id }) => {
                            Some((resource_id, self.gather_count(resource_id)))
                        }
                        _ => None,
                    };
                    let result = self.opening_mut()?.on_interaction(guid)?;
                    let accepted = result.accepted;
                    self.apply_opening(result, &mut out)?;
                    if accepted
                        && matches!(
                            &actor.action,
                            Some(crate::opening::OpeningTrigger::Interact { actor_guid })
                                if *actor_guid == guid
                        )
                    {
                        self.npc_quest_event(
                            crate::quest_engine::QuestEvent::InteractNpc { npc_id: guid },
                            &mut out,
                        )?;
                    }
                    if let Some((resource_id, before)) = gather_before {
                        let quantity = self.gather_count(resource_id).saturating_sub(before);
                        if quantity > 0 {
                            self.npc_quest_event(
                                crate::quest_engine::QuestEvent::GatherResource {
                                    resource_id,
                                    quantity,
                                    game_id: None,
                                },
                                &mut out,
                            )?;
                        }
                        if let Some(items) = self.local_gather_drop(resource_id, before) {
                            self.grant_reward(0, items, &mut out)?;
                            if self.opening_twins.contains(&guid)
                                && let Some((plant, ..)) = self.npc_table().and_then(|v| v.dressing(guid))
                            {
                                let seconds = (!self.opening()?.wants_actor(guid)).then_some(plant.regrow_seconds);
                                self.plant_picked(character.guid, guid, now_ms, seconds, &mut out)?;
                            }
                        }
                    }
                    self.opening_equipment_events(&mut out)?;
                    self.sync_world_stage(&mut out)?;
                    let pending =
                        self.opening()?.active_stage().and_then(|stage| {
                            if stage.giver_guid != guid {
                                return None;
                            }
                            let progress = &self.opening.as_ref()?.state().stages[&stage.id];
                            if !progress.accepted {
                                return None;
                            }
                            stage.objectives.iter().zip(&progress.counts).find_map(
                                |(goal, count)| {
                                    if *count >= goal.required {
                                        return None;
                                    }
                                    match goal.trigger {
                                        crate::opening::OpeningTrigger::DungeonCompleted {
                                            encounter_id,
                                        } => Some(encounter_id),
                                        _ => None,
                                    }
                                },
                            )
                        });
                    if let Some(id) = pending {
                        self.enter_opening_cave(id, character, &mut out)?;
                    } else if selection {
                        if let Some(id) = self.completed_dungeon_replay(guid) {
                            self.enter_opening_cave(id, character, &mut out)?;
                        }
                    }
                    return Ok(out);
                }
            }
        }
        let active_profile = self.profiles()?.active();
        // 36/12: tooltip/detail lookup. (R) Only the definitions already sent for this
        // job at this level resolve; any other id is silently dropped (no state change).
        if inner.starts_with(&[36, 0, 12, 0]) {
            let id = crate::abilities::parse_definition_request(inner)?;
            let loaded = self.ability_activation_for(active_profile)?;
            // L1249 (A61): else a weapon's own ability id (its definition row's list, which the
            // weapon tab and item tooltips read) answers with the toolbar slot it stands for.
            let reply = match crate::abilities::definition_reply(&loaded, id) {
                Some(reply) => Some(reply),
                None => self.weapon_ability_definition(active_profile, id)?,
            };
            out.replies.extend(reply);
            return Ok(out);
        }
        // Ground/pulse modes and other bars get a client failure, never silence. (R)
        if let Some(refusal) = crate::abilities::unsupported_cast(inner)? {
            out.replies.push(refusal);
            return Ok(out);
        }
        if inner.starts_with(&[36, 0, 10, 0])
            && let (Some(bar), Some(slot)) = (le::i32(inner, 4), le::i32(inner, 8))
        {
            // Native ActionBarData.Id is the bar category (1), not the job.
            // The supplied client's captured basic requests confirm bar1/slot0.
            // Only the actual displayed basic slot is implemented in this slice.
            // Job abilities on slots 1.. (keys 2..): targeted (type 0) requests.
            if bar == 1 && slot >= 1 {
                // T222: the held power-up owns its key slot; nothing held
                // falls through to the job ability below.
                if let Some(outcome) = self.use_power_up_request(slot, character, now_ms, None)? {
                    return Ok(outcome);
                }
                if let Some((ability, required_kind)) = self.job_cast_slot(active_profile, slot) {
                    if inner.len() == 24
                        && inner[12..16] == 0_i32.to_le_bytes()
                        && let Some(target) = le::u64(inner, 16)
                    {
                        if !crate::abilities::equipped_weapon_matches(
                            &self.inventory, active_profile, ability.weapon_class,
                        ) {
                            self.encounter_mut()?
                                .refuse_weapon(active_profile, slot, now_ms);
                            return Ok(out);
                        }
                        let ability = ability.clone();
                        if ability.definition_id == quest_pickups::FIRST_AID
                            && let Some(treatment) = self.cast_on_bixie(&ability, character, now_ms)?
                        {
                            return Ok(treatment);
                        }
                        if ability.definition_id == quest_pickups::FIREBALL
                            && let Some(thaw) = self.cast_on_yaren(&ability, slot, character, target, now_ms)?
                        {
                            return Ok(thaw);
                        }
                        let result = self.encounter_mut()?.job_ability_on(
                            &ability, Some(target), character.position, active_profile, now_ms, required_kind,
                        )?;
                        self.apply_encounter(result, &mut out)?;
                    }
                } else {
                    // Empty or level-locked slot: explicit failure, no state change. (R)
                    out.replies
                        .push(crate::abilities::unsupported_cast_failure());
                }
                return Ok(out);
            }
            if bar != 1 || slot != 0 || !self.abilities()?.supports_basic(active_profile) {
                // Slot 0 on a non-combat job: explicit failure. (R)
                out.replies
                    .push(crate::abilities::unsupported_cast_failure());
                return Ok(out);
            }
        }
        if inner.starts_with(&[26, 0, 10, 0])
            && inner.len() == 16
            && inner[12..16] == 103i32.to_le_bytes()
            && !self.abilities()?.supports_basic(active_profile)
        {
            out.replies.push(crate::abilities::non_combat_refusal(true));
            return Ok(out);
        }
        // Both native basic paths share the live equipment guard. (R) Job
        // weapon classes gate casts, including self-centred basic requests;
        // no damage, energy, effects or cooldown mutation precedes this check.
        let basic_cast = (inner.len() == 24
            && inner.starts_with(&[36, 0, 10, 0])
            && inner[4..8] == 1_i32.to_le_bytes()
            && inner[8..16] == [0; 8])
            || (inner.len() == 16
                && inner.starts_with(&[26, 0, 10, 0])
                && inner[12..16] == 103_i32.to_le_bytes());
        if basic_cast
            && !self.abilities()?.weapon_matches(
                &self.inventory,
                active_profile,
                0,
                self.job_level(active_profile),
            )
        {
            self.encounter_mut()?
                .refuse_weapon(active_profile, 0, now_ms);
            return Ok(out);
        }
        // Go on a battle start screen (41/108): the owning module runs the
        // prize gate and keeps the screen open on a refusal.
        if self.is_battle_go(inner) && self.handle_battle_go(character, &mut out)? {
            return Ok(out);
        }
        // A paid revive (41/122) charges the wallet with the revive (`knockout.rs`).
        if self.handle_paid_revive(inner, now_ms, &mut out)? {
            return Ok(out);
        }
        let job = self.profiles()?.active();
        let result =
            self.encounter_mut()?
                .handle(inner, character.guid, character.position, job, now_ms)?;
        self.apply_encounter(result, &mut out)?;
        Ok(out)
    }

    /// The two local opening gather drops: only on a raised count with the
    /// matching service and active job. Not an original loot table.
    fn local_gather_drop(&self, resource: u32, before: u32) -> Option<&'static [(i32, u32)]> {
        if self.gather_count(resource) <= before {
            return None;
        }
        let active = self.profiles.as_ref()?.active();
        match resource {
            1003 if self.smelting.is_some() && active == 14 => Some(&[(2739, 1), (879, 1)]),
            1001 if self.cooking.is_some() && active == 45 => Some(&[(2884, 1)]),
            1002 if self.cooking.is_some() && active == 45 => Some(&[(2875, 1)]),
            _ => None,
        }
    }

    fn opening_equipment_events(&mut self, out: &mut Outcome) -> io::Result<()> {
        let profile = self.profiles()?.active();
        let result = self.opening_mut()?.on_event(OpeningEvent::ClassSelected {
            profile_id: profile,
        })?;
        self.apply_opening(result, out)?;
        let equipped: Vec<_> = self
            .inventory
            .state()
            .equipment
            .iter()
            .filter(|e| e.profile_id == profile && e.item_id != 0)
            .filter_map(|e| {
                self.inventory
                    .state()
                    .items
                    .iter()
                    .find(|i| i.id == e.item_id)
                    .map(|i| i.definition_id)
            })
            .collect();
        for definition in equipped {
            let result = self
                .opening_mut()?
                .on_event(OpeningEvent::CosmeticEquipped {
                    definition_id: definition,
                })?;
            self.apply_opening(result, out)?;
        }
        Ok(())
    }

    fn apply_opening(&mut self, result: OpeningOutcome, out: &mut Outcome) -> io::Result<()> {
        out.changed |= result.changed;
        out.replies
            .extend(result.messages.iter().map(|m| chat::system(m)));
        for id in result.unlock_profiles {
            if self.profiles_mut()?.unlock(id)? {
                out.changed = true;
                self.dress_new_job(id, out)?;
                self.npc_quest_profiles_changed(out)?;
            }
        }
        // F576: only an unlock or a reward changes profiles; a plain footstep scans nothing.
        for reward in result.rewards {
            self.grant_earned(reward.coins, &reward.items, out)?;
            let xp = self.payout_boost().stars(25);
            let level = self.active_job_level();
            let profiles = self.profiles_mut()?;
            let previous_xp = profiles
                .state()
                .experience
                .get(&profiles.active())
                .copied()
                .unwrap_or(0);
            out.changed |= profiles.add_experience(xp)?;
            out.replies.extend(profiles.experience_packets(previous_xp));
            self.settle_new_job_level(level, out)?;
            self.npc_quest_profiles_changed(out)?;
        }
        out.changed |= self.settle_opening_twins(result.completed_title_ids);
        Ok(())
    }

    fn sync_world_stage(&mut self, out: &mut Outcome) -> io::Result<()> {
        let opening = self.opening()?;
        // Do not expose finite quest enemies until their ordered defeat goal
        // can count them. Otherwise early kills permanently exhaust the pool.
        let stage = opening
            .active_stage()
            .filter(|s| {
                let progress = &opening.state().stages[&s.id];
                progress.accepted
                    && s.objectives
                        .iter()
                        .zip(&progress.counts)
                        .find(|(goal, count)| **count < goal.required)
                        .is_some_and(|(goal, _)| {
                            matches!(goal.trigger, crate::opening::OpeningTrigger::Defeat { .. })
                        })
            })
            .map(|s| s.id)
            .unwrap_or(0);
        let result = self.encounter_mut()?.set_world_stage(stage);
        self.apply_encounter(result, out)
    }

    fn apply_encounter(&mut self, result: EncounterOutcome, out: &mut Outcome) -> io::Result<()> {
        if self.mitch.is_some() && (result.zoning.is_some() || self.activity_busy()) {
            self.end_mitch(out);
        }
        self.retire_quest_escort(out);
        let before_results = out.replies.len();
        out.changed |= result.changed;
        out.replies.extend(result.replies);
        if let Some((actor, text)) = result.dialogue {
            out.replies.push(self.encounter_dialogue(actor, text)?);
        }
        if let Some(feedback) = result.feedback {
            out.replies.push(chat::system(&feedback));
        }
        self.sync_dungeon_materials(out)?;
        // Keep the actual combat packets, never grant loot, quest/achievement credit or
        // party effects from a rehearsal (including kills and pickups before the win).
        if self.in_rehearsal() {
            out.zoning = result.zoning.or(out.zoning.take());
            return Ok(());
        }
        out.group_heal = result.group_heal.or(out.group_heal.take());
        // Only job XP, a kill or a completed run can move the achievement
        // counters; a plain hit or a coin-only reward skips the scan.
        let counters_before = (result.rewards.iter().any(|reward| reward.job_xp > 0)
            || !result.defeated.is_empty()
            || result.completed.is_some())
        .then(|| self.achievement_counters());
        let mut victory = None;
        for reward in result.rewards {
            let wheel = reward.victory_wheel_coins;
            if let Some((coins, stars)) = self.apply_encounter_reward(reward, out)?
                && let Some(wheel) = wheel
            {
                // The wheel displays its own landing, not a second base award.
                victory = Some((coins - wheel, stars));
            }
        }
        self.credit_combat(
            result.defeated,
            result.abilities_used,
            result.win_completed,
            result.kills,
            result.facts,
            out,
        )?;
        // Clear and win can arrive together. Build the card after personal credit,
        // but send it before GameOver. Leave can already have closed the battle.
        if let Some((coins, stars)) = victory
            && let Some(battle) = self.encounter.as_ref().filter(|e| e.active())
            && let Some(update) = battle.victory_display(coins, stars)?
        {
            out.replies.insert(before_results, update);
        }
        if let Some(id) = result.completed {
            let result = self
                .opening_mut()?
                .on_event(OpeningEvent::DungeonCompleted { encounter_id: id })?;
            self.apply_opening(result, out)?;
        }
        if let Some(zone) = result.zoning {
            out.zoning = Some(if result.completed.is_some() {
                self.opening_dungeon_destination(None).unwrap_or(zone)
            } else {
                zone
            });
        }
        self.count_earned_coins(out);
        if let Some(counters_before) = counters_before {
            self.settle_achievement_counters(&counters_before, out)?;
        }
        Ok(())
    }

    /// Follow the completed cave objective to the next story guide. Locale
    /// 4420033/4420043 prove the magic-door journey; the nearby offset is local.
    fn opening_dungeon_destination(&self, giver: Option<u64>) -> Option<ZoneTransition> {
        let opening = self.opening.as_ref()?;
        let stage = opening.active_stage()?;
        if giver.is_some_and(|id| id != stage.giver_guid) {
            return None;
        }
        let progress = opening.state().stages.get(&stage.id)?;
        if !progress.accepted {
            return None;
        }
        let mut cleared_cave = false;
        for (goal, count) in stage.objectives.iter().zip(&progress.counts) {
            if *count >= goal.required {
                if let crate::opening::OpeningTrigger::DungeonCompleted { encounter_id } =
                    goal.trigger
                {
                    cleared_cave |= self
                        .encounter
                        .as_ref()?
                        .state()
                        .rewarded
                        .contains(&encounter_id);
                }
                continue;
            }
            if !cleared_cave {
                return None;
            }
            let crate::opening::OpeningTrigger::Talk { actor_guid } = goal.trigger else {
                return None;
            };
            let actor = opening.actors().iter().find(|a| a.guid == actor_guid)?;
            let mut zone = self.encounter.as_ref()?.world().clone();
            if actor.zone_id != zone.zone_id || actor.guid == stage.giver_guid {
                return None;
            }
            zone.position = actor.position;
            zone.position[0] += 3.0;
            zone.rotation = [-1.0, 0.0, 0.0];
            return Some(zone);
        }
        None
    }

    /// Switch to a basic-combat job when needed, then begin the bound cave run.
    fn enter_opening_cave(
        &mut self,
        encounter_id: u32,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if !self.abilities()?.supports_basic(self.profiles()?.active()) {
            let outfit_before = self
                .inventory
                .profile_attachments(self.profiles()?.active())?;
            let profiles = self.profiles.as_mut().ok_or_else(|| unloaded("profiles"))?;
            let reply = profiles.select(43, &self.inventory)?;
            out.changed = true;
            out.replies.push(reply);
            out.replies.extend(self.ability_activation_for(43)?);
            out.replies
                .push(chat::system("Switched to Brawler for the opening cave."));
            self.opening_equipment_events(out)?;
            self.announce_profile_outfit(character.guid, &outfit_before, true, out)?;
        }
        let job = self.profiles()?.active();
        let result = self
            .encounter_mut()?
            .begin(encounter_id, character.clone(), job)?;
        self.apply_encounter(result, out)
    }

    /// Replay gate for the finished opening cave. The giver, stage and
    /// encounter are derived from the opening content already loaded in
    /// `OpeningEngine`; no id is hardcoded and no save schema is involved.
    /// Fails closed: no start while any story stage is unfinished or
    /// unrewarded, for a different actor, for an ambiguous binding, or without
    /// a rewarded-dungeon proof.
    fn completed_dungeon_replay(&self, guid: u64) -> Option<u32> {
        let opening = self.opening.as_ref()?;
        if opening.active_stage().is_some() {
            return None;
        }
        let state = opening.state();
        if state.stages.values().any(|progress| !progress.rewarded) {
            return None;
        }
        let mut bound = None;
        for stage in opening
            .stages()
            .iter()
            .filter(|stage| stage.giver_guid == guid)
        {
            let progress = state.stages.get(&stage.id)?;
            if !progress.completed || !progress.rewarded {
                return None;
            }
            for goal in &stage.objectives {
                if let OpeningTrigger::DungeonCompleted { encounter_id } = goal.trigger {
                    if bound.is_some_and(|id| id != encounter_id) {
                        return None;
                    }
                    bound = Some(encounter_id);
                }
            }
        }
        let encounter_id = bound?;
        let encounter = self.encounter.as_ref()?;
        if encounter.active() || !encounter.state().rewarded.contains(&encounter_id) {
            return None;
        }
        Some(encounter_id)
    }

    /// Job level on the local rank curve (R): one base rank, one per 100 XP,
    /// capped at 20 (as `character_eligibility` uses).
    fn job_level(&self, profile: i32) -> u32 {
        self.profiles
            .as_ref()
            .map_or(1, |profiles| profiles.rank(profile))
    }

    /// Experience for the active job; a level that unlocks a job ability
    /// refreshes the ability bar at once. L087: a live star booster raises it.
    fn award_job_xp(&mut self, amount: u32, out: &mut Outcome) -> io::Result<()> {
        let amount = self.payout_boost().stars(amount);
        let profile = self.profiles()?.active();
        let before = self.job_level(profile);
        let profiles = self.profiles_mut()?;
        let previous_xp = profiles
            .state()
            .experience
            .get(&profile)
            .copied()
            .unwrap_or(0);
        out.changed |= profiles.add_experience(amount)?;
        out.replies.extend(profiles.experience_packets(previous_xp));
        if self.settle_new_job_level(before, out)? {
            // T361: only a rank change can satisfy an open job-level goal.
            self.sync_job_level_objectives(out)?;
        }
        Ok(())
    }

    fn grant_reward(
        &mut self,
        coins: u32,
        items: &[(i32, u32)],
        out: &mut Outcome,
    ) -> io::Result<()> {
        let before = self.inventory.state().clone();
        let result = self.inventory.grant_bundle(coins, items)?;
        out.changed |= result.changed;
        out.replies.extend(result.replies);
        out.granted_items.extend(result.granted);
        self.npc_inventory_events(&before, out)?;
        Ok(())
    }

    /// (R) Player facts for equip eligibility; ranks use `job_level`'s curve.
    /// `None` without class progression, where the permissive route applies.
    fn equip_context(&self) -> Option<crate::inventory::EquipContext> {
        let profiles = self.profiles.as_ref()?;
        Some(crate::inventory::EquipContext {
            gender: self.gender,
            member: self
                .game_rules
                .membership
                .is_active_at(current_unix_seconds()),
            profile_ranks: profiles
                .state()
                .unlocked
                .iter()
                .map(|&id| (id, self.job_level(id) as i32))
                .collect(),
            rental_now: None, // (R) rental expiry unit unproven
        })
    }

    /// A refused request is logged with its head (ids only), so a refusal shows which field failed
    /// (owner 2026-11-13: "equipment does not match profile or slot" from the item window; the
    /// trace hides a bundle's bodies).
    fn handle_inventory(&mut self, inner: &[u8]) -> io::Result<crate::inventory::InventoryOutcome> {
        let result = match self.equip_context() {
            Some(player) => self.inventory.handle_with(inner, &player),
            None => self.inventory.handle(inner),
        };
        result.or_else(|error| {
            let head = crate::trace::hex_prefix_len(inner, false, 24);
            let reason = error.to_string();
            npc_event(serde_json::json!({
                "event": "inventory_refused", "reason": reason, "request": head
            }));
            // The item window says "You can use this right now" to every job, so the player is told.
            let told = self.inventory.wearers(inner).map(|(slot, jobs)| crate::profiles::wrong_job(slot, &jobs));
            told.map(|line| crate::inventory::InventoryOutcome {
                replies: vec![crate::chat::system(&line)],
                ..Default::default()
            }).ok_or(error)
        })
    }

    pub fn initialization(&mut self, position: [f32; 3]) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        out.replies
            .extend(self.categories.as_ref().map(ItemCategories::initialization));
        if let Some(profiles) = &self.profiles {
            out.replies
                .push(profiles.activation(profiles.shown(), &self.inventory)?);
        }
        out.replies.extend(self.combat.initialization(position));
        let quest = self.quests.initialization()?;
        self.apply_quest(quest, &mut out)?;
        self.teach_quest_recipes(&mut out)?;
        out.replies.push(self.recipe_replace_all_packet()?);
        out.replies.push(chat::system(
            "Rust restoration is live. Talk to the nearby guide, or type realm help in chat.",
        ));
        Ok(out)
    }

    pub fn on_position(&mut self, position: [f32; 3], now_ms: u64) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        let quest = self.quests.on_position(position, now_ms)?;
        self.apply_quest(quest, &mut out)?;
        Ok(out)
    }

    pub fn handle(
        &mut self,
        inner: &[u8],
        guid: u64,
        position: [f32; 3],
        now_ms: u64,
    ) -> io::Result<Outcome> {
        if let Some(out) = self.command_refusal(inner, guid)? {
            return Ok(out);
        }
        let mut out = Outcome::default();
        let text = match chat::request(inner, guid) {
            Ok(text) => text,
            Err(_) => return Ok(out),
        };
        if let Some(text) = text {
            let lower = text.trim().to_ascii_lowercase();
            if let Some(command) = lower.strip_prefix("realm ") {
                let raw = &text.trim()["realm ".len()..];
                if command.split_whitespace().next() == Some("broadcast") {
                    crate::world_notice::stage(raw, &mut out);
                    return Ok(out);
                }
                match command {
                    "help" => out.replies.push(chat::system("Local play: realm titles / realm quest / realm quests / realm attack / realm respawn / realm status / realm inventory. Native inventory equip/unequip also works. Combat and checkpoint rules are reconstructed for this local build. Host and testers: realm sc <amount> / realm coins <amount> / realm give <item id> [count] / realm level <1-20> / realm god / realm goto <x> <y> <z>.")),
                    "attack" => {
                        let combat=self.combat.attack(position,now_ms);
                        self.apply_combat(combat,&mut out)?;
                    }
                    "respawn" => {
                        let combat=self.combat.respawn(position);
                        self.apply_combat(combat,&mut out)?;
                    }
                    "inventory" => out.replies.push(chat::system(&format!("Inventory: {} coins; {} item instances. Open your backpack to equip items and see reward quantities.",self.inventory.state().coins,self.inventory.state().items.len()))),
                    "status" => {
                        out.replies.push(chat::system(&format!("Saved wallet: {} coins. Quest and checkpoint status follows.",self.inventory.state().coins)));
                        self.quest_command("status",now_ms,&mut out)?;
                    }
                    other => {
                        self.quest_command(other,now_ms,&mut out)?;
                    }
                }
            }
            return Ok(out);
        }
        if let Some(result) = self.handle_style_card(inner, guid)? {
            return Ok(result);
        }
        if let Some(result) = self.handle_mystery_chest(inner, guid)? {
            return Ok(result);
        }
        if inner.len() >= 4 && (inner[..2] == [42, 0] || inner[..4] == [35, 0, 34, 0]) {
            let before = self.inventory.state().clone();
            let inventory = self.handle_inventory(inner)?;
            out.changed |= inventory.changed;
            let (inactive, broadcast) =
                self.inventory_visibility(inner, guid, inventory.changed, &inventory.replies);
            out.replies.extend(
                inventory
                    .replies
                    .into_iter()
                    .filter(|r| !(inactive && r.starts_with(&[35, 0, 6, 0]))),
            );
            out.nearby.extend(broadcast);
            self.npc_inventory_events(&before, &mut out)?;
            self.resend_bar_after_weapon_change(&before, &mut out)?;
            if before.equipment != self.inventory.state().equipment {
                if let Some(encounter) = &mut self.encounter {
                    encounter.set_player_guid(guid);
                }
                self.sync_player_level(&mut out);
            }
        }
        if inner.starts_with(&[26, 0, 13, 0]) {
            let (8, Some(id)) = (inner.len(), le::i32(inner, 4)) else {
                return Err(invalid("invalid class selection request"));
            };
            // No class content: the same silent no-op `stage_job_selection` gives.
            let Some(active) = self.active_profile() else {
                return Ok(out);
            };
            let outfit_before = self.profile_attachments(active)?;
            if let Some(changed) = self.stage_job_selection(id, &mut out)? {
                self.announce_profile_outfit(guid, &outfit_before, changed, &mut out)?;
            }
        }
        let combat = self
            .combat
            .handle(inner, position, now_ms)
            .map_err(invalid)?;
        self.apply_combat(combat, &mut out)?;
        Ok(out)
    }

    fn apply_combat(&mut self, combat: CombatOutcome, out: &mut Outcome) -> io::Result<()> {
        out.changed |= combat.changed;
        out.replies.extend(combat.replies);
        if let Some(feedback) = combat.feedback {
            out.replies.push(chat::system(&feedback));
        }
        if let Some(guid) = combat.interacted {
            let quest = self.quests.interaction(guid)?;
            self.apply_quest(quest, out)?;
        }
        if let Some(definition) = combat.defeated {
            let quest = self.quests.enemy_defeated(definition)?;
            self.apply_quest(quest, out)?;
        }
        Ok(())
    }
}

/// CommandPacketEndDialog: family 26 subtype 4, header only. Client handler
/// `CommandPacketEndDialog_Handle` (`00aa0870`) requires exactly the 4-byte
/// header; constructor `009f5760` (BaseCommandPacket sub-opcode 4).
const END_DIALOG_26_4: [u8; 4] = [26, 0, 4, 0];

#[cfg(test)]
mod developer_teleport;

#[cfg(test)]
mod ordinary_quit_routing;

#[cfg(test)]
mod w64_regional_quest_tests;

#[cfg(test)]
mod w95_vendor_coin_store_regressions;

#[cfg(test)]
mod w104_quest_tests;

#[cfg(test)]
mod music_stand_tests;

#[cfg(test)]
mod t013_objective_events;

#[cfg(test)]
mod t018_station_refresh;

#[cfg(test)]
mod reward_adoption;

#[cfg(test)]
mod s15_npc_transactions;

#[cfg(test)]
mod style_card_use_tests;

#[cfg(test)]
mod l1208_opening_twins;
