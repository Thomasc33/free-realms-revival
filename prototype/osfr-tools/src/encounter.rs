//! Local opening encounters over community-documented native packets.
//!
//! The supplied map, models and story are reference facts. Actor placements,
//! health, waves, damage, timing and rewards are explicitly reconstructed local
//! rules. Callers stage a clone, save it with inventory/progression, then commit.

use crate::{
    abilities::{EffectRecipient, JobEffect},
    character_store::CharacterState,
    npc_notifications::Notification,
    power_ups::{self, PowerUps, Rng},
    terrain::Terrain,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    sync::Arc,
};

mod acts;
mod arena;
mod arena_ai;
mod battle_drops;
mod battle_items;
mod card;
mod behaviour;
pub mod brain;
pub mod combat_rules;
mod combat_scale;
pub mod director;
pub mod facts;
mod field;
mod load;
mod looping;
mod field_marker;
mod skirmish;
pub mod field_rewards;
pub mod kits;
pub mod pacing;
mod pickups;
mod power_up_use;
mod restore;
mod revive;
pub mod scale;
mod shared;
pub mod sim;
mod skills;
mod strikes;
mod threat;
pub mod wire;
pub use self::arena::{MAX_MEMBERS, SharedArena};
use self::arena_ai::ArenaSim;
pub use self::behaviour::{Behaviour, Mode};
use self::combat_rules::CombatRules;
use self::combat_scale::CombatScale;
pub use self::facts::{FightFact, KillFact, Rank};
pub(crate) use self::pickups::QuestPickup;
pub(crate) use self::field::level_refusal;
pub use self::card::MAX_PRIZE_QUANTITY;
use self::card::{Prize, details_packet, prize_bundle, wheel_rows};
use self::field_marker::MarkerSetting;
use self::shared::FieldSim;
pub use self::load::EncounterTemplate;
pub use self::field::field_realm::RealmStaging;
pub use self::shared::{SharedFieldAction, SharedFieldState};
use self::skills::{SkillBuff, SkillDot, SkillEffects};
pub use self::wire::{animation, zone_begin_packet};
// The packet writers live in `wire`; the sibling modules reach them through `super::*`.
#[allow(unused_imports)]
use self::wire::{
    attack_processed, boss_display, combat_flag, encounter_header, encounter_state,
    enemy_health, enemy_hp, game_over, header, menu, minigame, movement, objective,
    objective_complete, player_hp, relevance, instance_relevance, remove, replace_string, respawn_hide, rules,
    left_unfinished, spawn_actor,
};
use self::looping::{composite_effect, is_endless};

/// Upper bound for saved player health (level 20 is about 7,135, 8,205 for a Brawler).
const PLAYER_HEALTH_CAP: u32 = 20_000;

/// Lowest job level a battle difficulty admits (wiki: 1 open, 2 recommended
/// 3+, then 5 / 9 / 13); its enemies scale like a player of that level.
fn difficulty_level(difficulty: i32) -> u32 {
    match difficulty {
        ..=1 => 1,
        2 => 3,
        3 => 5,
        4 => 9,
        _ => 13,
    }
}
/// Job type of combat jobs in the profile definitions (field 3).
const COMBAT_PROFILE_TYPE: i32 = 2;
pub const GUIDE_GUID: u64 = 0x4f50_454e_0000_f001;
/// Personal pickup actors get `"PWUP"` plus a per-player serial (R). They are
/// personal to the killer, so the serial only has to be unique per engine.
const PICKUP_GUID_BASE: u64 = 0x5057_5550_0000_0000;
/// Personal pickup actors live in one engine only (never fanned out).
pub fn is_pickup_guid(guid: u64) -> bool {
    guid & 0xFFFF_FFFF_0000_0000 == PICKUP_GUID_BASE
}
/// SFX_PowerUp_Pickup composite (ActorCompositeEffectDefinitions.xml 15509,
/// Combat Power-ups note 1.1); played at the pickup when it is collected.
const POWER_UP_PICKUP_EFFECT: i32 = 15509;
/// The client's own tutorial line, shown when a second stored kind is refused.
const ONE_POWER_UP_TEXT: &str = "You can have one power up active at a time.";
/// (R) The points a finished goal is worth (its 45/3 award), the `per_objective` default of
/// a fight's score; the results card adds it to kills, time and knockouts left
/// (`director::bind::results_card`).
const OBJECTIVE_AWARD_SCORE: u32 = 5000;
const EXIT: i32 = 101;
const RETRY: i32 = 102;
const ATTACK: i32 = 103;
const START: i32 = 104;
/// A field read past a length its branch already checked: unreachable, refused, not a panic.
const SHORT: &str = "encounter request ended early";

