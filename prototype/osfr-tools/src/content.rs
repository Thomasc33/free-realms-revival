//! Versioned offline content records. Loader cross-reference checks are (R)
//! packaging invariants; they do not claim historical server policy.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fmt, fs,
    path::{Path, PathBuf},
};

pub const SCHEMA_VERSION: u32 = 1;

/// The server's bundled authored content directory.
pub fn bundled_content() -> PathBuf {
    shipped_folder("content", "data/content")
}

/// A folder that comes with the server. Tests and a developer's debug build take it from the
/// repository, `in_crate`.
#[cfg(any(test, debug_assertions))]
pub fn shipped_folder(_beside: &str, in_crate: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(in_crate)
}

/// A folder that comes with the server: `beside` the running program, as the releases pack it. The
/// repository's path must not be in a released program: it names the home folder of whoever built it
/// (`packaging/sign_release.py` refuses such a program).
#[cfg(not(any(test, debug_assertions)))]
pub fn shipped_folder(beside: &str, _in_crate: &str) -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    program.with_file_name(beside)
}

/// The NPC content set `Gameplay::load` binds: the save's own directory when it
/// carries the NPC package, else the bundled content.
pub fn npc_content(directory: &Path) -> PathBuf {
    if directory.join("npc_spawns_extra.json").is_file() && directory.join("npcs").is_dir() {
        directory.to_path_buf()
    } else {
        bundled_content()
    }
}

/// Whether that set has what the NPC interaction layer (and its coin shop)
/// needs. `Gameplay::load` binds both from this one rule.
pub fn npc_shop_enabled(content: &Path) -> bool {
    content.join("npcs").is_dir()
        && content.join("stores.json").is_file()
        && content.join("vendors.json").is_file()
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    content = "evidence",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum SourceTag {
    Client(String),
    Video(String),
    Wiki(String),
    Reconstructed(String),
    #[serde(rename = "legacy-data")]
    LegacyData(String),
}

impl SourceTag {
    pub(crate) fn evidence(&self) -> &str {
        match self {
            Self::Client(value)
            | Self::Video(value)
            | Self::Wiki(value)
            | Self::Reconstructed(value)
            | Self::LegacyData(value) => value,
        }
    }

    pub(crate) fn is_reconstructed(&self) -> bool {
        matches!(self, Self::Reconstructed(_))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VersionedFile<T> {
    pub schema_version: u32,
    pub records: Vec<T>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub id: u32,
    pub name: String,
    pub geometry_id: Option<u32>,
    pub zone_type: Option<i32>,
    pub tutorial: Option<bool>,
    pub sky: Option<String>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Rotation {
    Heading(f32),
    Quaternion([f32; 4]),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    pub position: [f32; 3],
    /// (R) Preserves startup NPC float4's fourth component without naming its meaning.
    pub position_w: Option<f32>,
    pub rotation: Rotation,
    pub scale: Option<f32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NpcRole {
    Vendor,
    QuestGiver,
    Ambient,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NpcSpawn {
    pub actor_id: u64,
    pub zone_id: u32,
    pub model_id: u32,
    pub name_string_id: u32,
    pub transform: Transform,
    /// One spawn may serve multiple roles; each role still needs provenance.
    pub role: Vec<NpcRole>,
    pub quest_ids: Vec<u32>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointOfInterest {
    pub id: u32,
    pub zone_id: u32,
    pub name_string_id: u32,
    pub transform: Transform,
    pub icon_id: Option<u32>,
    /// Startup opcode 57 crosswalk fields; meanings remain unresolved where noted.
    pub location_id: Option<u32>,
    pub notification_type: Option<u32>,
    pub sub_name_string_id: Option<u32>,
    pub unknown_field: Option<u32>,
    pub breadcrumb_quest_id: Option<u32>,
    pub teleport_location_id: Option<u32>,
    pub atlas_name: Option<String>,
    pub unknown_trailing_field: Option<u32>,
    pub source: Vec<SourceTag>,
}

/// Content-facing item data. `startup_catalogues::ItemDefinition` is a borrowed
/// wire-record view, so it is not suitable as a deserialized catalogue row.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: i32,
    pub name_string_id: u32,
    pub description_string_id: Option<u32>,
    pub category_id: Option<i32>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ItemGrant {
    pub definition_id: i32,
    pub count: u32,
    pub source: Vec<SourceTag>,
}

/// Content-facing grant, shaped for conversion to `rewards::RewardGrant`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RewardGrant {
    pub coins: u32,
    pub items: Vec<ItemGrant>,
    /// Keys are the client profile IDs used by `rewards::RewardGrant::job_xp`.
    pub job_xp: BTreeMap<i32, u32>,
    /// L1241: `recipes.json` recipe ids a finished quest teaches (a wiki "<name> Recipe" reward
    /// no client pattern item carries, such as Breaking a Sweat's Motorsmith Gloves).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipe_ids: Vec<u32>,
    pub source: Vec<SourceTag>,
}

/// Supplies and instruction delivered once on acceptance, never part of the turn-in payout.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuestAcceptance {
    #[serde(default)]
    pub recipe_ids: Vec<u32>,
    #[serde(default)]
    pub items: Vec<ItemGrant>,
}

/// (R) T787: an authored bound on one settled minigame result. Every unset field is
/// unconstrained; a requirement with no bound at all is refused (it would only flip the
/// objective kind and could never credit), and a bound on a fact the producer does not
/// report cannot be met.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MinigameRequirement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_elapsed_seconds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_placement: Option<u8>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_knockout: bool,
}

/// (R) T787 sanity bounds for authored `finish_minigame` requirements. They are not
/// retail values; they keep a content typo from authoring an unreachable goal.
pub(crate) const MAX_MINIGAME_SCORE: u32 = 1_000_000_000;
pub(crate) const MAX_MINIGAME_ELAPSED_SECONDS: u32 = 86_400;
/// One derby results list (`derby::MAX_DERBY_DRIVERS`): the most placements a match
/// can report.
pub(crate) const MAX_MINIGAME_PLACEMENT: u8 = crate::derby::MAX_DERBY_DRIVERS as u8;

/// Only these settled movies have authored score goals. Their numbers are
/// client-reported, never facts for a server-measured result requirement.
pub(crate) fn reports_movie_score(id: u32) -> bool {
    matches!(id, 79 | 137 | 180 | 188)
}

impl MinigameRequirement {
    pub(crate) fn valid(&self) -> bool {
        (self.min_score.is_some()
            || self.max_elapsed_seconds.is_some()
            || self.max_placement.is_some()
            || self.no_knockout)
            && self
                .min_score
                .is_none_or(|score| (1..=MAX_MINIGAME_SCORE).contains(&score))
            && self
                .max_elapsed_seconds
                .is_none_or(|seconds| (1..=MAX_MINIGAME_ELAPSED_SECONDS).contains(&seconds))
            && self
                .max_placement
                .is_none_or(|placement| (1..=MAX_MINIGAME_PLACEMENT).contains(&placement))
    }
}

/// (R) T790: the family one `any_of` goal counts. A goal's alternatives are all one
/// family, so the journal, marker and event rules can treat them as one target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AnyOfFamily {
    TalkToNpc,
    CollectItem,
    GatherResource,
    /// Combat design section 12: "defeat any of these kinds" as plain `defeat` leaves.
    Defeat,
    CompleteDungeon,
    FinishMinigame,
}

/// One leaf of a [`ContentGoal::AnyOf`]. The leaf names only the id the event carries;
/// the goal's single `count` is the shared total. No per-leaf provenance: the goal's
/// `source` carries it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AnyOfTarget {
    TalkToNpc { npc_id: u64 },
    CollectItem { item_id: i32 },
    GatherResource { resource_id: u32 },
    /// One enemy definition; the leaf has no place or condition of its own.
    Defeat { model_id: u32 },
    /// One terminal battle win, under the same id as the plain goal.
    CompleteDungeon { encounter_id: u32 },
    FinishMinigame { minigame_id: u32 },
}

impl AnyOfTarget {
    pub(crate) fn family(&self) -> AnyOfFamily {
        match self {
            Self::TalkToNpc { .. } => AnyOfFamily::TalkToNpc,
            Self::CollectItem { .. } => AnyOfFamily::CollectItem,
            Self::GatherResource { .. } => AnyOfFamily::GatherResource,
            Self::Defeat { .. } => AnyOfFamily::Defeat,
            Self::CompleteDungeon { .. } => AnyOfFamily::CompleteDungeon,
            Self::FinishMinigame { .. } => AnyOfFamily::FinishMinigame,
        }
    }

    /// The positive id a matching event must carry, across the families.
    fn target_id(&self) -> Option<u64> {
        match self {
            Self::Defeat { model_id } => (*model_id != 0).then_some(u64::from(*model_id)),
            Self::FinishMinigame { minigame_id } => (*minigame_id != 0).then_some(u64::from(*minigame_id)),
            Self::CompleteDungeon { encounter_id } => {
                (*encounter_id != 0).then_some(u64::from(*encounter_id))
            }
            Self::TalkToNpc { npc_id } => (*npc_id != 0).then_some(*npc_id),
            Self::CollectItem { item_id } => u64::try_from(*item_id).ok().filter(|id| *id > 0),
            Self::GatherResource { resource_id } => {
                (*resource_id != 0).then_some(u64::from(*resource_id))
            }
        }
    }
}

/// (R) T790: one `any_of` names 2 to 16 alternatives of one family (a lure shop sells 13).
pub(crate) const MIN_ANY_OF_ALTERNATIVES: usize = 2;
pub(crate) const MAX_ANY_OF_ALTERNATIVES: usize = 16;

/// The authored `any_of` shape: 2..=16 alternatives of one family, each with a positive
/// id, no repeated target. Both quest loaders call this, so the flat and split paths
/// refuse the same JSON for the same reason.
pub(crate) fn validate_any_of(
    alternatives: &[AnyOfTarget],
    count: u32,
) -> Result<(), &'static str> {
    if !(MIN_ANY_OF_ALTERNATIVES..=MAX_ANY_OF_ALTERNATIVES).contains(&alternatives.len()) {
        return Err("any_of goal requires 2 to 16 alternatives");
    }
    if !(1..=crate::quest_engine::MAX_COUNT).contains(&count) {
        return Err("any_of goal count must be 1..=MAX_COUNT");
    }
    let family = alternatives.first().map(AnyOfTarget::family);
    if alternatives
        .iter()
        .any(|alternative| Some(alternative.family()) != family)
    {
        return Err("any_of goal alternatives must all be one family");
    }
    // At most eight ids, so a linear scan beats a set allocation.
    let mut seen = Vec::new();
    for alternative in alternatives {
        let id = alternative
            .target_id()
            .ok_or("any_of goal alternative target must be positive")?;
        if seen.contains(&id) {
            return Err("any_of goal must not repeat an alternative target");
        }
        seen.push(id);
    }
    Ok(())
}

/// (R) Combat design section 12: what must also be true of a kill for a `defeat` goal to count
/// it. Every field narrows; a goal's `with` names at least one.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DefeatWith {
    /// One name on the kill's credit list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo: bool,
    /// The credited player's active profile (job) id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u32>,
    /// The ability that landed the kill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ability_id: Option<i32>,
    /// The item (a borrowed weapon, a thrown consumable) that landed the kill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<i32>,
}

