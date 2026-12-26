//! Definition-driven quest state and protocol sequence candidate.
//!
//! Native packet layouts and ordering citations live beside each message builder.
//! Eligibility, progress bindings, silent flags, unknown trailing values, turn-in
//! order, and grant keys are reconstructed server policy (R).

use crate::{
    content::{ArtifactCount, ContentDb, ContentGoal},
    encounter::KillFact,
    opening::{OpeningEngine, OpeningTrigger},
    rewards::{
        self, GrantFailure, ItemGrant, RewardBundleRow, RewardDisplay, RewardGrant, RewardState,
    },
    startup_messages, startup_world,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// G3: the staff quest setter (`character_admin`), kept beside its module.
#[path = "character_admin/quest_set.rs"]
mod admin_set;
#[path = "quest_offer_block.rs"]
mod offer_block;
pub use offer_block::OfferBlock;
#[path = "quest_repeat.rs"]
mod repeat;
#[path = "trick_or_treat.rs"]
pub mod treats;
pub use repeat::{QuestRepeat, Repeats};

pub(crate) const TRUFFLE_SHUFFLE: u32 = 3_958_181;
const SMITHY_MERCHANDISE: u32 = 3_020_003;
const BAG_HAND_INS: [u32; 4] = [TRUFFLE_SHUFFLE, 3_010_032, 3_150_021, 3_160_034];

pub(crate) fn inventory_turnin(quest_id: u32) -> bool {
    BAG_HAND_INS.contains(&quest_id)
}

const MAX_OBJECTIVES: usize = 64;
// A sanity bound on catalogue and save size, not a game rule: the wiki lists about 1,420 quests (1,337 live),
// so 1,024 refused the shipped catalogue once it passed that count (2026-11-10).
const MAX_QUESTS: usize = 4096;
pub(crate) const MAX_COUNT: u32 = 1_000_000;
/// Local bound on one quest's `excludes_quest_ids` (R; no recovered retail table).
const MAX_EXCLUSIONS: usize = 16;
/// Local bound on a registered UI event name (R; the native limit is not recovered).
const MAX_UI_EVENT_BYTES: usize = 64;
const MAX_SPLIT_CONTENT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SPLIT_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// (R) Global.Text 416261 "Thanks for helping us!", the client's stock NPC line (beside its
/// player reply 416262; no client code references it), already the closing of quests the wiki
/// gives none: what a talk step with no line of its own says instead of another quest's text.
pub const STOCK_THANKS: u32 = 416_261;

#[derive(Deserialize)]
struct SplitNpcFile {
    schema_version: u32,
    records: Vec<SplitNpcRecord>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitQuestFile {
    schema_version: u32,
    records: Vec<Value>,
}

// (R) Additional server objective bindings. The client consumes counters,
// not these event identities; authors must supply provenance in `source`.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RuntimeGoal {
    GatherResource {
        id: u32,
        resource_id: u32,
        quantity: u32,
        source: Vec<crate::content::SourceTag>,
    },
    CraftRecipe {
        id: u32,
        recipe_id: u32,
        quantity: u32,
        source: Vec<crate::content::SourceTag>,
    },
    FinishMinigame {
        id: u32,
        minigame_id: u32,
        count: u32,
        #[serde(default)]
        require: Option<crate::content::MinigameRequirement>,
        #[serde(default)]
        artifact_count: Option<ArtifactCount>,
        #[serde(default)]
        min_movie_score: Option<u32>,
        #[serde(default)]
        perfect_smash: bool,
        source: Vec<crate::content::SourceTag>,
    },
    EquipItem {
        id: u32,
        definition_id: i32,
        source: Vec<crate::content::SourceTag>,
    },
    VisitPosition {
        id: u32,
        zone_id: u32,
        position: [f32; 3],
        radius: f32,
        source: Vec<crate::content::SourceTag>,
    },
    ClientReported {
        id: u32,
        client_id: u32,
        trigger: ClientTrigger,
        source: Vec<crate::content::SourceTag>,
    },
    // Explicit reach geometry avoids guessing a radius from a POI id.
    ReachPoi {
        id: u32,
        poi_id: u32,
        zone_id: u32,
        position: [f32; 3],
        radius: f32,
        source: Vec<crate::content::SourceTag>,
    },
}

fn minigame_kind(
    minigame_id: u32,
    require: Option<crate::content::MinigameRequirement>,
    artifact_count: Option<ArtifactCount>,
    min_movie_score: Option<u32>,
    perfect_smash: bool,
) -> ObjectiveKind {
    if perfect_smash {
        ObjectiveKind::PerfectFruitSmash
    } else if let Some(minimum) = min_movie_score {
        ObjectiveKind::MovieScore { minigame_id, minimum }
    } else if let Some(counter) = artifact_count {
        ObjectiveKind::Artifact(counter)
    } else if let Some(require) = require {
        ObjectiveKind::MinigameResult { minigame_id, require }
    } else {
        ObjectiveKind::FinishMinigame { minigame_id }
    }
}

fn runtime_objective(
    value: Value,
) -> io::Result<(QuestObjective, Option<(u32, u32, [f32; 3], f32)>)> {
    let goal: RuntimeGoal =
        serde_json::from_value(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut location = None;
    let (id, required, kind, source) = match goal {
        RuntimeGoal::GatherResource {
            id,
            resource_id,
            quantity,
            source,
        } => (
            id,
            quantity,
            ObjectiveKind::GatherResource { resource_id },
            source,
        ),
        RuntimeGoal::CraftRecipe {
            id,
            recipe_id,
            quantity,
            source,
        } => (
            id,
            quantity,
            ObjectiveKind::CraftRecipe { recipe_id },
            source,
        ),
        RuntimeGoal::FinishMinigame {
            id,
            minigame_id,
            count,
            require,
            artifact_count,
            min_movie_score,
            perfect_smash,
            source,
        } => {
            if min_movie_score.is_some() && (!crate::content::reports_movie_score(minigame_id) || require.is_some()) {
                return Err(invalid("min_movie_score requires a supported movie without a server result bound"));
            }
            if artifact_count.is_some() && (minigame_id != 57 || require.is_some()) {
                return Err(invalid("artifact_count requires ungraded Artifact Hunt"));
            }
            if perfect_smash && (minigame_id != 185 || require.is_some()) {
                return Err(invalid("perfect_smash requires Fried Starnut Stick without a server result bound"));
            }
            let kind = minigame_kind(minigame_id, require, artifact_count, min_movie_score, perfect_smash);
            (id, count, kind, source)
        }
        RuntimeGoal::EquipItem {
            id,
            definition_id,
            source,
        } => (id, 1, ObjectiveKind::EquipItem { definition_id }, source),
        RuntimeGoal::ClientReported {
            id,
            client_id,
            trigger,
            source,
        } => (
            id,
            1,
            ObjectiveKind::ClientReported { client_id, trigger },
            source,
        ),
        RuntimeGoal::VisitPosition {
            id,
            zone_id,
            position,
            radius,
            source,
        } => (
            id,
            1,
            ObjectiveKind::VisitPosition {
                zone_id,
                position,
                radius,
            },
            source,
        ),
        RuntimeGoal::ReachPoi {
            id,
            poi_id,
            zone_id,
            position,
            radius,
            source,
        } => {
            if !valid_objective_kind(&ObjectiveKind::VisitPosition {
                zone_id,
                position,
                radius,
            }) {
                return Err(invalid("invalid reach geometry"));
            }
            location = Some((poi_id, zone_id, position, radius));
            (id, 1, ObjectiveKind::ReachPoi { poi_id }, source)
        }
    };
    if source.is_empty() {
        return Err(invalid("runtime quest objective requires provenance"));
    }
    Ok((
        QuestObjective {
            id,
            required,
            description: format!("Objective {id}"),
            kind,
        },
        location,
    ))
}

#[derive(Clone, Copy, Debug, Default)]
struct QuestLocaleFields {
    intro_text_string_id: Option<u32>,
    description_string_id: Option<u32>,
    /// Giver's turn-in line (locale block slot T+2; scripts/quest_text_backfill.py).
    end_text_string_id: Option<u32>,
}

fn take_optional_locale_id(record: &mut Value, field: &str) -> io::Result<Option<u32>> {
    let value = record
        .as_object_mut()
        .ok_or_else(|| invalid("split quest record is not an object"))?
        .remove(field);
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let id = value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| invalid("split quest locale ID is invalid"))?;
    Ok(Some(id))
}

/// The numbers a quest's record sends as an i32 (`quest_record`). A larger one is refused here,
/// by name, so that the content's author sees it; at login the quest could only be left out.
fn check_record_numbers(quest: &Value) -> io::Result<()> {
    let check = |field: &str, value: &Value| match value.as_u64() {
        Some(number) if number > i32::MAX as u64 => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("quest {}: {field} {number} is above {}", quest["id"], i32::MAX),
        )),
        _ => Ok(()),
    };
    for field in ["id", "title_string_id", "description_string_id"] {
        check(field, &quest[field])?;
    }
    for goal in quest["objectives"].as_array().into_iter().flatten() {
        check("objective id", &goal["id"])?;
        check("objective text_string_id", &goal["text_string_id"])?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct SplitNpcRecord {
    npc_id: u64,
    #[serde(default)]
    quest_ids_given: Vec<u32>,
    #[serde(default)]
    quests_given: Vec<SplitNpcQuest>,
    #[serde(default)]
    quests_accepted: Vec<SplitNpcQuest>,
}

#[derive(Deserialize)]
struct SplitNpcQuest {
    #[serde(default)]
    quest_id: Option<u32>,
}

/// `total` counts up; `limit` is for all of them.
fn read_split_file<T: DeserializeOwned>(path: &Path, total: &mut u64, limit: u64) -> io::Result<T> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_SPLIT_CONTENT_BYTES {
        return Err(invalid("split quest input is not a bounded regular file"));
    }
    *total = total.saturating_add(metadata.len());
    if *total > limit {
        return Err(invalid("split quest content exceeds 64 MiB"));
    }
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterEligibility {
    /// Caller supplies the real active job level, never a client claim.
    pub player_level: u8,
    /// Jobs eligible for offers and their real levels: every learned job (rc-0136; accepting a
    /// job quest switches into it). The engine does not infer profiles.
    pub job_levels: BTreeMap<String, u8>,
    pub member: bool,
    pub nonmember_quest_limit: usize,
    pub member_quest_limit: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestRequirements {
    pub player_level: Option<u8>,
    pub job: Option<(String, u8)>,
    pub members_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ObjectiveKind {
    TalkToNpc {
        npc_id: u64,
    },
    /// (R) T786: the Talk step hands `quantity` of `item_id` to `npc_id`. The objective's
    /// `required` is 1: the hand-over is one event, while `quantity` is how many units the
    /// bag must give up (`gameplay/quest_delivery.rs`).
    DeliverItem {
        npc_id: u64,
        item_id: i32,
        quantity: u32,
    },
    KillActorKind {
        actor_kind_id: u32,
    },
    CollectItem {
        item_id: i32,
    },
    EnterArea {
        area_id: u32,
    },
    ReachPoi {
        poi_id: u32,
    },
    FinishMinigame {
        minigame_id: u32,
    },
    Artifact(ArtifactCount),
    MovieScore { minigame_id: u32, minimum: u32 },
    PerfectFruitSmash,
    /// (R) T787: one settled result for this minigame must also meet every authored
    /// bound. A goal with no `require` keeps [`Self::FinishMinigame`].
    MinigameResult {
        minigame_id: u32,
        require: crate::content::MinigameRequirement,
    },
    /// T788: the owner's pet performs the trick the client names by its `pets.json` id.
    /// The server accepts the 53/7 request; the client-computed grade is never sent.
    PetTrick {
        trick_id: u32,
    },
    UseItem {
        item_id: i32,
    },
    InteractNpc {
        npc_id: u64,
    },
    GatherResource {
        resource_id: u32,
    },
    /// (R) T503: one pickup of a quest-only world node of this `quest_nodes.json` type.
    CollectNode {
        node_type: String,
    },
    CraftRecipe {
        recipe_id: u32,
    },
    SelectJob {
        profile_id: i32,
    },
    /// A job-rank gate (Warrior W5). The event must name the same profile and
    /// carry at least `level`; the goal completes once and never regresses (R).
    JobLevel {
        profile_id: i32,
        level: u8,
    },
    EquipItem {
        definition_id: i32,
    },
    CompleteDungeon {
        encounter_id: u32,
    },
    UseAbility {
        ability_id: i32,
        /// T789: the enemy definition the cast landed on; absent matches any target.
        target_actor_kind_id: Option<u32>,
    },
    VisitPosition {
        zone_id: u32,
        position: [f32; 3],
        radius: f32,
    },
    TrickOrTreat,
    EmoteAt {
        phrase_id: u32,
        zone_id: u32,
        position: [f32; 3],
        radius: f32,
    },
    /// A goal only the client can judge (a look, a UI event, a first movement). The client
    /// reports it with 45/7; `client_id` names it on the wire and is unique in the
    /// catalogue (R, W175).
    ClientReported {
        client_id: u32,
        trigger: ClientTrigger,
    },
    /// (R) T790: one counter over 2..=16 leaves of one family (`TalkToNpc`, `CollectItem`
    /// or `GatherResource`). `event_matches` uses the first matching alternative only, so
    /// an event counts once even for a repeated leaf; both content loaders reject a
    /// repeated or mixed-family list, this is defense in depth.
    AnyOf {
        alternatives: Vec<ObjectiveKind>,
    },
    /// (R) Combat design section 12: a kill that also meets a rule (several kinds, a place, a
    /// condition). A plain one-kind `defeat` stays [`Self::KillActorKind`].
    Kill {
        rule: KillRule,
    },
    /// (R) Section 12: the player's run of this battle, dungeon or fight began.
    EnterFight {
        fight_id: u32,
    },
    /// (R) Section 12: a counted goal inside one fight; `goal` is the fight objective's id.
    FightGoal {
        fight_id: u32,
        goal: String,
    },
    /// (R) Section 12: a guarded captive. Only the fight's "freed" fact credits it, never a
    /// click. `guid` 0 means any actor of `actor_kind_id`.
    FreeCaptive {
        guid: u64,
        actor_kind_id: Option<u32>,
        job: Option<u32>,
    },
}

/// (R) What a kill must be for an [`ObjectiveKind::Kill`] step to count it. Every set field
/// narrows; an empty `kinds` list means any enemy (a place then says which).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KillRule {
    pub kinds: Vec<u32>,
    pub fight: Option<u32>,
    pub area: Option<u32>,
    pub zone: Option<u32>,
    pub solo: bool,
    pub job: Option<u32>,
    pub ability: Option<i32>,
    pub item: Option<i32>,
}

impl KillRule {
    pub fn matches(&self, kill: &KillFact) -> bool {
        (self.kinds.is_empty() || self.kinds.contains(&kill.kind))
            && self.fight.is_none_or(|fight| kill.fight == Some(fight))
            && self.area.is_none_or(|area| kill.area == Some(area))
            && self.zone.is_none_or(|zone| kill.zone == zone)
            && (!self.solo || kill.solo)
            && self.job.is_none_or(|job| kill.job == job)
            && self.ability.is_none_or(|ability| kill.ability == Some(ability))
            && self.item.is_none_or(|item| kill.item == Some(item))
    }

    /// The same bounds `content::validate_defeat` puts on the authored goal, plus "names
    /// something": a rule that would count every kill anywhere is refused.
    fn valid(&self) -> bool {
        self.kinds.len() <= crate::content::MAX_DEFEAT_KINDS
            && !self.kinds.contains(&0)
            && self.fight != Some(0)
            && self.area != Some(0)
            && self.job != Some(0)
            && self.ability.is_none_or(|id| id > 0)
            && self.item.is_none_or(|id| id > 0)
            && (!self.kinds.is_empty()
                || self.fight.is_some()
                || self.area.is_some()
                || self.zone.is_some())
    }
}

impl ObjectiveKind {
    fn leaves(&self) -> &[Self] {
        match self {
            Self::AnyOf { alternatives } => alternatives,
            leaf => std::slice::from_ref(leaf),
        }
    }

    fn minigames(&self) -> impl Iterator<Item = u32> + '_ {
        self.leaves().iter().filter_map(|kind| match kind {
            Self::FinishMinigame { minigame_id }
            | Self::MinigameResult { minigame_id, .. }
            | Self::MovieScore { minigame_id, .. } => Some(*minigame_id),
            Self::Artifact(_) => Some(57),
            Self::PerfectFruitSmash => Some(185),
            _ => None,
        })
    }

    /// Every NPC a Talk to this objective finishes on: its talk target or delivery NPC.
    /// An `any_of` over talk targets
    /// finishes on any of its leaves; every other kind names none. Cheap and allocation-free
    /// because the marker path calls it per candidate NPC.
    pub(crate) fn talk_targets(&self) -> impl Iterator<Item = u64> + '_ {
        self.leaves().iter().filter_map(|kind| match kind {
            Self::TalkToNpc { npc_id } | Self::DeliverItem { npc_id, .. } => Some(*npc_id),
            _ => None,
        })
    }

    /// Whether a Talk to `npc_id` finishes this objective: its one talk target or delivery
    /// NPC, or any talk alternative of an `any_of`.
    pub(crate) fn talks_to(&self, npc_id: u64) -> bool {
        self.talk_targets().any(|target| target == npc_id)
    }
}

/// The one family an `any_of` leaf belongs to; `None` for every other kind, including a
/// nested `any_of` (the content loaders and `valid_objective_kind` both refuse one).
fn any_of_family(kind: &ObjectiveKind) -> Option<crate::content::AnyOfFamily> {
    match kind {
        ObjectiveKind::TalkToNpc { .. } => Some(crate::content::AnyOfFamily::TalkToNpc),
        ObjectiveKind::CollectItem { .. } => Some(crate::content::AnyOfFamily::CollectItem),
        ObjectiveKind::GatherResource { .. } => Some(crate::content::AnyOfFamily::GatherResource),
        ObjectiveKind::KillActorKind { .. } => Some(crate::content::AnyOfFamily::Defeat),
        ObjectiveKind::CompleteDungeon { .. } => Some(crate::content::AnyOfFamily::CompleteDungeon),
        ObjectiveKind::FinishMinigame { .. } => Some(crate::content::AnyOfFamily::FinishMinigame),
        _ => None,
    }
}

impl From<&crate::content::AnyOfTarget> for ObjectiveKind {
    fn from(target: &crate::content::AnyOfTarget) -> Self {
        match target {
            crate::content::AnyOfTarget::TalkToNpc { npc_id } => {
                Self::TalkToNpc { npc_id: *npc_id }
            }
            crate::content::AnyOfTarget::CollectItem { item_id } => {
                Self::CollectItem { item_id: *item_id }
            }
            crate::content::AnyOfTarget::GatherResource { resource_id } => Self::GatherResource {
                resource_id: *resource_id,
            },
            crate::content::AnyOfTarget::Defeat { model_id } => Self::KillActorKind {
                actor_kind_id: *model_id,
            },
            crate::content::AnyOfTarget::CompleteDungeon { encounter_id } => Self::CompleteDungeon {
                encounter_id: *encounter_id,
            },
            crate::content::AnyOfTarget::FinishMinigame { minigame_id } => Self::FinishMinigame {
                minigame_id: *minigame_id,
            },
        }
    }
}