fn invalid(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn valid_position(p: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= 1_000_000.0)
}
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f32>()
        .sqrt()
}
fn horizontal_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ZoneTransition {
    pub zone_id: u32,
    pub name: String,
    pub sky: String,
    pub geometry_id: i32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub tutorial: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EncounterPhase {
    Loading,
    Fighting,
    Won,
    Lost,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EnemyState {
    pub guid: u64,
    pub health: u32,
    pub position: [f32; 3],
    /// A summoned minion that has not been called in yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dormant: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ActiveEncounter {
    pub encounter_id: u32,
    pub instance_id: i32,
    pub phase: EncounterPhase,
    pub return_location: CharacterState,
    pub enemies: Vec<EnemyState>,
    /// Personal collection crates spent in this instance, not the group's shared run.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub material_nodes: BTreeSet<u64>,
    /// The director's saved run, so a relog resumes the fight (`director::RunSave`, P5's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_save: Option<Box<director::RunSave>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EncounterState {
    pub version: u32,
    pub content_sha256: String,
    pub active: Option<ActiveEncounter>,
    pub world_stage: u32,
    pub world_enemies: Vec<EnemyState>,
    pub player_health: u32,
    pub rewarded: BTreeSet<u32>,
    pub next_instance_id: i32,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Actor {
    guid: u64,
    definition_id: i32,
    model_id: i32,
    /// Locale id for the client nameplate; 0 shows the literal `name`, so an
    /// actor with no visible name leaves both empty (pickups below).
    name_id: i32,
    name: String,
    texture_alias: String,
    #[serde(default)]
    tint_alias: String,
    nameplate: Option<director::fight::EnemyPlate>,
    position: [f32; 3],
    /// Initial facing in radians; actors without a heading keep the spawn template's rotation.
    heading: Option<f32>,
    max_health: u32,
    damage: u32,
    /// Server-side content band, never sent to the client. The field and
    /// world/dungeon loaders scale authored health by it (`CombatScale`); only
    /// the field path scales damage too (R).
    /// Absent means level 1; rows with an explicit level are scaled by it (T737).
    #[serde(default = "one")]
    level: u32,
    boss: bool,
    #[serde(default)]
    boss_bar_on_hit: bool,
    #[serde(default)]
    boss_bar_hit_to_results: bool,
    #[serde(default)]
    stages: Vec<u32>,
    /// Summoned minion: absent until the encounter's summoner drops below this percentage of its
    /// health, then appears in a puff (the owner's Troll Summoner notes). Not a goal count.
    #[serde(default)]
    summon_below_percent: Option<u32>,
    /// Skittish (the Troll Summoner, after the owner's notes and design): fights in melee while
    /// its summoned minions stand; alone, it runs from the player, rests, then runs again (R).
    #[serde(default)]
    skittish: bool,
    /// EV: an `event_calendar.json` key; a field enemy or battle starter is there only while
    /// that event runs (`SharedFieldState::set_active_quests`).
    #[serde(default)]
    live_event: Option<String>,
    #[serde(default)]
    overhead_effect_id: Option<i32>,
    /// AddNpc scale; the summoned "small trolls" are shrunken troll models.
    #[serde(default)]
    scale: Option<f32>,
    /// A `behaviours.json` preset name, or `{"preset": ..., overrides}`.
    #[serde(default)]
    behaviour: Option<serde_json::Value>,
    /// Drop table id in `power_ups.json`; absent means this enemy drops nothing (training
    /// dummies and summoned minions stay off the table so they cannot be farmed).
    #[serde(default)]
    power_up_table: Option<String>,
    // The rows below are read by the combat pieces only; the engine itself reads `dormant`.
    /// The catalogue rank (P4); absent follows `boss` (Boss or Normal). A battle row may name
    /// its own when its kind has no catalogue row (`CombatScale::rank_enemy`).
    #[serde(default)]
    rank: Option<Rank>,
    /// Tags that goals, rules and kill facts name (P3, P5, P6).
    #[serde(default)]
    #[allow(dead_code)]
    tags: Vec<String>,
    /// Absent when the fight starts, until woken; unlike `summon_below_percent` it counts to goals.
    #[serde(default)]
    dormant: bool,
}

impl Actor {
    fn shows_boss_bar(&self, health: u32) -> bool {
        self.boss && (health < self.max_health || !(self.boss_bar_on_hit || self.boss_bar_hit_to_results))
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Dungeon {
    id: u32,
    title_id: i32,
    description_id: i32,
    objective_id: i32,
    #[serde(skip)]
    completion_only: bool,
    /// Start-screen picture: MiniGameInfo.IconId (41/114; -1 = default).
    #[serde(default = "no_icon")]
    icon_id: i32,
    zone: ZoneTransition,
    /// The cave's Darkthorne guide (Start/Retry/Exit menu). Overworld battles
    /// have none: they start from the start screen's Go and the first swing.
    #[serde(default)]
    guide: Option<Actor>,
    enemies: Vec<Actor>,
    reward_coins: u32,
    reward_items: Vec<(i32, u32)>,
    #[serde(default)]
    prizes: Vec<Prize>,
    /// The wheel's coin slot (the wiki's "N Coins").
    #[serde(default)]
    wheel_coins: u32,
}
#[derive(Clone, Deserialize)]
struct Content {
    schema_version: u32,
    template_file: String,
    template_sha256: String,
    world: ZoneTransition,
    world_enemies: Vec<Actor>,
    dungeons: Vec<Dungeon>,
    #[serde(skip)]
    template: Vec<u8>,
    /// (definition, guid, home, linked starter) per field enemy row: the quest pin's lookup, which must
    /// outlive `take_shared_fields` moving the live rows into the shared field.
    #[serde(skip)]
    field_sites: Vec<(i32, u64, [f32; 3], Option<u64>)>,
    #[serde(skip)]
    opening_starters: BTreeMap<u64, u32>,
    /// Owner 2026-11-12: an `interactable` world object's guid -> (its position, the starter or
    /// entrance guid its click opens), from `npc_spawns_extra.json` and `npcs/*.json`.
    #[serde(skip)]
    object_links: std::collections::BTreeMap<u64, ([f32; 3], u64)>,
}

/// Overworld enemy that patrols outside the opening's story stages (e.g. the
/// Hooligan Delinquents south of Jones). Loaded from world content, never saved.
/// A spawn group supplies shared policy and the individual respawn timer; the
/// actor keeps its own GUID, home and roam disc. Spawn, hit, HP and defeat use
/// the same packets as the opening's world enemies.
#[derive(Clone, Debug, Deserialize)]
struct FieldActor {
    #[serde(flatten)]
    actor: Actor,
    #[serde(default)]
    respawn_seconds: Option<u32>,
    /// The enemy chases a player within this range and otherwise walks home.
    #[serde(default)]
    aggro_range: Option<f32>,
    #[serde(default)]
    level_band: Option<[u32; 2]>,
    #[serde(default)]
    spawn_area: Option<SpawnArea>,
    #[serde(default)]
    leash_radius: Option<f32>,
    #[serde(default)]
    region: Option<String>,
    #[serde(default)]
    zone_id: u32,
    /// The enemy exists only while one of these quests is active (The owner's
    /// field notes: overworld enemies belong to active quests, like the
    /// opening's stage-gated wolves). Empty means always present.
    #[serde(default)]
    quest_ids: Vec<u32>,
    /// T879: this enemy's combat marker; absent follows the file's shared row.
    #[serde(default)]
    combat_marker: MarkerSetting,
    #[serde(default)]
    #[allow(dead_code)]
    source: serde_json::Value,
    /// Owner 2026-11-12: clicking this enemy opens `instance`'s start card instead of a fight in
    /// the overworld (the original game fought every battle in an instance).
    #[serde(default)]
    instance_enemy: bool,
    /// Owner 2026-11-12: whether it notices and chases a player in the overworld. Off, it only
    /// answers a player who hurts it.
    #[serde(default = "attacks_in_overworld")]
    attacks_in_overworld: bool,
    /// The starter or entrance guid whose start card an `instance_enemy` click opens.
    #[serde(default)]
    instance: Option<u64>,
}

fn attacks_in_overworld() -> bool {
    true
}

/// One always-on population. The group owns the policy shared by its explicit
/// placed actors; each member keeps its own GUID, home position and spawn disc.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldSpawnGroup {
    id: String,
    zone_id: u32,
    region: String,
    respawn_seconds: u32,
    aggro_range: f32,
    #[serde(default)]
    level_band: Option<[u32; 2]>,
    leash_radius: f32,
    behaviour: serde_json::Value,
    members: Vec<u64>,
    source: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
struct SpawnArea {
    id: String,
    centre: [f32; 3],
    radius: f32,
    count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldMotion {
    Idle,
    Chasing,
    Returning,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldContent {
    schema_version: u32,
    /// (R) Knockout "Revive here" price (`revive.rs`); absent: the retail 1,000.
    #[serde(default)]
    paid_revive: Option<revive::PaidRevive>,
    /// T879 (R): the shared combat marker row; absent sends none (`name_id` 0 = the actor's own).
    #[serde(default)]
    combat_marker: Option<Notification>,
    enemies: Vec<FieldActor>,
    #[serde(default)]
    spawn_groups: Vec<FieldSpawnGroup>,
}

#[derive(Clone, Debug)]
struct FieldEnemy {
    actor: Actor,
    respawn_ms: u64,
    aggro_range: f32,
    quest_ids: Vec<u32>,
    present: bool,
    state: EnemyState,
    respawn_at: Option<u64>,
    leash_radius: Option<f32>,
    roam_radius: f32,
    motion: FieldMotion,
    roam_goal: Option<[f32; 3]>,
    pause_until: u64,
    seed: u64,
    target: Option<u64>,
    reset_serial: u64,
    /// The resolved combat marker sent after this enemy's 35/2 (T879).
    marker: Option<Notification>,
    /// L083: who hurt it and by how much (Sanctuary `MobBrain`).
    threat: threat::Threat,
    /// Owner 2026-11-12: the starter or entrance its click opens (`instance_enemy` rows only).
    instance: Option<u64>,
    /// Aggression in open combat. An instance starter never fights outside.
    attacks: bool,
    starter: Option<u32>,
}

/// Overworld battle started from a spawner (red crossed swords): clicking it
/// opens the minigame start screen (41/114 details, not launched); Go sends
/// 41/108 and the player is zoned into the battle's arena. Titles, descriptions and goals are
/// client locale ids (e.g. Encounter 96 "Troll Summoner Madness!" 42056/42059/42071).
#[derive(Clone, Debug, Deserialize)]
struct FieldBattle {
    /// A field body already draws the clickable actor; never draw a second marker.
    #[serde(skip)]
    field_only: bool,
    id: u32,
    title_id: i32,
    description_id: i32,
    objective_id: i32,
    /// One check at victory, not a per-round kill counter. Never changes the win rule.
    #[serde(default)]
    completion_only: bool,
    /// Start-screen difficulty 1..5; 3/4/5 show "Requires a level 5/9/13
    /// combat job" (locale 4199-4201).
    difficulty: i32,
    #[serde(default)]
    required_combat_level: u32,
    spawner: Actor,
    /// T879: this battle's marker; absent follows the file's shared row.
    #[serde(default)]
    combat_marker: MarkerSetting,
    /// The resolved marker sent after the spawner's 35/2.
    #[serde(skip)]
    marker: Option<Notification>,
    /// The instanced arena the battle runs in (e.g. sg_random_encounter_clearing).
    zone: ZoneTransition,
    /// Start-screen picture (MiniGameInfo.IconId); e.g. Images.txt 4543
    /// icon_ui_combatstart_panelgraphic_trollsummonermadness.
    #[serde(default = "no_icon")]
    icon_id: i32,
    #[serde(default)]
    prizes: Vec<Prize>,
    #[serde(default)]
    wheel_coins: u32,
    /// Chance items on a win, beside the prize wheel (`battle_drops.rs`).
    #[serde(default)]
    drops: Vec<battle_drops::BattleDrop>,
    /// Overhead crossed-swords icon on the spawner: an Images.txt id sent as
    /// AddNpc NameplateImageId (1345 icon_minigame_combat_encounter_start_64;
    /// 11968-11970 the easy/medium/hard variants). Which one the live game
    /// sent is not known (R).
    #[serde(default = "default_battle_icon")]
    nameplate_image_id: i32,
    enemies: Vec<Actor>,
    #[serde(default)]
    reward_coins: u32,
    #[serde(default)]
    #[allow(dead_code)]
    source: serde_json::Value,
}

fn one() -> u32 {
    1
}

fn no_icon() -> i32 {
    -1
}

fn default_battle_icon() -> i32 {
    11970
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldBattleFile {
    schema_version: u32,
    #[serde(default)]
    skirmishes: Option<skirmish::Rules>,
    /// T879 (R): the shared battle marker row; absent sends none.
    #[serde(default)]
    combat_marker: Option<Notification>,
    battles: Vec<FieldBattle>,
}

#[derive(Clone, Debug, Default)]
pub struct EncounterReward {
    pub coins: u32,
    /// Only a victory carries a results card. The wheel displays this part of `coins` itself.
    pub victory_wheel_coins: Option<u32>,
    /// (Pile, collector) for the private coin notification after a successful grant.
    pub coin_pickup: Option<(u64, u64)>,
    pub items: Vec<(i32, u32)>,
    /// Chance drops: granted only if the bag has room; a full bag loses the drop silently and never the rest. The developer `realm win` (debug_win) clears them, so the dev route never grants one.
    pub bonus_items: Vec<(i32, u32)>,
    /// Experience for the active (combat) job: battles level combat jobs.
    pub job_xp: u32,
    /// L927: the part of `job_xp` that is one field kill's row XP (0 for a row that pays none). The
    /// active job's per-kill `activity_xp` takes its place when the payout is applied.
    pub kill_xp: u32,
}
#[derive(Debug, Default)]
pub struct EncounterOutcome {
    pub replies: Vec<Vec<u8>>,
    /// Speaker and body for the clicker's own 26/3. Only the trial progress is shared.
    pub dialogue: Option<(u64, u32)>,
    pub changed: bool,
    pub zoning: Option<ZoneTransition>,
    pub rewards: Vec<EncounterReward>,
    pub completed: Option<u32>,
    /// The encounter/dungeon id reported on the **win transition** for regional
    /// `CompleteDungeon` quest credit. `completed` still marks the results Close and
    /// drives the opening story destination; do not use one field for both.
    pub win_completed: Option<u32>,
    /// Positive definition ids defeated here; `0` names no quest target.
    pub defeated: Vec<i32>,
    /// T789: accepted job-ability casts as (ability definition id, the primary target's
    /// enemy definition id; `None` for a cast with no enemy target). Refusals add nothing.
    pub abilities_used: Vec<(i32, Option<u32>)>,
    /// One fact per entry of `defeated`, in the same order.
    pub kills: Vec<KillFact>,
    /// What happened in the fight other than kills.
    pub facts: Vec<FightFact>,
    pub feedback: Option<String>,
    /// Party effects for the gateway; the caster already received their share.
    pub group_heal: Option<GroupHeal>,
}

/// A percentage restore (heart, potion or proc) can coincide with a flat
/// weapon heal or party buff, e.g. a critical Triage with Combat Medicine.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupHeal {
    pub percent: u32,
    pub kill: (u64, u64),
    skill: Option<kits::GroupSkill>,
}

impl GroupHeal {
    pub fn percent(percent: u32, kill: (u64, u64)) -> Self {
        Self { percent, kill, skill: None }
    }
}

#[derive(Clone)]
pub struct EncounterEngine {
    content: Arc<Content>,
    state: EncounterState,
    last_attack: Option<u64>,
    last_tick: Option<u64>,
    /// The whole field simulation; swapped with the shared field as one value.
    field_sim: FieldSim,
    // Player energy for job abilities (session only; full on login) and its
    // next regeneration step, plus each ability slot's cooldown end.
    energy: i32,
    energy_regen_at: u64,
    /// L085: a potion's heal still to come (session only, like energy).
    heal_over_time: Option<restore::HealOverTime>,
    /// Damage, health and tier levels from `combat_scale.json`.
    scale: CombatScale,
    /// Timing and chance rules from `combat_rules.json`.
    rules: Arc<CombatRules>,
    /// The fight run in progress (`director`).
    run: director::RunSlot,
    // One slot per combat piece for its loaded content and session state. Each type is its
    // owner's to fill; they outlive `reset_session` (clear what must not in your own hooks).
    // Boxed: the engine is moved by value on threads near their stack limit, so each slot
    // costs it one pointer however much its owner puts inside.
    #[allow(dead_code)]
    wire_state: Box<wire::WireState>,
    kit_state: Box<kits::KitState>,
    #[allow(dead_code)]
    brain_state: Box<acts::BrainState>,
    #[allow(dead_code)]
    fight_state: Box<director::FightState>,
    // The player's max health and weapon damage multiplier at the active
    // job's level (set by gameplay; level 1 = the base health and x1).
    max_health: u32,
    damage_scale: f32,
    // Crit chance of the active job (0 until gameplay sets the job) and a
    // small deterministic generator for the rolls.
    crit_percent: u32,
    crit_seed: u64,
    // Developer tools: the player takes no damage; the current fight's log.
    god: bool,
    fight_log: Vec<FightEvent>,
    ability_ready: BTreeMap<i32, u64>,
    last_weapon_refusal: Option<u64>,
    skills: SkillEffects,
    player_profile: i32,
    job_level: u32,
    // Where a dropped saved battle started; the gateway moves the character
    // there on login (its saved location is still inside the arena).
    dropped_return: Option<CharacterState>,
    /// One run's enemy clocks and walks; moved in and out with `enter_arena` / `leave_arena`.
    arena: ArenaSim,
    // Readiness is local to the connection. Rejoining never resumes attacks
    // while the client is still loading its scene and models.
    armed: bool,
    // Remove presents the original results screen. Keep the finished server
    // encounter until the player closes it; the client's 39/7 is only an ack.
    results_presented: bool,
    // (R) Metadata only after World takes ownership. No local HP copy remains.
    shared_fields: Option<Arc<BTreeSet<u64>>>,
    shared_sender: Option<u64>,
    // Combat rules are on while a field enemy is engaged.
    field_combat: bool,
    // After an overworld knockout, field enemies ignore the player until then.
    field_grace_until: u64,
    /// When the current overworld knockout was first seen by `tick` (session-only).
    knocked_out_at: Option<u64>,
    /// Coins a paid revive costs (`field_enemies.json` `paid_revive`).
    paid_revive_cost: u32,
    // Shared, as `behaviour_of`: every staged message and tick clones the engine.
    battles: Arc<Vec<FieldBattle>>,
    skirmishes: Option<Arc<skirmish::Policy>>,
    /// Start screen shown for (battle id, instance id); Go (41/108) starts it.
    /// Session-local: cleared by a successful `begin`, by a close/leave
    /// packet, and by Go once the player has left the marker; never saved.
    pending_battle: Option<(u32, i32)>,
    // Ground heights (osfr-terrain grids); without them enemies keep the
    // heights they interpolate.
    terrain: Option<Arc<Terrain>>,
    // Named behaviour presets and every enemy's resolved behaviour by GUID
    // (rebuilt whenever content or presets load; shared, as the engine is cloned every tick).
    behaviour_presets: Arc<BTreeMap<String, Behaviour>>,
    behaviour_of: Arc<BTreeMap<u64, Behaviour>>,
    // Combat power-ups (session only, never saved: a pickup lasts seconds and
    // the held kind is not a bag item, so it cannot be traded or duplicated).
    power_ups: Option<Arc<PowerUps>>,
    power_up_rng: Option<Rng>,
    pickups: Vec<pickups::GroundDrop>,
    next_pickup: u64,
    /// The single stored power-up (kind id in `power_ups.json`). Slice 3 shows
    /// it in the key-3 slot and takes it on use; nothing else reads it.
    held_power_up: Option<String>,
    /// (R) Coins and active-job XP for a field kill (`field_kill_rewards.json`).
    field_rewards: Arc<field_rewards::FieldKillRewards>,
    /// Zone the pickups were dropped in; a different zone clears them.
    pickup_zone: Option<u32>,
    /// World instance this session's scene is bound to (`bind_run_instance`).
    /// A begin-zoning reload (opcode 31) drops the ground pickups even into the
    /// same instance; the held power-up stays (player state).
    pickup_instance: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct FieldParticipant {
    pub guid: u64,
    pub position: [f32; 3],
    pub health: u32,
    pub max_health: u32,
    pub mitigation: f32,
    pub absorb: u32,
    pub dodge: u32,
    pub grace_until: u64,
    pub combat: bool,
    /// (R) Live shared aggro requires an observed NPC. Solo/unit callers use
    /// None; the gateway supplies its final combined NPC set after reconciliation.
    pub known_npcs: Option<BTreeSet<u64>>,
}

/// Terrain heights for the zone the encounter runs in.
#[derive(Clone)]
struct Ground(Option<(Arc<Terrain>, u32)>);

use crate::terrain::MAX_SNAP;

impl Ground {
    /// Snap a position onto the ground (`Terrain::snapped`, the one rule).
    fn snap(&self, p: &mut [f32; 3]) {
        if let Some((t, zone)) = self.0.as_ref() {
            *p = t.snapped(*zone, *p);
        }
    }
    fn snapped(&self, mut p: [f32; 3]) -> [f32; 3] {
        self.snap(&mut p);
        p
    }
    fn has_floor_data(&self) -> bool {
        self.0.as_ref().is_some_and(|(terrain, zone)| {
            terrain.grid(*zone).is_some() || terrain.obstacles().has(*zone)
        })
    }

    /// Field motion must not cross missing terrain or snap over a ledge (R); where it may, the
    /// step stands on the one ground rule. Without a terrain grid, retain the authored height.
    fn field_position(&self, p: [f32; 3]) -> Option<[f32; 3]> {
        self.grounded_position(p, None)
    }

    /// A moving body can already be on a sloping bridge. The ground grid under
    /// the deck is the ravine, not a reason to refuse the step. Keep the tighter
    /// placement rule for props unless the previous footfall was on a dry top.
    fn grounded_position(&self, p: [f32; 3], from: Option<[f32; 3]>) -> Option<[f32; 3]> {
        let Some((terrain, zone)) = &self.0 else { return Some(p) };
        let mesh = terrain.obstacles();
        let Some(grid) = terrain.grid(*zone) else {
            // Room meshes are the floor. Never let the target's Y pull a chase
            // to a different deck, or interpolate into empty space past a ledge.
            let reference = [p[0], from.unwrap_or(p)[1], p[2]];
            let floor = mesh.room_floor(*zone, reference, 1.)?;
            return Some([p[0], floor, p[2]]);
        };
        let height = grid.height_at(p[0], p[2])?;
        // The snow grid over a tunnel is its roof, not an impassable cliff.
        // Stay on nearby collision support; never climb to the surface above.
        if height > p[1] + MAX_SNAP && let Some(from) = from {
            let floor = mesh.room_floor(*zone, [p[0], from[1], p[2]], 1.)?;
            return Some([p[0], floor, p[2]]);
        }
        let lift = crate::terrain::FLOOR_STEP_UP_M;
        if let Some(from) = from
            && height < from[1] - 0.5
            && let Some(deck) = mesh.dry_surface_below(*zone, p[0], p[2], from[1] + 0.5, 1.5)
            && deck > height
            && (deck <= p[1] + lift || mesh.dry_surface_below(
                *zone, from[0], from[2], from[1] + lift, 2. * lift,
            ).is_some())
        {
            return Some([p[0], deck, p[2]]);
        }
        ((height - p[1]).abs() <= MAX_SNAP).then(|| terrain.snapped(*zone, p))
    }
}

/// Go echoes the card's encounter and instance (native 00938f00); the trailing
/// session word pair is absent in short requests. Leave may omit the encounter
/// by writing zero (008A31A0), but must still identify the instance.
pub(crate) fn matches_battle_request(inner: &[u8], battle: u32, instance: i32) -> bool {
    let matches_id = match inner {
        [41, 0, 108, 0, ..] if matches!(inner.len(), 12 | 20) => {
            crate::le::u32(inner, 4) == Some(battle)
        }
        [41, 0, 124, 0, ..] if inner.len() == 12 => crate::le::u32(inner, 4) == Some(battle),
        [41, 0, 109, 0, ..] if inner.len() == 12 => {
            crate::le::u32(inner, 4).is_some_and(|id| id == 0 || id == battle)
        }
        _ => false,
    };
    matches_id && crate::le::i32(inner, 8) == Some(instance)
}

impl EncounterEngine {
    /// Bind the session to its membership instance. `scene_reload` is the
    /// commit's begin-zoning fact: every opcode 31 begin-zoning (body reader
    /// 0x008e4ae0) makes the client reload its scene, including into the same
    /// world instance (a safe-location revive or a same-instance transfer), so
    /// its ground pickups no longer exist there. A changed instance id is a
    /// reload too. The held power-up is player state and stays.
    pub fn bind_run_instance(&mut self, instance: i32, scene_reload: bool) -> io::Result<bool> {
        if instance < 0 {
            return Err(invalid("negative encounter instance"));
        }
        if scene_reload
            || self
                .pickup_instance
                .is_some_and(|previous| previous != instance)
        {
            self.pickups.clear();
        }
        self.pickup_instance = Some(instance);
        if let Some(active) = &mut self.state.active {
            let changed = active.instance_id != instance;
            active.instance_id = instance;
            self.state.next_instance_id = self.state.next_instance_id.max(
                instance
                    .checked_add(1)
                    .ok_or_else(|| invalid("encounter instance exhausted"))?,
            );
            Ok(changed)
        } else {
            Ok(false)
        }
    }
    pub fn field_participant(
        &self,
        guid: u64,
        position: [f32; 3],
        combat: bool,
    ) -> FieldParticipant {
        FieldParticipant {
            guid,
            position,
            health: self.state.player_health,
            max_health: self.max_health,
            mitigation: if self.god {
                0.
            } else {
                self.skills.mitigation()
            },
            absorb: self.kit_state.gear.absorb,
            dodge: self.skills.kit.passive.dodge,
            grace_until: self.field_grace_until,
            combat: combat && !self.active(),
            known_npcs: None,
        }
    }
    pub(crate) fn receive_field_damage(
        &mut self,
        damage: u32,
        _now_ms: u64,
        engaged: bool,
    ) -> EncounterOutcome {
        let mut out = EncounterOutcome::default();
        if damage > 0 && self.state.player_health > 0 {
            self.state.player_health = self.state.player_health.saturating_sub(damage);
            out.changed = true;
            out.replies
                .push(player_hp(self.state.player_health, self.max_health));
            if self.state.player_health == 0 {
                // (R) Hold the knockout; 41/122 chooses the way back up.
                self.skills.kit.survival_heal = None;
                out.replies.extend(self.respawn_window());
            }
        }
        if self.field_combat != engaged && !self.world_stage_fighting() {
            self.field_combat = engaged;
            out.replies.extend([
                rules(engaged),
                combat_flag(132, 0, 0, engaged),
                combat_flag(133, 0, 0, engaged),
            ]);
        }
        out
    }
    pub fn set_terrain(&mut self, terrain: Option<Arc<Terrain>>) {
        self.terrain = terrain;
    }
    fn ground(&self) -> Ground {
        let zone = self
            .dungeon()
            .map_or(self.content.world.zone_id, |d| d.zone.zone_id);
        Ground(self.terrain.clone().map(|t| (t, zone)))
    }

    /// Load `power_ups.json` (also a hot reload). A bad file is an `Err` and
    /// the previous tables stay in force.
    pub fn load_power_ups(&mut self, path: &Path) -> io::Result<()> {
        let power_ups = PowerUps::load(path)?;
        let statuses = &self.skills.kit.statuses;
        if statuses.ids().next().is_some() {
            for id in power_ups.kinds.values().filter_map(|kind| kind.status.as_deref()) {
                if statuses.row(id).is_none() {
                    return Err(invalid(&format!("unknown power-up status {id}")));
                }
            }
        }
        if self.power_up_rng.is_none() {
            self.power_up_rng = Some(Rng::from_entropy()?);
        }
        self.power_ups = Some(Arc::new(power_ups));
        Ok(())
    }

    /// Drop nothing from now on. The balance simulator fights on a clone of
    /// this engine and must not be helped by hearts it never earned.
    pub fn unload_power_ups(&mut self) {
        self.power_ups = None;
        self.pickups.clear();
    }

    /// The stored power-up, if any (slice 3 reads it for the key-3 slot).
    pub fn held_power_up(&self) -> Option<&str> {
        self.held_power_up.as_deref()
    }

    /// No weapon-specific refusal message is recovered. (R) The gameplay cast
    /// gate refuses silently and logs at most once per five seconds per session.
    pub(crate) fn refuse_weapon(&mut self, profile: i32, slot: i32, now_ms: u64) {
        if self
            .last_weapon_refusal
            .is_none_or(|last| now_ms.saturating_sub(last) >= 5_000)
        {
            eprintln!("combat: weapon requirement refused profile={profile} slot={slot}");
            self.last_weapon_refusal = Some(now_ms);
        }
    }

    /// L1212 (A42): the solo player's own guid. A realm's characters are 7, 8 and so on; only a
    /// lab character is 1, so a fixed 1 dropped every other player's basic attack (the client
    /// aims it at itself) and aimed enemy hits at nobody. 1 until gameplay names the player.
    pub(super) fn solo_guid(&self) -> u64 {
        match self.fight_state.player_guid {
            0 => 1,
            guid => guid,
        }
    }

    /// The acting player: a shared field's sender, else the solo player.
    pub(super) fn me(&self) -> u64 {
        self.shared_sender.unwrap_or_else(|| self.solo_guid())
    }

    /// L1212: gameplay names the character before each tick; `handle` takes it from the message.
    pub fn set_player_guid(&mut self, guid: u64) {
        if guid != 0 {
            self.fight_state.player_guid = guid;
        }
    }

    /// The active job's level: max health and weapon damage follow it. A
    /// player at full health stays full; health never exceeds the new max.
    pub fn set_player_job(&mut self, profile: i32, level: u32) -> Vec<Vec<u8>> {
        let mut replies = Vec::new();
        self.set_worn_job(profile, level, true, std::iter::empty(), &mut replies);
        replies
    }

    fn log_fight(
        &mut self,
        time_ms: u64,
        kind: &'static str,
        source: &str,
        target: &str,
        amount: i64,
    ) {
        if self.fight_log.len() >= FIGHT_LOG_CAP {
            self.fight_log.remove(0);
        }
        self.fight_log.push(FightEvent {
            time_ms,
            kind,
            source: source.to_owned(),
            target: target.to_owned(),
            amount,
        });
    }

    /// The developer fight log of the current (or last) fight.
    pub fn fight_log(&self) -> &[FightEvent] {
        &self.fight_log
    }

    pub fn player_health(&self) -> (u32, u32) {
        (self.state.player_health, self.max_health)
    }

    /// Developer: toggle invulnerability; returns the new state.
    pub fn toggle_god(&mut self) -> bool {
        self.god = !self.god;
        self.god
    }

    /// W146: heal the player by `percent` of maximum health (R), clamped to the maximum.
    /// A knocked-out player is not healed. Returns the 38/1 health update.
    pub fn heal_player_percent(&mut self, percent: u32) -> Vec<Vec<u8>> {
        if self.state.player_health == 0 {
            return Vec::new();
        }
        let gain = u64::from(self.max_health) * u64::from(percent.min(100)) / 100;
        let health = u64::from(self.state.player_health) + gain;
        self.state.player_health = health.min(u64::from(self.max_health)) as u32;
        vec![player_hp(self.state.player_health, self.max_health)]
    }

    /// Developer: full health and energy.
    pub fn heal_full(&mut self) -> Vec<Vec<u8>> {
        let was_down = self.state.player_health == 0;
        self.state.player_health = self.max_health;
        self.energy = self.energy_max();
        let mut out = vec![
            player_hp(self.max_health, self.max_health),
            crate::abilities::build_energy(self.energy, self.energy),
        ];
        if was_down {
            out.push(respawn_hide(self.battle_ids()));
            out.push(self.knockout_state(false));
        }
        out
    }

    /// Standing enemies of the active encounter: (guid, position, shielded).
    pub fn standing_enemies(&self) -> Vec<(u64, [f32; 3], bool)> {
        let (Some(d), Some(active)) = (self.dungeon(), self.state.active.as_ref()) else {
            return Vec::new();
        };
        d.enemies
            .iter()
            .zip(&active.enemies)
            .filter(|(_, s)| s.health > 0 && !s.dormant)
            .map(|(a, s)| (a.guid, s.position, self.shielded(a.guid)))
            .collect()
    }

    /// Developer: defeat every standing enemy of the active encounter through
    /// the normal hit path (minions first, so shields drop), finishing it.
    pub fn debug_win(&mut self, now_ms: u64) -> io::Result<EncounterOutcome> {
        let mut total = EncounterOutcome::default();
        if !self.active() {
            total.feedback = Some("No encounter is active.".into());
            return Ok(total);
        }
        for _ in 0..256 {
            let mut standing = self.standing_enemies();
            if standing.is_empty() {
                // L1187 (lead): a paced battle row brings its roster back after a gap (F2's
                // pacing); the debug win plays the waiting rounds out now instead of stopping.
                let Some(due) = self.round_due() else {
                    break;
                };
                let mut round = EncounterOutcome::default();
                self.tick_rounds(due, &mut round);
                skills::merge_skill_outcome(&mut total, round);
                if self.round_due().is_some() {
                    break;
                }
                continue;
            }
            standing.sort_by_key(|(_, _, shielded)| *shielded);
            let (guid, position, shielded) = standing[0];
            // Debug victory runs without arena ticks. Skip only the revival wait, not shields.
            if shielded && let Some(memory) = self.arena.brains.get_mut(&guid) {
                memory.down_until = 0;
                memory.prone = false;
            }
            self.last_attack = None;
            let out = self.strike(guid, position, f32::MAX, u32::MAX / 4, now_ms)?;
            skills::merge_skill_outcome(&mut total, out);
        }
        // T658 review: `realm win` is a debug shortcut, not a loot route, so it
        // pays no chance drop (`realm give` grants one for inspection).
        for reward in &mut total.rewards {
            reward.bonus_items.clear();
        }
        Ok(total)
    }

    fn world_stage_fighting(&self) -> bool {
        self.content.opening_starters.is_empty() && self.content
            .world_enemies
            .iter()
            .zip(&self.state.world_enemies)
            .any(|(a, s)| a.stages.contains(&self.state.world_stage) && s.health > 0)
    }

    pub fn state(&self) -> &EncounterState {
        &self.state
    }
    pub(crate) fn take_material_node(&mut self, guid: u64) -> bool {
        self.state.active.as_mut().is_some_and(|run| run.material_nodes.insert(guid))
    }
    pub fn world(&self) -> &ZoneTransition {
        &self.content.world
    }
    pub fn active(&self) -> bool {
        self.state.active.is_some()
    }
    pub fn zone(&self) -> Option<ZoneTransition> {
        self.dungeon().map(|d| d.zone.clone())
    }
    pub fn supports_location(&self, location: &CharacterState) -> bool {
        location.validate().is_ok()
            && location.zone_id
                == self
                    .dungeon()
                    .map_or(self.content.world.zone_id, |d| d.zone.zone_id)
    }
    pub(crate) fn pending_battle_matches(&self, inner: &[u8]) -> bool {
        self.pending_battle
            .is_some_and(|(battle, instance)| matches_battle_request(inner, battle, instance))
    }

    fn next_battle_instance(&self) -> i32 {
        self.state.next_instance_id.max(self.fight_state.card_instance_floor)
    }

    fn retire_battle_instance(&mut self, instance: i32) {
        // Never wrap to an old Go. At MAX, begin's checked increment refuses the run.
        self.fight_state.card_instance_floor = instance.saturating_add(1);
    }

    pub(crate) fn cancel_battle_card(&mut self) {
        if let Some((_, instance)) = self.pending_battle.take() {
            self.retire_battle_instance(instance);
            self.fight_state.dismissed_battle = None;
        }
        self.fight_state.card_from = None;
    }

    pub fn reset_session(&mut self) {
        self.cancel_battle_card();
        self.skills.clear();
        self.armed = false;
        self.results_presented = false;
        self.fight_state.dismissed_battle = None;
        self.last_attack = None;
        self.last_tick = None;
        self.field_sim.attacks.clear();
        self.field_sim.moving.clear();
        self.arena = ArenaSim::default();
        // Zoning wipes the client's actors, so the pickups go with them. The
        // held power-up stays: it belongs to the player, not the zone.
        self.pickups.clear();
    }
    fn dungeon(&self) -> Option<&Dungeon> {
        self.dungeon_for(self.state.active.as_ref()?.encounter_id)
    }

    fn dungeon_for(&self, id: u32) -> Option<&Dungeon> {
        self.fight_state.rehearsal.as_ref()
            .map(|r| r.dungeon.as_ref())
            .filter(|d| d.id == id)
            .or_else(|| self.content.dungeons.iter().find(|d| d.id == id))
    }

    /// What `begin` asks before anything changes, so an entrance can ask it before it switches jobs.
    pub(crate) fn can_begin(&self, return_location: &CharacterState) -> io::Result<()> {
        return_location.validate()?;
        if self.active() {
            return Err(invalid("encounter already active"));
        }
        if self.state.player_health == 0 {
            return Err(invalid("cannot begin an encounter while knocked out"));
        }
        if return_location.zone_id != self.content.world.zone_id {
            return Err(invalid("encounter return must be the local world"));
        }
        Ok(())
    }

    pub fn begin(
        &mut self,
        id: u32,
        return_location: CharacterState,
        _profile_id: i32,
    ) -> io::Result<EncounterOutcome> {
        self.can_begin(&return_location)?;
        let d = self.dungeon_for(id).ok_or_else(|| invalid("unknown encounter"))?;
        self.admit_battle(id)?;
        let instance_id = self.next_battle_instance();
        let next = instance_id
            .checked_add(1)
            .ok_or_else(|| invalid("encounter instance exhausted"))?;
        let enemies = self.fresh_enemies(d);
        let (zone, guided) = (d.zone.clone(), d.guide.is_some());
        self.state.active = Some(ActiveEncounter {
            encounter_id: id,
            instance_id,
            phase: EncounterPhase::Loading,
            return_location,
            enemies,
            material_nodes: BTreeSet::new(),
            run_save: None,
        });
        self.state.next_instance_id = next;
        self.state.player_health = self.max_health;
        // All starts, including portal Play, retire any open preview.
        self.reset_session();
        self.fight_log.clear();
        let feedback = if guided {
            "Entering the opening cave."
        } else {
            "Entering the battle."
        };
        Ok(EncounterOutcome {
            changed: true,
            zoning: Some(zone),
            feedback: Some(feedback.into()),
            ..Default::default()
        })
    }

    pub fn world_initialization(&self) -> Vec<Vec<u8>> {
        if self.active() {
            return Vec::new();
        }
        let fighting = self.world_stage_fighting();
        let mut packets = vec![
            rules(fighting),
            combat_flag(132, 0, 0, fighting),
            combat_flag(133, 0, 0, fighting),
            player_hp(self.state.player_health, self.max_health),
        ];
        let mut active = Vec::new();
        for (a, s) in self
            .content
            .world_enemies
            .iter()
            .zip(&self.state.world_enemies)
        {
            if a.stages.contains(&self.state.world_stage) && s.health > 0 {
                if self.content.opening_starters.contains_key(&a.guid) {
                    packets.push(wire::spawn_starter(&self.content.template, a, s.position));
                } else {
                    packets.push(self.spawn(a, s.position, 0));
                    packets.extend(enemy_health(a.guid, s.health, a.max_health));
                }
                active.push(a.guid);
            }
        }
        if !active.is_empty() {
            packets.push(relevance(&active, false));
        }
        packets
    }

    pub fn set_world_stage(&mut self, stage: u32) -> EncounterOutcome {
        let stage = self.fight_state.doors.world_stage(stage);
        if self.state.world_stage == stage {
            return EncounterOutcome::default();
        }
        let mut outcome = EncounterOutcome { changed: true, ..Default::default() };
        if !self.active() {
            for a in &self.content.world_enemies {
                if a.stages.contains(&self.state.world_stage) && !a.stages.contains(&stage) {
                    outcome.replies.push(remove(a.guid));
                }
            }
        }
        self.state.world_stage = stage;
        outcome.replies.extend(self.world_initialization());
        outcome
    }

    pub fn on_zone_ready(&mut self, _profile_id: i32, now_ms: u64) -> io::Result<EncounterOutcome> {
        let Some(active) = self.state.active.as_mut() else {
            self.cancel_battle_card();
            let mut replies = self.world_initialization();
            replies.extend(self.field_initialization());
            if self.state.player_health == 0 {
                // (R) A knocked-out player whose scene reloads gets the window back.
                replies.extend(self.respawn_window());
            }
            return Ok(EncounterOutcome {
                replies,
                ..Default::default()
            });
        };
        let loading = active.phase == EncounterPhase::Loading;
        if loading {
            active.phase = EncounterPhase::Fighting;
        }
        self.armed = false;
        self.results_presented = false;
        self.last_tick = Some(now_ms);
        let (Some(active), Some(d)) = (self.state.active.as_ref(), self.dungeon()) else {
            return Err(invalid("unknown encounter"));
        };
        let mut out = EncounterOutcome {
            changed: loading,
            ..Default::default()
        };
        out.replies.push(self.details(d, active, true));
        out.replies
            .push(encounter_state(d.id, active.instance_id, 4));
        out.replies
            .push(encounter_header(107, d.id, active.instance_id));
        out.replies
            .push(encounter_state(d.id, active.instance_id, 5));
        let mut enter = encounter_header(2, d.id, active.instance_id);
        enter.extend(1_u64.to_le_bytes());
        enter.push(0);
        out.replies.push(enter);
        out.replies.push(minigame(17, active.instance_id, d.id));
        out.replies
            .push(rules(active.phase == EncounterPhase::Fighting));
        out.replies.push(combat_flag(
            133,
            d.id,
            active.instance_id,
            active.phase == EncounterPhase::Fighting,
        ));
        out.replies
            .push(player_hp(self.state.player_health, self.max_health));
        let mut guids = Vec::new();
        if let Some(guide) = &d.guide {
            out.replies.push(self.spawn(guide, guide.position, 2));
            guids.push(guide.guid);
        }
        let mut deferred_bars = false;
        for (a, s) in d.enemies.iter().zip(&active.enemies) {
            if s.health > 0 && !s.dormant {
                out.replies.push(self.spawn(a, s.position, 0));
                out.replies.extend(enemy_health(a.guid, s.health, a.max_health));
                guids.push(a.guid);
                if a.shows_boss_bar(s.health) {
                    if a.boss_bar_hit_to_results && self.arena.lead_boss.is_some_and(|lead| lead != a.guid) {
                        deferred_bars = true;
                    } else {
                        out.replies.push(boss_display(a.guid, true));
                    }
                }
            }
        }
        if deferred_bars {
            for (a, s) in d.enemies.iter().zip(&active.enemies) {
                if a.boss_bar_hit_to_results && Some(a.guid) != self.arena.lead_boss
                    && !s.dormant && s.health > 0 && a.shows_boss_bar(s.health)
                {
                    out.replies.push(boss_display(a.guid, true));
                }
            }
        }
        // L1213: the talk cursor only when a guide leads the list; without one, the first enemy
        // took the talk cursor.
        out.replies.extend(instance_relevance(&guids, d.guide.is_some()));
        let directed = self.run_goals(&mut out);
        if !directed {
            let (count, goal) = if d.completion_only {
                (i32::from(active.phase == EncounterPhase::Won), 1)
            } else {
                goal_progress(d, active)
            };
            out.replies.extend(card::goal_opened(&card::goal_row(d.objective_id, false, goal)));
            out.replies.extend(card::goal_counted(d.objective_id, count));
        }
        if active.phase == EncounterPhase::Won {
            if !directed {
                out.replies.extend(card::goal_met(d.objective_id, OBJECTIVE_AWARD_SCORE));
            }
            out.replies.push(game_over(true, active.instance_id, d.id));
        } else if active.phase == EncounterPhase::Lost {
            out.replies.push(game_over(false, active.instance_id, d.id));
        } else {
            out.replies
                .push(encounter_state(d.id, active.instance_id, 6));
            if d.guide.is_some() {
                out.feedback =
                    Some("Speak to Darkthorne and choose Start, or attack when ready.".into());
            }
        }
        // A battle has no guide to say Start: it begins once the arena loads.
        let fighting = active.phase == EncounterPhase::Fighting;
        if d.guide.is_none() && fighting {
            self.armed = true;
        }
        if loading {
            self.run_begin(now_ms, &mut out);
        } else if fighting && self.run.run.is_none() {
            // A relog (or any reload) into a running fight whose run is not in memory.
            self.run_resume(now_ms, &mut out);
        }
        self.enemies_spawned(&guids, now_ms, &mut out);
        self.present_results(now_ms, &mut out);
        Ok(out)
    }

    pub fn handle(
        &mut self,
        inner: &[u8],
        player_guid: u64,
        position: [f32; 3],
        profile_id: i32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        self.set_player_guid(player_guid);
        let Some(op) = crate::le::u16(inner, 0) else {
            return Ok(EncounterOutcome::default());
        };
        if !valid_position(position) {
            return Err(invalid("invalid encounter player position"));
        }
        if op == 39 {
            if inner.len() < 3 {
                return Err(invalid("truncated minigame request"));
            }
            // 41/121 calls HUD:showMain while IsInHub is still true. Only after
            // removal can MiniMap:Configure enable Atlas. The ack names the encounter,
            // not the instance; don't disturb results or a newly opened card.
            if inner[2] == 7 && inner.len() == 15 && inner[7..] == [0xff; 8]
                && let Some(battle) = self.fight_state.dismissed_battle
                && crate::le::u32(inner, 3) == Some(battle)
            {
                self.fight_state.dismissed_battle = None;
                if self.pending_battle.is_none() && !self.active() {
                    return Ok(EncounterOutcome {
                        replies: vec![crate::base_ui::execute_script("MiniMap.Configure", &[])?],
                        ..Default::default()
                    });
                }
            }
            // Game-start ack, end-screen/exit: only our exact active state is accepted.
            if inner[2] == 5 {
                if inner.len() != 15 {
                    return Err(invalid("malformed minigame ready ack"));
                }
                return Ok(EncounterOutcome::default());
            }
            return Ok(EncounterOutcome::default());
        }
        let Some(sub) = crate::le::u16(inner, 2) else {
            return if matches!(op, 26 | 36 | 41) {
                Err(invalid("truncated encounter family header"))
            } else {
                Ok(EncounterOutcome::default())
            };
        };
        match (op, sub) {
            (26, 42) => {
                if inner.len() != 4 {
                    return Err(invalid("malformed minigame end-screen close"));
                }
                if self
                    .state
                    .active
                    .as_ref()
                    .is_some_and(|a| matches!(a.phase, EncounterPhase::Won | EncounterPhase::Lost))
                {
                    self.exit()
                } else {
                    // Closing the start screen releases its pending Go.
                    self.cancel_battle_card();
                    Ok(EncounterOutcome::default())
                }
            }

            (41, 122) => self.resume(inner, now_ms),
            (41, 124) => self.close_offer(inner),
            (41, 109) => {
                if inner.len() != 12 {
                    return Err(invalid("malformed encounter exit"));
                }

                if let Some(a) = &self.state.active {
                    if matches_battle_request(inner, a.encounter_id, a.instance_id) {
                        return self.leave(now_ms);
                    }
                } else if self.pending_battle_matches(inner) {
                    self.cancel_battle_card();
                }
                Ok(EncounterOutcome::default())
            }
            (26, 8) => {
                if inner.len() != 13 || inner[12] > 1 {
                    return Err(invalid("malformed encounter interaction"));
                }
                let guid = crate::le::u64(inner, 4).ok_or_else(|| invalid(SHORT))?;
                if is_pickup_guid(guid) {
                    let mut out = EncounterOutcome::default();
                    self.tick_power_ups(position, now_ms, Some(guid), &mut out);
                    return Ok(out);
                }
                if let Some(home) = self.won_door_exit(guid, position, now_ms) {
                    return home;
                }
                if self.is_battle_spawner(guid) {
                    return Ok(self.battle_screen(guid, position, profile_id));
                }
                if let Some(card) = self.linked_battle_screen(guid, position, profile_id) {
                    return Ok(card);
                }
                Ok(self.interact(guid, position, now_ms))
            }
            (26, 10) => {
                if inner.len() != 16 {
                    return Err(invalid("malformed encounter selection"));
                }
                let guid = crate::le::u64(inner, 4).ok_or_else(|| invalid(SHORT))?;
                let choice = crate::le::i32(inner, 12).ok_or_else(|| invalid(SHORT))?;
                if let (Some(d), Some(active)) = (self.dungeon(), &self.state.active) {
                    if d.guide
                        .as_ref()
                        .is_some_and(|g| guid == g.guid && distance(position, g.position) <= 12.0)
                    {
                        if choice == EXIT {
                            return self.exit();
                        }
                        if choice == RETRY {
                            return self.retry(profile_id, now_ms);
                        }
                        if choice == START
                            && !self.armed
                            && active.phase == EncounterPhase::Fighting
                        {
                            self.armed = true;
                            self.last_tick = Some(now_ms);
                            return Ok(EncounterOutcome {
                                feedback: Some(
                                    "Defend Darkthorne! Defeat the Gloamlings and Gloam King."
                                        .into(),
                                ),
                                ..Default::default()
                            });
                        }
                    }
                }
                if choice == ATTACK {
                    self.attack(guid, position, profile_id, 0, now_ms)
                } else {
                    Ok(EncounterOutcome::default())
                }
            }
            (36, 10) => {
                if inner.len() < 16 {
                    return Err(invalid("truncated encounter ability"));
                }
                let bar = crate::le::i32(inner, 4).ok_or_else(|| invalid(SHORT))?;
                let slot = crate::le::i32(inner, 8).ok_or_else(|| invalid(SHORT))?;
                let target_type = crate::le::i32(inner, 12).ok_or_else(|| invalid(SHORT))?;
                if target_type == 1 {
                    if inner.len() != 32 {
                        return Err(invalid("malformed ground ability"));
                    }
                    return Ok(EncounterOutcome::default());
                }
                if inner.len() != 24 {
                    return Err(invalid("malformed targeted ability"));
                }
                if bar != 1 || slot != 0 || target_type != 0 {
                    return Ok(EncounterOutcome::default());
                }
                let guid = crate::le::u64(inner, 16).ok_or_else(|| invalid(SHORT))?;
                self.basic_cast(guid, player_guid, position, profile_id, slot, now_ms)
            }
            _ => Ok(EncounterOutcome::default()),
        }
    }

    fn interact(&mut self, guid: u64, position: [f32; 3], now_ms: u64) -> EncounterOutcome {
        if let Some(guide) = self.dungeon().and_then(|d| d.guide.as_ref())
            && let Some(active) = &self.state.active
            && guid == guide.guid
            && distance(position, guide.position) <= 12.0
        {
            let phase = &active.phase;
            let entries = if *phase == EncounterPhase::Lost {
                vec![(RETRY, 432500), (EXIT, 4826)]
            } else if *phase == EncounterPhase::Fighting && !self.armed {
                vec![(START, 386175), (EXIT, 4826)]
            } else {
                vec![(EXIT, 4826)]
            };
            return EncounterOutcome {
                replies: vec![menu(guid, &guide.name, &entries, false)],
                ..Default::default()
            };
        }
        if let Some((a, s)) = self.enemy(guid).filter(|(_, s)| s.health > 0) {
            // T889: beyond 3 m (R) from the target's edge, answer a line, not silence.
            let menu = if distance(position, s.position) <= 3.0 + self.target_radius(guid) {
                EncounterOutcome {
                    replies: vec![menu(guid, &a.name, &[(ATTACK, 22498)], true)],
                    ..Default::default()
                }
            } else {
                EncounterOutcome {
                    feedback: Some("Move closer to attack.".into()),
                    ..Default::default()
                }
            };
            self.skills.kit.focus = Some(guid);
            return menu;
        }
        // Not the guide and not a standing enemy: a fight actor (door, captive, talker), if any.
        let mut out = EncounterOutcome::default();
        self.actor_talked(guid, position, now_ms, &mut out);
        out
    }

    fn enemy(&self, guid: u64) -> Option<(&Actor, &EnemyState)> {
        if self.shared_sender.is_some() {
            return self
                .field_sim
                .enemies
                .iter()
                .find(|f| f.present && f.actor.guid == guid && !f.is_starter() && f.motion != FieldMotion::Returning)
                .map(|f| (&f.actor, &f.state));
        }
        if let Some(active) = &self.state.active {
            if active.phase != EncounterPhase::Fighting {
                return None;
            }
            self.dungeon()?
                .enemies
                .iter()
                .zip(&active.enemies)
                .find(|(a, s)| a.guid == guid && !s.dormant)
        } else {
            self.content
                .world_enemies
                .iter()
                .zip(&self.state.world_enemies)
                .find(|(a, _)| a.guid == guid && a.stages.contains(&self.state.world_stage)
                    && !self.content.opening_starters.contains_key(&guid))
                .or_else(|| {
                    self.field_sim
                        .enemies
                        .iter()
                        .find(|f| f.present && f.actor.guid == guid && !f.is_starter())
                        .map(|f| (&f.actor, &f.state))
                })
        }
    }

    pub fn attack(
        &mut self,
        guid: u64,
        position: [f32; 3],
        profile_id: i32,
        slot: i32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        if !valid_position(position) || !(0..=4).contains(&slot) {
            return Err(invalid("invalid encounter attack"));
        }
        if self.state.player_health == 0 {
            return Ok(EncounterOutcome::default());
        }
        self.basic_strike(guid, position, profile_id, slot, now_ms)
    }

    pub fn tick(
        &mut self,
        position: [f32; 3],
        profile_id: i32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        let mut out = self.tick_encounter(position, profile_id, now_ms)?;
        self.arena.pace.center = Some(position);
        self.tick_rounds(now_ms, &mut out);
        self.tick_power_ups(position, now_ms, None, &mut out);
        Ok(out)
    }

    fn tick_encounter(
        &mut self,
        position: [f32; 3],
        _profile_id: i32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        if !valid_position(position) {
            return Err(invalid("invalid encounter player position"));
        }
        if self.state.player_health > 0 {
            self.knocked_out_at = None;
        } else if self.state.active.is_none() {
            let at = *self.knocked_out_at.get_or_insert(now_ms);
            if now_ms >= at.saturating_add(self.rules.revive.auto_ms) {
                return Ok(self.revive_at_safe_location(now_ms));
            }
        }
        if let Some(exit) = self.unclosed_results_exit(now_ms) {
            return exit;
        }
        // The run's own clock goes first, on every call: a run keeps time while the player is
        // down, the fight is not armed yet, or less than a tick has passed.
        let mut energy = EncounterOutcome::default();
        self.run_tick(position, now_ms, &mut energy);
        if self
            .state
            .active
            .as_ref()
            .is_some_and(|a| a.phase != EncounterPhase::Fighting)
            || (self.active() && !self.armed)
            || self.state.player_health == 0
        {
            return Ok(energy);
        }
        let elapsed = self.last_tick.map_or(100, |t| now_ms.saturating_sub(t));
        if elapsed < 100 {
            return Ok(energy);
        }
        self.last_tick = Some(now_ms);
        self.tick_job_effects(now_ms, &mut energy)?;
        self.tick_heal_over_time(now_ms, &mut energy);
        if self
            .state
            .active
            .as_ref()
            .is_some_and(|a| a.phase != EncounterPhase::Fighting)
        {
            return Ok(energy);
        }
        self.regenerate_energy(now_ms, &mut energy);
        self.regenerate_health(now_ms, &mut energy);
        let mut out = energy;
        let mut total_damage = self.tick_solo_arena(position, now_ms, elapsed, &mut out);
        if !self.active() && self.shared_fields.is_none() {
            self.tick_field(
                position,
                now_ms,
                elapsed,
                &mut out,
                &mut total_damage,
                None,
                &mut Vec::new(),
            );
            self.tick_wanderers_for(
                &[self.field_participant(self.solo_guid(), position, true)],
                now_ms,
                elapsed,
                &mut out,
            );
        }
        // Enemy swings can be shared, but each member owns their poison and its clock.
        total_damage = total_damage.saturating_add(self.skills.kit.book.poison_damage(now_ms));
        self.take_enemy_damage(total_damage, now_ms, &mut out);
        if self.arena.acting.is_none() {
            self.react_to_arena_hits(now_ms, &mut out)?;
        }
        self.present_results(now_ms, &mut out);
        Ok(out)
    }

    fn present_results(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        if self.results_presented {
            return;
        }
        let (Some(active), Some(d)) = (&self.state.active, self.dungeon()) else {
            return;
        };
        if matches!(active.phase, EncounterPhase::Won | EncounterPhase::Lost) {
            if active.phase == EncounterPhase::Lost {
                // The native target listens to the boss registry even over
                // results. Unregister living bosses without killing/removing
                // them; Retry's normal spawn registers their display again.
                for (actor, state) in d.enemies.iter().zip(&active.enemies) {
                    if actor.boss && state.health > 0 {
                        out.replies.push(boss_display(actor.guid, false));
                    }
                }
            }
            // The original Flash screen automatically closes if Lua has no
            // score/stat/reward pages. Populate its score data before Show.
            out.replies.push(self.results_card(active, now_ms));
            // Native OnGameOver only stores results. LeaveMiniGame (39/19)
            // calls the Lua score screen; zoning here would cover that screen.
            out.replies
                .push(minigame(19, active.instance_id, active.encounter_id));
            self.results_presented = true;
        }
    }

    fn close_fight_bars(&self, active: &ActiveEncounter, replies: &mut Vec<Vec<u8>>) {
        let Some(d) = self.dungeon_for(active.encounter_id) else { return };
        for (actor, state) in d.enemies.iter().zip(&active.enemies) {
            if !state.dormant && actor.shows_boss_bar(state.health)
                && (actor.boss_bar_hit_to_results || (active.phase == EncounterPhase::Lost && state.health > 0))
            {
                replies.push(boss_display(actor.guid, false));
            }
        }
    }

    pub fn exit(&mut self) -> io::Result<EncounterOutcome> {
        self.exit_to_world(false)
    }

    fn exit_to_world(&mut self, native_quit: bool) -> io::Result<EncounterOutcome> {
        let Some(a) = self.state.active.take() else {
            return Ok(EncounterOutcome::default());
        };
        self.fight_state.over_since = None;
        let native_quit = std::mem::take(&mut self.fight_state.leave_card) || native_quit;
        let mut zone = self.content.world.clone();
        zone.zone_id = a.return_location.zone_id;
        zone.position = a.return_location.position;
        zone.rotation = a.return_location.rotation;
        let results_presented = self.results_presented;
        let was_down = self.state.player_health == 0;
        let mut replies = Vec::new();
        if was_down {
            // Left while lying down: the knockout window does not come along.
            replies.push(respawn_hide((a.encounter_id, a.instance_id)));
        }
        replies.extend([
            rules(false),
            combat_flag(132, 0, 0, false),
            combat_flag(133, a.encounter_id, a.instance_id, false),
        ]);
        if !results_presented {
            self.close_fight_bars(&a, &mut replies);
            // A guide or server exit lacks QuitMiniGame's no-score flag; unlink
            // first there so 39/19 cannot open a results screen during zoning.
            if !native_quit {
                replies.push(wire::terminate(a.encounter_id, a.instance_id));
            }
            replies.extend(left_unfinished(a.instance_id, a.encounter_id));
        }
        if native_quit {
            // 39/19 enters leave state 5 even without a row (009bf190). Finish
            // with 41/121: reset the manager (009bef50) and unlink the combat
            // row MyStuffBrowser reads via GetMinigameType (00c468c0, column 4).
            replies.push(wire::terminate(a.encounter_id, a.instance_id));
        }
        self.release_player_statuses(&mut replies);
        let rehearsal = self.in_rehearsal();
        if rehearsal {
            self.end_rehearsal();
            replies.push(crate::abilities::build_energy(self.energy, self.energy_max()));
        } else {
            self.state.player_health = self.max_health;
        }
        replies.push(player_hp(self.state.player_health, self.max_health));
        if was_down {
            // A lost run left the player knocked out: they leave standing (L1236).
            replies.push(self.knockout_state(false));
        }
        self.remove_pickups(&mut replies);
        // A73: the Goals panel keeps a left battle's rows unless told to clear.
        replies.extend(crate::minigame::goal_panel_clear_packets());
        self.reset_session();
        self.run_closed();
        let completed = a.phase == EncounterPhase::Won && !rehearsal;
        Ok(EncounterOutcome {
            changed: true,
            zoning: Some(zone),
            completed: completed.then_some(a.encounter_id),
            replies,
            ..Default::default()
        })
    }

    pub fn retry(&mut self, _profile_id: i32, _now_ms: u64) -> io::Result<EncounterOutcome> {
        // A dungeon exists exactly while an encounter is active (`dungeon`).
        let Some(d) = self.dungeon() else {
            return Ok(EncounterOutcome::default());
        };
        let enemies = self.fresh_enemies(d);
        let lost = |a: &&mut ActiveEncounter| a.phase == EncounterPhase::Lost;
        let Some(a) = self.state.active.as_mut().filter(lost) else {
            return Ok(EncounterOutcome::default());
        };
        a.enemies = enemies;
        a.phase = EncounterPhase::Loading;
        self.fight_state.over_since = None;
        let mut replies = Vec::new();
        self.release_player_statuses(&mut replies);
        let stood_up = (self.state.player_health == 0).then(|| self.knockout_state(false));
        replies.extend(stood_up);
        self.remove_pickups(&mut replies);
        // A73: the retry's 47/1 rows would be skipped as known ids, keeping the old counts.
        replies.extend(crate::minigame::goal_panel_clear_packets());
        self.state.player_health = self.max_health;
        self.reset_session();
        self.run_closed();
        Ok(EncounterOutcome {
            changed: true,
            zoning: self.zone(),
            replies,
            ..Default::default()
        })
    }

}

fn validate_zone(z: &ZoneTransition) -> io::Result<()> {
    if z.name.is_empty()
        || z.name.len() > 128
        || !z
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || z.sky.len() > 128
        || !z
            .sky
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        || !valid_position(z.position)
        || !valid_position(z.rotation)
    {
        return Err(invalid("invalid zone definition"));
    }
    Ok(())
}
fn validate_actor(a: &Actor) -> io::Result<()> {
    if a.guid <= 1
        || a.model_id <= 0
        || a.name_id < 0
        || a.definition_id < 0
        || a.name.is_empty()
        || a.name.len() > 120
        || a.name.chars().any(char::is_control)
        || a.texture_alias.len() > 120
        || !valid_position(a.position)
        || a.max_health == 0
        || a.max_health > 100000
        || a.damage > 1000
        || !(1..=20).contains(&a.level)
        || a.stages.len() > 32
        || a.power_up_table
            .as_ref()
            .is_some_and(|t| t.is_empty() || t.len() > 64)
        || a.tags.len() > 16
        || a.tags.iter().any(|t| t.is_empty() || t.len() > 64)
    {
        return Err(invalid("invalid encounter actor"));
    }
    Ok(())
}
/// Saved enemies are absolute health but the scale file is tunable: clamp each to the loaded max
/// (a full-health enemy stays full when the scale drops), then check the rest.
fn restore_enemies(states: &mut [EnemyState], actors: &[Actor]) -> io::Result<()> {
    for (s, a) in states.iter_mut().zip(actors) {
        s.health = s.health.min(a.max_health);
    }
    if states.len() != actors.len()
        || states.iter().zip(actors).any(|(s, a)| {
            s.guid != a.guid || s.health > a.max_health || !valid_position(s.position)
        })
    {
        return Err(invalid("invalid saved enemies"));
    }
    Ok(())
}
fn enemy_state(a: &Actor) -> EnemyState {
    EnemyState {
        guid: a.guid,
        health: a.max_health,
        position: a.position,
        dormant: a.dormant || a.summon_below_percent.is_some(),
    }
}
/// (defeated goal enemies, goal enemies). Summoned minions are not goals.
fn goal_progress(d: &Dungeon, active: &ActiveEncounter) -> (i32, i32) {
    let goals = d
        .enemies
        .iter()
        .zip(&active.enemies)
        .filter(|(a, _)| a.summon_below_percent.is_none());
    let (mut down, mut total) = (0, 0);
    for (_, s) in goals {
        total += 1;
        if s.health == 0 {
            down += 1;
        }
    }
    (down, total)
}

/// One line of the developer fight log (Studio): who did what to whom.
#[derive(Clone, Debug, Serialize)]
pub struct FightEvent {
    pub time_ms: u64,
    pub kind: &'static str,
    pub source: String,
    pub target: String,
    pub amount: i64,
}
const FIGHT_LOG_CAP: usize = 600;