/// (R) The most enemy kinds one `defeat` goal lists.
pub(crate) const MAX_DEFEAT_KINDS: usize = 16;
/// (R) The longest fight goal name a `fight_goal` step may carry.
pub(crate) const MAX_FIGHT_GOAL_CHARS: usize = 64;

/// The authored `defeat` shape. One kind (`model_id`), several (`kinds`) or, with a place,
/// none at all ("enemies in Briarheart Caverns 0/30"). Both quest loaders call this.
pub(crate) fn validate_defeat(goal: &ContentGoal) -> Result<(), &'static str> {
    let ContentGoal::Defeat {
        model_id,
        kinds,
        count,
        in_fight,
        in_area,
        in_zone,
        with,
        ..
    } = goal
    else {
        return Ok(());
    };
    if !(1..=crate::quest_engine::MAX_COUNT).contains(count) {
        return Err("defeat goal count must be 1..=MAX_COUNT");
    }
    if *model_id != 0 && !kinds.is_empty() {
        return Err("defeat goal names model_id or kinds, not both");
    }
    if kinds.len() > MAX_DEFEAT_KINDS || kinds.contains(&0) {
        return Err("defeat goal kinds must be 1 to 16 positive ids");
    }
    if kinds
        .iter()
        .enumerate()
        .any(|(index, kind)| kinds[..index].contains(kind))
    {
        return Err("defeat goal must not repeat a kind");
    }
    if *in_fight == Some(0) || *in_area == Some(0) {
        return Err("defeat goal in_fight and in_area must be positive");
    }
    // Zone 0 is the open world, so `in_zone` has no zero rule.
    let placed = in_fight.is_some() || in_area.is_some() || in_zone.is_some();
    if *model_id == 0 && kinds.is_empty() && !placed {
        return Err("defeat goal needs model_id, kinds or a place");
    }
    if let Some(with) = with {
        if *with == DefeatWith::default() {
            return Err("defeat goal `with` needs at least one condition");
        }
        if with.job == Some(0)
            || with.ability_id.is_some_and(|id| id <= 0)
            || with.item_id.is_some_and(|id| id <= 0)
        {
            return Err("defeat goal `with` ids must be positive");
        }
    }
    Ok(())
}

/// The authored `interact_actor` shape. A plain step names one drawn actor. A `guarded` step
/// is a captive: one actor by guid, or `count` actors of one kind.
pub(crate) fn validate_interact_actor(goal: &ContentGoal) -> Result<(), &'static str> {
    let ContentGoal::InteractActor {
        actor_guid,
        actor_kind_id,
        count,
        guarded,
        job,
        ..
    } = goal
    else {
        return Ok(());
    };
    if *job == Some(0) {
        return Err("interact_actor job must be positive");
    }
    if !*guarded {
        return if *actor_guid == 0 || actor_kind_id.is_some() || count.is_some() || job.is_some() {
            Err("interact_actor needs a positive actor_guid; actor_kind_id, count and job need guarded")
        } else {
            Ok(())
        };
    }
    if *actor_kind_id == Some(0) || (*actor_guid == 0) == actor_kind_id.is_none() {
        return Err("guarded interact_actor names one positive actor_guid or one actor_kind_id");
    }
    if count.is_some_and(|count| {
        !(1..=crate::quest_engine::MAX_COUNT).contains(&count) || (*actor_guid != 0 && count != 1)
    }) {
        return Err("guarded interact_actor count must be 1..=MAX_COUNT, and 1 for one actor");
    }
    Ok(())
}