/// What the client is told to watch for: 45/6 LookAt, 45/10 UIEvent or 45/11 FirstMovement
/// (piece 072, readers `00c436b0`, `00c437a0`, `00c43870`).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientTrigger {
    /// Actor target. The world-position branch needs the client's private sentinel GUID,
    /// which is not recovered, so content must name an actor (R).
    LookAt {
        guid: u64,
        /// Vertical offset in tenths of a world unit: the client reads an i32 and
        /// scales it by 0.1 (reader `009b2760`, dispatcher `009be130`).
        offset_tenths: i32,
        range: u32,
        angle_degrees: u32,
    },
    UiEvent {
        event: String,
    },
    FirstMovement {
        mouse: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestObjective {
    pub id: u32,
    pub required: u32,
    pub description: String,
    pub kind: ObjectiveKind,
}

#[derive(Clone, Debug)]
pub struct QuestDefinition {
    pub id: u32,
    pub title: String,
    pub description: String,
    pub giver_npc_id: u64,
    /// NPC that validates `begin_turnin` and presents the 49/13 end screen.
    /// NPC content binds it with a `quests_accepted` row; it defaults to the giver.
    pub turnin_npc_id: u64,
    pub prerequisite_quest_ids: Vec<u32>,
    pub requirements: QuestRequirements,
    pub ordered: bool,
    pub objectives: Vec<QuestObjective>,
    pub reward: RewardGrant,
}

impl QuestDefinition {
    // Safety First (ATNDJ0I3sf0 0:44): the same encounter advances distinct
    // species together. The next conversation still waits for the whole hunt.
    fn stage(&self, counts: &[u32]) -> std::ops::Range<usize> {
        let goals = &self.objectives;
        if !self.ordered {
            return 0..goals.len();
        }
        let mut first = 0;
        while first < goals.len() {
            let mut end = first + 1;
            // Contract trackers list independent hunts, including multi-species
            // targets and different fights. The report still waits for all hunts.
            if matches!(self.id, 3_010_010 | 3_010_031 | 3_030_022 | 3_030_036 | 3_030_042 | 3_110_008 | 3_110_014 | 3_110_019
                | 3_150_006 | 3_150_011
                | 3_150_023 | 3_160_018 | 3_160_025)
                && matches!(goals[first].kind, ObjectiveKind::Kill { .. } | ObjectiveKind::KillActorKind { .. })
            {
                while matches!(goals.get(end).map(|g| &g.kind), Some(ObjectiveKind::Kill { .. } | ObjectiveKind::KillActorKind { .. })) {
                    end += 1;
                }
            } else if matches!(self.id, 3_010_009 | 3_010_017 | 3_010_024 | 3_010_030 | 3_030_021 | 3_030_035 | 3_030_041) && first == 0
                && matches!(goals[first].kind, ObjectiveKind::JobLevel { .. })
                && matches!(goals.get(end).map(|g| &g.kind), Some(ObjectiveKind::TalkToNpc { .. }))
            {
                // Visit Eddie or Fernando while training. The final report needs both goals.
                end += 1;
            } else if matches!(self.id, 3_010_014 | 3_110_023) && first == 0
                && matches!(goals[first].kind, ObjectiveKind::Kill { .. })
                && matches!(goals.get(end).map(|g| &g.kind), Some(ObjectiveKind::CollectNode { .. }))
            {
                // The bow and the medicine can each be found while the enemy is alive.
                end += 1;
            } else if let Some((fight, _)) = goals[first].hunt_target() {
                while let Some((next, kind)) = goals.get(end).and_then(QuestObjective::hunt_target) {
                    if next != fight
                        || goals[first..end].iter().any(|g| g.hunt_target() == Some((next, kind)))
                    {
                        break;
                    }
                    end += 1;
                }
            } else if matches!((&goals[first].kind, goals.get(end).map(|g| &g.kind)),
                (ObjectiveKind::MovieScore { minigame_id: 180, .. }, Some(ObjectiveKind::FinishMinigame { minigame_id: 180 }))
                | (ObjectiveKind::MovieScore { minigame_id: 188, .. }, Some(ObjectiveKind::CraftRecipe { recipe_id: 48 }))
                | (ObjectiveKind::PerfectFruitSmash, Some(ObjectiveKind::CraftRecipe { recipe_id: 45 })))
            {
                // A grade is an extra condition on the dish, not a prerequisite
                // for counting servings (72245–47, 72563–64 and 400449–51).
                end += 1;
            } else if matches!(self.id, 3_090_024 | 3_090_032 | 3_110_011 | 3_958_661 | 3_958_662)
                && matches!(goals[first].kind, ObjectiveKind::CollectNode { .. })
            {
                // Missing Patrol, Gailug, the Bat Cave and Noggle: distinct
                // sites in any order, then the report. Never count a respawn twice.
                while matches!(goals.get(end).map(|g| &g.kind), Some(ObjectiveKind::CollectNode { .. })) {
                    end += 1;
                }
            } else if (inventory_turnin(self.id) || (first == 0 && self.id == SMITHY_MERCHANDISE))
                && matches!(goals[first].kind, ObjectiveKind::CollectItem { .. })
            {
                // Hand-ins and Bruno's supplies can arrive in any order. Talk remains last.
                while matches!(goals.get(end).map(|g| &g.kind), Some(ObjectiveKind::CollectItem { .. })) {
                    end += 1;
                }
            } else if matches!(goals[first].kind, ObjectiveKind::GatherResource { .. }) {
                // One harvest or deposit can pay several ingredients. Their bin order
                // is not quest order. A repeated ingredient begins a fresh request.
                while let Some(goal) = goals.get(end) {
                    if !matches!(goal.kind, ObjectiveKind::GatherResource { .. })
                        || goals[first..end].iter().any(|g| g.kind == goal.kind)
                    {
                        break;
                    }
                    end += 1;
                }
            }
            if (first..end).any(|i| counts[i] < goals[i].required) {
                return first..end;
            }
            first = end;
        }
        first..first
    }

    // Remain Vigilant saves Han and Hannah separately so a second Han cannot
    // replace Hannah. The journal, like the Vale card, has one 20472 counter.
    fn paired_bosses(&self) -> bool {
        self.id == 3_010_028 && self.objectives.len() >= 2
    }

    fn journal_indices(&self) -> impl ExactSizeIterator<Item = usize> {
        let paired = self.paired_bosses();
        (0..self.objectives.len() - usize::from(paired))
            .map(move |i| i + usize::from(paired && i > 0))
    }

    fn journal_goal(&self, i: usize, counts: &[u32]) -> (u32, u32, u32) {
        if i < 2 && self.paired_bosses() {
            (self.objectives[0].id, counts[0] + counts[1], 2)
        } else {
            (self.objectives[i].id, counts[i], self.objectives[i].required)
        }
    }

    fn activations(&self, counts: &[u32], from: usize) -> impl Iterator<Item = QuestMessage> {
        self.stage(counts).filter_map(move |i| {
            if i < from || (i == 1 && self.paired_bosses()) { return None; }
            let (objective_id, current, required) = self.journal_goal(i, counts);
            (current < required).then_some(QuestMessage::ObjectiveActivated {
                quest_id: self.id, objective_id, required,
            })
        })
    }
}

impl QuestObjective {
    fn hunt_target(&self) -> Option<(u32, u32)> {
        if let ObjectiveKind::Kill { rule } = &self.kind
            && let [kind] = rule.kinds.as_slice()
        {
            return Some((rule.fight?, *kind));
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestStatus {
    Offered,
    Active,
    Completed,
    Abandoned,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestProgress {
    pub status: QuestStatus,
    pub counts: Vec<u32>,
}

/// Character-owned quest state. Persist with the reward state in one save commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestState {
    pub version: u32,
    pub character_id: u64,
    pub quests: BTreeMap<u32, QuestProgress>,
    pub pending_offer: Option<u32>,
    /// The completed quest whose 49/13 end screen waits for the client's 49/14. Only a paid
    /// turn-in, the locked-profile denial (F249), the quest's own 26/23 abandon or the load-time
    /// save repair of that quest clears it; any other refused reward keeps it so the player can
    /// retry (T382).
    pub pending_turnin: Option<u32>,
    /// Content NPC key that opened `pending_turnin`; it may be a Talk objective target
    /// rather than the formal `turnin_npc_id`. Missing on older saves: the definition's
    /// turn-in NPC is the fallback. Cleared with `pending_turnin`.
    #[serde(default)]
    pub pending_turnin_actor: Option<u64>,
    pub selected_quest_id: Option<u32>,
    pub auto_switch_selected: bool,
    /// Each repeatable quest's last completion and count (`quest_repeat.rs`). Absent on
    /// older saves.
    #[serde(default, skip_serializing_if = "Repeats::is_empty")]
    pub repeats: Repeats,
    /// (Quest, actor) rescues survive leaving or rejoining the instance.
    #[serde(default, alias = "released_travelers", deserialize_with = "read_rescues", skip_serializing_if = "Vec::is_empty")]
    pub rescues: Vec<(u32, u64)>,
    /// Lifetime receipts survive abandon and reaccept. Turn-in grant keys are session-only.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub provisioned: BTreeSet<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treats: Option<treats::TreatRun>,
    /// Running quests that the content here does not know: of a mod that is not there now
    /// (docs/Modding.md), or of a newer release that another device of the player has. They go on when it does.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aside: BTreeMap<u32, QuestProgress>,
    /// The one of them that the player had chosen, to be chosen again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aside_selected: Option<u32>,
}

fn read_rescues<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<(u32, u64)>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Tagged(Vec<(u32, u64)>),
        BatCave(Vec<u64>),
    }
    Ok(match Saved::deserialize(input)? {
        Saved::Tagged(rows) => rows,
        Saved::BatCave(ids) => ids.into_iter().map(|id| (3_110_011, id)).collect(),
    })
}

impl QuestState {
    /// Open a completed quest's end-screen step, recording the actor that opened it so a
    /// reconnect or a second Talk can name that actor in 49/13.
    fn open_pending_turnin(&mut self, quest_id: u32, actor_id: u64) {
        self.pending_turnin = Some(quest_id);
        self.pending_turnin_actor = Some(actor_id);
    }

    fn clear_pending_turnin(&mut self) {
        self.pending_turnin = None;
        self.pending_turnin_actor = None;
    }

    /// The actor that opened the pending screen; older saves fall back to the definition's
    /// formal turn-in NPC.
    fn turnin_actor(&self, turnin_npc_id: u64) -> u64 {
        self.pending_turnin_actor.unwrap_or(turnin_npc_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuestDenial {
    WrongGiver,
    Prerequisite,
    Level,
    Job,
    Membership,
    Limit,
    Unavailable,
    Incomplete,
    WrongTurnin,
    NoPendingTurnin,
    /// The bag cannot hold the reward; the end screen stays for a retry (T382).
    NeedSpace,
    /// A content or server fault in the reward row; the end screen stays and 26/23 abandon is
    /// the player's exit (T382).
    RewardData,
    /// A coin or XP amount would pass its wire field; the end screen stays (T382).
    RewardLimit,
}

impl QuestDenial {
    /// The one chat line a reward denial speaks (R wording). The other denials stay silent, as
    /// they were before T382.
    pub fn message(&self) -> Option<&'static str> {
        match self {
            Self::Limit => Some("Your quest log is full. Finish or abandon a quest to take a new one."),
            Self::NeedSpace => Some("Your bag is full. Make room and turn the quest in again."),
            Self::RewardData => {
                Some("This quest's reward cannot be paid. You can abandon it from your journal.")
            }
            Self::RewardLimit => {
                Some("You cannot receive this reward right now. Turn the quest in again later.")
            }
            _ => None,
        }
    }
}

/// Semantic quest message. `encode_exact` only returns bytes where the body is
/// decoded by the reviewed guide; 49/1, 49/3 and 49/13 remain typed intents.
/// See Build Guides/Gameplay/Quests and Objectives.md ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§Network for reader/writer
/// provenance: 49/1 `00c7bb60`/`00a94be0`; 49/3 `00c7cc80`/`00c7ccd0`;
/// 49/8 `00c7b570`/`00c7a910`; 49/9 `00c7b5e0`/`00c7a990`;
/// 49/10 `00c7b650`/`00c7aa10`; 49/13 `00c7bbd0`/`00c7c030`;
/// 49/4 `00c7b420`; 49/6 `00c7b500`; 49/12 `00c7b730`; 47/15 `00a91bf0`.
#[derive(Clone, Debug, PartialEq)]
pub enum QuestMessage {
    QuestInfo {
        quest_id: u32,
    },
    QuestAdd {
        quest_id: u32,
    },
    ObjectiveActivated {
        quest_id: u32,
        objective_id: u32,
        required: u32,
    },
    ObjectiveUpdate {
        quest_id: u32,
        objective_id: u32,
        current: u32,
        progress: f32,
        /// No "Goal Update" line. A goal of one is complete in the same moment, and the client
        /// (`00a8b9a0`) would print its count without a total: "Return to Jones. - 1".
        silent: bool,
    },
    ObjectiveComplete {
        quest_id: u32,
        objective_id: u32,
        progress: f32,
    },
    QuestEnd {
        quest_id: u32,
        actor_id: u64,
    },
    QuestComplete {
        quest_id: u32,
    },
    CompletedQuestCount {
        count: u32,
    },
    QuestAbandoned {
        quest_id: u32,
    },
    QuestLimit {
        member: bool,
    },
}

impl QuestMessage {
    /// Family and subtype, matching the headers in Quests and Objectives.md ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§Network.
    pub fn opcode(&self) -> (u16, u32) {
        match self {
            Self::QuestInfo { .. } => (49, 1),
            Self::QuestAdd { .. } => (49, 3),
            Self::ObjectiveActivated { .. } => (49, 8),
            Self::ObjectiveUpdate { .. } => (49, 9),
            Self::ObjectiveComplete { .. } => (49, 10),
            Self::QuestEnd { .. } => (49, 13),
            Self::QuestComplete { .. } => (49, 4),
            Self::CompletedQuestCount { .. } => (49, 12),
            Self::QuestAbandoned { .. } => (49, 6),
            Self::QuestLimit { .. } => (47, 15),
        }
    }

    /// Encodes decoded bodies only. `None` means the guide leaves this body
    /// incomplete or unresolved; callers must not treat an opcode as a packet.
    pub fn encode_exact(&self) -> Option<Vec<u8>> {
        match self {
            Self::ObjectiveActivated {
                quest_id,
                objective_id,
                required,
            } => {
                let mut bytes = header49(8);
                for value in [*quest_id, *objective_id, *required] {
                    put_i32(&mut bytes, value.try_into().ok()?);
                }
                bytes.push(0); // (R) visible notification flag; required field meaning is unresolved.
                Some(bytes)
            }
            Self::ObjectiveUpdate {
                quest_id,
                objective_id,
                current,
                progress,
                silent,
            } => {
                if !progress.is_finite() || !(0.0..=1.0).contains(progress) {
                    return None;
                }
                let mut bytes = header49(9);
                for value in [*quest_id, *objective_id, *current] {
                    put_i32(&mut bytes, value.try_into().ok()?);
                }
                bytes.extend(progress.to_le_bytes());
                bytes.push(u8::from(*silent)); // `00c7d593`: a set byte skips the notice.
                put_i32(&mut bytes, 0); // (R) unresolved trailing dword.
                Some(bytes)
            }
            Self::ObjectiveComplete {
                quest_id,
                objective_id,
                progress,
            } => {
                if !progress.is_finite() || !(0.0..=1.0).contains(progress) {
                    return None;
                }
                let mut bytes = header49(10);
                put_i32(&mut bytes, (*quest_id).try_into().ok()?);
                put_i32(&mut bytes, (*objective_id).try_into().ok()?);
                bytes.extend(progress.to_le_bytes());
                put_i32(&mut bytes, 0); // (R) unresolved dword.
                bytes.push(0); // (R) visible completion notification.
                Some(bytes)
            }
            Self::QuestComplete { quest_id } => Some(id_packet49(4, *quest_id)?),
            Self::CompletedQuestCount { count } => Some(id_packet49(12, *count)?),
            Self::QuestAbandoned { quest_id } => {
                // Reader `0x00c7ae40` (via `0x00c7b500`, exact length): header, u32 id, bool.
                // Without the bool the client drops the packet and keeps the quest listed.
                let mut bytes = id_packet49(6, *quest_id)?;
                bytes.push(0); // (R) 0 = show the abandon chat line (`0x00c7cd40` case 6).
                Some(bytes)
            }
            Self::QuestLimit { member } => Some(vec![47, 0, 15, if *member { 1 } else { 2 }]),
            Self::QuestInfo { .. } | Self::QuestAdd { .. } | Self::QuestEnd { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestRewardSummary {
    pub quest_id: u32,
    pub coins: u32,
    pub items: Vec<(i32, u32)>,
}

#[derive(Clone, Debug, Default)]
pub struct QuestOutcome {
    pub changed: bool,
    pub messages: Vec<String>,
    /// Ordered server output. Reward bytes come directly from `apply_grant`.
    pub outbound: Vec<OutboundMessage>,
    pub rewards: Vec<QuestRewardSummary>,
    pub denial: Option<QuestDenial>,
}

impl QuestOutcome {
    /// Whether an ordered quest just opened its next step (a 49/8 `ObjectiveActivated`).
    pub fn activated_step(&self) -> bool {
        self.outbound.iter().any(|message| {
            matches!(
                message,
                OutboundMessage::Quest(QuestMessage::ObjectiveActivated { .. })
            )
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum OutboundMessage {
    Quest(QuestMessage),
    Reward(Vec<u8>),
}

/// (R) T787: the server-observed facts of one settled minigame. `None` means the
/// producer did not report that fact; a requirement bound on it is not met.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MinigameResult {
    pub won: bool,
    pub elapsed_seconds: Option<u32>,
    pub score: Option<u32>,
    pub placement: Option<u8>,
    pub knocked_out: bool,
}

impl MinigameResult {
    /// (R) T787: every authored bound holds for this result. A bound on a fact the
    /// result does not carry is not met. Exact bounds count.
    pub fn meets(&self, require: &crate::content::MinigameRequirement) -> bool {
        self.won
            && require
                .min_score
                .is_none_or(|min| self.score.is_some_and(|score| score >= min))
            && require
                .max_elapsed_seconds
                .is_none_or(|max| self.elapsed_seconds.is_some_and(|elapsed| elapsed <= max))
            && require
                .max_placement
                .is_none_or(|max| self.placement.is_some_and(|placement| placement <= max))
            && (!require.no_knockout || !self.knocked_out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum QuestEvent {
    TalkToNpc {
        npc_id: u64,
    },
    /// (R) T786: the server handed this Talk step its `quantity` units of `item_id`. Only
    /// `gameplay/quest_delivery.rs` builds it, after staging the consume.
    DeliverItem {
        npc_id: u64,
        item_id: i32,
        quantity: u32,
    },
    KillActorKind {
        actor_kind_id: u32,
        count: u32,
    },
    CollectItem {
        item_id: i32,
        quantity: u32,
    },
    EnterArea {
        area_id: u32,
    },
    ReachPoi {
        poi_id: u32,
    },
    FinishMinigame {
        minigame_id: u32,
    },
    /// Only the home board reports these. Level zero means no new level clear.
    ArtifactProgress { started: bool, cleared: u32, bowls: u32 },
    /// The movie total only after its engine accepted the run and settled the win.
    /// Never reported as a server-measured MinigameResult.
    MovieWin { minigame_id: u32, reported_score: u32 },
    PerfectFruitSmash,
    /// (R) T787: the facts of one settled server minigame. Both this and
    /// [`Self::FinishMinigame`] are emitted for the same settle; an objective matches
    /// only one of them, so a result never counts twice.
    MinigameResult {
        minigame_id: u32,
        result: MinigameResult,
    },
    /// T788: one accepted 53/7 for this trick on the owner's summoned pet.
    PetTrick {
        trick_id: u32,
    },
    UseItem {
        item_id: i32,
        quantity: u32,
    },
    InteractNpc {
        npc_id: u64,
    },
    /// An authoritative job rank after a level change. The match is profile-exact
    /// and completes when this rank is at least the objective level (R).
    JobLevel {
        profile_id: i32,
        level: u8,
    },
    GatherResource {
        resource_id: u32,
        quantity: u32,
        /// The paying board, absent for an ordinary world gather.
        game_id: Option<i32>,
    },
    /// (R) T503: one picked quest-only node of this type.
    CollectNode {
        node_type: String,
    },
    CraftRecipe {
        recipe_id: u32,
        quantity: u32,
    },
    SelectJob {
        profile_id: i32,
    },
    EquipItem {
        definition_id: i32,
    },
    CompleteDungeon {
        encounter_id: u32,
    },
    UseAbility {
        ability_id: i32,
        /// T789: the enemy definition the accepted cast targeted, `None` for a self cast.
        target_actor_kind_id: Option<u32>,
    },
    VisitPosition {
        zone_id: u32,
        position: [f32; 3],
    },
    TreatClaim { actor: u64 },
    /// A local quick-chat animation accepted by the hosting session, not text or movement.
    Emote {
        phrase_id: u32,
        zone_id: u32,
        position: [f32; 3],
    },
    ClientReported {
        client_id: u32,
    },
    /// T543: the player answered the last line of `npc_id`'s conversation for this
    /// step. Only a step whose content sets `complete_after_dialogue` accepts it;
    /// every other talk step still completes from [`Self::TalkToNpc`].
    DialogueFinished {
        quest_id: u32,
        objective_id: u32,
        npc_id: u64,
    },
    /// T538: the character joined a dance-off side by wearing that side's costume inside
    /// the dance area. The hook is emitted once per run; the listening quest is separate.
    JoinDanceOff {
        team: DanceTeam,
    },
    /// (R) Combat design section 12: one enemy this player is credited for, with everything
    /// the fight knows about the kill. It counts for a plain [`ObjectiveKind::KillActorKind`]
    /// step of its kind and for every [`ObjectiveKind::Kill`] step whose rule it meets.
    Kill {
        fact: KillFact,
    },
    /// (R) Section 12: the player's run of this fight began.
    EnterFight {
        fight_id: u32,
    },
    /// (R) Section 12: a fight goal stands at `done` of `of`.
    FightGoal {
        fight_id: u32,
        goal: String,
        done: u32,
        of: u32,
    },
    /// (R) Section 12: the fight let the player free this captive (its guards are dead).
    Freed {
        actor_kind_id: u32,
        guid: u64,
        /// The active job of the player it counts for.
        job: u32,
    },
}

/// The two sides of a dance-off. Content names them `vampire` and `werewolf`; a quest
/// objective and the event hook both carry the side this names (T538).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum DanceTeam {
    Vampire,
    Werewolf,
}

impl DanceTeam {
    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

impl From<OpeningTrigger> for ObjectiveKind {
    fn from(value: OpeningTrigger) -> Self {
        match value {
            OpeningTrigger::Talk { actor_guid } => Self::TalkToNpc { npc_id: actor_guid },
            OpeningTrigger::Interact { actor_guid } => Self::InteractNpc { npc_id: actor_guid },
            OpeningTrigger::Gather { resource_id } => Self::GatherResource { resource_id },
            OpeningTrigger::Craft { recipe_id } => Self::CraftRecipe { recipe_id },
            OpeningTrigger::Visit {
                zone_id,
                position,
                radius,
            } => Self::VisitPosition {
                zone_id,
                position,
                radius,
            },
            OpeningTrigger::Defeat { definition_id } => Self::KillActorKind {
                actor_kind_id: definition_id.cast_unsigned(),
            },
            OpeningTrigger::ClassSelected { profile_id } => Self::SelectJob { profile_id },
            OpeningTrigger::CosmeticEquipped { definition_id } => Self::EquipItem { definition_id },
            OpeningTrigger::DungeonCompleted { encounter_id } => {
                Self::CompleteDungeon { encounter_id }
            }
            OpeningTrigger::AbilityUsed { ability_id } => Self::UseAbility {
                ability_id,
                target_actor_kind_id: None,
            },
        }
    }
}

impl From<OpeningTrigger> for QuestEvent {
    fn from(value: OpeningTrigger) -> Self {
        // The same mapping as `ObjectiveKind::from` above, made directly so it is total.
        match value {
            OpeningTrigger::Talk { actor_guid } => Self::TalkToNpc { npc_id: actor_guid },
            OpeningTrigger::Interact { actor_guid } => Self::InteractNpc { npc_id: actor_guid },
            OpeningTrigger::Gather { resource_id } => Self::GatherResource {
                resource_id,
                quantity: 1,
                game_id: None,
            },
            OpeningTrigger::Craft { recipe_id } => Self::CraftRecipe {
                recipe_id,
                quantity: 1,
            },
            OpeningTrigger::Visit {
                zone_id, position, ..
            } => Self::VisitPosition { zone_id, position },
            OpeningTrigger::Defeat { definition_id } => Self::KillActorKind {
                actor_kind_id: definition_id.cast_unsigned(),
                count: 1,
            },
            OpeningTrigger::ClassSelected { profile_id } => Self::SelectJob { profile_id },
            OpeningTrigger::CosmeticEquipped { definition_id } => Self::EquipItem { definition_id },
            OpeningTrigger::DungeonCompleted { encounter_id } => {
                Self::CompleteDungeon { encounter_id }
            }
            OpeningTrigger::AbilityUsed { ability_id } => Self::UseAbility {
                ability_id,
                target_actor_kind_id: None,
            },
        }
    }
}

#[derive(Clone, Debug)]
struct EngineOptions {
    opening_order: Option<Vec<u32>>,
}

#[derive(Clone, Debug)]
pub struct QuestEngine {
    character_id: u64,
    eligibility: CharacterEligibility,
    definitions: Arc<BTreeMap<u32, QuestDefinition>>,
    split_locale_fields: Arc<BTreeMap<u32, QuestLocaleFields>>,
    /// (quest id, objective id) -> what the NPC says when that talk step is done.
    step_dialogue: Arc<BTreeMap<(u32, u32), u32>>,
    /// T543: (quest id, objective id) -> the talk step's conversation and whether it
    /// completes when the lines end. One entry per step, so the two facts cannot drift.
    conversations: Arc<BTreeMap<(u32, u32), StepConversation>>,
    /// (quest id, objective id) -> goal line locale id (content `text_string_id`).
    objective_text: Arc<BTreeMap<(u32, u32), u32>>,
    job_profile_ids: Arc<BTreeMap<String, i32>>,
    state: QuestState,
    options: EngineOptions,
    /// Quest offered by the developer `realm offer` command; its accept skips
    /// the exclusion, prerequisite, level, job and membership checks. It belongs to the
    /// current `pending_offer` only: a successful accept, a decline or a later
    /// ordinary offer clears it, so it can never bypass a later offer's gates.
    dev_offer: Option<u32>,
    disabled: Arc<BTreeSet<u32>>,
    /// T418: `live_event` quests and whether an admin has them open
    /// (`gameplay/live_events.rs`). A closed one is neither offered nor
    /// accepted, but it is not `disabled`: saves, progress and turn-ins keep it.
    live_events: BTreeMap<u32, bool>,
    /// T465: split content `excludes_quest_ids`, validated symmetric at load.
    exclusions: Arc<BTreeMap<u32, Vec<u32>>>,
    /// Quests that need any one of a list completed (`Quest::prerequisite_any_quest_ids`).
    any_prerequisites: Arc<BTreeMap<u32, Vec<u32>>>,
    location_quests: Arc<BTreeMap<u32, BTreeSet<u32>>>,
    poi_locations: Arc<BTreeMap<u32, (u32, [f32; 3], f32)>>,
    /// T499: moves whenever anything `quest_markers::marker_for` reads changes (a method's
    /// `changed` outcome, a new eligibility, a live event opening or closing). Not saved; it
    /// restarts at 0 on load, and a live rebind continues from the old engine's value.
    revision: u64,
    /// T499: every NPC that gives, takes in or is a talk target of any quest. Built once.
    quest_npcs: Arc<BTreeSet<u64>>,
    /// Repeats, calendar event keys and completion counts (`quest_repeat.rs`).
    rules: Box<repeat::Rules>,
}

/// 49/13 fields before the reward bundle: the turn-in actor as an 8-byte value, then three
/// dwords. `ShowQuestEndScreen` (`00a95420`) receives the actor pair first, the quest id
/// the "Thanks!" button sends back in 49/14 second, the NPC end-text locale id third, and
/// an animation fourth. The client resolves the actor through its actor table (`00984960`),
/// so `actor_id` must be the runtime actor GUID. A Talk event names the content NPC key;
/// when that key is bound to a different extra-spawn actor, `gameplay/npc.rs` patches the
/// held end screen with the clicked runtime GUID when 26/6 releases it.
fn put_end_screen_ids(bytes: &mut Vec<u8>, quest_id: i32, actor_id: u64, end_text: u32) {
    bytes.extend(actor_id.to_le_bytes());
    put_i32(bytes, quest_id);
    bytes.extend(end_text.to_le_bytes());
    bytes.extend([0; 4]);
}

/// Stands in for the player in the shared catalogue; `for_character` replaces it.
const NO_CHARACTER: u64 = 1;

impl QuestEngine {
    /// Build the regional quest catalogue from the split authored data. The
    /// files provide definitions and NPC bindings; eligibility defaults and
    /// missing client fields are reconstructed server policy (R).
    pub fn from_split_content(
        directory: &Path,
        character_id: u64,
        eligibility: CharacterEligibility,
        state: Option<QuestState>,
    ) -> io::Result<Self> {
        Self::split_content(directory)?.for_character(character_id, eligibility, state)
    }

    /// The parsed split catalogue with no character's progress, which logins share.
    pub(crate) fn split_content(directory: &Path) -> io::Result<Self> {
        let quest_dir = directory.join("quests");
        let npc_dir = directory.join("npcs");
        if !quest_dir.is_dir() || !npc_dir.is_dir() {
            return Err(invalid("split quest content requires quests/ and npcs/"));
        }
        let mut quest_paths: Vec<PathBuf> = fs::read_dir(&quest_dir)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<_>>()?;
        quest_paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
        quest_paths.sort();
        let mut total_bytes = 0u64;
        let limit = MAX_SPLIT_TOTAL_BYTES + crate::mods::room(directory);
        let mut quests = Vec::new();
        let mut split_locale_fields = BTreeMap::new();
        let mut objective_text = BTreeMap::new();
        let mut disabled = BTreeSet::new();
        let mut runtime_goals = BTreeMap::new();
        let mut poi_locations = BTreeMap::new();
        for path in quest_paths {
            let file: SplitQuestFile = read_split_file(&path, &mut total_bytes, limit)?;
            if file.schema_version != crate::content::SCHEMA_VERSION {
                return Err(invalid("unsupported split quest schema"));
            }
            for mut record in file.records {
                // A disabled quest is never sent, so its numbers do no harm.
                if record["enabled"] != Value::Bool(false) {
                    check_record_numbers(&record)?;
                }
                let object = record
                    .as_object_mut()
                    .ok_or_else(|| invalid("split quest record is not an object"))?;
                let enabled = object.remove("enabled").unwrap_or(Value::Bool(true));
                let enabled = enabled
                    .as_bool()
                    .ok_or_else(|| invalid("quest enabled must be boolean"))?;
                let mut goals = object
                    .remove("objectives")
                    .ok_or_else(|| invalid("quest objectives missing"))?;
                let goals = goals
                    .as_array_mut()
                    .ok_or_else(|| invalid("quest objectives must be a list"))?;
                if goals.len() > MAX_OBJECTIVES {
                    return Err(invalid("too many quest objectives"));
                }
                let mut standard = Vec::new();
                let mut extras = BTreeMap::new();
                let mut goal_text = Vec::new();
                for (index, goal) in goals.iter_mut().enumerate() {
                    let id = goal.get("id").and_then(Value::as_u64);
                    // Stripped before the typed goal parse, like the quest-level locale ids.
                    if let Some(text) = take_optional_locale_id(goal, "text_string_id")? {
                        let id = id.and_then(|id| u32::try_from(id).ok());
                        goal_text.push((id.ok_or_else(|| invalid("invalid objective id"))?, text));
                    }
                    match goal.get("kind").and_then(Value::as_str) {
                        Some(
                            "gather_resource" | "craft_recipe" | "finish_minigame" | "equip_item"
                            | "visit_position" | "reach_poi" | "client_reported",
                        ) => {
                            let (objective, location) = runtime_objective(goal.clone())?;
                            if let Some((id, zone, position, radius)) = location {
                                if poi_locations
                                    .insert(id, (zone, position, radius))
                                    .is_some_and(|old| old != (zone, position, radius))
                                {
                                    return Err(invalid("conflicting quest POI geometry"));
                                }
                            }
                            extras.insert(index, objective);
                        }
                        _ => standard.push(goal.clone()),
                    }
                }
                object.insert("objectives".into(), Value::Array(standard));
                let locale_fields = QuestLocaleFields {
                    intro_text_string_id: take_optional_locale_id(
                        &mut record,
                        "intro_text_string_id",
                    )?,
                    description_string_id: take_optional_locale_id(
                        &mut record,
                        "description_string_id",
                    )?,
                    end_text_string_id: take_optional_locale_id(&mut record, "end_text_string_id")?,
                };
                let quest: crate::content::Quest =
                    serde_json::from_value(record).map_err(|error| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("{}: {error}", path.display()),
                        )
                    })?;
                if !enabled {
                    disabled.insert(quest.id);
                }
                objective_text.extend(
                    goal_text
                        .into_iter()
                        .map(|(id, text)| ((quest.id, id), text)),
                );
                if !extras.is_empty() {
                    runtime_goals.insert(quest.id, extras);
                }
                if locale_fields.intro_text_string_id.is_some()
                    || locale_fields.description_string_id.is_some()
                    || locale_fields.end_text_string_id.is_some()
                {
                    split_locale_fields.insert(quest.id, locale_fields);
                }
                quests.push(quest);
            }
            if quests.len() > MAX_QUESTS {
                return Err(invalid("split quest catalogue exceeds 4,096 records"));
            }
        }
        if quests.is_empty() {
            return Err(invalid("split quest catalogue is empty"));
        }
        let quest_ids: BTreeSet<u32> = quests.iter().map(|quest| quest.id).collect();
        if quest_ids.len() != quests.len() {
            return Err(invalid("duplicate split quest id"));
        }
        // T465: explicit both ways; a missing or one-sided id has no listing back.
        let exclusions: BTreeMap<u32, Vec<u32>> = quests
            .iter()
            .filter(|quest| !quest.excludes_quest_ids.is_empty())
            .map(|quest| (quest.id, quest.excludes_quest_ids.clone()))
            .collect();
        for (id, excluded) in &exclusions {
            if excluded.len() > MAX_EXCLUSIONS
                || excluded.iter().collect::<BTreeSet<_>>().len() != excluded.len()
                || excluded.iter().any(|other| {
                    other == id || !exclusions.get(other).is_some_and(|back| back.contains(id))
                })
            {
                return Err(invalid(
                    "quest exclusions must name up to 16 distinct other quests that list it back",
                ));
            }
        }
        let jobs: crate::content::VersionedFile<crate::content::Job> =
            read_split_file(&directory.join("jobs.json"), &mut total_bytes, limit)?;
        if jobs.schema_version != crate::content::SCHEMA_VERSION {
            return Err(invalid("unsupported split job schema"));
        }
        let job_profile_ids: BTreeMap<String, i32> = jobs
            .records
            .iter()
            .filter_map(|job| {
                job.profile_id
                    .map(|profile_id| (job.id.clone(), profile_id))
            })
            .collect();
        let job_quests: BTreeSet<u32> = jobs
            .records
            .iter()
            .flat_map(|job| job.quest_ids.iter().copied())
            .collect();
        if job_quests.iter().any(|id| !quest_ids.contains(id))
            || quests.iter().any(|quest| !job_quests.contains(&quest.id))
        {
            return Err(invalid("split jobs reference missing quest definitions"));
        }

        let mut known_npcs = BTreeSet::new();
        let mut givers = BTreeMap::new();
        let mut turnins = BTreeMap::new();
        let mut npc_paths: Vec<PathBuf> = fs::read_dir(&npc_dir)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<io::Result<_>>()?;
        npc_paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
        npc_paths.sort();
        for path in npc_paths {
            let file: SplitNpcFile = read_split_file(&path, &mut total_bytes, limit)?;
            if file.schema_version != 1 {
                return Err(invalid("unsupported split NPC schema"));
            }
            for npc in file.records {
                if npc.npc_id == 0 || !known_npcs.insert(npc.npc_id) {
                    return Err(invalid("duplicate or zero split NPC id"));
                }
                let giver_ids: BTreeSet<u32> = npc
                    .quest_ids_given
                    .iter()
                    .copied()
                    .chain(npc.quests_given.iter().filter_map(|quest| quest.quest_id))
                    .collect();
                for quest_id in giver_ids {
                    if !quest_ids.contains(&quest_id) {
                        return Err(invalid("split NPC references missing quest definition"));
                    }
                    if givers
                        .insert(quest_id, npc.npc_id)
                        .is_some_and(|previous| previous != npc.npc_id)
                    {
                        return Err(invalid("quest has multiple split giver NPCs"));
                    }
                }
                for quest_id in npc
                    .quests_accepted
                    .iter()
                    .filter_map(|quest| quest.quest_id)
                {
                    if !quest_ids.contains(&quest_id) {
                        return Err(invalid("split NPC references missing quest definition"));
                    }
                    if turnins.insert(quest_id, npc.npc_id).is_some() {
                        return Err(invalid("quest has multiple split turn-in NPCs"));
                    }
                }
            }
        }
        // NPC relationship rows are an independently authored mapping. Keep
        // their explicit bindings consistent with each typed quest record.
        for (quest_id, npc_id) in givers {
            let quest = quests
                .iter()
                .find(|quest| quest.id == quest_id)
                .ok_or_else(|| invalid("split NPC references missing quest definition"))?;
            if quest.giver_npc_id != npc_id {
                return Err(invalid("split quest and NPC giver bindings disagree"));
            }
        }
        let mut definitions = quests
            .iter()
            .map(|quest| definition_from_content(quest, NO_CHARACTER, &job_profile_ids))
            .collect::<io::Result<Vec<_>>>()?;
        for definition in &mut definitions {
            if let Some(extras) = runtime_goals.remove(&definition.id) {
                let mut standard = definition.objectives.drain(..);
                let total = standard.len() + extras.len();
                let mut extras = extras;
                let objectives = (0..total)
                    .map(|index| {
                        extras
                            .remove(&index)
                            .or_else(|| standard.next())
                            .ok_or_else(|| invalid("quest objective order does not match content"))
                    })
                    .collect::<io::Result<_>>()?;
                drop(standard);
                definition.objectives = objectives;
            }
            if let Some(npc_id) = turnins.get(&definition.id) {
                definition.turnin_npc_id = *npc_id;
            }
        }
        let step_dialogue = quests
            .iter()
            .flat_map(|quest| {
                quest.objectives.iter().filter_map(move |goal| match goal {
                    crate::content::ContentGoal::TalkToNpc {
                        id,
                        dialogue_string_id: Some(text),
                        ..
                    } => Some(((quest.id, *id), *text)),
                    _ => None,
                })
            })
            .collect();
        let conversations = conversation_steps(&quests);
        let mut engine =
            Self::new_with_disabled(NO_CHARACTER, definitions, Default::default(), None, disabled)?;
        engine.poi_locations = Arc::new(poi_locations);
        // An admin event (T418) and a calendar event start closed; the session opens them.
        engine.live_events = quests
            .iter()
            .filter(|quest| !quest.live_event.is_off())
            .map(|quest| (quest.id, false))
            .collect();
        engine.set_rules(&quests)?;
        engine.exclusions = Arc::new(exclusions);
        let any_prerequisites: BTreeMap<u32, Vec<u32>> = quests
            .iter()
            .filter(|quest| !quest.prerequisite_any_quest_ids.is_empty())
            .map(|quest| (quest.id, quest.prerequisite_any_quest_ids.clone()))
            .collect();
        for (id, any) in &any_prerequisites {
            if any.iter().any(|other| other == id || !quest_ids.contains(other)) {
                return Err(invalid("quest any-of prerequisite names itself or an unknown quest"));
            }
        }
        engine.any_prerequisites = Arc::new(any_prerequisites);
        engine.index_location_quests();
        engine.job_profile_ids = Arc::new(job_profile_ids);
        engine.split_locale_fields = Arc::new(split_locale_fields);
        engine.step_dialogue = Arc::new(step_dialogue);
        engine.conversations = Arc::new(conversations);
        engine.objective_text = Arc::new(objective_text);
        Ok(engine)
    }

    /// This catalogue for one character, with its saved progress checked against it.
    pub(crate) fn for_character(
        &self,
        character_id: u64,
        eligibility: CharacterEligibility,
        state: Option<QuestState>,
    ) -> io::Result<Self> {
        let state = checked_state(state, character_id, &self.definitions, &self.disabled)?;
        let mut engine = Self { character_id, eligibility, state, ..self.clone() };
        // Older journals could carry two alternate introductions to Petra.
        // Keep paid history, otherwise the open reward or one active referral.
        if engine.exclusions.contains_key(&3_030_009) {
            let state = &mut engine.state;
            let referrals = [3_030_009, 3_030_014, 3_030_019];
            let keep = referrals.into_iter().max_by_key(|id| match state.quests.get(id).map(|p| &p.status) {
                Some(QuestStatus::Completed) => 4,
                Some(QuestStatus::Active) if state.pending_turnin == Some(*id) => 3,
                Some(QuestStatus::Active) => 2,
                Some(QuestStatus::Offered) => 1,
                _ => 0,
            });
            for id in referrals {
                if Some(id) == keep || !state.quests.get(&id).is_some_and(|p| {
                    matches!(p.status, QuestStatus::Offered | QuestStatus::Active)
                }) {
                    continue;
                }
                state.quests.remove(&id);
                if state.pending_turnin == Some(id) { state.clear_pending_turnin(); }
                if state.pending_offer == Some(id) { state.pending_offer = None; }
                if state.selected_quest_id == Some(id) { state.selected_quest_id = None; }
            }
        }
        if let Some(id) = engine
            .state
            .pending_offer
            .filter(|id| !engine.is_enabled(*id))
        {
            engine.decline(id);
        }
        Ok(engine)
    }

    pub fn from_content_db(
        content: &ContentDb,
        character_id: u64,
        eligibility: CharacterEligibility,
        state: Option<QuestState>,
    ) -> io::Result<Self> {
        let job_profile_ids = content
            .jobs
            .iter()
            .filter_map(|job| job.profile_id.map(|profile| (job.id.clone(), profile)))
            .collect();
        let definitions = content
            .quests
            .iter()
            .map(|quest| definition_from_content(quest, character_id, &job_profile_ids))
            .collect::<io::Result<Vec<_>>>()?;
        let conversations = conversation_steps(&content.quests);
        let mut engine = Self::new(character_id, definitions, eligibility, state)?;
        engine.conversations = Arc::new(conversations);
        engine.set_rules(&content.quests)?;
        Ok(engine)
    }

    /// Transitional adapter for the reviewed 17-stage opening content. The old
    /// engine remains the parity oracle until the lead retires its bindings.
    pub fn from_opening(
        opening: &OpeningEngine,
        character_id: u64,
        eligibility: CharacterEligibility,
        state: Option<QuestState>,
    ) -> io::Result<Self> {
        let stages = opening.stages();
        let mut definitions = Vec::with_capacity(stages.len());
        for (index, stage) in stages.iter().enumerate() {
            let objectives = stage
                .objectives
                .iter()
                .map(|objective| QuestObjective {
                    id: objective.id,
                    required: objective.required,
                    description: objective.description.clone(),
                    kind: objective.trigger.clone().into(),
                })
                .collect();
            let prerequisite_quest_ids = stages[..index]
                .last()
                .map(|previous| vec![previous.id])
                .unwrap_or_default();
            let item_grants = stage
                .reward
                .items
                .iter()
                .map(|(definition_id, count)| ItemGrant {
                    definition_id: *definition_id,
                    count: *count,
                })
                .collect();
            let reward = RewardGrant {
                coins: stage.reward.coins,
                items: item_grants,
                job_xp: BTreeMap::new(),
                sc: 0,
                display: RewardDisplay {
                    source_guid: stage.giver_guid,
                    player_guid: character_id,
                    reward_kind: 0,
                    icon_id: 0,
                    name_id: stage.title_id.try_into().unwrap_or(0),
                    rows: Vec::<RewardBundleRow>::new(),
                },
            };
            definitions.push(QuestDefinition {
                id: stage.id,
                title: stage.title.clone(),
                description: stage.description.clone(),
                giver_npc_id: stage.giver_guid,
                turnin_npc_id: stage.turnin_guid,
                prerequisite_quest_ids,
                requirements: QuestRequirements::default(),
                ordered: stage.ordered,
                objectives,
                reward,
            });
        }
        let mut engine = Self::new(character_id, definitions, eligibility, state)?;
        engine.options.opening_order = Some(stages.iter().map(|stage| stage.id).collect());
        Ok(engine)
    }

    pub fn new(
        character_id: u64,
        definitions: Vec<QuestDefinition>,
        eligibility: CharacterEligibility,
        state: Option<QuestState>,
    ) -> io::Result<Self> {
        Self::new_with_disabled(
            character_id,
            definitions,
            eligibility,
            state,
            BTreeSet::new(),
        )
    }

    fn new_with_disabled(
        character_id: u64,
        definitions: Vec<QuestDefinition>,
        eligibility: CharacterEligibility,
        state: Option<QuestState>,
        disabled: BTreeSet<u32>,
    ) -> io::Result<Self> {
        if character_id == 0 || definitions.is_empty() || definitions.len() > MAX_QUESTS {
            return Err(invalid(
                "unsupported quest engine identity or definition count",
            ));
        }
        let mut indexed = BTreeMap::new();
        for definition in definitions {
            validate_definition(&definition)?;
            if indexed.insert(definition.id, definition).is_some() {
                return Err(invalid("duplicate quest definition"));
            }
        }
        for definition in indexed.values() {
            if definition
                .prerequisite_quest_ids
                .iter()
                .any(|id| !indexed.contains_key(id) || *id == definition.id)
            {
                return Err(invalid(
                    "quest prerequisite references unknown or self quest",
                ));
            }
        }
        // (R) A 45/7 claim must name exactly one objective, so client ids are unique.
        let mut client_ids = BTreeSet::new();
        for objective in indexed.values().flat_map(|d| &d.objectives) {
            if let ObjectiveKind::ClientReported { client_id, .. } = &objective.kind {
                if !client_ids.insert(*client_id) {
                    return Err(invalid("duplicate client objective id"));
                }
            }
        }
        let state = checked_state(state, character_id, &indexed, &disabled)?;
        let quest_npcs = indexed
            .values()
            .flat_map(|definition| {
                let talks = definition
                    .objectives
                    .iter()
                    .flat_map(|goal| goal.kind.talk_targets());
                talks.chain([definition.giver_npc_id, definition.turnin_npc_id])
            })
            .collect();
        let mut engine = Self {
            character_id,
            eligibility,
            definitions: Arc::new(indexed),
            split_locale_fields: Arc::default(),
            step_dialogue: Arc::default(),
            conversations: Arc::default(),
            objective_text: Arc::default(),
            job_profile_ids: Arc::default(),
            dev_offer: None,
            disabled: Arc::new(disabled),
            live_events: BTreeMap::new(),
            exclusions: Arc::default(),
            any_prerequisites: Arc::default(),
            location_quests: Arc::default(),
            poi_locations: Arc::default(),
            revision: 0,
            quest_npcs: Arc::new(quest_npcs),
            state,
            options: EngineOptions {
                opening_order: None,
            },
            rules: Box::default(),
        };
        engine.index_location_quests();
        Ok(engine)
    }

    fn index_location_quests(&mut self) {
        let mut location_quests = BTreeMap::<u32, BTreeSet<u32>>::new();
        for definition in self.definitions.values() {
            for objective in &definition.objectives {
                let zone = match &objective.kind {
                    ObjectiveKind::EnterArea { area_id } => Some(*area_id),
                    ObjectiveKind::VisitPosition { zone_id, .. } => Some(*zone_id),
                    ObjectiveKind::ReachPoi { poi_id } => {
                        self.poi_locations.get(poi_id).map(|p| p.0)
                    }
                    _ => None,
                };
                if let Some(zone) = zone {
                    location_quests
                        .entry(zone)
                        .or_default()
                        .insert(definition.id);
                }
            }
        }
        self.location_quests = Arc::new(location_quests);
    }

    pub fn state(&self) -> &QuestState {
        &self.state
    }

    pub(crate) fn rescue(&mut self, quest: u32, guid: u64) -> bool {
        if self.state.rescues.contains(&(quest, guid)) {
            return false;
        }
        self.state.rescues.push((quest, guid));
        true
    }

    pub fn eligibility(&self) -> &CharacterEligibility {
        &self.eligibility
    }

    pub fn set_eligibility(&mut self, eligibility: CharacterEligibility) {
        if self.eligibility != eligibility {
            self.bump();
        }
        self.eligibility = eligibility;
    }

    /// T499: see the `revision` field. Callers compare it for equality only.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// T499: a rebuilt engine (a live content rebind) continues past the one it replaces, so
    /// a stored revision can never match by accident.
    pub(crate) fn continue_revision(&mut self, previous: u64) {
        self.revision = previous.wrapping_add(1);
    }

    /// T499: whether any quest names this NPC as giver, turn-in or talk target.
    pub fn is_quest_npc(&self, npc_id: u64) -> bool {
        self.quest_npcs.contains(&npc_id)
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn job_profile_ids(&self) -> impl Iterator<Item = (&str, i32)> {
        self.job_profile_ids
            .iter()
            .map(|(job_id, profile_id)| (job_id.as_str(), *profile_id))
    }

    /// The two cards and the hand-in must agree on the run's prize. Do not
    /// mutate the shared definition: its name is also the journal title.
    fn run_reward<'a>(&self, quest: &'a QuestDefinition) -> std::borrow::Cow<'a, RewardGrant> {
        let mut reward = std::borrow::Cow::Borrowed(&quest.reward);
        // Characters share the definitions, so none names its player.
        if reward.display.player_guid != self.character_id {
            reward.to_mut().display.player_guid = self.character_id;
        }
        if quest.id == 3_958_631 {
            // (R) The three reported Sunstone samples, not confirmed Harley odds.
            // Retries and reconnects keep the same draw until the grant commits.
            let prizes = [38863, 910229, 910230];
            let index = self.character_id.wrapping_add(u64::from(self.state.completions(quest.id)));
            let definition_id = prizes[(index % prizes.len() as u64) as usize];
            let grant = reward.to_mut();
            grant.display.name_id = 8609; // Global.Text: Mystery Reward
            grant.items.push(rewards::ItemGrant { definition_id, count: 1 });
        }
        reward
    }

    /// Build only the empty-reward 49/13 case. The native reader consumes five dwords, the
    /// 69-byte empty bundle base, and a float; meanings/defaults beyond the quest ID are (R).
    pub fn empty_reward_quest_end_packet(&self, quest_id: u32, actor_id: u64) -> Option<Vec<u8>> {
        let reward = self.run_reward(self.definitions.get(&quest_id)?);
        self.empty_end(quest_id, actor_id, &reward)
    }

    fn empty_end(&self, quest_id: u32, actor_id: u64, reward: &RewardGrant) -> Option<Vec<u8>> {
        if reward.coins != 0
            || !reward.items.is_empty()
            || reward.job_xp.values().any(|amount| *amount != 0)
            || !reward.display.rows.is_empty()
        {
            return None;
        }
        let mut bytes = header49(13);
        put_end_screen_ids(
            &mut bytes,
            quest_id.try_into().ok()?,
            actor_id,
            self.end_text_string_id(quest_id).unwrap_or(0),
        );
        bytes.extend([0; 69]);
        bytes.extend(0.0f32.to_le_bytes());
        Some(bytes)
    }

    /// The 49/1/49/13 ClientRewardBundle body for this quest's authored reward.
    ///
    /// Both screens call the client bundle reader `sub_8E7930` (`0x008e7930`): the 49/1
    /// reader `0x00c7b7a0` at packet offset 31 and the 49/13 reader `0x00c7b990` at
    /// packet offset 26. They share `encode_quest_reward_bundle`, so the displayed coins,
    /// summed job-XP stars and counted display rows cannot drift. The bundle is
    /// display-only: sending it grants nothing.
    pub fn quest_reward_bundle(&self, quest_id: u32) -> io::Result<Vec<u8>> {
        let quest = self.definitions.get(&quest_id).ok_or_else(|| invalid("unknown quest reward"))?;
        encode_quest_reward_bundle(&self.run_reward(quest))
    }

    /// Build the populated quest end screen from the saved definition (R field defaults).
    pub fn quest_end_packet(&self, quest_id: u32, actor_id: u64) -> io::Result<Vec<u8>> {
        let quest = self.definitions.get(&quest_id).ok_or_else(|| invalid("unknown quest end definition"))?;
        let reward = self.run_reward(quest);
        if let Some(packet) = self.empty_end(quest_id, actor_id, &reward) {
            return Ok(packet);
        }

        let mut bytes = header49(13);
        put_end_screen_ids(
            &mut bytes,
            quest_id
                .try_into()
                .map_err(|_| invalid("quest id exceeds i32"))?,
            actor_id,
            self.end_text_string_id(quest_id).unwrap_or(0),
        );
        bytes.extend(encode_quest_reward_bundle(&reward)?);
        bytes.extend(0.0f32.to_le_bytes());
        Ok(bytes)
    }

    /// Login journal order required by the client: 209/1 definitions, then 209/2 set.
    /// Field meanings and membership/self-data blocks remain separate integration work.
    pub fn journal_login_packets(
        definitions: &startup_world::JournalDefinitions,
        entries: &[(u32, u32)],
    ) -> Vec<Vec<u8>> {
        vec![
            startup_world::build_journal_definitions(definitions),
            startup_messages::build_journal_set(entries),
        ]
    }

    /// Every item a quest pays, with its quest.
    pub fn reward_items(&self) -> impl Iterator<Item = (u32, i32)> + '_ {
        (self.definitions.values())
            .flat_map(|quest| quest.reward.items.iter().map(|item| (quest.id, item.definition_id)))
    }

    pub fn has_completed(&self, quest_id: u32) -> bool {
        (self.state.quests.get(&quest_id)).is_some_and(|quest| quest.status == QuestStatus::Completed)
    }

    pub fn progress(&self, quest_id: u32) -> Option<&QuestProgress> {
        self.state.quests.get(&quest_id)
    }

    /// Whether the quest is not completed yet while every quest before it is.
    pub(crate) fn is_ahead(&self, quest_id: u32) -> bool {
        let completed = |id: &u32| {
            self.progress(*id).is_some_and(|p| p.status == QuestStatus::Completed)
        };
        !completed(&quest_id)
            && self.definitions.get(&quest_id)
                .is_some_and(|quest| quest.prerequisite_quest_ids.iter().all(completed))
    }

    /// The recipes the active quests ask the player to craft.
    pub fn active_craft_recipes(&self) -> Vec<u32> {
        (self.state.quests.iter())
            .filter(|(id, progress)| progress.status == QuestStatus::Active && !self.waiting_for_supplies(**id))
            .filter_map(|(id, _)| self.definitions.get(id))
            .flat_map(|definition| &definition.objectives)
            .filter_map(|objective| match objective.kind {
                ObjectiveKind::CraftRecipe { recipe_id } => Some(recipe_id),
                _ => None,
            })
            .collect()
    }

    /// Unfinished goals of an active quest that can be worked on now: all of them, or only
    /// the current stage when the quest is ordered (the same rule as `accept`). Empty for a
    /// quest that is not active, which keeps a forged or stale selection from tracking.
    pub fn current_objectives(&self, quest_id: u32) -> Vec<&QuestObjective> {
        let (Some(definition), Some(progress)) = (
            self.definitions.get(&quest_id),
            self.state.quests.get(&quest_id),
        ) else {
            return Vec::new();
        };
        if progress.status != QuestStatus::Active {
            return Vec::new();
        }
        definition.stage(&progress.counts)
            .filter(|&i| progress.counts[i] < definition.objectives[i].required)
            .map(|i| &definition.objectives[i])
            .collect()
    }

    /// The last goal of a quest whose reward screen is open: done, but the quest is not yet.
    pub(crate) fn closing_goal(&self, quest_id: u32) -> Option<u32> {
        let open = self.state.pending_turnin == Some(quest_id);
        open.then(|| self.definitions.get(&quest_id)?.objectives.last().map(|goal| goal.id)).flatten()
    }

    /// Zone and position of a reach-POI objective's target.
    pub fn poi_location(&self, poi_id: u32) -> Option<(u32, [f32; 3])> {
        self.poi_locations
            .get(&poi_id)
            .map(|(zone, position, _)| (*zone, *position))
    }

    pub(crate) fn members_only(&self, quest_id: u32) -> bool {
        self.definitions.get(&quest_id).is_some_and(|d| d.requirements.members_only)
    }

    pub fn title_string_id(&self, quest_id: u32) -> Option<u32> {
        self.definitions
            .get(&quest_id)
            .map(|definition| definition.reward.display.name_id)
            .filter(|id| *id != 0)
            .map(|id| id as u32)
    }

    /// (R) L1208: an opening stage and a regional record can be the same client quest (one
    /// title id, e.g. Fighting off the Pack 4420074 = 3000009). When the stage completes, mark
    /// every enabled record with that title that is not in the journal (not Active) and not
    /// done Completed without paying it (the stage paid), so its giver never offers it again.
    /// An Active twin the player took first stays theirs to finish. Returns whether anything
    /// changed.
    pub fn settle_twins(&mut self, title_string_id: u32) -> bool {
        let open = |p: &QuestProgress| {
            !matches!(p.status, QuestStatus::Active | QuestStatus::Completed)
        };
        let twins: Vec<(u32, Vec<u32>)> = (self.definitions.iter())
            .filter(|(id, _)| self.is_enabled(**id))
            .filter(|(id, _)| self.title_string_id(**id) == Some(title_string_id))
            .filter(|(id, _)| self.state.quests.get(id).is_none_or(open))
            .map(|(id, d)| (*id, d.objectives.iter().map(|goal| goal.required).collect()))
            .collect();
        let changed = !twins.is_empty();
        for (quest_id, counts) in twins {
            let status = QuestStatus::Completed;
            self.state.quests.insert(quest_id, QuestProgress { status, counts });
            if self.state.pending_offer == Some(quest_id) {
                self.state.pending_offer = None;
            }
        }
        if changed {
            self.bump();
        }
        changed
    }

    pub fn intro_text_string_id(&self, quest_id: u32) -> Option<u32> {
        self.split_locale_fields
            .get(&quest_id)
            .and_then(|fields| fields.intro_text_string_id)
    }

    /// What the NPC says for a talk step this outcome just completed: the step's own line, or,
    /// when it has none and the NPC's `greeting` is a quest's offer or another quest's closing,
    /// the stock [`STOCK_THANKS`] (A51: Clover said Clover's Crisis's offer at Tummies in
    /// Turmoil's "Speak to Clover"). `None` keeps the greeting, the quest's own closing too.
    pub fn step_dialogue_for(&self, outcome: &QuestOutcome, greeting: Option<u32>) -> Option<u32> {
        let step = outcome.outbound.iter().find_map(|message| match message {
            OutboundMessage::Quest(QuestMessage::ObjectiveComplete {
                quest_id,
                objective_id,
                ..
            }) => Some((*quest_id, *objective_id)),
            _ => None,
        })?;
        if let Some(line) = self.step_dialogue.get(&step) {
            return Some(*line);
        }
        let greeting = greeting.filter(|&id| id != 0)?;
        let own_closing = self.end_text_string_id(step.0) == Some(greeting);
        let quest_text = (self.split_locale_fields.values()).any(|fields| {
            fields.intro_text_string_id == Some(greeting)
                || fields.end_text_string_id == Some(greeting)
        });
        (quest_text && !own_closing).then_some(STOCK_THANKS)
    }

    /// T543: the open talk step at `npc_id` that has a conversation, if any. Only a
    /// currently open objective can start one (`current_objectives`), so a later
    /// step of an ordered quest cannot be talked into early.
    pub fn conversation_for_talk(
        &self,
        npc_id: u64,
    ) -> Option<crate::quest_dialogue::TalkDialogue> {
        for quest_id in self.state.quests.keys().copied() {
            for objective in self.current_objectives(quest_id) {
                if !objective.kind.talks_to(npc_id) {
                    continue;
                }
                let Some(step) = self.conversations.get(&(quest_id, objective.id)) else {
                    continue;
                };
                return Some(crate::quest_dialogue::TalkDialogue {
                    quest_id,
                    objective_id: objective.id,
                    complete_after_dialogue: step.complete_after_dialogue,
                    lines: step.lines.clone(),
                });
            }
        }
        None
    }

    pub fn end_text_string_id(&self, quest_id: u32) -> Option<u32> {
        self.split_locale_fields
            .get(&quest_id)
            .and_then(|fields| fields.end_text_string_id)
    }

    pub fn description_string_id(&self, quest_id: u32) -> Option<u32> {
        self.split_locale_fields
            .get(&quest_id)
            .and_then(|fields| fields.description_string_id)
    }

    /// The offer card's "Show Details" text. The client writes it into a plain text field
    /// (`queststart.gfx`, `QuestStartQuestDetails`), which shows a text's markup as it stands. A
    /// quest without a description of its own repeats the giver's speech there, and speeches
    /// carry `<font>` tags: it shows its first goal line instead, which never does (R).
    pub fn details_string_id(&self, quest_id: u32) -> Option<u32> {
        let own = (self.description_string_id(quest_id))
            .filter(|id| self.intro_text_string_id(quest_id) != Some(*id));
        let goal = || {
            let first = self.definitions.get(&quest_id)?.objectives.first()?;
            self.objective_text.get(&(quest_id, first.id)).copied()
        };
        own.or_else(goal).or_else(|| self.description_string_id(quest_id))
    }

    /// (R) What `npc_id` says on a Talk that offers nothing when it has no greeting: the open
    /// goal line of an active quest it gives or takes back (its description when the goal has
    /// none), else the closing line of the last quest handed in to it.
    pub fn talk_line(&self, npc_id: u64) -> Option<u32> {
        let mut closing = None;
        for (&id, progress) in &self.state.quests {
            let Some(quest) = self.definitions.get(&id) else {
                continue;
            };
            match progress.status {
                QuestStatus::Active
                    if npc_id == quest.giver_npc_id || npc_id == quest.turnin_npc_id =>
                {
                    let goal = (self.current_objectives(id).first()).map(|goal| (id, goal.id));
                    let line = goal.and_then(|goal| self.objective_text.get(&goal).copied());
                    if let Some(line) = line.or_else(|| self.description_string_id(id)) {
                        return Some(line);
                    }
                }
                QuestStatus::Completed if npc_id == quest.turnin_npc_id => {
                    closing = self.end_text_string_id(id).or(closing);
                }
                _ => {}
            }
        }
        closing
    }

    pub fn quest_ids_for_giver(&self, npc_id: u64) -> impl Iterator<Item = u32> + '_ {
        self.definitions
            .values()
            .filter(move |definition| definition.giver_npc_id == npc_id)
            .map(|definition| definition.id)
    }

    /// Serialize the client-reader 49/3 quest record (`0093c840`, `00c7cc80`).
    /// Locale fields absent from this content set and reward display rows use
    /// zero/empty placeholders (R); authoritative reward grants remain typed.
    pub fn quest_add_packet(&self, quest_id: u32) -> io::Result<Vec<u8>> {
        let mut bytes = header49(3);
        bytes.extend(self.quest_record(quest_id)?);
        bytes.push(u8::from(self.state.selected_quest_id == Some(quest_id)));
        Ok(bytes)
    }

    /// The quest record itself (`0093c840`), shared by the 49/3 and the login self data. Its
    /// SuppressStartBanner byte (+36; Sanctuary's `ClientQuest`) stays 0: the client keeps it on
    /// the quest, and a set one mutes every later "Goal Update" and "Quest Completed!" too
    /// (`00a931b0`, `00a936e0`, `00a928b0`), not only "Quest Started!" (`00a92680`).
    fn quest_record(&self, quest_id: u32) -> io::Result<Vec<u8>> {
        let definition = self
            .definitions
            .get(&quest_id)
            .ok_or_else(|| invalid("unknown quest add definition"))?;
        let progress = self
            .state
            .quests
            .get(&quest_id)
            .ok_or_else(|| invalid("quest add has no saved progress"))?;
        let mut bytes = Vec::new();
        put_i32(
            &mut bytes,
            quest_id
                .try_into()
                .map_err(|_| invalid("quest id exceeds i32"))?,
        );
        put_i32(&mut bytes, definition.reward.display.name_id);
        put_i32(&mut bytes, 0);
        put_i32(&mut bytes, 0);
        bytes.push(0);
        bytes.extend(0i64.to_le_bytes());
        put_i32(&mut bytes, 0);
        bytes.push(0);
        bytes.extend(0.0f32.to_le_bytes());
        bytes.extend([0; 69]);
        let indices = definition.journal_indices();
        put_i32(&mut bytes, indices.len() as i32);
        // (R) A goal without authored text shows the quest description, else its title.
        let fallback_text = self
            .description_string_id(quest_id)
            .or(self.title_string_id(quest_id))
            .unwrap_or(0);
        for index in indices {
            let (id, current, required) = definition.journal_goal(index, &progress.counts);
            let text = self
                .objective_text
                .get(&(quest_id, id))
                .copied()
                .unwrap_or(fallback_text);
            // Key, definition id, name and description locale ids (`008fd770`). The client
            // rekeys objectives by definition id (`00baf380` -> `00bab950`) and 49/8/9/10 find
            // them by it (`00c7a910`), so it is the objective id. The helper's goal line is
            // the name (`00cf7fd0` column 0; id 0 prints "<STRING 0 NOT FOUND>"); description
            // repeats it (R), as the opening journal's goal labels do.
            for value in [id, id, text, text] {
                put_i32(
                    &mut bytes,
                    value
                        .try_into()
                        .map_err(|_| invalid("objective id exceeds i32"))?,
                );
            }
            bytes.push(0);
            bytes.extend([0; 69]);
            for value in [0, current, required, 0] {
                put_i32(
                    &mut bytes,
                    value
                        .try_into()
                        .map_err(|_| invalid("objective count exceeds i32"))?,
                );
            }
            bytes.push(0);
            put_i32(&mut bytes, 0);
        }
        put_i32(&mut bytes, 0);
        bytes.push(0);
        bytes.push(0);
        Ok(bytes)
    }

    /// The held quests, without the `excluded` opening IDs, whose journal owns them.
    fn held_quests<'a>(&'a self, excluded: &'a BTreeSet<u32>) -> impl Iterator<Item = u32> + 'a {
        self.state.quests.iter().filter_map(|(&id, progress)| {
            (progress.status == QuestStatus::Active && !excluded.contains(&id)).then_some(id)
        })
    }

    /// The held quests' records for the login self data. They go there and not in a 49/3,
    /// which would announce each of them with "Quest Started!" at every login. A quest whose
    /// record cannot be written is left out and logged; it must not stop the login.
    pub fn login_records(&self, excluded: &BTreeSet<u32>) -> Vec<Vec<u8>> {
        self.held_quests(excluded)
            .filter_map(|id| login_part(id, self.quest_record(id)))
            .collect()
    }

    /// The objective states of the quests [`Self::login_records`] listed: the open goals (49/8)
    /// and the counts (49/9, 49/10), the latter two silent, as they are no news.
    pub fn active_login_packets(&self, excluded: &BTreeSet<u32>) -> Vec<Vec<u8>> {
        self.held_quests(excluded)
            .filter_map(|id| login_part(id, self.objective_states(id)))
            .flatten()
            .collect()
    }

    fn objective_states(&self, quest_id: u32) -> io::Result<Vec<Vec<u8>>> {
        let mut packets = Vec::new();
        let (Some(definition), Some(progress)) = (
            self.definitions.get(&quest_id),
            self.state.quests.get(&quest_id),
        ) else {
            return Err(invalid("unknown quest add definition"));
        };
        for activation in definition.activations(&progress.counts, 0) {
            packets.push(activation.encode_exact()
                .ok_or_else(|| invalid("quest objective activation cannot be encoded"))?);
        }
        for index in definition.journal_indices() {
            let (objective_id, current, required) = definition.journal_goal(index, &progress.counts);
            if current == 0 {
                continue;
            }
            let percent = overall_progress(definition, &progress.counts);
            let update = QuestMessage::ObjectiveUpdate {
                quest_id,
                objective_id,
                current,
                progress: percent,
                silent: true,
            }
            .encode_exact()
            .ok_or_else(|| invalid("quest objective progress cannot be encoded"))?;
            packets.push(update);
            if current == required {
                let mut complete = QuestMessage::ObjectiveComplete {
                    quest_id,
                    objective_id,
                    progress: percent,
                }
                .encode_exact()
                .ok_or_else(|| invalid("quest objective completion cannot be encoded"))?;
                // Its silent byte is the last one (`00c7d647`).
                let silent = complete.len() - 1;
                complete[silent] = 1;
                packets.push(complete);
            }
        }
        Ok(packets)
    }

    /// The actor that must be visible before the pending 49/13 can open, if one is pending.
    pub fn pending_turnin_actor(&self) -> Option<u64> {
        let quest_id = self.state.pending_turnin?;
        let fallback = self.definitions.get(&quest_id)?.turnin_npc_id;
        Some(self.state.turnin_actor(fallback))
    }

    /// Persist the client-selected active quest after decoding 47/12 (R policy).
    pub fn select_quest(&mut self, quest_id: u32) -> QuestOutcome {
        if self
            .state
            .quests
            .get(&quest_id)
            .is_none_or(|progress| progress.status != QuestStatus::Active)
        {
            return denied(QuestDenial::Unavailable);
        }
        if self.state.selected_quest_id == Some(quest_id) {
            return QuestOutcome::default();
        }
        self.state.selected_quest_id = Some(quest_id);
        self.bump();
        QuestOutcome {
            changed: true,
            ..QuestOutcome::default()
        }
    }

    /// Persist the client's auto-switch flag (`manager+0x10f8`). The 47/13 wire byte is its
    /// inverse (`00c7c5d0` sends `sete`), so `quest_journal::handle` passes `!locked` (R policy).
    pub fn set_auto_switch_selected(&mut self, auto_switch: bool) -> QuestOutcome {
        if self.state.auto_switch_selected == auto_switch {
            return QuestOutcome::default();
        }
        self.state.auto_switch_selected = auto_switch;
        self.bump();
        QuestOutcome {
            changed: true,
            ..QuestOutcome::default()
        }
    }

    /// Forgets an offer the player walked away from: Escape closes the window with no reply,
    /// and a window does not outlive its session, yet an open offer refuses every other.
    pub fn drop_open_offer(&mut self) {
        if let Some(open) = self.state.pending_offer.take() {
            self.state.quests.remove(&open);
            self.bump();
        }
    }

    /// Offer only after server-side prerequisites, level/job, membership and limit checks (R).
    pub fn offer(&mut self, quest_id: u32, giver_npc_id: u64) -> QuestOutcome {
        if let Some(denial) = self.offer_denial(quest_id, giver_npc_id) {
            let mut outcome = denied(denial.clone());
            if denial == QuestDenial::Limit {
                outcome
                    .outbound
                    .push(OutboundMessage::Quest(QuestMessage::QuestLimit {
                        member: self.eligibility.member,
                    }));
            }
            return outcome;
        }
        let Some(definition) = self.definitions.get(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        self.state.quests.insert(
            quest_id,
            QuestProgress {
                status: QuestStatus::Offered,
                counts: vec![0; definition.objectives.len()],
            },
        );
        self.state.pending_offer = Some(quest_id);
        self.dev_offer = None;
        self.bump();
        QuestOutcome {
            changed: true,
            outbound: vec![OutboundMessage::Quest(QuestMessage::QuestInfo { quest_id })],
            ..QuestOutcome::default()
        }
    }

    /// Developer `realm offer` only: make a quest acceptable without the giver
    /// and prerequisite checks, so a test can start mid-chain quests directly.
    pub fn dev_mark_offered(&mut self, quest_id: u32) -> bool {
        let Some(definition) = self.definitions.get(&quest_id) else {
            return false;
        };
        if definition.objectives.is_empty() || self.disabled.contains(&quest_id) {
            return false;
        }
        if self.state.quests.get(&quest_id).is_some_and(|progress| {
            matches!(
                progress.status,
                QuestStatus::Active | QuestStatus::Completed
            )
        }) {
            return false;
        }
        self.state.quests.insert(
            quest_id,
            QuestProgress {
                status: QuestStatus::Offered,
                counts: vec![0; definition.objectives.len()],
            },
        );
        self.state.pending_offer = Some(quest_id);
        self.dev_offer = Some(quest_id);
        self.bump();
        true
    }

    pub fn can_offer(&self, quest_id: u32, giver_npc_id: u64) -> bool {
        self.offer_denial(quest_id, giver_npc_id).is_none()
    }

    /// The NPC that gives `quest_id`; a breadcrumb start offers through this giver (R).
    pub fn giver_npc_id(&self, quest_id: u32) -> Option<u64> {
        self.definitions.get(&quest_id).map(|d| d.giver_npc_id)
    }

    /// The NPC that accepts `quest_id`'s completed turn-in.
    pub fn turnin_npc_id(&self, quest_id: u32) -> Option<u64> {
        self.definitions.get(&quest_id).map(|d| d.turnin_npc_id)
    }

    /// Selecting a bucket game is the initial prop interaction, not a conversation.
    /// The other game at the same bucket must not advance this quest.
    pub(crate) fn use_bucket(&mut self, quest: u32, npc_id: u64) -> io::Result<QuestOutcome> {
        if !self.current_objectives(quest).iter().any(|o| o.kind.talks_to(npc_id)) {
            return Ok(QuestOutcome::default());
        }
        self.apply_event(QuestEvent::TalkToNpc { npc_id }, Some(quest))
    }

    /// Whether an active quest's open step is to finish this minigame.
    pub fn wants_minigame(&self, minigame_id: u32) -> bool {
        let active = self.state.quests.iter().filter(|(_, p)| matches!(p.status, QuestStatus::Active));
        active.into_iter().any(|(id, _)| {
            self.current_objectives(*id).iter().any(|objective| {
                objective.kind.minigames().any(|game| game == minigame_id)
            })
        })
    }

    pub fn is_enabled(&self, quest_id: u32) -> bool {
        !self.disabled.contains(&quest_id)
            && self
                .definitions
                .get(&quest_id)
                .is_some_and(|d| !d.objectives.is_empty())
    }

    /// T418: every admin-opened `live_event` quest and whether it is open. A quest whose
    /// `live_event` is a calendar key follows its event (`event_quests`), not this list.
    pub fn live_events(&self) -> BTreeMap<u32, bool> {
        (self.live_events.iter())
            .filter(|(id, _)| self.event_quests().all(|(keyed, _)| keyed != **id))
            .map(|(id, open)| (*id, *open))
            .collect()
    }

    /// T418: open exactly the live events in `open` (the live world's
    /// `events.json`). Returns the ids that are not live events; they are ignored.
    pub fn set_open_events(&mut self, open: &BTreeSet<u32>) -> Vec<u32> {
        let mut moved = false;
        for (id, is_open) in &mut self.live_events {
            moved |= std::mem::replace(is_open, open.contains(id)) != *is_open;
        }
        if moved {
            self.bump();
        }
        open.iter()
            .copied()
            .filter(|id| !self.live_events.contains_key(id))
            .collect()
    }

    /// Event calendar: these quests are offered only while their event runs, as T418's live
    /// events are. Ids the catalogue does not hold are ignored.
    pub fn gate_events(&mut self, quest_ids: impl IntoIterator<Item = u32>) {
        for id in quest_ids {
            if self.definitions.contains_key(&id) {
                self.live_events.entry(id).or_insert(false);
            }
        }
    }

    /// Event calendar: forget a finished quest so its event's next run offers it again.
    pub fn forget_completed(&mut self, quest_id: u32) -> bool {
        let done = |progress: &QuestProgress| progress.status == QuestStatus::Completed;
        if !self.state.quests.get(&quest_id).is_some_and(done) {
            return false;
        }
        self.state.quests.remove(&quest_id);
        self.bump();
        true
    }

    fn event_closed(&self, quest_id: u32) -> bool {
        self.live_events.get(&quest_id) == Some(&false)
    }

    fn offer_denial(&self, quest_id: u32, giver_npc_id: u64) -> Option<QuestDenial> {
        self.offer_block(quest_id, giver_npc_id)
            .map(|block| block.denial())
    }

    /// Accept without a supply sink. An unpaid provision withdraws the offer with a denial.
    /// Character hosts should use [`Self::accept_with`]; `changed` alone does not mean accepted.
    pub fn accept(&mut self, quest_id: u32) -> QuestOutcome {
        self.accept_with(quest_id, |_| Err(invalid("acceptance requires the character inventory")))
    }

    /// Run `give` only after the offer passes all gates and only without a lifetime receipt.
    /// The host must deliver the entire grant or none, then persist bag, book and quest state
    /// together. Returning an error withdraws the offer without recording the receipt.
    pub fn accept_with(&mut self, quest_id: u32,
        give: impl FnOnce(&crate::content::QuestAcceptance) -> io::Result<()>,
    ) -> QuestOutcome {
        if self.state.pending_offer != Some(quest_id) || !self.is_enabled(quest_id) {
            return denied(QuestDenial::Unavailable);
        }
        let developer_offer = self.dev_offer == Some(quest_id);
        // T418: an offer shown before the admin closed the event is not accepted.
        // The client forgets its offer once it sends this accept (0x00a97d70
        // sets the offer id to -1), so the refusal withdraws the offer like a
        // decline; a kept pending offer would block every later offer.
        if self.event_closed(quest_id) && !developer_offer {
            let mut outcome = self.decline(quest_id);
            outcome.denial = Some(QuestDenial::Unavailable);
            return outcome;
        }
        let Some(definition) = self.definitions.get(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        if let Some(denial) = self
            .requirement_denial(definition)
            .filter(|_| !developer_offer)
        {
            // An expired membership closes the card just like a closed event.
            if denial == QuestDenial::Membership {
                let mut outcome = self.decline(quest_id);
                outcome.denial = Some(denial);
                return outcome;
            }
            return denied(denial);
        }
        let active_limit = if self.eligibility.member {
            self.eligibility.member_quest_limit
        } else {
            self.eligibility.nonmember_quest_limit
        };
        if self
            .state
            .quests
            .values()
            .filter(|p| matches!(p.status, QuestStatus::Active))
            .count()
            >= active_limit
        {
            let mut outcome = denied(QuestDenial::Limit);
            outcome
                .outbound
                .push(OutboundMessage::Quest(QuestMessage::QuestLimit {
                    member: self.eligibility.member,
                }));
            return outcome;
        }
        // A pending offer always has its Offered record (`offer`, `validate_state`).
        let Some(progress) = self.state.quests.get_mut(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        if self.rules.provision(quest_id, &mut self.state.provisioned, give).is_err() {
            let mut outcome = self.decline(quest_id);
            outcome.denial = Some(QuestDenial::Unavailable);
            return outcome;
        }
        self.dev_offer = None;
        self.state.pending_offer = None;
        progress.status = QuestStatus::Active;
        let mut packets = vec![QuestMessage::QuestAdd { quest_id }];
        packets.extend(definition.activations(&progress.counts, 0));
        if quest_id == treats::QUEST {
            self.state.start_treats();
        }
        self.revision = self.revision.wrapping_add(1); // `definition` still borrows self
        let mut outcome = QuestOutcome {
            changed: true,
            outbound: packets.into_iter().map(OutboundMessage::Quest).collect(),
            ..QuestOutcome::default()
        };
        if self.options.opening_order.is_some() {
            outcome.messages.push(format!(
                "Accepted: {}. {}",
                definition.title, definition.description
            ));
        }
        outcome
    }

    /// Decline is client-to-server 49/2 with accept=0; this clears the pending offer silently.
    pub fn decline(&mut self, quest_id: u32) -> QuestOutcome {
        if self.state.pending_offer != Some(quest_id) {
            return denied(QuestDenial::Unavailable);
        }
        self.state.pending_offer = None;
        self.dev_offer = None;
        self.state.quests.remove(&quest_id);
        self.bump();
        QuestOutcome {
            changed: true,
            ..QuestOutcome::default()
        }
    }

    /// Progress only from authoritative server events. NPC range/ownership and event authenticity
    /// remain the caller's responsibility (R).
    pub fn on_event(&mut self, event: QuestEvent) -> io::Result<QuestOutcome> {
        self.apply_event(event, None)
    }

    /// (R) Learning from the referral's named trainer counts as speaking to that
    /// trainer. It is not a general Talk: unrelated quests at the same NPC stay put.
    pub(crate) fn trainer_lesson(&mut self, profile: i32, npc_id: u64) -> io::Result<QuestOutcome> {
        let Some(id) = self.job_referral(profile) else {
            return Ok(QuestOutcome::default());
        };
        if !self.progress(id).is_some_and(|p| p.status == QuestStatus::Active) {
            return Ok(QuestOutcome::default());
        }
        self.apply_event(QuestEvent::TalkToNpc { npc_id }, Some(id))
    }

    pub(crate) fn personal_objectives(&self, id: u32) -> Option<&[QuestObjective]> {
        Some(&self.definitions.get(&id)?.objectives)
    }

    /// Locations that require the viewer's own movement rather than a group member's visit.
    pub(crate) fn personal_visit(&mut self, id: u32, zone_id: u32, position: [f32; 3]) -> io::Result<QuestOutcome> {
        self.apply_event(QuestEvent::VisitPosition { zone_id, position }, Some(id))
    }

    fn apply_event(&mut self, event: QuestEvent, only: Option<u32>) -> io::Result<QuestOutcome> {
        validate_event(&event)?;
        let mut outcome = QuestOutcome::default();
        let ids: Vec<u32> = self
            .state
            .quests
            .iter()
            .filter(|(id, progress)| {
                progress.status == QuestStatus::Active && only.is_none_or(|quest| quest == **id)
            })
            .filter(|(id, _)| match &event {
                QuestEvent::DialogueFinished { quest_id, .. } => *id == quest_id,
                // The bow string and orb require current possession, not a past acquisition.
                QuestEvent::CollectItem { .. } if matches!(**id, 3_010_032 | 3_160_034) => false,
                // Grunt Work: both ingredients must come from Sunstone Copper
                // Veins (client 439860), not the same ore mined in Snowhill.
                QuestEvent::GatherResource { game_id, .. } if **id == 3_020_033 => {
                    game_id.is_some_and(crate::mining::is_sunstone_copper)
                }
                // Field interactions and group credit can arrive after the event closed.
                QuestEvent::TreatClaim { .. } => **id == treats::QUEST && self.treats().is_some(),
                QuestEvent::CollectNode { .. } | QuestEvent::Emote { .. } => {
                    self.field_objectives_enabled(**id)
                }
                // No party credit for a personal visit, disguise or escort.
                QuestEvent::VisitPosition { .. } if matches!(**id, 3_160_032 | 3_160_033 | 3_958_628 | 3_958_631)
                    && only.is_none() => false,
                QuestEvent::VisitPosition { zone_id, .. }
                | QuestEvent::EnterArea { area_id: zone_id } => self
                    .location_quests
                    .get(zone_id)
                    .is_some_and(|ids| ids.contains(id)),
                _ => true,
            })
            .map(|(id, _)| *id)
            .collect();
        for quest_id in ids {
            let Some(definition) = self.definitions.get(&quest_id) else {
                continue;
            };
            let Some(progress) = self.state.quests.get_mut(&quest_id) else {
                continue;
            };
            if progress.status != QuestStatus::Active {
                continue;
            }
            let stage = definition.stage(&progress.counts);
            let next = stage.end;
            let mut completed = false;
            for index in stage {
                let objective = &definition.objectives[index];
                if progress.counts[index] >= objective.required {
                    continue;
                }
                let increment = match (&objective.kind, &event) {
                    (
                        ObjectiveKind::Artifact(counter),
                        QuestEvent::ArtifactProgress { started, cleared, bowls },
                    ) => match counter {
                        ArtifactCount::Started => u32::from(*started),
                        ArtifactCount::Levels => u32::from(*cleared > 0),
                        ArtifactCount::BestLevel => cleared.saturating_sub(progress.counts[index]),
                        ArtifactCount::Bowls => *bowls,
                    },
                    (ObjectiveKind::TrickOrTreat, QuestEvent::TreatClaim { actor }) => {
                        u32::from(self.state.treats.as_mut().is_some_and(|run| run.claim(*actor)))
                    }
                    // T543: this step finishes with its conversation, not the Talk.
                    (ObjectiveKind::TalkToNpc { .. }, QuestEvent::TalkToNpc { .. })
                        if self
                            .conversations
                            .get(&(quest_id, objective.id))
                            .is_some_and(|step| step.complete_after_dialogue) =>
                    {
                        0
                    }
                    (
                        ObjectiveKind::TalkToNpc { npc_id },
                        QuestEvent::DialogueFinished {
                            quest_id: finished_quest,
                            objective_id: finished_objective,
                            npc_id: finished_npc,
                        },
                    ) if *finished_quest == quest_id
                        && *finished_objective == objective.id
                        && finished_npc == npc_id
                        && self
                            .conversations
                            .get(&(quest_id, objective.id))
                            .is_some_and(|step| step.complete_after_dialogue) =>
                    {
                        1
                    }
                    (
                        ObjectiveKind::EnterArea { area_id },
                        QuestEvent::VisitPosition { zone_id, .. },
                    ) if area_id == zone_id => 1,
                    // (R) The step follows the fight's own counter, so a repeated fact never
                    // counts twice. A fight goal smaller than the step ("win the defence
                    // three times") counts once each time it is finished.
                    (
                        ObjectiveKind::FightGoal { fight_id, goal },
                        QuestEvent::FightGoal {
                            fight_id: fight,
                            goal: reached,
                            done,
                            of,
                        },
                    ) if fight_id == fight && goal == reached => {
                        if *of >= objective.required {
                            (*done).min(*of).saturating_sub(progress.counts[index])
                        } else {
                            u32::from(done >= of)
                        }
                    }
                    (
                        ObjectiveKind::ReachPoi { poi_id },
                        QuestEvent::VisitPosition { zone_id, position },
                    ) => u32::from(self.poi_locations.get(poi_id).is_some_and(
                        |(zone, target, radius)| {
                            zone == zone_id && within(*target, *position, *radius)
                        },
                    )),
                    _ => event_matches(&objective.kind, &event),
                };
                if increment == 0 {
                    continue;
                }
                progress.counts[index] = progress.counts[index]
                    .saturating_add(increment)
                    .min(objective.required);
                outcome.changed = true;
                let percent = overall_progress(definition, &progress.counts);
                let (objective_id, current, required) = definition.journal_goal(index, &progress.counts);
                outcome.messages.push(format!(
                    "{}: {}/{}.",
                    objective.description, current, required
                ));
                outcome
                    .outbound
                    .push(OutboundMessage::Quest(QuestMessage::ObjectiveUpdate {
                        quest_id,
                        objective_id,
                        current,
                        progress: percent,
                        silent: required == 1,
                    }));
                if current == required {
                    outcome.outbound.push(OutboundMessage::Quest(
                        QuestMessage::ObjectiveComplete {
                            quest_id,
                            objective_id,
                            progress: percent,
                        },
                    ));
                    completed = true;
                }
            }
            if completed && definition.ordered {
                outcome.outbound.extend(
                    definition.activations(&progress.counts, next).map(OutboundMessage::Quest),
                );
            }
            let ready = !definition.objectives.is_empty()
                && progress
                    .counts
                    .iter()
                    .zip(&definition.objectives)
                    .all(|(count, objective)| *count == objective.required);
            // T743: in an ordered quest only the final step's NPC is a named end-screen target;
            // an earlier step's NPC (3090027: Beth, then a rank goal) is not where it ends.
            // T543: a finished conversation names the same NPC its Talk did.
            let event_npc = match &event {
                QuestEvent::TalkToNpc { npc_id } | QuestEvent::DialogueFinished { npc_id, .. } => {
                    Some(*npc_id)
                }
                _ => None,
            };
            let named_objective_target = event_npc.is_some_and(|npc_id| {
                definition
                    .objectives
                    .iter()
                    .enumerate()
                    .any(|(index, objective)| {
                        objective.kind.talks_to(npc_id)
                            && (!definition.ordered || index + 1 == definition.objectives.len())
                    })
            });
            if ready
                && self.state.pending_turnin.is_none()
                && (event_npc == Some(definition.turnin_npc_id) || named_objective_target)
            {
                // The screen opens at the NPC the player talked to.
                if let Some(actor_id) = event_npc {
                    self.state.open_pending_turnin(quest_id, actor_id);
                    outcome.changed = true;
                    outcome
                        .outbound
                        .push(OutboundMessage::Quest(QuestMessage::QuestEnd {
                            quest_id,
                            actor_id,
                        }));
                }
            }
        }
        // A Talk can open the end screen without moving a count: its outbound says so.
        if outcome.changed || !outcome.outbound.is_empty() {
            self.bump();
        }
        Ok(outcome)
    }

    /// Start the 49/13 end-screen step. The 49/14 reply must call `finish_turnin`.
    /// Repeating it at the actor that opened an already pending screen re-sends the
    /// end screen without changing state (end-screen recovery).
    pub fn begin_turnin(&mut self, quest_id: u32, npc_id: u64) -> QuestOutcome {
        let Some(definition) = self.definitions.get(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        if npc_id != definition.turnin_npc_id {
            return denied(QuestDenial::WrongTurnin);
        }
        if self.state.pending_turnin.is_some() {
            return self.reopen_turnin(quest_id, npc_id);
        }
        self.begin_ready_turnin(quest_id, npc_id)
    }

    /// Begin a completed quest turn-in after NPC content identifies the named target (R policy).
    /// A Talk that already opened the screen goes through [`Self::on_event`] alone; a second
    /// explicit begin must not queue another 49/13.
    pub fn begin_named_target_turnin(&mut self, quest_id: u32, npc_id: u64) -> QuestOutcome {
        if self.state.pending_turnin.is_some() {
            return denied(QuestDenial::Unavailable);
        }
        self.begin_ready_turnin(quest_id, npc_id)
    }

    /// Re-send the already pending screen for `quest_id` when `npc_id` is the actor that
    /// opened it. A different actor or quest returns a denial with no outbound (recovery).
    pub fn reopen_turnin(&self, quest_id: u32, npc_id: u64) -> QuestOutcome {
        if self.state.pending_turnin != Some(quest_id) {
            return denied(QuestDenial::Unavailable);
        }
        let Some(actor_id) = self.pending_turnin_actor() else {
            return denied(QuestDenial::Unavailable);
        };
        if npc_id != actor_id {
            return denied(QuestDenial::Unavailable);
        }
        QuestOutcome {
            outbound: vec![OutboundMessage::Quest(QuestMessage::QuestEnd {
                quest_id,
                actor_id,
            })],
            ..QuestOutcome::default()
        }
    }

    fn begin_ready_turnin(&mut self, quest_id: u32, npc_id: u64) -> QuestOutcome {
        if self.state.pending_turnin.is_some() {
            return denied(QuestDenial::Unavailable);
        }
        let Some(definition) = self.definitions.get(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        let Some(progress) = self.state.quests.get(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        if definition.objectives.is_empty()
            || progress.status != QuestStatus::Active
            || !is_complete(definition, &progress.counts)
        {
            return denied(QuestDenial::Incomplete);
        }
        self.state.open_pending_turnin(quest_id, npc_id);
        self.bump();
        QuestOutcome {
            changed: true,
            outbound: vec![OutboundMessage::Quest(QuestMessage::QuestEnd {
                quest_id,
                actor_id: npc_id,
            })],
            ..QuestOutcome::default()
        }
    }

    /// Settle one pending 49/14 turn-in through the idempotent rewards transaction (R key policy).
    pub fn finish_turnin(
        &mut self,
        quest_id: u32,
        reward_state: &RewardState,
    ) -> io::Result<(QuestOutcome, RewardState)> {
        self.finish_turnin_with_bonus(quest_id, reward_state, None)
    }

    /// A conditional item (Trina's on-time bow) belongs to the same transaction as the
    /// present: either both fit or the end screen stays pending.
    pub(crate) fn finish_turnin_with_bonus(
        &mut self,
        quest_id: u32,
        reward_state: &RewardState,
        bonus: Option<i32>,
    ) -> io::Result<(QuestOutcome, RewardState)> {
        if self.state.pending_turnin != Some(quest_id) {
            return Ok((denied(QuestDenial::NoPendingTurnin), reward_state.clone()));
        }
        let definition = self
            .definitions
            .get(&quest_id)
            .ok_or_else(|| invalid("pending quest definition disappeared"))?;
        // A repeatable quest pays on every run: each run's key carries its ordinal.
        let grant_key = match self.repeat_hours(quest_id) {
            Some(_) => {
                let run = self.state.completions(quest_id).saturating_add(1);
                format!("quest:{}:{}:{run}", self.character_id, quest_id)
            }
            None => format!("quest:{}:{}", self.character_id, quest_id),
        };
        let mut grant = self.run_reward(definition);
        if let Some(definition_id) = bonus {
            grant.to_mut().items.push(rewards::ItemGrant { definition_id, count: 1 });
        }
        let reward = grant.as_ref();
        let (next_reward_state, reward_packets) =
            match rewards::apply_grant(reward_state, reward, &grant_key) {
                Ok(granted) => granted,
                Err(failure) => {
                    return Ok((self.refuse_turnin(quest_id, failure), reward_state.clone()));
                }
            };
        // `validate_state` proves a pending turn-in has its Active record.
        let Some(progress) = self.state.quests.get_mut(&quest_id) else {
            return Err(invalid("pending quest progress disappeared"));
        };
        progress.status = QuestStatus::Completed;
        self.state.rescues.retain(|(id, _)| *id != quest_id);
        if quest_id == treats::QUEST {
            self.state.treats = None;
        }
        self.state.clear_pending_turnin();
        if self.state.selected_quest_id == Some(quest_id) {
            self.state.selected_quest_id = None;
        }
        self.revision = self.revision.wrapping_add(1); // `definition` still borrows self
        let completed_count = u32::try_from(self.state.completed_count()).unwrap_or(u32::MAX);
        let mut outcome = QuestOutcome {
            changed: true,
            outbound: reward_packets
                .into_iter()
                .map(OutboundMessage::Reward)
                .chain([
                    OutboundMessage::Quest(QuestMessage::QuestComplete { quest_id }),
                    OutboundMessage::Quest(QuestMessage::CompletedQuestCount {
                        count: completed_count,
                    }),
                ])
                .collect(),
            rewards: vec![reward_summary(quest_id, reward)],
            messages: vec![format!("Completed: {}.", definition.title)],
            ..QuestOutcome::default()
        };
        if let Some(order) = &self.options.opening_order {
            let next = order
                .iter()
                .skip_while(|id| **id != quest_id)
                .nth(1)
                .copied();
            if let Some(next_id) = next {
                // The order lists the opening's own definitions.
                if let Some(next) = self.definitions.get(&next_id) {
                    outcome
                        .messages
                        .push(format!("Next: {}. Talk to its guide.", next.title));
                }
            } else {
                outcome.messages.push(
                    "Opening story complete. Explore your discoveries and return safely.".into(),
                );
            }
        }
        self.record_completion(quest_id);
        Ok((outcome, next_reward_state))
    }

    /// A refused grant pays nothing and completes nothing; it is a per-player denial, never a
    /// session-ending error (T382). Only the locked profile releases the end screen; every other
    /// refusal keeps `pending_turnin` for a retry or a 26/23 abandon.
    fn refuse_turnin(&mut self, quest_id: u32, failure: GrantFailure) -> QuestOutcome {
        let denial = match failure {
            // (R) The job gate is an offer gate, so a save written before this reward row gained
            // its job XP can hold an active quest whose reward names a profile the character has
            // not unlocked. Release the screen so the player can unlock the job and retry, or
            // abandon (F249 review).
            GrantFailure::LockedProfile => {
                self.state.clear_pending_turnin();
                self.bump();
                return QuestOutcome {
                    changed: true,
                    denial: Some(QuestDenial::Job),
                    ..QuestOutcome::default()
                };
            }
            GrantFailure::BagFull => QuestDenial::NeedSpace,
            // Always the player's wallet or XP: `validate_definition` refuses a reward row past
            // the wire field when the engine loads.
            GrantFailure::WireRange => QuestDenial::RewardLimit,
            GrantFailure::UnknownItem
            | GrantFailure::BadItem
            | GrantFailure::Shape
            | GrantFailure::InvalidKey
            | GrantFailure::NoWallet => {
                // Not the player's fault: one bounded line for the operator, like
                // `quest_save_repair` (fixed text, a u32 id and the class; no identity or chat).
                eprintln!("quest_turnin_reward_refused quest={quest_id} reason={failure:?}");
                QuestDenial::RewardData
            }
        };
        denied(denial)
    }

    /// 26/0x17 command result: remove active quest without any grant. A pending end screen for
    /// this quest goes with it, so a reward that cannot be paid never traps the quest (T382).
    pub fn abandon(&mut self, quest_id: u32) -> QuestOutcome {
        let Some(progress) = self.state.quests.get_mut(&quest_id) else {
            return denied(QuestDenial::Unavailable);
        };
        if progress.status != QuestStatus::Active {
            return denied(QuestDenial::Unavailable);
        }
        progress.status = QuestStatus::Abandoned;
        self.state.rescues.retain(|(id, _)| *id != quest_id);
        if quest_id == treats::QUEST {
            self.state.abandon_treats();
        }
        if self.state.pending_turnin == Some(quest_id) {
            self.state.clear_pending_turnin();
        }
        if self.state.selected_quest_id == Some(quest_id) {
            self.state.selected_quest_id = None;
        }
        self.bump();
        QuestOutcome {
            changed: true,
            outbound: vec![OutboundMessage::Quest(QuestMessage::QuestAbandoned {
                quest_id,
            })],
            ..QuestOutcome::default()
        }
    }

    /// The gates `offer_denial` and `accept` share, after the quest's own status.
    fn requirement_denial(&self, definition: &QuestDefinition) -> Option<QuestDenial> {
        self.requirement_block(definition)
            .map(|block| block.denial())
    }
}

/// T543: one talk step's conversation.
#[derive(Clone, Debug)]
struct StepConversation {
    lines: Vec<crate::quest_dialogue::DialogueLine>,
    /// The Talk starts the conversation but the last line completes the step.
    complete_after_dialogue: bool,
}

/// T543: every talk step that has a conversation, keyed by (quest, objective).
fn conversation_steps(quests: &[crate::content::Quest]) -> BTreeMap<(u32, u32), StepConversation> {
    let mut conversations = BTreeMap::new();
    for quest in quests {
        for goal in &quest.objectives {
            let ContentGoal::TalkToNpc {
                id,
                lines,
                complete_after_dialogue,
                ..
            } = goal
            else {
                continue;
            };
            if lines.is_empty() && !*complete_after_dialogue {
                continue;
            }
            conversations.insert(
                (quest.id, *id),
                StepConversation {
                    lines: lines.clone(),
                    complete_after_dialogue: *complete_after_dialogue,
                },
            );
        }
    }
    conversations
}

/// A save checked against (and repaired for) these definitions, or a new character's.
fn checked_state(
    state: Option<QuestState>,
    character_id: u64,
    definitions: &BTreeMap<u32, QuestDefinition>,
    disabled: &BTreeSet<u32>,
) -> io::Result<QuestState> {
    let mut state = state.unwrap_or_else(|| QuestState {
        version: 1,
        character_id,
        quests: BTreeMap::new(),
        pending_offer: None,
        pending_turnin: None,
        pending_turnin_actor: None,
        selected_quest_id: None,
        auto_switch_selected: false,
        repeats: Repeats::default(),
        rescues: Vec::new(),
        provisioned: BTreeSet::new(),
        treats: None,
        aside: BTreeMap::new(),
        aside_selected: None,
    });
    if character_id == 0
        || state.version != 1
        || state.character_id != character_id
        || state.quests.len() > MAX_QUESTS
        || state.repeats.len() > MAX_QUESTS
        || state.provisioned.len() > MAX_QUESTS
        || state.aside.len() > MAX_QUESTS
    {
        return Err(invalid("saved quest identity, version or count is invalid"));
    }
    keep_unknown_quests(&mut state, definitions);
    repair_counters(&mut state, definitions, disabled);
    state.rescues.retain(|(id, _)| {
        state.aside.contains_key(id) || state.quests.get(id).is_some_and(|p| p.status == QuestStatus::Active)
    });
    validate_state(&state, character_id, definitions, disabled)?;
    state.restore_treats()?;
    Ok(state)
}

fn definition_from_content(
    quest: &crate::content::Quest,
    character_id: u64,
    job_profile_ids: &BTreeMap<String, i32>,
) -> io::Result<QuestDefinition> {
    if quest
        .min_level
        .is_some_and(|level| !(1..=20).contains(&level))
    {
        return Err(invalid("quest min_level must be in 1..=20"));
    }
    // (R) An explicit job gate uses that job's level, not another job/avatar level.
    let job = quest
        .job
        .map(|profile| {
            job_profile_ids
                .iter()
                .find(|(_, id)| **id == profile && profile > 0)
                .map(|(job, _)| (job.clone(), quest.min_level.unwrap_or(1)))
                .ok_or_else(|| invalid("quest job must reference a known positive profile id"))
        })
        .transpose()?;
    for goal in &quest.objectives {
        match goal {
            // T543: both content paths share these bounds; `content::validate_goal` checks
            // the same rules for the unsplit `ContentDb` loader.
            ContentGoal::TalkToNpc {
                lines,
                complete_after_dialogue,
                ..
            } => {
                crate::quest_dialogue::validate(lines).map_err(invalid)?;
                if *complete_after_dialogue && lines.is_empty() {
                    return Err(invalid("complete_after_dialogue requires a conversation"));
                }
            }
            ContentGoal::DeliverItem {
                npc_id,
                item_id,
                quantity,
                source,
                ..
            } => {
                if *npc_id == 0
                    || *item_id <= 0
                    || !(1..=MAX_COUNT).contains(quantity)
                    || source.is_empty()
                {
                    return Err(invalid(
                        "deliver_item objective requires a positive NPC and item, quantity 1..=MAX_COUNT and provenance",
                    ));
                }
            }
            ContentGoal::InteractActor { source, .. } => {
                crate::content::validate_interact_actor(goal).map_err(invalid)?;
                if source.is_empty() {
                    return Err(invalid(
                        "interact_actor objective requires a positive actor and provenance",
                    ));
                }
            }
            // Combat design section 12: both content paths share the authored shape rules.
            ContentGoal::Defeat { .. } => {
                crate::content::validate_defeat(goal).map_err(invalid)?;
            }
            ContentGoal::EnterFight {
                fight_id, source, ..
            } => {
                if *fight_id == 0 || source.is_empty() {
                    return Err(invalid(
                        "enter_fight objective requires a positive fight and provenance",
                    ));
                }
            }
            ContentGoal::FightGoal {
                fight_id,
                goal: name,
                count,
                source,
                ..
            } => {
                if *fight_id == 0
                    || !crate::content::valid_fight_goal(name)
                    || !(1..=MAX_COUNT).contains(count)
                    || source.is_empty()
                {
                    return Err(invalid(
                        "fight_goal objective requires a positive fight, a goal name, count 1..=MAX_COUNT and provenance",
                    ));
                }
            }
            ContentGoal::CompleteDungeon {
                encounter_id,
                source,
                ..
            } => {
                if *encounter_id == 0 || source.is_empty() {
                    return Err(invalid(
                        "complete_dungeon objective requires a positive encounter and provenance",
                    ));
                }
            }
            ContentGoal::JobLevel {
                profile_id,
                level,
                source,
                ..
            } => {
                if *profile_id <= 0
                    || !job_profile_ids.values().any(|known| known == profile_id)
                    || !(1..=20).contains(level)
                    || source.is_empty()
                {
                    return Err(invalid(
                        "job_level objective requires a known positive profile, level 1..=20 and provenance",
                    ));
                }
            }
            ContentGoal::PerformPetTrick {
                trick_id,
                count,
                source,
                ..
            } => {
                if *trick_id == 0 || !(1..=MAX_COUNT).contains(count) || source.is_empty() {
                    return Err(invalid(
                        "perform_pet_trick objective requires a positive trick, count 1..=MAX_COUNT and provenance",
                    ));
                }
            }
            ContentGoal::UseAbility {
                ability_id,
                count,
                target_actor_kind_id,
                source,
                ..
            } => {
                if *ability_id <= 0
                    || !(1..=MAX_COUNT).contains(count)
                    || target_actor_kind_id.is_some_and(|target| target == 0)
                    || source.is_empty()
                {
                    return Err(invalid(
                        "use_ability objective requires a positive ability, count 1..=MAX_COUNT, a positive target or none, and provenance",
                    ));
                }
            }
            ContentGoal::UseItem {
                item_id,
                count,
                source,
                ..
            } => {
                if *item_id <= 0 || !(1..=MAX_COUNT).contains(count) || source.is_empty() {
                    return Err(invalid(
                        "use_item objective requires a positive item, count 1..=MAX_COUNT and provenance",
                    ));
                }
            }
            // T790: both content paths share the authored shape rule
            // (`content::validate_any_of`); an empty source would otherwise slip through
            // here because only the flat loader checks goal provenance.
            ContentGoal::AnyOf {
                count,
                alternatives,
                source,
                ..
            } => {
                crate::content::validate_any_of(alternatives, *count).map_err(invalid)?;
                if source.is_empty() {
                    return Err(invalid("any_of objective requires provenance"));
                }
            }
            _ => {}
        }
    }
    let objectives = quest
        .objectives
        .iter()
        .map(|goal| match goal {
            ContentGoal::Defeat {
                id,
                model_id,
                kinds,
                count,
                in_fight,
                in_area,
                in_zone,
                with,
                ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                // One plain kind keeps the kind every shipped quest and save was built on;
                // anything more is a rule over the whole kill fact.
                kind: if *model_id != 0
                    && in_fight.is_none()
                    && in_area.is_none()
                    && in_zone.is_none()
                    && with.is_none()
                {
                    // (R) Content supplies the enemy definition id as `model_id`.
                    ObjectiveKind::KillActorKind {
                        actor_kind_id: *model_id,
                    }
                } else {
                    let with = with.clone().unwrap_or_default();
                    ObjectiveKind::Kill {
                        rule: KillRule {
                            kinds: if *model_id != 0 {
                                vec![*model_id]
                            } else {
                                kinds.clone()
                            },
                            fight: *in_fight,
                            area: *in_area,
                            zone: *in_zone,
                            solo: with.solo,
                            job: with.job,
                            ability: with.ability_id,
                            item: with.item_id,
                        },
                    }
                },
            },
            ContentGoal::EnterFight { id, fight_id, .. } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::EnterFight {
                    fight_id: *fight_id,
                },
            },
            ContentGoal::FightGoal {
                id,
                fight_id,
                goal,
                count,
                ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::FightGoal {
                    fight_id: *fight_id,
                    goal: goal.clone(),
                },
            },
            ContentGoal::TalkToNpc { id, npc_id, .. } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::TalkToNpc { npc_id: *npc_id },
            },
            ContentGoal::DeliverItem {
                id,
                npc_id,
                item_id,
                quantity,
                ..
            } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::DeliverItem {
                    npc_id: *npc_id,
                    item_id: *item_id,
                    quantity: *quantity,
                },
            },
            ContentGoal::CollectItem {
                id,
                item_id,
                quantity,
                ..
            } => QuestObjective {
                id: *id,
                required: *quantity,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::CollectItem { item_id: *item_id },
            },
            ContentGoal::ReachPoi { id, poi_id, .. } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::ReachPoi { poi_id: *poi_id },
            },
            ContentGoal::VisitZone { id, zone_id, .. } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::EnterArea { area_id: *zone_id },
            },
            // W104 kinds, mapped exactly as `runtime_objective` maps them.
            ContentGoal::GatherResource {
                id,
                resource_id,
                quantity,
                ..
            } => QuestObjective {
                id: *id,
                required: *quantity,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::GatherResource {
                    resource_id: *resource_id,
                },
            },
            ContentGoal::CollectNode {
                id,
                node_type,
                quantity,
                ..
            } => QuestObjective {
                id: *id,
                required: *quantity,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::CollectNode {
                    node_type: node_type.clone(),
                },
            },
            ContentGoal::CraftRecipe {
                id,
                recipe_id,
                quantity,
                ..
            } => QuestObjective {
                id: *id,
                required: *quantity,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::CraftRecipe {
                    recipe_id: *recipe_id,
                },
            },
            ContentGoal::FinishMinigame {
                id,
                minigame_id,
                count,
                require,
                artifact_count,
                min_movie_score,
                perfect_smash,
                ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                kind: minigame_kind(*minigame_id, *require, *artifact_count, *min_movie_score, *perfect_smash),
            },
            ContentGoal::PerformPetTrick {
                id,
                trick_id,
                count,
                ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::PetTrick {
                    trick_id: *trick_id,
                },
            },
            ContentGoal::EquipItem {
                id, definition_id, ..
            } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::EquipItem {
                    definition_id: *definition_id,
                },
            },
            ContentGoal::TrickOrTreat { id, .. } => QuestObjective {
                id: *id,
                required: treats::COUNT,
                description: format!("Objective {id}"),
                kind: ObjectiveKind::TrickOrTreat,
            },
            ContentGoal::EmoteAt { id, phrase_id, zone_id, position, radius, .. } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {id}"),
                kind: ObjectiveKind::EmoteAt {
                    phrase_id: *phrase_id,
                    zone_id: *zone_id,
                    position: *position,
                    radius: *radius,
                },
            },
            ContentGoal::VisitPosition {
                id,
                zone_id,
                position,
                radius,
                ..
            } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::VisitPosition {
                    zone_id: *zone_id,
                    position: *position,
                    radius: *radius,
                },
            },
            ContentGoal::ClientReported {
                id,
                client_id,
                trigger,
                ..
            } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::ClientReported {
                    client_id: *client_id,
                    trigger: trigger.clone(),
                },
            },
            ContentGoal::InteractActor {
                id,
                actor_guid,
                actor_kind_id,
                count,
                guarded,
                job,
                ..
            } => QuestObjective {
                id: *id,
                required: count.unwrap_or(1),
                description: format!("Objective {}", id),
                kind: if *guarded {
                    ObjectiveKind::FreeCaptive {
                        guid: *actor_guid,
                        actor_kind_id: *actor_kind_id,
                        job: *job,
                    }
                } else {
                    ObjectiveKind::InteractNpc {
                        npc_id: *actor_guid,
                    }
                },
            },
            ContentGoal::CompleteDungeon {
                id, encounter_id, ..
            } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::CompleteDungeon {
                    encounter_id: *encounter_id,
                },
            },
            ContentGoal::UseAbility {
                id,
                ability_id,
                count,
                target_actor_kind_id,
                ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::UseAbility {
                    ability_id: *ability_id,
                    target_actor_kind_id: *target_actor_kind_id,
                },
            },
            ContentGoal::UseItem {
                id, item_id, count, ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::UseItem { item_id: *item_id },
            },
            ContentGoal::JobLevel {
                id,
                profile_id,
                level,
                ..
            } => QuestObjective {
                id: *id,
                required: 1,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::JobLevel {
                    profile_id: *profile_id,
                    level: *level,
                },
            },
            ContentGoal::AnyOf {
                id,
                count,
                alternatives,
                ..
            } => QuestObjective {
                id: *id,
                required: *count,
                description: format!("Objective {}", id),
                kind: ObjectiveKind::AnyOf {
                    alternatives: alternatives.iter().map(ObjectiveKind::from).collect(),
                },
            },
        })
        .collect::<Vec<_>>();
    let mut reward = RewardGrant {
        coins: 0,
        items: Vec::new(),
        job_xp: BTreeMap::new(),
        sc: 0,
        display: RewardDisplay {
            source_guid: quest.giver_npc_id,
            player_guid: character_id,
            reward_kind: 0,
            icon_id: 0,
            name_id: quest.title_string_id.map(|id| id as i32).unwrap_or(0),
            rows: Vec::new(),
        },
    };
    for row in &quest.rewards {
        reward.coins = reward
            .coins
            .checked_add(row.coins)
            .ok_or_else(|| invalid("quest coin reward overflow"))?;
        for item in &row.items {
            reward.items.push(ItemGrant {
                definition_id: item.definition_id,
                count: item.count,
            });
        }
        for (profile, amount) in &row.job_xp {
            let total = reward.job_xp.entry(*profile).or_default();
            *total = total
                .checked_add(*amount)
                .ok_or_else(|| invalid("quest XP reward overflow"))?;
        }
    }
    if let Some(profile) = crate::content::job_xp_profile_unknown(&reward.job_xp, |profile| {
        job_profile_ids.values().any(|id| *id == profile)
    }) {
        // (R) The content-DB path checks the same key rule in
        // `content::validate_reward`; `scripts/content_check.py` audits authored JSON.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("quest XP references unknown job profile {profile}"),
        ));
    }
    Ok(QuestDefinition {
        id: quest.id,
        title: quest
            .title_string_id
            .map(|id| format!("Quest {id}"))
            .unwrap_or_else(|| format!("Quest {}", quest.id)),
        description: String::new(),
        giver_npc_id: quest.giver_npc_id,
        turnin_npc_id: quest.giver_npc_id,
        prerequisite_quest_ids: quest.prerequisite_quest_ids.clone(),
        requirements: QuestRequirements {
            player_level: quest.min_level.filter(|_| quest.job.is_none()),
            job,
            members_only: quest.members_only,
        },
        // Steps run in order, one active at a time, as the quest helper shows them.
        // Unordered, "report back to the giver" steps (Call the Crew!: Shakey, then
        // Ricky) would complete on the accepting conversation.
        ordered: true,
        objectives,
        reward,
    })
}

fn validate_definition(definition: &QuestDefinition) -> io::Result<()> {
    if definition.id == 0
        || definition.giver_npc_id == 0
        || definition.turnin_npc_id == 0
        || definition.objectives.len() > MAX_OBJECTIVES
        || definition.title.len() > 512
        || definition.description.len() > 4096
        || definition.reward.coins > i32::MAX as u32
        || definition
            .reward
            .items
            .iter()
            .any(|item| item.definition_id <= 0 || item.count == 0 || item.count > i32::MAX as u32)
        || definition
            .reward
            .job_xp
            .values()
            .try_fold(0u32, |total, amount| total.checked_add(*amount))
            .is_none_or(|total| total > i32::MAX as u32)
        || definition
            .requirements
            .player_level
            .is_some_and(|level| level == 0)
        || definition
            .requirements
            .job
            .as_ref()
            .is_some_and(|(job, level)| job.is_empty() || *level == 0)
    {
        return Err(invalid("invalid quest definition"));
    }
    let ids: BTreeSet<_> = definition
        .objectives
        .iter()
        .map(|objective| objective.id)
        .collect();
    if ids.len() != definition.objectives.len()
        || ids.contains(&0)
        || definition.objectives.iter().any(|objective| {
            objective.required == 0
                || objective.required > MAX_COUNT
                || objective.description.len() > 4096
                || !valid_objective_kind(&objective.kind)
        })
        // T503: one collect_node count is bounded at load (R; the fork goals are single digits).
        || definition.objectives.iter().any(|objective| {
            matches!(objective.kind, ObjectiveKind::CollectNode { .. })
                && !(1..=crate::content::MAX_COLLECT_NODE_QUANTITY).contains(&objective.required)
        })
    {
        return Err(invalid("invalid quest objective definition"));
    }
    Ok(())
}

/// A running quest that is unknown here waits in `aside`, and comes back with the mod or the release
/// that has it. If it was the chosen one it is chosen again, unless the player has chosen another since.
fn keep_unknown_quests(state: &mut QuestState, definitions: &BTreeMap<u32, QuestDefinition>) {
    for (id, progress) in std::mem::take(&mut state.aside) {
        if definitions.contains_key(&id) {
            state.quests.entry(id).or_insert(progress);
        } else {
            state.aside.insert(id, progress);
        }
    }
    if let Some(id) = state.aside_selected.take_if(|id| !state.aside.contains_key(id)) {
        let open = state.quests.get(&id).is_some_and(|progress| progress.status == QuestStatus::Active);
        state.selected_quest_id = state.selected_quest_id.or(open.then_some(id));
    }
    let gone = |id: &u32, progress: &QuestProgress| {
        progress.status == QuestStatus::Active && !definitions.contains_key(id)
    };
    for (id, mut progress) in state.quests.extract_if(.., |id, progress| gone(id, progress)) {
        // Its reward screen cannot stay open meanwhile, so the end of the last step is done again.
        if let Some(last) = progress.counts.last_mut().filter(|_| state.pending_turnin == Some(id)) {
            *last = last.saturating_sub(1);
        }
        state.pending_turnin.take_if(|open| *open == id);
        state.aside_selected = state.selected_quest_id.take_if(|chosen| *chosen == id).or(state.aside_selected);
        state.aside.insert(id, progress);
    }
}

/// (R) Content-edit migration, including W92's formerly hollow records. No grants
/// run here: completed status is authoritative history, never a new reward claim.
fn repair_counters(
    state: &mut QuestState,
    definitions: &BTreeMap<u32, QuestDefinition>,
    disabled: &BTreeSet<u32>,
) {
    state.quests.retain(|id, progress| {
        let available = definitions.get(id).filter(|_| !disabled.contains(id));
        let reason = if let Some(definition) = available {
            // Samantha's referral used to include an extra Mongo win. Keep the
            // interview, and project the real arena win onto both entry and victory.
            if progress.counts.len() == 2 {
                match (*id, definition.objectives.len()) {
                    (3_010_009 | 3_030_021, 3) => {
                        // Keep earned rank. Only a prior report includes the trainer's introduction.
                        let done = progress.status == QuestStatus::Completed
                            || state.pending_turnin == Some(*id) || progress.counts[1] == 1;
                        progress.counts.insert(1, u32::from(done));
                    }
                    (3_030_004, 1) => progress.counts.truncate(1),
                    (3_030_005, 3) => progress.counts.insert(0, progress.counts[0]),
                    (3_160_024, 3) => {
                        // Insert the missing Natali visit without shifting earned rank back to zero.
                        let reported = progress.status == QuestStatus::Completed
                            || state.pending_turnin == Some(*id) || progress.counts[1] == 1;
                        progress.counts.insert(0, u32::from(reported));
                    }
                    _ => {}
                }
            }
            if *id == 3_090_003 && progress.counts.len() == 1 && definition.objectives.len() == 3 {
                // Legacy House Call ended at Greyli. Preserve his open reward and paid history.
                let done = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                let visited = u32::from(done || progress.counts[0] == 1);
                progress.counts = vec![visited, visited, u32::from(done)];
            }
            if *id == 3_030_007 && progress.counts.len() == 1 && definition.objectives.len() == 2 {
                let reported = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                progress.counts.push(u32::from(reported));
            }
            if *id == 3_110_023 && progress.counts.len() == 1 && definition.objectives.len() == 3 {
                // The old POI was not a kill or a pickup. Preserve paid and open rewards only.
                let earned = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                progress.counts = vec![u32::from(earned); 3];
            }
            if matches!(*id, 3_110_007 | 3_110_013) && progress.counts.len() == 1 && definition.objectives.len() == 2 {
                // Only a previously earned hand-in predates the meeting with Ree.
                let earned = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                progress.counts = vec![u32::from(earned); 2];
            }
            if *id == 3_110_008 && let [_, _, n @ 26..=36] = progress.counts.as_mut_slice() {
                // The tracker caps Yetis at 25 rather than the old wiki's 36.
                *n = 25;
            }
            // The pre-roster task used one conversation. Preserve paid and pending rewards,
            // but do not invent ten receipts from an unfinished conversation-only run.
            if *id == treats::QUEST && state.treats.is_none() && progress.counts.len() == 2
                && matches!(definition.objectives[0].kind, ObjectiveKind::TrickOrTreat)
                && progress.counts[0] == 1
            {
                progress.counts[0] = if progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id) {
                    treats::COUNT
                } else { 0 };
            }
            // Anne previously required a win and no explicit return. Only the old
            // one-counter shape can mean a clear; a new 1/6 stays 1/6 on reload.
            if *id == 3_000_061 && progress.counts.len() == 1 && definition.objectives.len() == 2 {
                let returned = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                let tracked = returned || progress.counts[0] == 1;
                progress.counts[0] = if tracked { definition.objectives[0].required } else { 0 };
                progress.counts.push(u32::from(returned));
            }
            // Cella used to append the harvest alternative after the entire
            // cooking route. Preserve the three Chef steps and any open reward.
            if *id == 3_953_323 && progress.counts.len() == 8 && definition.objectives.len() == 3 {
                progress.counts.truncate(3);
            }
            // The old stall visit proves no purchases. Keep an earned reward card or payout.
            if *id == SMITHY_MERCHANDISE && progress.counts.len() == 2 && definition.objectives.len() == 3 {
                let earned = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                progress.counts = definition.objectives.iter().map(|g| if earned { g.required } else { 0 }).collect();
            }
            // Old Warrior saves had Terrence and Tumbolina with no crate counter.
            // Preserve an earned hand-in, not three kills for just speaking to Terrence.
            if *id == 3_150_007 && progress.counts.len() == 2 && definition.objectives.len() == 3 {
                let earned = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                progress.counts.insert(1, if earned { definition.objectives[1].required } else { 0 });
            }
            // These saves counted smelts, not bars. New counters advance in
            // fives, so a second load cannot multiply them again. Preserve a
            // delivery already accepted by Ramberry, including an open turn-in.
            if progress.status == QuestStatus::Active {
                match (*id, progress.counts.as_mut_slice()) {
                    (3_020_002, [n @ 1..=2, _, _]) => *n *= 5,
                    (3_020_034, [n @ 1, _]) => *n = 5,
                    (3_100_022, [n @ 1, delivered, _]) => *n = if *delivered == 1 { 10 } else { 5 },
                    _ => {}
                }
            }
            // Easy Money omitted two workers between Oswald and Virgil. Keep
            // Virgil's delivery and grandfather an already earned Rumor hand-in.
            if *id == 3_958_508 && progress.counts.len() == 6 && definition.objectives.len() == 8 {
                let returned = progress.counts[5];
                progress.counts.splice(4..4, [returned; 2]);
            }
            // These single-step quests gained intermediate objectives. Preserve the
            // first counter and only grandfather rewards already offered or paid.
            if matches!(
                (*id, definition.objectives.len()),
                (3_060_030 | 3_100_003, 3) | (3_080_007, 4) | (3_130_032, 2)
            ) && progress.counts.len() == 1
            {
                let earned = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                progress.counts.extend(definition.objectives[1..].iter().map(|goal| if earned { goal.required } else { 0 }));
            }
            // The four-step Basin route credited any fish and a visit to
            // Snowhill. Keep Sigmundr and earned handoffs, not unverified fish.
            if *id == 3_070_038 && progress.counts.len() == 4 && definition.objectives.len() == 5 {
                let paid = progress.status == QuestStatus::Completed || state.pending_turnin == Some(*id);
                let sticks = if paid || progress.counts[2] == 1 { 6 } else { 0 };
                let holes = if paid || progress.counts[3] == 1 { 6 } else { 0 };
                progress.counts = vec![progress.counts[0], sticks, u32::from(sticks > 0), holes, u32::from(paid)];
            }
            // A finished gold board used to fill Pinkelug's first step. Keep
            // that credit even if the miner had not yet returned to her.
            if *id == 3_100_025 && matches!(progress.counts.as_slice(), [1, _])
                && definition.objectives.len() == 2 && definition.objectives[0].required == 40
            {
                progress.counts[0] = 40;
            }
            // Dominating at Wildwood and Taking the Wheel used to end after one
            // win. Keep an earned end screen; a racer still on course keeps one.
            if matches!(*id, 3_080_012 | 3_060_006) && progress.counts == [1, 1] && definition.objectives.len() == 2 {
                progress.counts[0] = definition.objectives[0].required;
            }
            // A pre-counter save already at the final NPC must still be able to claim.
            if state.pending_turnin == Some(*id) {
                for (goal, n) in definition.objectives.iter().zip(&mut progress.counts) {
                    if matches!(goal.kind, ObjectiveKind::Artifact(_)) && *n == 1 {
                        *n = goal.required;
                    }
                }
            }
            if progress.counts.len() == definition.objectives.len()
                && !progress
                    .counts
                    .iter()
                    .zip(&definition.objectives)
                    .any(|(count, goal)| {
                        *count > goal.required
                            || (progress.status == QuestStatus::Completed
                                && *count != goal.required)
                    })
            {
                return true;
            }
            progress.counts = definition
                .objectives
                .iter()
                .map(|goal| {
                    if progress.status == QuestStatus::Completed {
                        goal.required
                    } else {
                        0
                    }
                })
                .collect();
            "reset_counters"
        } else {
            if progress.status == QuestStatus::Completed && progress.counts.is_empty() {
                return true;
            }
            progress.counts.clear();
            "drop_unavailable_counters"
        };
        // Only fixed text and a u32 id: one bounded line per repaired quest, no identity/chat.
        eprintln!("quest_save_repair quest={id} action={reason}");
        if state.pending_offer == Some(*id) && available.is_none() {
            state.pending_offer = None;
        }
        if state.pending_turnin == Some(*id) {
            state.pending_turnin = None;
        }
        if state.selected_quest_id == Some(*id) && available.is_none() {
            state.selected_quest_id = None;
        }
        available.is_some() || progress.status == QuestStatus::Completed
    });
    if state.pending_turnin.is_none() {
        state.pending_turnin_actor = None;
    }
}

fn validate_state(
    state: &QuestState,
    character_id: u64,
    definitions: &BTreeMap<u32, QuestDefinition>,
    disabled: &BTreeSet<u32>,
) -> io::Result<()> {
    if state.version != 1 || state.character_id != character_id || state.quests.len() > MAX_QUESTS {
        return Err(invalid(
            "saved quest state does not match definitions or character",
        ));
    }
    for (id, progress) in &state.quests {
        let Some(definition) = definitions.get(id).filter(|_| !disabled.contains(id)) else {
            if progress.status != QuestStatus::Completed || !progress.counts.is_empty() {
                return Err(invalid("unavailable quest has nonhistorical progress"));
            }
            continue;
        };
        if progress.counts.len() != definition.objectives.len()
            || progress
                .counts
                .iter()
                .zip(&definition.objectives)
                .any(|(count, objective)| *count > objective.required)
            || (progress.status == QuestStatus::Offered
                && progress.counts.iter().any(|count| *count != 0))
            || (progress.status == QuestStatus::Completed
                && !is_complete(definition, &progress.counts))
        {
            return Err(invalid("saved quest counters are inconsistent"));
        }
    }
    let offered_count = state
        .quests
        .values()
        .filter(|progress| progress.status == QuestStatus::Offered)
        .count();
    if state.pending_offer.is_some_and(|id| {
        state
            .quests
            .get(&id)
            .is_none_or(|progress| progress.status != QuestStatus::Offered)
    }) || offered_count > 1
        || (state.pending_offer.is_some() != (offered_count == 1))
        || state.selected_quest_id.is_some_and(|id| {
            state
                .quests
                .get(&id)
                .is_none_or(|progress| progress.status != QuestStatus::Active)
        })
        || state.pending_turnin.is_some_and(|id| {
            state.quests.get(&id).is_none_or(|progress| {
                progress.status != QuestStatus::Active
                    || definitions
                        .get(&id)
                        .is_none_or(|definition| !is_complete(definition, &progress.counts))
            })
        })
    {
        return Err(invalid("saved quest handshake is inconsistent"));
    }
    Ok(())
}

fn valid_objective_kind(kind: &ObjectiveKind) -> bool {
    match kind {
        ObjectiveKind::TalkToNpc { npc_id } | ObjectiveKind::InteractNpc { npc_id } => *npc_id != 0,
        ObjectiveKind::DeliverItem {
            npc_id,
            item_id,
            quantity,
        } => *npc_id != 0 && *item_id > 0 && (1..=MAX_COUNT).contains(quantity),
        ObjectiveKind::KillActorKind { actor_kind_id } => *actor_kind_id != 0,
        ObjectiveKind::Kill { rule } => rule.valid(),
        ObjectiveKind::EnterFight { fight_id } => *fight_id != 0,
        ObjectiveKind::FightGoal { fight_id, goal } => {
            *fight_id != 0 && crate::content::valid_fight_goal(goal)
        }
        ObjectiveKind::FreeCaptive {
            guid,
            actor_kind_id,
            job,
        } => {
            *actor_kind_id != Some(0) && *job != Some(0) && (*guid != 0) != actor_kind_id.is_some()
        }
        ObjectiveKind::CollectItem { item_id } | ObjectiveKind::UseItem { item_id } => *item_id > 0,
        ObjectiveKind::EnterArea { .. } => true,
        ObjectiveKind::ReachPoi { poi_id } => *poi_id != 0,
        ObjectiveKind::FinishMinigame { minigame_id } => *minigame_id != 0,
        ObjectiveKind::Artifact(_) => true,
        ObjectiveKind::PerfectFruitSmash => true,
        ObjectiveKind::TrickOrTreat => true,
        ObjectiveKind::MovieScore { minigame_id, minimum } => crate::content::reports_movie_score(*minigame_id)
            && (1..=crate::content::MAX_MINIGAME_SCORE).contains(minimum),
        ObjectiveKind::MinigameResult {
            minigame_id,
            require,
        } => *minigame_id != 0 && require.valid(),
        ObjectiveKind::PetTrick { trick_id } => *trick_id != 0,
        ObjectiveKind::GatherResource { resource_id } => *resource_id != 0,
        ObjectiveKind::CollectNode { node_type } => crate::content::valid_node_type(node_type),
        ObjectiveKind::CraftRecipe { recipe_id } => *recipe_id != 0,
        ObjectiveKind::SelectJob { profile_id } => *profile_id > 0,
        ObjectiveKind::JobLevel { profile_id, level } => {
            *profile_id > 0 && (1..=20).contains(level)
        }
        ObjectiveKind::EquipItem { definition_id } => *definition_id > 0,
        ObjectiveKind::CompleteDungeon { encounter_id } => *encounter_id != 0,
        ObjectiveKind::UseAbility {
            ability_id,
            target_actor_kind_id,
        } => *ability_id > 0 && target_actor_kind_id.is_none_or(|target| target != 0),
        ObjectiveKind::ClientReported { client_id, trigger } => {
            (1..=i32::MAX as u32).contains(client_id)
                && match trigger {
                    ClientTrigger::LookAt {
                        guid,
                        offset_tenths,
                        range,
                        angle_degrees,
                    } => {
                        *guid != 0
                            && (-10_000_000..=10_000_000).contains(offset_tenths)
                            && (1..=i32::MAX as u32).contains(range)
                            && (1..=360).contains(angle_degrees)
                    }
                    ClientTrigger::UiEvent { event } => {
                        (1..=MAX_UI_EVENT_BYTES).contains(&event.len())
                            && event.bytes().all(|byte| byte.is_ascii_graphic())
                    }
                    ClientTrigger::FirstMovement { .. } => true,
                }
        }
        ObjectiveKind::EmoteAt { phrase_id, .. }
            if crate::social_chat::piece_093::emote_action(*phrase_id).is_none() => false,
        ObjectiveKind::EmoteAt { position, radius, .. }
        | ObjectiveKind::VisitPosition { position, radius, .. } => {
            position
                .iter()
                .all(|value| value.is_finite() && value.abs() <= 1_000_000.0)
                && radius.is_finite()
                && (0.1..=1000.0).contains(radius)
        }
        // T790: 2..=16 leaves of one family. A repeated leaf is allowed here because
        // `event_matches` uses the first match only; the content loaders reject it so an
        // author never ships one. A nested any_of is never a leaf.
        ObjectiveKind::AnyOf { alternatives } => {
            let Some(family) = alternatives.first().and_then(any_of_family) else {
                return false;
            };
            (crate::content::MIN_ANY_OF_ALTERNATIVES..=crate::content::MAX_ANY_OF_ALTERNATIVES)
                .contains(&alternatives.len())
                && alternatives.iter().all(|alternative| {
                    any_of_family(alternative) == Some(family) && valid_objective_kind(alternative)
                })
        }
    }
}

fn validate_event(event: &QuestEvent) -> io::Result<()> {
    let valid = match event {
        QuestEvent::TalkToNpc { npc_id } | QuestEvent::InteractNpc { npc_id } => *npc_id != 0,
        QuestEvent::DeliverItem {
            npc_id,
            item_id,
            quantity,
        } => *npc_id != 0 && *item_id > 0 && (1..=MAX_COUNT).contains(quantity),
        QuestEvent::KillActorKind {
            actor_kind_id,
            count,
        } => *actor_kind_id != 0 && (1..=MAX_COUNT).contains(count),
        QuestEvent::CollectItem { item_id, quantity }
        | QuestEvent::UseItem { item_id, quantity } => {
            *item_id > 0 && (1..=MAX_COUNT).contains(quantity)
        }
        QuestEvent::EnterArea { .. } => true,
        QuestEvent::ReachPoi { poi_id } => *poi_id != 0,
        QuestEvent::FinishMinigame { minigame_id } => *minigame_id != 0,
        QuestEvent::PerfectFruitSmash => true,
        QuestEvent::TreatClaim { actor } => *actor != 0,
        QuestEvent::MovieWin { minigame_id, reported_score } => crate::content::reports_movie_score(*minigame_id)
            && *reported_score <= crate::content::MAX_MINIGAME_SCORE,
        QuestEvent::ArtifactProgress { started, cleared, bowls } => {
            (*started || *cleared != 0 || *bowls != 0) && *cleared <= 5 && *bowls <= MAX_COUNT
        }
        // (R) T787: the producers are server-side, so these are sanity nets against a
        // malformed report, not a client check.
        QuestEvent::MinigameResult {
            minigame_id,
            result,
        } => {
            *minigame_id != 0
                && result
                    .score
                    .is_none_or(|score| score <= crate::content::MAX_MINIGAME_SCORE)
                && result
                    .elapsed_seconds
                    .is_none_or(|elapsed| elapsed <= crate::content::MAX_MINIGAME_ELAPSED_SECONDS)
                && result.placement.is_none_or(|placement| {
                    (1..=crate::content::MAX_MINIGAME_PLACEMENT).contains(&placement)
                })
        }
        QuestEvent::PetTrick { trick_id } => *trick_id != 0,
        QuestEvent::GatherResource { resource_id, quantity, .. } => {
            *resource_id != 0 && (1..=MAX_COUNT).contains(quantity)
        }
        QuestEvent::CollectNode { node_type } => crate::content::valid_node_type(node_type),
        QuestEvent::CraftRecipe {
            recipe_id,
            quantity,
        } => *recipe_id != 0 && (1..=MAX_COUNT).contains(quantity),
        QuestEvent::SelectJob { profile_id } => *profile_id > 0,
        QuestEvent::UseAbility {
            ability_id,
            target_actor_kind_id,
        } => *ability_id > 0 && target_actor_kind_id.is_none_or(|target| target != 0),
        QuestEvent::JobLevel { profile_id, level } => *profile_id > 0 && (1..=20).contains(level),
        QuestEvent::EquipItem { definition_id } => *definition_id > 0,
        QuestEvent::CompleteDungeon { encounter_id } => *encounter_id != 0,
        QuestEvent::ClientReported { client_id } => (1..=i32::MAX as u32).contains(client_id),
        QuestEvent::DialogueFinished {
            quest_id,
            objective_id,
            npc_id,
        } => *quest_id != 0 && *objective_id != 0 && *npc_id != 0,
        QuestEvent::JoinDanceOff { .. } => true,
        // The fight engine authors these; the checks are sanity nets, not client checks.
        QuestEvent::Kill { fact } => fact.kind != 0,
        QuestEvent::EnterFight { fight_id } => *fight_id != 0,
        QuestEvent::FightGoal {
            fight_id, goal, of, ..
        } => *fight_id != 0 && *of != 0 && crate::content::valid_fight_goal(goal),
        QuestEvent::Freed {
            actor_kind_id,
            guid,
            ..
        } => *actor_kind_id != 0 || *guid != 0,
        QuestEvent::Emote { position, .. } | QuestEvent::VisitPosition { position, .. } => position
            .iter()
            .all(|value| value.is_finite() && value.abs() <= 1_000_000.0),
    };
    if valid {
        Ok(())
    } else {
        Err(invalid("invalid authoritative quest event"))
    }
}

fn event_matches(kind: &ObjectiveKind, event: &QuestEvent) -> u32 {
    match (kind, event) {
        // T790: the first alternative that matches supplies the count; an event never
        // counts for more than one alternative, and a quantity is kept whole.
        (ObjectiveKind::AnyOf { alternatives }, event) => alternatives
            .iter()
            .find_map(|alternative| {
                let count = event_matches(alternative, event);
                (count > 0).then_some(count)
            })
            .unwrap_or(0),
        (ObjectiveKind::TalkToNpc { npc_id: a }, QuestEvent::TalkToNpc { npc_id: b }) if a == b => {
            1
        }
        (
            ObjectiveKind::DeliverItem {
                npc_id: a,
                item_id: c,
                quantity: e,
            },
            QuestEvent::DeliverItem {
                npc_id: b,
                item_id: d,
                quantity: f,
            },
        ) if a == b && c == d && e == f => 1,
        (
            ObjectiveKind::KillActorKind { actor_kind_id: a },
            QuestEvent::KillActorKind {
                actor_kind_id: b,
                count,
            },
        ) if a == b => *count,
        // Section 12: one kill fact counts for a plain step of its kind and for a rule it meets.
        (ObjectiveKind::KillActorKind { actor_kind_id }, QuestEvent::Kill { fact })
            if *actor_kind_id == fact.kind =>
        {
            1
        }
        (ObjectiveKind::Kill { rule }, QuestEvent::Kill { fact }) if rule.matches(fact) => 1,
        (ObjectiveKind::EnterFight { fight_id: a }, QuestEvent::EnterFight { fight_id: b })
            if a == b =>
        {
            1
        }
        // A freed captive with a content guid also finishes a plain interact step on it: the
        // fight only raises the fact once the guards are dead.
        (ObjectiveKind::InteractNpc { npc_id }, QuestEvent::Freed { guid, .. })
            if npc_id == guid =>
        {
            1
        }
        (
            ObjectiveKind::FreeCaptive {
                guid: wanted,
                actor_kind_id: kind,
                job: needed,
            },
            QuestEvent::Freed {
                actor_kind_id,
                guid,
                job,
            },
        ) if ((*wanted != 0 && wanted == guid) || *kind == Some(*actor_kind_id))
            && needed.is_none_or(|needed| needed == *job) =>
        {
            1
        }
        (
            ObjectiveKind::CollectItem { item_id: a },
            QuestEvent::CollectItem {
                item_id: b,
                quantity,
            },
        ) if a == b => *quantity,
        (ObjectiveKind::EnterArea { area_id: a }, QuestEvent::EnterArea { area_id: b })
            if a == b =>
        {
            1
        }
        (ObjectiveKind::ReachPoi { poi_id: a }, QuestEvent::ReachPoi { poi_id: b }) if a == b => 1,
        (ObjectiveKind::PerfectFruitSmash, QuestEvent::PerfectFruitSmash) => 1,
        (ObjectiveKind::FinishMinigame { minigame_id: a }, QuestEvent::MovieWin { minigame_id: b, .. })
            if a == b => 1,
        (ObjectiveKind::MovieScore { minigame_id: a, minimum }, QuestEvent::MovieWin { minigame_id: b, reported_score })
            if a == b && reported_score >= minimum => 1,
        (
            ObjectiveKind::FinishMinigame { minigame_id: a },
            QuestEvent::FinishMinigame { minigame_id: b },
        ) if a == b => 1,
        (
            ObjectiveKind::MinigameResult {
                minigame_id: a,
                require,
            },
            QuestEvent::MinigameResult {
                minigame_id: b,
                result,
            },
        ) if a == b && result.meets(require) => 1,
        (ObjectiveKind::PetTrick { trick_id: a }, QuestEvent::PetTrick { trick_id: b })
            if a == b =>
        {
            1
        }
        (
            ObjectiveKind::UseItem { item_id: a },
            QuestEvent::UseItem {
                item_id: b,
                quantity,
            },
        ) if a == b => *quantity,
        (ObjectiveKind::InteractNpc { npc_id: a }, QuestEvent::InteractNpc { npc_id: b })
            if a == b =>
        {
            1
        }
        (
            ObjectiveKind::GatherResource { resource_id: a },
            QuestEvent::GatherResource { resource_id: b, quantity, .. },
        ) if a == b => *quantity,
        (ObjectiveKind::CollectNode { node_type: a }, QuestEvent::CollectNode { node_type: b })
            if a == b =>
        {
            1
        }
        (
            ObjectiveKind::CraftRecipe { recipe_id: a },
            QuestEvent::CraftRecipe {
                recipe_id: b,
                quantity,
            },
        ) if a == b => *quantity,
        (ObjectiveKind::SelectJob { profile_id: a }, QuestEvent::SelectJob { profile_id: b })
            if a == b =>
        {
            1
        }
        (
            ObjectiveKind::EquipItem { definition_id: a },
            QuestEvent::EquipItem { definition_id: b },
        ) if a == b => 1,
        (
            ObjectiveKind::CompleteDungeon { encounter_id: a },
            QuestEvent::CompleteDungeon { encounter_id: b },
        ) if a == b => 1,
        (
            ObjectiveKind::UseAbility {
                ability_id: a,
                target_actor_kind_id: wanted,
            },
            QuestEvent::UseAbility {
                ability_id: b,
                target_actor_kind_id: actual,
            },
        ) if a == b && wanted.is_none_or(|wanted| *actual == Some(wanted)) => 1,
        (
            ObjectiveKind::EmoteAt { phrase_id, zone_id, position, radius },
            QuestEvent::Emote { phrase_id: action, zone_id: zone, position: at },
        ) if action == phrase_id && zone == zone_id && within(*position, *at, *radius) => 1,
        (
            ObjectiveKind::VisitPosition {
                zone_id: a,
                position: target,
                radius,
            },
            QuestEvent::VisitPosition {
                zone_id: b,
                position,
            },
        ) if a == b && within(*target, *position, *radius) => 1,
        (
            ObjectiveKind::ClientReported { client_id: a, .. },
            QuestEvent::ClientReported { client_id: b },
        ) if a == b => 1,
        (
            ObjectiveKind::JobLevel {
                profile_id: a,
                level: objective_level,
            },
            QuestEvent::JobLevel {
                profile_id: b,
                level: event_level,
            },
        ) if a == b && event_level >= objective_level => 1,
        _ => 0,
    }
}

/// Client 45/7 `ClientComplete` (`00cffba0` builds it, `00cffa70` sends it; piece 072):
/// `u16 45`, `u8 7`, `i32 objective id` = 7 bytes. `Ok(None)` means another packet. The length
/// must be exact and the id positive (R). The id only names a goal; whether that goal is open
/// is the engine's call.
pub fn decode_client_complete(inner: &[u8]) -> io::Result<Option<u32>> {
    let [45, 0, 7, rest @ ..] = inner else {
        return Ok(None);
    };
    let bytes: [u8; 4] = rest
        .try_into()
        .map_err(|_| invalid("client objective completion must be 7 bytes"))?;
    u32::try_from(i32::from_le_bytes(bytes))
        .ok()
        .filter(|id| *id != 0)
        .map(Some)
        .ok_or_else(|| invalid("client objective id out of range"))
}

impl QuestEngine {
    /// The client-reported goals the client should be watching right now: the open goals of
    /// active quests (R).
    pub fn open_client_objectives(&self) -> Vec<(u32, &ClientTrigger)> {
        self.state
            .quests
            .keys()
            .flat_map(|quest_id| self.current_objectives(*quest_id))
            .filter_map(|objective| match &objective.kind {
                ObjectiveKind::ClientReported { client_id, trigger } => Some((*client_id, trigger)),
                _ => None,
            })
            .collect()
    }

    /// The open job-level goals of the character's active quests. `current_objectives`
    /// already limits an ordered quest to its first unfinished step, so a later goal
    /// cannot be credited early. A goal that becomes the open step after earlier steps
    /// (T743) is credited by the caller's sync when the step activates (`QuestOutcome::
    /// activated_step`) and on every later rank change.
    pub fn open_job_level_objectives(&self) -> Vec<(i32, u8)> {
        self.state
            .quests
            .keys()
            .flat_map(|quest_id| self.current_objectives(*quest_id))
            .filter_map(|objective| match &objective.kind {
                ObjectiveKind::JobLevel { profile_id, level } => Some((*profile_id, *level)),
                _ => None,
            })
            .collect()
    }

    /// The game ids of the open `finish_minigame` objectives across this character's active
    /// quests. Try the tracked quest first, then the other open quests in stable id order.
    /// `current_objectives` already keeps an ordered quest to its open step, so a later step
    /// cannot choose a hosted row early.
    pub fn open_finish_minigame_ids(&self) -> Vec<u32> {
        let selected = self.state.selected_quest_id;
        selected.into_iter()
            .chain(self.state.quests.keys().copied().filter(|&id| Some(id) != selected))
            .flat_map(|id| self.current_objectives(id))
            .flat_map(|objective| objective.kind.minigames())
            .collect()
    }

    fn field_objectives_enabled(&self, quest_id: u32) -> bool {
        // At login the calendar is known before the first tick cleans the journal.
        self.is_enabled(quest_id) && !self.event_closed(quest_id)
    }

    /// Both actor visibility and click admission follow the union of open collect steps,
    /// not just the tracked quest. `current_objectives` handles ordering and full counters.
    pub(crate) fn open_pickup_types(&self) -> impl Iterator<Item = &str> {
        self.state
            .quests
            .iter()
            .filter(|(id, p)| p.status == QuestStatus::Active && self.field_objectives_enabled(**id))
            .flat_map(|(id, _)| self.current_objectives(*id))
            .filter_map(|objective| match &objective.kind {
                ObjectiveKind::CollectNode { node_type } => Some(node_type.as_str()),
                _ => None,
            })
    }

    /// T503: whether picking up `node_type` would credit an open objective now.
    pub fn wants_node(&self, node_type: &str) -> bool {
        self.open_pickup_types().any(|kind| kind == node_type)
    }

    /// Consume the same items the journal counted, only in the staged reward bag.
    pub(crate) fn consume_inventory_turnin(&self, quest_id: u32, bag: &mut crate::inventory::Inventory, replies: &mut Vec<Vec<u8>>) -> io::Result<()> {
        for goal in &self.definitions[&quest_id].objectives {
            if let ObjectiveKind::CollectItem { item_id } = goal.kind {
                replies.extend(bag.consume_definition(item_id, goal.required)?.replies);
            }
        }
        Ok(())
    }

    /// Count held items, not lifetime purchases. Removing an item also invalidates
    /// an outstanding reward card. These quests can be active at the same time.
    pub(crate) fn sync_inventory_turnins(&mut self, bag: &crate::inventory::InventoryState, out: &mut Vec<Vec<u8>>) -> bool {
        // Global.Text 76283-85: the purchase pays the debt. Unlike the hand-ins
        // below the diploma stays with its graduate, including across re-accepts.
        let mut changed = self.sync_hand_in(3_090_033, bag, out);
        // Noggle checks for an existing Sunstone, but doesn't take it (Committed to the Plan).
        changed |= self.sync_hand_in(3_958_663, bag, out);
        for quest_id in BAG_HAND_INS {
            changed |= self.sync_hand_in(quest_id, bag, out);
        }
        changed
    }

    fn sync_hand_in(&mut self, quest_id: u32, bag: &crate::inventory::InventoryState, out: &mut Vec<Vec<u8>>) -> bool {
        let Some(progress) = self.state.quests.get_mut(&quest_id) else { return false };
        if progress.status != QuestStatus::Active { return false; }
        // An orb retained across abandonment counts only after Osgood's new briefing.
        if quest_id == 3_160_034 && progress.counts.first() != Some(&1) { return false; }
        let definition = &self.definitions[&quest_id];
        let mut changed = false;
        let mut missing = false;
        for (i, goal) in definition.objectives.iter().enumerate() {
            let ObjectiveKind::CollectItem { item_id } = goal.kind else { continue };
            let current = u32::from(bag.items.iter().any(|row| {
                row.definition_id == item_id && row.rental.is_none() && row.spendable() > 0
            }));
            missing |= current == 0;
            if progress.counts[i] == current { continue; }
            progress.counts[i] = current;
            changed = true;
            let objective_id = goal.id;
            let percent = overall_progress(definition, &progress.counts);
            if current == 0 {
                out.extend(QuestMessage::ObjectiveActivated { quest_id, objective_id, required: 1 }.encode_exact());
            }
            out.extend(QuestMessage::ObjectiveUpdate { quest_id, objective_id, current, progress: percent, silent: current == 1 }.encode_exact());
            if current != 0 {
                out.extend(QuestMessage::ObjectiveComplete { quest_id, objective_id, progress: percent }.encode_exact());
            }
        }
        if changed {
            if missing {
                if let Some(talk) = progress.counts.last_mut() { *talk = 0; }
                if self.state.pending_turnin == Some(quest_id) { self.state.clear_pending_turnin(); }
            } else {
                out.extend(definition.activations(&progress.counts, 0).filter_map(|msg| msg.encode_exact()));
            }
            self.bump();
        }
        changed
    }

    /// (R) Combat design section 12: whether a quest drop of `item_id` for `quest_id` may be
    /// rolled now. True only while that quest is active and enabled and one of its open steps
    /// (the one open step of an ordered quest) still collects that item, alone or as an
    /// `any_of` leaf. A kill before or after the step drops nothing.
    pub fn wants_quest_drop(&self, quest_id: u32, item_id: i32) -> bool {
        let wanted = ObjectiveKind::CollectItem { item_id };
        self.is_enabled(quest_id)
            && self
                .current_objectives(quest_id)
                .into_iter()
                .any(|objective| match &objective.kind {
                    ObjectiveKind::AnyOf { alternatives } => alternatives.contains(&wanted),
                    kind => *kind == wanted,
                })
    }

    /// (R) T786: the hand-over the active step of this NPC's quest waits on, as
    /// `(item definition id, units)`. `current_objectives` limits an ordered quest to its
    /// open step, so a later delivery cannot be read early. A disabled quest is skipped, so
    /// it never takes items. An event matches an objective by NPC, item and units, so two open
    /// steps that differ in units are credited one at a time; the reachability audit refuses
    /// two enabled steps that share NPC and item.
    pub fn pending_delivery(&self, npc_id: u64) -> Option<(i32, u32)> {
        self.state
            .quests
            .keys()
            .filter(|quest_id| self.is_enabled(**quest_id))
            .flat_map(|quest_id| self.current_objectives(*quest_id))
            .find_map(|objective| match &objective.kind {
                ObjectiveKind::DeliverItem {
                    npc_id: target,
                    item_id,
                    quantity,
                } if *target == npc_id => Some((*item_id, *quantity)),
                _ => None,
            })
    }
}

/// What this session has told the client about client-reported goals; not saved. The client
/// keeps registrations and never de-duplicates them (`00c43140`), so each id is registered
/// once (45/6, 45/10 or 45/11) and a goal that opens again is re-armed with 45/9 (R).
#[derive(Clone, Debug, Default)]
pub struct ClientObjectives {
    registered: BTreeSet<u32>,
    armed: BTreeSet<u32>,
}

impl ClientObjectives {
    /// The packets that tell the client about goals opened since the last call.
    pub fn update(&mut self, engine: &QuestEngine) -> Vec<Vec<u8>> {
        let open = engine.open_client_objectives();
        let mut packets = Vec::new();
        for (client_id, trigger) in &open {
            if self.armed.contains(client_id) {
                continue;
            }
            let (sub, tail) = match trigger {
                _ if !self.registered.insert(*client_id) => (9, Vec::new()),
                ClientTrigger::LookAt {
                    guid,
                    offset_tenths,
                    range,
                    angle_degrees,
                } => {
                    // 45/6 actor form read by 009b2760 and dispatched by 009be130:
                    // id, u64 GUID, i32 offset in tenths, i32 range, i32 degrees.
                    let mut tail = guid.to_le_bytes().to_vec();
                    tail.extend(offset_tenths.to_le_bytes());
                    tail.extend(range.to_le_bytes());
                    tail.extend(angle_degrees.to_le_bytes());
                    (6, tail)
                }
                ClientTrigger::UiEvent { event } => {
                    let mut tail = (event.len() as u32).to_le_bytes().to_vec();
                    tail.extend(event.as_bytes());
                    (10, tail)
                }
                ClientTrigger::FirstMovement { mouse } => (11, vec![u8::from(*mouse)]),
            };
            let mut packet = vec![45, 0, sub];
            packet.extend(client_id.to_le_bytes());
            packet.extend(tail);
            packets.push(packet);
        }
        self.armed = open.into_iter().map(|(client_id, _)| client_id).collect();
        packets
    }
}

fn within(a: [f32; 3], b: [f32; 3], radius: f32) -> bool {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>() <= radius * radius
}

fn is_complete(definition: &QuestDefinition, counts: &[u32]) -> bool {
    counts.len() == definition.objectives.len()
        && counts
            .iter()
            .zip(&definition.objectives)
            .all(|(count, objective)| *count == objective.required)
}

/// One held quest's part of the login; a refused one is logged and skipped.
fn login_part<T>(quest_id: u32, part: io::Result<T>) -> Option<T> {
    part.inspect_err(|error| eprintln!("quest_login_skipped quest={quest_id} reason={error}")).ok()
}

fn overall_progress(definition: &QuestDefinition, counts: &[u32]) -> f32 {
    (counts
        .iter()
        .zip(&definition.objectives)
        .map(|(count, objective)| *count as f64 / objective.required as f64)
        .sum::<f64>()
        / definition.objectives.len() as f64) as f32
}

fn reward_summary(quest_id: u32, grant: &RewardGrant) -> QuestRewardSummary {
    QuestRewardSummary {
        quest_id,
        coins: grant.coins,
        items: grant
            .items
            .iter()
            .map(|item| (item.definition_id, item.count))
            .collect(),
    }
}

fn denied(reason: QuestDenial) -> QuestOutcome {
    QuestOutcome {
        denial: Some(reason),
        ..QuestOutcome::default()
    }
}

fn encode_quest_reward_bundle(reward: &RewardGrant) -> io::Result<Vec<u8>> {
    let stars = reward.job_xp.values().try_fold(0u32, |total, amount| {
        total
            .checked_add(*amount)
            .ok_or_else(|| invalid("quest reward XP display total overflow"))
    })?;
    let coins =
        i32::try_from(reward.coins).map_err(|_| invalid("quest coins exceed wire field"))?;
    let stars = i32::try_from(stars).map_err(|_| invalid("quest XP exceeds wire field"))?;
    let row_count = i32::try_from(reward.display.rows.len())
        .map_err(|_| invalid("quest reward bundle has too many rows"))?;
    if reward.display.rows.len() > 1024
        || reward.display.rows.iter().any(|row| {
            !matches!(
                row.type_id,
                1 | 3 | 6 | 7 | 8 | 10 | 11 | 12 | 13 | 14 | 15 | 17 | 18 | 19 | 20 | 22 | 23
            ) || row.body.len() < 34
                || row.body.len() > 65_536
        })
    {
        return Err(invalid("unsupported quest reward display row"));
    }

    // This is the 69-byte body consumed by 008e7930, without family 50/subtype 1.
    // Success/default fields follow the existing reward writer and remain reconstructed (R).
    let mut bytes = Vec::new();
    bytes.push(1);
    for value in [coins, stars, 0, reward.display.reward_kind, 0, 0] {
        put_i32(&mut bytes, value);
    }
    bytes.extend(1.0f32.to_le_bytes());
    put_i32(&mut bytes, 0);
    put_i32(&mut bytes, 0);
    bytes.extend(reward.display.source_guid.to_le_bytes());
    bytes.extend(reward.display.player_guid.to_le_bytes());
    put_i32(&mut bytes, reward.display.icon_id);
    put_i32(&mut bytes, reward.display.name_id);
    put_i32(&mut bytes, row_count);
    for row in &reward.display.rows {
        bytes.extend(row.type_id.to_le_bytes());
        bytes.extend(&row.body);
    }
    put_i32(&mut bytes, 0);
    Ok(bytes)
}

fn header49(subtype: i32) -> Vec<u8> {
    let mut bytes = 49u16.to_le_bytes().to_vec();
    put_i32(&mut bytes, subtype);
    bytes
}

fn id_packet49(subtype: i32, id: u32) -> Option<Vec<u8>> {
    let mut bytes = header49(subtype);
    put_i32(&mut bytes, id.try_into().ok()?);
    Some(bytes)
}

fn put_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend(value.to_le_bytes());
}