/// A fight goal name: 1..=64 printable ASCII characters without spaces (the `id` of a fight
/// objective, design section 10).
pub(crate) fn valid_fight_goal(goal: &str) -> bool {
    (1..=MAX_FIGHT_GOAL_CHARS).contains(&goal.len()) && goal.bytes().all(|b| b.is_ascii_graphic())
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

/// Facts from the five-level Artifact Hunt, distinct from a whole-run win.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactCount {
    Started,
    Levels,
    BestLevel,
    Bowls,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContentGoal {
    /// Defeat `count` enemies. `model_id` is one enemy definition id (the shape every shipped
    /// quest uses). (R) Section 12 adds: `kinds` for several definitions, `in_fight` /
    /// `in_area` / `in_zone` for a place (kinds then optional), and `with` for a condition.
    Defeat {
        id: u32,
        #[serde(default, skip_serializing_if = "is_zero")]
        model_id: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        kinds: Vec<u32>,
        count: u32,
        /// A battle, dungeon or fight id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_fight: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_area: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_zone: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<DefeatWith>,
        source: Vec<SourceTag>,
    },
    /// (R) Section 12: the player's run of this battle, dungeon or fight began.
    EnterFight {
        id: u32,
        fight_id: u32,
        source: Vec<SourceTag>,
    },
    /// (R) Section 12: a counted goal inside one fight ("Defend Darkthorne from the Gloam
    /// 0/3"). `goal` is the fight objective's id.
    FightGoal {
        id: u32,
        fight_id: u32,
        goal: String,
        count: u32,
        source: Vec<SourceTag>,
    },
    TalkToNpc {
        id: u32,
        npc_id: u64,
        /// Locale id the NPC says when this step is done (Call the Crew!: Shakey's
        /// "Tell Ricky I'll come fix his car", 94258).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dialogue_string_id: Option<u32>,
        /// T543: the step's multi-line conversation. A step without lines keeps the
        /// single `dialogue_string_id` behavior.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<crate::quest_dialogue::DialogueLine>,
        /// T543: the Talk starts the conversation but does not complete the step; the
        /// finished conversation does (`QuestEvent::DialogueFinished`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        complete_after_dialogue: bool,
        source: Vec<SourceTag>,
    },
    /// (R) T786: the Talk step hands `quantity` of `item_id` to one NPC. The server takes
    /// them from the bag in the same transaction that credits the step
    /// (`gameplay/quest_delivery.rs`).
    DeliverItem {
        id: u32,
        npc_id: u64,
        item_id: i32,
        quantity: u32,
        source: Vec<SourceTag>,
    },
    CollectItem {
        id: u32,
        item_id: i32,
        quantity: u32,
        source: Vec<SourceTag>,
    },
    ReachPoi {
        id: u32,
        poi_id: u32,
        // W104 explicit reach geometry (quest_engine::RuntimeGoal::ReachPoi).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zone_id: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<[f32; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radius: Option<f32>,
        source: Vec<SourceTag>,
    },
    VisitZone {
        id: u32,
        zone_id: u32,
        source: Vec<SourceTag>,
    },
    /// (R) The character's job rank reaches `level`: one authoritative server fact
    /// from the `Profiles::rank` 100-XP curve. `profile_id` is a jobs.json profile id.
    JobLevel {
        id: u32,
        profile_id: i32,
        level: u8,
        source: Vec<SourceTag>,
    },
    // W104 runtime kinds; same fields as quest_engine::RuntimeGoal.
    GatherResource {
        id: u32,
        resource_id: u32,
        quantity: u32,
        source: Vec<SourceTag>,
    },
    /// (R) T503: pick up `quantity` quest-only world nodes of one `quest_nodes.json` type.
    CollectNode {
        id: u32,
        node_type: String,
        quantity: u32,
        source: Vec<SourceTag>,
    },
    CraftRecipe {
        id: u32,
        recipe_id: u32,
        quantity: u32,
        source: Vec<SourceTag>,
    },
    FinishMinigame {
        id: u32,
        minigame_id: u32,
        count: u32,
        /// (R) T787: a settled result must also meet these facts. Absent keeps the
        /// id-only objective the server has always credited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        require: Option<MinigameRequirement>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_count: Option<ArtifactCount>,
        /// A veto on a settled movie win, not a server-measured score.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_movie_score: Option<u32>,
        #[serde(default)]
        perfect_smash: bool,
        source: Vec<SourceTag>,
    },
    /// (R) T788: the owner's pet performs a trick the client names by id. `trick_id` is a
    /// `pets.json` `tricks[].id`; the event is the server accepting that 53/7, never a grade.
    PerformPetTrick {
        id: u32,
        trick_id: u32,
        count: u32,
        source: Vec<SourceTag>,
    },
    EquipItem {
        id: u32,
        definition_id: i32,
        source: Vec<SourceTag>,
    },
    VisitPosition {
        id: u32,
        zone_id: u32,
        position: [f32; 3],
        radius: f32,
        source: Vec<SourceTag>,
    },
    TrickOrTreat {
        id: u32,
        source: Vec<SourceTag>,
    },
    EmoteAt {
        id: u32,
        phrase_id: u32,
        zone_id: u32,
        position: [f32; 3],
        radius: f32,
        source: Vec<SourceTag>,
    },
    // W175: a goal only the client judges (look, UI event, first movement). The
    // client reports it with 45/7; `client_id` is that wire id.
    ClientReported {
        id: u32,
        client_id: u32,
        trigger: crate::quest_engine::ClientTrigger,
        source: Vec<SourceTag>,
    },
    /// (R) An accepted, non-talk interaction with one exact runtime actor.
    /// (R) Section 12: `guarded` makes it a captive ("rescue", "free", "save"). Only the
    /// fight's own "freed" fact credits it, which the fight raises once the captive's guards
    /// are dead; a click before that credits nothing. A captive is one `actor_guid`, or
    /// `count` actors of `actor_kind_id` (fight actors get their guids at run time).
    InteractActor {
        id: u32,
        #[serde(default, skip_serializing_if = "is_zero_u64")]
        actor_guid: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        actor_kind_id: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        count: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        guarded: bool,
        /// (R) The job the rescuer must play ("As a warrior, rescue"); needs `guarded`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<u32>,
        source: Vec<SourceTag>,
    },
    /// (R) The authoritative terminal win of one encounter or field battle.
    CompleteDungeon {
        id: u32,
        encounter_id: u32,
        source: Vec<SourceTag>,
    },
    /// T789: (R) one accepted job-ability cast from the toolbar. `target_actor_kind_id` is an
    /// `enemies.json` `definition_id`; absent means any target (and none for a self cast).
    UseAbility {
        id: u32,
        ability_id: i32,
        count: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_actor_kind_id: Option<u32>,
        source: Vec<SourceTag>,
    },
    /// T789: (R) one single-use item actually spent from the item bar.
    UseItem {
        id: u32,
        item_id: i32,
        count: u32,
        source: Vec<SourceTag>,
    },
    /// (R) T790: one counter that accepts any one of 2..=16 same-family targets. Any
    /// matching event counts toward the single `count`; an id outside the alternatives
    /// (or another family) counts nothing. A collect event of quantity 3 counts 3.
    AnyOf {
        id: u32,
        count: u32,
        alternatives: Vec<AnyOfTarget>,
        source: Vec<SourceTag>,
    },
}

impl ContentGoal {
    fn id(&self) -> u32 {
        match self {
            Self::Defeat { id, .. }
            | Self::EnterFight { id, .. }
            | Self::FightGoal { id, .. }
            | Self::TalkToNpc { id, .. }
            | Self::DeliverItem { id, .. }
            | Self::CollectItem { id, .. }
            | Self::ReachPoi { id, .. }
            | Self::VisitZone { id, .. }
            | Self::JobLevel { id, .. }
            | Self::GatherResource { id, .. }
            | Self::CollectNode { id, .. }
            | Self::CraftRecipe { id, .. }
            | Self::FinishMinigame { id, .. }
            | Self::PerformPetTrick { id, .. }
            | Self::EquipItem { id, .. }
            | Self::VisitPosition { id, .. }
            | Self::TrickOrTreat { id, .. }
            | Self::EmoteAt { id, .. }
            | Self::ClientReported { id, .. }
            | Self::InteractActor { id, .. }
            | Self::CompleteDungeon { id, .. }
            | Self::UseAbility { id, .. }
            | Self::UseItem { id, .. }
            | Self::AnyOf { id, .. } => *id,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Quest {
    pub id: u32,
    pub title_string_id: Option<u32>,
    pub giver_npc_id: u64,
    pub prerequisite_quest_ids: Vec<u32>,
    /// (R) Authored offer gate; with `job`, applies to that job's level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_level: Option<u8>,
    /// Numeric profile id from jobs.json; no inferred gate from the quest file name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<i32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub members_only: bool,
    /// W104 publication flag: hollow quests are `false` and never offered.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Offered only while its event runs (`gameplay/live_events.rs`); a closed event stays
    /// enabled. See [`LiveEvent`].
    #[serde(default, skip_serializing_if = "LiveEvent::is_off")]
    pub live_event: LiveEvent,
    /// Owner 2026-11-11: the quest can be taken again `repeat_hours` after each completion
    /// (`quest_engine/quest_repeat.rs`); 24 is daily. `repeat_hours` is required with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeatable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_hours: Option<u32>,
    /// Quest id to how many times it must have been completed first, as Halloween Fanatic
    /// needs Trick-or-Treat three times (fanbyte Category:Super_Spooktacular).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prerequisite_completions: BTreeMap<u32, u32>,
    /// T465: quests this one is mutually exclusive with. While any of them is
    /// offered, active or completed, this one is neither offered nor accepted
    /// (`QuestEngine::requirement_denial`); an abandon reopens it (R). The split
    /// loader requires at most 16 distinct other quests, each listing this one back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excludes_quest_ids: Vec<u32>,
    /// One of these must be completed first: exclusive branches that lead to one quest, such as
    /// the three "Introduce Yourself" quests. `prerequisite_quest_ids` needs all of its list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prerequisite_any_quest_ids: Vec<u32>,
    pub objectives: Vec<ContentGoal>,
    #[serde(default, deserialize_with = "QuestAcceptance::read_optional", skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<QuestAcceptance>,
    pub rewards: Vec<RewardGrant>,
    pub source: Vec<SourceTag>,
}

fn enabled_by_default() -> bool {
    true
}

/// A quest's event gate (owner 2026-11-11: an "Event quest" toggle and an event drop-down).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum LiveEvent {
    /// `false`: no gate. `true`: T418's admin event, open while `realm event open` lists it.
    Admin(bool),
    /// An `event_calendar.json` event key: open while the calendar runs that event.
    Calendar(String),
}

impl Default for LiveEvent {
    fn default() -> Self {
        Self::Admin(false)
    }
}

impl QuestAcceptance {
    // Serde structs also accept positional arrays. An authored grant and each ItemGrant must
    // name their fields; absent/null remains the ordinary no-grant representation.
    fn read_optional<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Self>, D::Error> {
        let Some(raw) = Option::<Value>::deserialize(input)? else { return Ok(None) };
        if !raw.is_object() || raw.get("items").and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| !item.is_object()))
        {
            return Err(serde::de::Error::custom("acceptance and its item rows must be objects"));
        }
        serde_json::from_value(raw).map(Some).map_err(serde::de::Error::custom)
    }

    /// Validate authored shape and provenance; catalogue references are checked by each consumer.
    pub fn validate(&self, quest_id: u32, repeatable: bool) -> Result<(), ContentError> {
        let bad = |detail: &str| ContentError::InvalidRecord {
            record: format!("quest {quest_id} acceptance"),
            detail: detail.into(),
        };
        if repeatable || (self.items.is_empty() && self.recipe_ids.is_empty()) {
            return Err(bad("acceptance needs a nonrepeatable quest and at least one item or recipe"));
        }
        let mut recipes = HashSet::new();
        if self.recipe_ids.iter().any(|&id| id == 0 || !recipes.insert(id)) {
            return Err(bad("acceptance recipe ids must be positive and distinct"));
        }
        let mut items = HashSet::new();
        for item in &self.items {
            if item.definition_id <= 0 || !items.insert(item.definition_id)
                || !(1..=i32::MAX as u32).contains(&item.count)
            {
                return Err(bad("acceptance needs distinct positive item ids and valid counts"));
            }
            check_sources(&format!("quest {quest_id} acceptance item {}", item.definition_id), &item.source)?;
        }
        Ok(())
    }
}

impl Quest {
    /// The hours between completions of a repeatable quest; `repeat_hours` (at least 1) goes
    /// with `repeatable` and only with it.
    pub fn repeat_rule(&self) -> Result<Option<u32>, &'static str> {
        match (self.repeatable, self.repeat_hours) {
            (false, None) => Ok(None),
            (true, Some(hours)) if hours >= 1 => Ok(Some(hours)),
            _ => Err("a repeatable quest needs repeat_hours of at least 1, and only it has them"),
        }
    }
}

impl LiveEvent {
    pub fn is_off(&self) -> bool {
        *self == Self::Admin(false)
    }

    /// The calendar event key, when the gate is one.
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Calendar(key) => Some(key),
            Self::Admin(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobCategory {
    Combat,
    Crafting,
    Freestyle,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JobAbility {
    pub level: u8,
    pub ability_id: u32,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// Stable slug, for example `archer`; not a recovered client numeric id.
    pub id: String,
    pub name: String,
    pub profile_id: Option<i32>,
    pub category: JobCategory,
    pub max_level: u8,
    pub members_only: bool,
    pub trainer_npc_ids: Vec<u64>,
    pub quest_ids: Vec<u32>,
    pub abilities: Vec<JobAbility>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EntryRequirement {
    QuestComplete {
        quest_id: u32,
        source: Vec<SourceTag>,
    },
    JobLevel {
        job_id: String,
        level: u8,
        source: Vec<SourceTag>,
    },
    PlayerLevel {
        level: u8,
        source: Vec<SourceTag>,
    },
    MembersOnly {
        source: Vec<SourceTag>,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Encounter {
    pub id: String,
    pub goals: Vec<ContentGoal>,
    pub rewards: Vec<RewardGrant>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dungeon {
    pub id: String,
    pub name_string_id: Option<u32>,
    pub zone_id: Option<u32>,
    pub entry_requirements: Vec<EntryRequirement>,
    pub encounters: Vec<Encounter>,
    pub rewards: Vec<RewardGrant>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MinigameRow {
    pub id: u32,
    pub game_type_id: u32,
    pub name_string_id: Option<u32>,
    pub dungeon_id: Option<String>,
    pub rewards: Vec<RewardGrant>,
    pub source: Vec<SourceTag>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContentDb {
    pub zones: Vec<Zone>,
    pub npcs: Vec<NpcSpawn>,
    pub pois: Vec<PointOfInterest>,
    pub items: Vec<Item>,
    pub quests: Vec<Quest>,
    pub jobs: Vec<Job>,
    pub dungeons: Vec<Dungeon>,
    pub minigames: Vec<MinigameRow>,
}

#[derive(Debug, PartialEq)]
pub enum ContentError {
    Io {
        file: String,
        message: String,
    },
    InvalidJson {
        file: String,
        message: String,
    },
    MissingProvenance {
        file: String,
        record_index: usize,
    },
    UnsupportedSchemaVersion {
        file: String,
        found: u32,
        expected: u32,
    },
    DuplicateId {
        kind: String,
        id: String,
    },
    DanglingReference {
        owner: String,
        field: String,
        target: String,
    },
    InvalidProvenance {
        record: String,
        detail: String,
    },
    InvalidRecord {
        record: String,
        detail: String,
    },
}

impl fmt::Display for ContentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { file, message } => write!(f, "{file}: {message}"),
            Self::InvalidJson { file, message } => write!(f, "{file}: {message}"),
            Self::MissingProvenance { file, record_index } => {
                write!(
                    f,
                    "{file}: record {record_index} is missing source provenance"
                )
            }
            Self::UnsupportedSchemaVersion {
                file,
                found,
                expected,
            } => write!(f, "{file}: schema_version {found}, expected {expected}"),
            Self::DuplicateId { kind, id } => write!(f, "duplicate {kind} id {id}"),
            Self::DanglingReference {
                owner,
                field,
                target,
            } => write!(f, "{owner}.{field} references missing id {target}"),
            Self::InvalidProvenance { record, detail } => {
                write!(f, "{record}: invalid source provenance: {detail}")
            }
            Self::InvalidRecord { record, detail } => write!(f, "{record}: {detail}"),
        }
    }
}

impl std::error::Error for ContentError {}

fn read_records<T: DeserializeOwned>(dir: &Path, file: &str) -> Result<Vec<T>, ContentError> {
    let path = dir.join(file);
    let raw = fs::read_to_string(&path).map_err(|error| ContentError::Io {
        file: path.display().to_string(),
        message: error.to_string(),
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|error| ContentError::InvalidJson {
        file: file.to_owned(),
        message: error.to_string(),
    })?;
    let version_value = value
        .get("schema_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| ContentError::InvalidJson {
            file: file.to_owned(),
            message: "missing or invalid schema_version".to_owned(),
        })?;
    let version = u32::try_from(version_value).map_err(|_| ContentError::InvalidJson {
        file: file.to_owned(),
        message: "schema_version is outside the u32 range".to_owned(),
    })?;
    if version != SCHEMA_VERSION {
        return Err(ContentError::UnsupportedSchemaVersion {
            file: file.to_owned(),
            found: version,
            expected: SCHEMA_VERSION,
        });
    }
    let records = value
        .get("records")
        .and_then(Value::as_array)
        .ok_or_else(|| ContentError::InvalidJson {
            file: file.to_owned(),
            message: "missing or invalid records array".to_owned(),
        })?;
    for (record_index, record) in records.iter().enumerate() {
        if record.get("source").is_none() {
            return Err(ContentError::MissingProvenance {
                file: file.to_owned(),
                record_index,
            });
        }
    }
    let document: VersionedFile<T> =
        serde_json::from_value(value).map_err(|error| ContentError::InvalidJson {
            file: file.to_owned(),
            message: error.to_string(),
        })?;
    Ok(document.records)
}

fn unique_ids(
    kind: &str,
    ids: impl IntoIterator<Item = String>,
) -> Result<HashSet<String>, ContentError> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.trim().is_empty() {
            return Err(ContentError::InvalidRecord {
                record: kind.to_owned(),
                detail: "id must not be empty".to_owned(),
            });
        }
        if !seen.insert(id.clone()) {
            return Err(ContentError::DuplicateId {
                kind: kind.to_owned(),
                id,
            });
        }
    }
    Ok(seen)
}

/// A flat MiniGameData table that a feature keeps beside its own content (the derby's hosted
/// rows, T791). It has the versioned loader, per-row provenance and unique-id rules of the
/// `minigames.json` table `ContentDb::load` reads.
pub(crate) fn read_minigame_rows(dir: &Path, file: &str) -> Result<Vec<MinigameRow>, ContentError> {
    let rows: Vec<MinigameRow> = read_records(dir, file)?;
    for row in &rows {
        check_sources(&format!("minigame {}", row.id), &row.source)?;
    }
    unique_ids("minigame", rows.iter().map(|row| row.id.to_string()))?;
    Ok(rows)
}

pub(crate) fn check_sources(record: &str, sources: &[SourceTag]) -> Result<(), ContentError> {
    if sources.is_empty() {
        return Err(ContentError::InvalidProvenance {
            record: record.to_owned(),
            detail: "source must contain at least one tag".to_owned(),
        });
    }
    for source in sources {
        let evidence = source.evidence().trim();
        if evidence.is_empty() {
            return Err(ContentError::InvalidProvenance {
                record: record.to_owned(),
                detail: "evidence must not be empty".to_owned(),
            });
        }
        if source.is_reconstructed() && !evidence.starts_with("(R)") {
            return Err(ContentError::InvalidProvenance {
                record: record.to_owned(),
                detail: "reconstructed evidence must start with (R)".to_owned(),
            });
        }
    }
    Ok(())
}

fn reference(
    owner: &str,
    field: &str,
    target: impl ToString,
    exists: bool,
) -> Result<(), ContentError> {
    if exists {
        Ok(())
    } else {
        Err(ContentError::DanglingReference {
            owner: owner.to_owned(),
            field: field.to_owned(),
            target: target.to_string(),
        })
    }
}

impl ContentDb {
    pub fn load(dir: impl AsRef<Path>) -> Result<Self, ContentError> {
        let dir = dir.as_ref();
        let db = Self {
            zones: read_records(&dir, "zones.json")?,
            npcs: read_records(&dir, "npcs.json")?,
            pois: read_records(&dir, "pois.json")?,
            items: read_records(&dir, "items.json")?,
            quests: read_records(&dir, "quests.json")?,
            jobs: read_records(&dir, "jobs.json")?,
            dungeons: read_records(&dir, "dungeons.json")?,
            minigames: read_records(&dir, "minigames.json")?,
        };
        db.validate()?;
        Ok(db)
    }

    fn validate(&self) -> Result<(), ContentError> {
        for row in &self.zones {
            check_sources(&format!("zone {}", row.id), &row.source)?;
        }
        for row in &self.npcs {
            let owner = format!("npc {}", row.actor_id);
            check_sources(&owner, &row.source)?;
            if row.role.is_empty() {
                return Err(ContentError::InvalidRecord {
                    record: owner,
                    detail: "role must contain at least one value".to_owned(),
                });
            }
            if row.role.iter().copied().collect::<HashSet<_>>().len() != row.role.len() {
                return Err(ContentError::InvalidRecord {
                    record: owner,
                    detail: "role contains a duplicate value".to_owned(),
                });
            }
        }
        for row in &self.pois {
            check_sources(&format!("poi {}", row.id), &row.source)?;
        }
        for row in &self.items {
            check_sources(&format!("item {}", row.id), &row.source)?;
        }
        for row in &self.quests {
            let owner = format!("quest {}", row.id);
            check_sources(&owner, &row.source)?;
            if row
                .min_level
                .is_some_and(|level| !(1..=20).contains(&level))
                || row.job.is_some_and(|profile| profile <= 0)
            {
                return Err(ContentError::InvalidRecord {
                    record: owner,
                    detail: "quest requirements need min_level 1..=20 and a positive job profile"
                        .into(),
                });
            }
            if let Err(detail) = row.repeat_rule() {
                return Err(ContentError::InvalidRecord {
                    record: owner,
                    detail: detail.into(),
                });
            }
            if let Some(grant) = &row.acceptance {
                grant.validate(row.id, row.repeatable)?;
            }
            for goal in &row.objectives {
                check_goal_sources(&owner, goal)?;
            }
            for reward in &row.rewards {
                check_reward_sources(&owner, reward)?;
            }
        }
        for row in &self.jobs {
            let owner = format!("job {}", row.id);
            check_sources(&owner, &row.source)?;
            for ability in &row.abilities {
                check_sources(
                    &format!("{owner} ability {}", ability.ability_id),
                    &ability.source,
                )?;
            }
        }
        for row in &self.dungeons {
            let owner = format!("dungeon {}", row.id);
            check_sources(&owner, &row.source)?;
            for requirement in &row.entry_requirements {
                check_requirement_sources(&owner, requirement)?;
            }
            for encounter in &row.encounters {
                let encounter_owner = format!("{owner} encounter {}", encounter.id);
                check_sources(&encounter_owner, &encounter.source)?;
                for goal in &encounter.goals {
                    check_goal_sources(&encounter_owner, goal)?;
                }
                for reward in &encounter.rewards {
                    check_reward_sources(&encounter_owner, reward)?;
                }
            }
            for reward in &row.rewards {
                check_reward_sources(&owner, reward)?;
            }
        }
        for row in &self.minigames {
            let owner = format!("minigame {}", row.id);
            check_sources(&owner, &row.source)?;
            for reward in &row.rewards {
                check_reward_sources(&owner, reward)?;
            }
        }

        let zones = unique_ids("zone", self.zones.iter().map(|row| row.id.to_string()))?;
        let npcs = unique_ids("npc", self.npcs.iter().map(|row| row.actor_id.to_string()))?;
        let pois = unique_ids("poi", self.pois.iter().map(|row| row.id.to_string()))?;
        let items = unique_ids("item", self.items.iter().map(|row| row.id.to_string()))?;
        let quests = unique_ids("quest", self.quests.iter().map(|row| row.id.to_string()))?;
        let jobs = unique_ids("job", self.jobs.iter().map(|row| row.id.clone()))?;
        let job_profiles = unique_ids(
            "job profile",
            self.jobs
                .iter()
                .filter_map(|row| row.profile_id.map(|id| id.to_string())),
        )?;
        let dungeons = unique_ids("dungeon", self.dungeons.iter().map(|row| row.id.clone()))?;
        unique_ids(
            "minigame",
            self.minigames.iter().map(|row| row.id.to_string()),
        )?;

        for row in &self.npcs {
            let owner = format!("npc {}", row.actor_id);
            reference(
                &owner,
                "zone_id",
                row.zone_id,
                zones.contains(&row.zone_id.to_string()),
            )?;
            for quest_id in &row.quest_ids {
                reference(
                    &owner,
                    "quest_ids",
                    quest_id,
                    quests.contains(&quest_id.to_string()),
                )?;
            }
        }
        for row in &self.pois {
            reference(
                &format!("poi {}", row.id),
                "zone_id",
                row.zone_id,
                zones.contains(&row.zone_id.to_string()),
            )?;
        }
        for row in &self.quests {
            let owner = format!("quest {}", row.id);
            if let Some(profile) = row.job {
                reference(
                    &owner,
                    "job",
                    profile,
                    job_profiles.contains(&profile.to_string()),
                )?;
            }
            reference(
                &owner,
                "giver_npc_id",
                row.giver_npc_id,
                npcs.contains(&row.giver_npc_id.to_string()),
            )?;
            unique_ids(
                "quest objective",
                row.objectives.iter().map(|goal| goal.id().to_string()),
            )?;
            for quest_id in &row.prerequisite_quest_ids {
                reference(
                    &owner,
                    "prerequisite_quest_ids",
                    quest_id,
                    quests.contains(&quest_id.to_string()),
                )?;
            }
            for quest_id in &row.prerequisite_any_quest_ids {
                reference(
                    &owner,
                    "prerequisite_any_quest_ids",
                    quest_id,
                    quests.contains(&quest_id.to_string()),
                )?;
            }
            for goal in &row.objectives {
                validate_goal(&owner, goal, &zones, &npcs, &pois, &items, &job_profiles)?;
            }
            if let Some(grant) = &row.acceptance {
                for item in &grant.items {
                    reference(&owner, "acceptance.items.definition_id", item.definition_id,
                        items.contains(&item.definition_id.to_string()))?;
                }
            }
            for reward in &row.rewards {
                validate_reward(&owner, reward, &items, &job_profiles)?;
            }
        }
        for row in &self.jobs {
            let owner = format!("job {}", row.id);
            for npc_id in &row.trainer_npc_ids {
                reference(
                    &owner,
                    "trainer_npc_ids",
                    npc_id,
                    npcs.contains(&npc_id.to_string()),
                )?;
            }
            for quest_id in &row.quest_ids {
                reference(
                    &owner,
                    "quest_ids",
                    quest_id,
                    quests.contains(&quest_id.to_string()),
                )?;
            }
        }
        for row in &self.dungeons {
            let owner = format!("dungeon {}", row.id);
            if let Some(zone_id) = row.zone_id {
                reference(
                    &owner,
                    "zone_id",
                    zone_id,
                    zones.contains(&zone_id.to_string()),
                )?;
            }
            for requirement in &row.entry_requirements {
                validate_requirement(&owner, requirement, &quests, &jobs)?;
            }
            unique_ids(
                &format!("encounter in dungeon {}", row.id),
                row.encounters.iter().map(|encounter| encounter.id.clone()),
            )?;
            for encounter in &row.encounters {
                let encounter_owner = format!("{owner} encounter {}", encounter.id);
                unique_ids(
                    "encounter goal",
                    encounter.goals.iter().map(|goal| goal.id().to_string()),
                )?;
                for goal in &encounter.goals {
                    validate_goal(
                        &encounter_owner,
                        goal,
                        &zones,
                        &npcs,
                        &pois,
                        &items,
                        &job_profiles,
                    )?;
                }
                for reward in &encounter.rewards {
                    validate_reward(&encounter_owner, reward, &items, &job_profiles)?;
                }
            }
            for reward in &row.rewards {
                validate_reward(&owner, reward, &items, &job_profiles)?;
            }
        }
        for row in &self.minigames {
            let owner = format!("minigame {}", row.id);
            if let Some(dungeon_id) = &row.dungeon_id {
                reference(
                    &owner,
                    "dungeon_id",
                    dungeon_id,
                    dungeons.contains(dungeon_id),
                )?;
            }
            for reward in &row.rewards {
                validate_reward(&owner, reward, &items, &job_profiles)?;
            }
        }
        Ok(())
    }
}

fn check_goal_sources(owner: &str, goal: &ContentGoal) -> Result<(), ContentError> {
    let (id, source) = match goal {
        ContentGoal::Defeat { id, source, .. }
        | ContentGoal::EnterFight { id, source, .. }
        | ContentGoal::FightGoal { id, source, .. }
        | ContentGoal::TalkToNpc { id, source, .. }
        | ContentGoal::DeliverItem { id, source, .. }
        | ContentGoal::CollectItem { id, source, .. }
        | ContentGoal::ReachPoi { id, source, .. }
        | ContentGoal::VisitZone { id, source, .. }
        | ContentGoal::JobLevel { id, source, .. }
        | ContentGoal::GatherResource { id, source, .. }
        | ContentGoal::CollectNode { id, source, .. }
        | ContentGoal::CraftRecipe { id, source, .. }
        | ContentGoal::FinishMinigame { id, source, .. }
        | ContentGoal::PerformPetTrick { id, source, .. }
        | ContentGoal::EquipItem { id, source, .. }
        | ContentGoal::VisitPosition { id, source, .. }
        | ContentGoal::TrickOrTreat { id, source, .. }
        | ContentGoal::EmoteAt { id, source, .. }
        | ContentGoal::ClientReported { id, source, .. }
        | ContentGoal::InteractActor { id, source, .. }
        | ContentGoal::CompleteDungeon { id, source, .. }
        | ContentGoal::UseAbility { id, source, .. }
        | ContentGoal::UseItem { id, source, .. }
        | ContentGoal::AnyOf { id, source, .. } => (id, source),
    };
    check_sources(&format!("{owner} goal {id}"), source)
}

fn check_reward_sources(owner: &str, reward: &RewardGrant) -> Result<(), ContentError> {
    check_sources(owner, &reward.source)?;
    for item in &reward.items {
        check_sources(
            &format!("{owner} item grant {}", item.definition_id),
            &item.source,
        )?;
    }
    Ok(())
}

fn check_requirement_sources(
    owner: &str,
    requirement: &EntryRequirement,
) -> Result<(), ContentError> {
    let source = match requirement {
        EntryRequirement::QuestComplete { source, .. }
        | EntryRequirement::JobLevel { source, .. }
        | EntryRequirement::PlayerLevel { source, .. }
        | EntryRequirement::MembersOnly { source } => source,
    };
    check_sources(&format!("{owner} entry requirement"), source)
}

fn validate_goal(
    owner: &str,
    goal: &ContentGoal,
    zones: &HashSet<String>,
    npcs: &HashSet<String>,
    pois: &HashSet<String>,
    items: &HashSet<String>,
    job_profiles: &HashSet<String>,
) -> Result<(), ContentError> {
    let shape = |detail: &'static str| ContentError::InvalidRecord {
        record: owner.to_owned(),
        detail: detail.to_owned(),
    };
    match goal {
        // The reachability gate resolves the kinds and the fight; this pass has no enemy table.
        ContentGoal::Defeat { .. } => validate_defeat(goal).map_err(shape),
        ContentGoal::EnterFight { fight_id, .. } => {
            positive_goal_field(owner, "goal.fight_id", u64::from(*fight_id))
        }
        ContentGoal::FightGoal {
            fight_id,
            goal: name,
            count,
            ..
        } => {
            positive_goal_field(owner, "goal.fight_id", u64::from(*fight_id))?;
            if !valid_fight_goal(name) {
                return Err(shape("goal.goal must be 1..=64 printable characters"));
            }
            use_goal_count(owner, count)
        }
        ContentGoal::TalkToNpc {
            npc_id,
            lines,
            complete_after_dialogue,
            ..
        } => {
            crate::quest_dialogue::validate(lines).map_err(|detail| {
                ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: detail.to_owned(),
                }
            })?;
            if *complete_after_dialogue && lines.is_empty() {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: "complete_after_dialogue requires lines".to_owned(),
                });
            }
            reference(
                owner,
                "goal.npc_id",
                npc_id,
                npcs.contains(&npc_id.to_string()),
            )
        }
        ContentGoal::CollectItem { item_id, .. } => reference(
            owner,
            "goal.item_id",
            item_id,
            items.contains(&item_id.to_string()),
        ),
        ContentGoal::DeliverItem {
            npc_id,
            item_id,
            quantity,
            ..
        } => {
            reference(
                owner,
                "goal.npc_id",
                npc_id,
                npcs.contains(&npc_id.to_string()),
            )?;
            reference(
                owner,
                "goal.item_id",
                item_id,
                items.contains(&item_id.to_string()),
            )?;
            if !(1..=crate::quest_engine::MAX_COUNT).contains(quantity) {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: format!(
                        "goal.quantity must be 1..={}",
                        crate::quest_engine::MAX_COUNT
                    ),
                });
            }
            Ok(())
        }
        ContentGoal::ReachPoi { poi_id, .. } => reference(
            owner,
            "goal.poi_id",
            poi_id,
            pois.contains(&poi_id.to_string()),
        ),
        ContentGoal::VisitZone { zone_id, .. } => reference(
            owner,
            "goal.zone_id",
            zone_id,
            zones.contains(&zone_id.to_string()),
        ),
        ContentGoal::JobLevel {
            profile_id, level, ..
        } => {
            reference(
                owner,
                "goal.profile_id",
                profile_id,
                *profile_id > 0 && job_profiles.contains(&profile_id.to_string()),
            )?;
            if !(1..=20).contains(level) {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: "goal.level must be 1..=20".to_owned(),
                });
            }
            Ok(())
        }
        ContentGoal::EquipItem { definition_id, .. } => reference(
            owner,
            "goal.definition_id",
            definition_id,
            items.contains(&definition_id.to_string()),
        ),
        ContentGoal::CollectNode {
            node_type,
            quantity,
            ..
        } => {
            if !valid_node_type(node_type) {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: format!("goal.node_type must be 1..={MAX_NODE_TYPE_CHARS} characters"),
                });
            }
            if !(1..=MAX_COLLECT_NODE_QUANTITY).contains(quantity) {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: format!("goal.quantity must be 1..={MAX_COLLECT_NODE_QUANTITY}"),
                });
            }
            // The node type resolves against quest_nodes.json in the enabled-quest
            // reachability gate, not in this id-reference pass.
            Ok(())
        }
        // T788: the trick id must be a real row; the enabled-quest reachability gate
        // resolves it in pets.json (the quest engine does not load pet content).
        ContentGoal::PerformPetTrick {
            trick_id, count, ..
        } => {
            positive_goal_field(owner, "goal.trick_id", u64::from(*trick_id))?;
            use_goal_count(owner, count)
        }
        // (R) T787: every authored bound must be within the documented sanity range,
        // so a typo cannot make an objective no result can ever meet.
        ContentGoal::FinishMinigame {
            minigame_id,
            require,
            artifact_count,
            min_movie_score,
            perfect_smash,
            ..
        } => {
            if min_movie_score.is_some_and(|n| !reports_movie_score(*minigame_id) || require.is_some() || !(1..=MAX_MINIGAME_SCORE).contains(&n)) {
                return Err(shape("min_movie_score needs a positive movie threshold without a server result bound"));
            }
            if *perfect_smash && (*minigame_id != 185 || require.is_some()) {
                return Err(shape("perfect_smash requires Fried Starnut Stick without a server result bound"));
            }
            if artifact_count.is_some() && (*minigame_id != 57 || require.is_some()) {
                return Err(shape("artifact_count requires ungraded Artifact Hunt"));
            }
            if *minigame_id == 0 {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: "goal.minigame_id must be positive".to_owned(),
                });
            }
            if require.is_some_and(|require| !require.valid()) {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: format!(
                        "goal.require needs at least one bound, and bounds must be \
                         min_score 1..={MAX_MINIGAME_SCORE}, max_elapsed_seconds \
                         1..={MAX_MINIGAME_ELAPSED_SECONDS} and max_placement \
                         1..={MAX_MINIGAME_PLACEMENT}"
                    ),
                });
            }
            Ok(())
        }
        // T790: shape first, so a mixed-family or duplicate list is reported as that,
        // not as a dangling id. Then each leaf resolves like its plain goal kind.
        ContentGoal::AnyOf {
            count,
            alternatives,
            ..
        } => {
            validate_any_of(alternatives, *count).map_err(|detail| {
                ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: detail.to_owned(),
                }
            })?;
            for alternative in alternatives {
                match alternative {
                    AnyOfTarget::TalkToNpc { npc_id } => reference(
                        owner,
                        "goal.npc_id",
                        npc_id,
                        npcs.contains(&npc_id.to_string()),
                    )?,
                    AnyOfTarget::CollectItem { item_id } => reference(
                        owner,
                        "goal.item_id",
                        item_id,
                        items.contains(&item_id.to_string()),
                    )?,
                    // The quest engine validates the resource binding, like gather_resource;
                    // the reachability gate resolves a defeat leaf's kind.
                    AnyOfTarget::GatherResource { .. }
                    | AnyOfTarget::Defeat { .. }
                    | AnyOfTarget::FinishMinigame { .. }
                    | AnyOfTarget::CompleteDungeon { .. } => {}
                }
            }
            Ok(())
        }
        // The quest engine validates resource, recipe and geometry bindings.
        ContentGoal::GatherResource { .. }
        | ContentGoal::CraftRecipe { .. }
        | ContentGoal::VisitPosition { .. }
        | ContentGoal::TrickOrTreat { .. }
        | ContentGoal::EmoteAt { .. }
        | ContentGoal::ClientReported { .. } => Ok(()),
        ContentGoal::InteractActor { .. } => validate_interact_actor(goal).map_err(shape),
        ContentGoal::CompleteDungeon { encounter_id, .. } => {
            positive_goal_field(owner, "goal.encounter_id", u64::from(*encounter_id))
        }
        // T789: sanity bounds only here. The enabled-quest reachability gate resolves the
        // ability id in `job_abilities.json`, the target in `enemies.json` and the item in the
        // shipped catalogue, because the quest engine loads none of those tables.
        ContentGoal::UseAbility {
            ability_id,
            count,
            target_actor_kind_id,
            ..
        } => {
            positive_goal_field(
                owner,
                "goal.ability_id",
                u64::try_from(*ability_id).unwrap_or(0),
            )?;
            use_goal_count(owner, count)?;
            if target_actor_kind_id.is_some_and(|target| target == 0) {
                return Err(ContentError::InvalidRecord {
                    record: owner.to_owned(),
                    detail: "goal.target_actor_kind_id must be positive or absent".to_owned(),
                });
            }
            Ok(())
        }
        ContentGoal::UseItem { item_id, count, .. } => {
            positive_goal_field(owner, "goal.item_id", u64::try_from(*item_id).unwrap_or(0))?;
            use_goal_count(owner, count)
        }
    }
}

fn use_goal_count(owner: &str, count: &u32) -> Result<(), ContentError> {
    if !(1..=crate::quest_engine::MAX_COUNT).contains(count) {
        return Err(ContentError::InvalidRecord {
            record: owner.to_owned(),
            detail: format!("goal.count must be 1..={}", crate::quest_engine::MAX_COUNT),
        });
    }
    Ok(())
}

fn positive_goal_field(owner: &str, field: &str, value: u64) -> Result<(), ContentError> {
    if value == 0 {
        return Err(ContentError::InvalidRecord {
            record: owner.to_owned(),
            detail: format!("{field} must be positive"),
        });
    }
    Ok(())
}

/// (R) T503: one `collect_node` node-type key, 1..=64 characters with no control
/// characters. Recovered fork keys are short words; the bound keeps a content typo from
/// becoming an unbounded key in the save and in the reachability gate.
const MAX_NODE_TYPE_CHARS: usize = 64;
/// (R) T503: one `collect_node` count (the fork goals are single digits).
pub(crate) const MAX_COLLECT_NODE_QUANTITY: u32 = 100;

pub(crate) fn valid_node_type(node_type: &str) -> bool {
    (1..=MAX_NODE_TYPE_CHARS).contains(&node_type.chars().count())
        && !node_type.chars().any(char::is_control)
}

/// (R) Job XP may only name a positive profile id declared by `jobs.json`. The split
/// quest loader (`quest_engine::definition_from_content`) shares this rule, so the two
/// content paths cannot drift; `scripts/content_check.py` audits the authored JSON.
pub(crate) fn job_xp_profile_unknown(
    job_xp: &BTreeMap<i32, u32>,
    profile_known: impl Fn(i32) -> bool,
) -> Option<i32> {
    job_xp
        .keys()
        .copied()
        .find(|profile| *profile <= 0 || !profile_known(*profile))
}

fn validate_reward(
    owner: &str,
    reward: &RewardGrant,
    items: &HashSet<String>,
    job_profiles: &HashSet<String>,
) -> Result<(), ContentError> {
    for item in &reward.items {
        reference(
            owner,
            "reward.items.definition_id",
            item.definition_id,
            items.contains(&item.definition_id.to_string()),
        )?;
    }
    if let Some(profile_id) = job_xp_profile_unknown(&reward.job_xp, |profile_id| {
        job_profiles.contains(&profile_id.to_string())
    }) {
        reference(
            owner,
            "reward.job_xp.profile_id",
            profile_id,
            job_profiles.contains(&profile_id.to_string()),
        )?;
    }
    Ok(())
}

fn validate_requirement(
    owner: &str,
    requirement: &EntryRequirement,
    quests: &HashSet<String>,
    jobs: &HashSet<String>,
) -> Result<(), ContentError> {
    match requirement {
        EntryRequirement::QuestComplete { quest_id, .. } => reference(
            owner,
            "entry_requirement.quest_id",
            quest_id,
            quests.contains(&quest_id.to_string()),
        ),
        EntryRequirement::JobLevel { job_id, .. } => reference(
            owner,
            "entry_requirement.job_id",
            job_id,
            jobs.contains(job_id),
        ),
        EntryRequirement::PlayerLevel { .. } | EntryRequirement::MembersOnly { .. } => Ok(()),
    }
}
