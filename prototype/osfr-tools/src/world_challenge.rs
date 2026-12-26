//! L937: in-world timed challenges, the client's minigame TYPE 1 ("SAMPLE").
//!
//! An NPC offers the challenge from its menu; the client shows the start screen, the HUD (the
//! countdown, the goal tracker, the star counter, the target arrow) and the end screen as it is
//! told, so what is out there, what the player touched and whether time ran out is decided here.
//! This module is the pure part: the content (`data/content/world_challenges.json`), the layout
//! of the things around the giver and one run's rules (`Session`). The server glue that owns the
//! 39/x lifecycle, the rewards and the quest credit is `gameplay/world_challenge.rs`.
//!
//! Adapted from the Sanctuary community server fork (BubbaJoeX): `Sanctuary.Game/Challenges/
//! ChallengeManager.cs`, `ChallengeLayout.cs` and `Resources/Challenges.json` (AGPL-3.0, credited
//! in NOTICE). Kept: the six kinds, the touch and click rules, the packet order. Changed: the
//! things are placed on the height grid instead of a navmesh, a run is ticked by the host's
//! clock, a race is won inside its one time limit (no "slow" half pay), and a loss pays nothing.
//! Counts, timers and rewards are reconstructed unless the row cites original gameplay.
//!
//! What a TYPE 2 mail-delivery run needs on top of this: the same lifecycle with the client's
//! "no results page" exit, the Postman ability bar (Mail Toss, Bone Toss), the route order and
//! mailbox targets; `Kind::Deliver` already visits fixed points in any order.

mod layout;
mod buckets;
pub(crate) use buckets::{bucket_quest, bucket_unlocked};
use buckets::{Bucket, BucketRun};
pub(crate) mod wire;

use crate::quest_journal::Pin;
use layout::{Field, Rng, flat_distance};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
    sync::Arc,
};

pub const CONTENT_FILE: &str = "world_challenges.json";

/// The Mayor gives out the list on the timed treatment step (Global.Text 73835, 73838).
pub(crate) const FLU_SEASON: u32 = 268;
/// MiniGameData 236: Nenjai starts the game, not Annabelle.
pub(crate) const MASTERLESS_NINJA: u32 = 236;

/// (R) Trina's three snowball rounds have no MiniGameData ids. Unlike the other
/// challenges, they require the matching active quest and the full authored layout.
pub fn snowball_round(id: u32) -> bool {
    matches!(id, 733..=735)
}
/// Instance ids start here, clear of every other activity's range.
pub const FIRST_INSTANCE_ID: i32 = 937_000_001;
/// Sent as the client's SCAVENGER_HUNT type for every row, SAMPLE rows included: type 2 ends with
/// no score screen (`SetMiniGameEndData`). Owner 2026-11-09: the results board is for dungeons and
/// proper minigames, not quests in the world, although a 2009 video shows it on Guest of Honor.
pub const TYPE_ID: i32 = 2;
/// The goal every game has first: "Win the Game" on the results board. It is never in the panel.
const WIN_GOAL_ID: u32 = 1;
const MAX_STAGES: usize = 8;
/// How long a used target that has an effect stays up (the fireworks of frame 128 last seconds).
const EFFECT_LINGER_MS: i32 = 8_000;
const MAX_BONUSES: usize = 4;
/// Briarwood green and red flags (client `Models.txt` 371, 374) for a race.
const GREEN_FLAG_MODEL: i32 = 371;
const RED_FLAG_MODEL: i32 = 374;
/// "WC" in the top bytes: the guids of a run's things (tag, instance, index).
const THING_GUID_TAG: u64 = 0x5743 << 48;

pub(crate) fn is_challenge_prop(guid: u64) -> bool {
    guid >> 48 == THING_GUID_TAG >> 48
}
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_ROWS: usize = 512;
const MAX_COUNT: u32 = 64;
const MAX_SECONDS: u32 = 3_600;
const MAX_PAYOUT: u32 = 100_000;
const MAX_DISTANCE: f32 = 1_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Collect,
    /// The hand-in, not the pickup, scores a point.
    Carry,
    Return,
    /// Only the next checkpoint accepts contact.
    Race,
    Catch,
    /// Explicit clicks only. The actor survives until stage cleanup.
    Use,
    /// (R) One actor, several distinct throws. Movement never scores a hit.
    Volley,
    /// Existing NPCs, not temporary actors.
    Deliver,
}

/// Distances and layout bounds. (R) The fork's values, except `max_rise` (new: it stands in for
/// the navmesh's idea of reachable ground).
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tuning {
    /// The player must be this near the giver when pressing Go.
    pub start_range: f32,
    /// A run is lost this far beyond its reach.
    pub abandon_margin: f32,
    /// Walking over a thing takes it.
    pub touch_range: f32,
    pub flag_range: f32,
    pub return_range: f32,
    pub deliver_range: f32,
    /// A click counts from this far, and it is the client's X-prompt radius.
    pub click_range: f32,
    pub min_center_distance: f32,
    pub min_spacing: f32,
    /// A spot whose ground is higher or lower than the giver's by more is skipped.
    pub max_rise: f32,
    pub attempts_per_point: u32,
    /// Walking out from the giver is tried in steps of this many metres.
    pub walk_cell: f32,
    /// One step may climb or drop this much: more is a wall or a cliff the player cannot walk.
    pub walk_step: f32,
    /// A prop lower than this above the feet is stepped over.
    pub prop_clearance: f32,
    /// A prop inside this body height blocks the way, and a thing is not put inside one.
    pub body_height: f32,
}

impl Tuning {
    fn check(&self) -> io::Result<()> {
        let distances = [
            self.start_range,
            self.abandon_margin,
            self.touch_range,
            self.flag_range,
            self.return_range,
            self.deliver_range,
            self.click_range,
            self.min_center_distance,
            self.min_spacing,
            self.max_rise,
            self.walk_cell,
            self.walk_step,
            self.prop_clearance,
            self.body_height,
        ];
        if distances
            .iter()
            .any(|d| !d.is_finite() || *d <= 0.0 || *d > MAX_DISTANCE)
            || !(1..=100).contains(&self.attempts_per_point)
            || self.walk_cell < 0.5
        {
            return Err(invalid("world challenge tuning is out of bounds"));
        }
        Ok(())
    }
}

/// A single disappearing catch target. Both delays run from the successful interaction.
/// Repeated positions are intentional: each appearance gets its own run-local GUID.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pursuit {
    pub spots: Vec<[f32; 3]>,
    pub taunt_id: i32,
    pub vanish_ms: u64,
    pub reappear_ms: u64,
}

/// One goal of a run, in the order the player meets them (the panel grows as they open).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    pub kind: Kind,
    /// Requested goal size before terrain and recipient checks.
    pub count: u32,
    /// Search radius for generated actors.
    #[serde(default)]
    pub radius: f32,
    /// The client model of what is taken, caught or used (a race uses the flags).
    #[serde(default)]
    pub model_id: i32,
    /// `Deliver`: actors to visit. `Return`: optional existing actor GUID to click
    /// instead of walking back to the starter.
    #[serde(default)]
    pub recipients: Vec<u64>,
    /// When present, one simultaneous HUD goal per recipient, in display order.
    #[serde(default)]
    pub recipient_goals: Vec<u32>,
    /// Carry one pickup at a time to its own clickable bucket. All buckets open at Go.
    #[serde(default)]
    pub bucket: Option<Bucket>,
    /// The goal's `Global.Text` id.
    pub name_id: u32,
    /// The text over each thing (`Global.Text`), like the live game's "Fireworks"; 0 shows none.
    #[serde(default)]
    pub label_id: i32,
    /// One pursued giver instead of simultaneous catch targets.
    #[serde(default)]
    pub pursuit: Option<Pursuit>,
    /// Use/throw effect, or the smoke when a pursued actor disappears; 0 for none.
    #[serde(default)]
    pub effect_id: i32,
}

impl Stage {
    fn places(&self) -> bool {
        !matches!(self.kind, Kind::Deliver | Kind::Return)
    }

    fn goal_count(&self) -> u32 {
        if self.bucket.is_some() { 2 } else { self.recipient_goals.len().max(1) as u32 }
    }

    fn is_bad(&self) -> bool {
        self.name_id == 0
            || self.bucket.is_some_and(|b| self.kind != Kind::Carry || b.key == 0 || b.return_goal == 0)
            || !(1..=MAX_COUNT).contains(&self.count)
            || (self.places()
                && (!self.radius.is_finite() || self.radius <= 0.0 || self.radius > MAX_DISTANCE))
            || (matches!(
                self.kind,
                Kind::Collect | Kind::Carry | Kind::Catch | Kind::Use | Kind::Volley
            ) && self.model_id <= 0)
            || self.pursuit.as_ref().is_some_and(|p| {
                self.kind != Kind::Catch || self.label_id <= 0 || !self.recipients.is_empty()
                    || p.taunt_id <= 0 || p.vanish_ms == 0 || p.vanish_ms >= p.reappear_ms
                    || p.spots.len() != self.count as usize
                    || !p.spots.iter().flatten().all(|v| v.is_finite())
            })
            || (self.kind == Kind::Race && self.count < 2)
            || (self.kind == Kind::Return
                && (self.count != 1 || self.recipients.len() > 1 || self.recipients.first() == Some(&0)))
            || (self.kind == Kind::Deliver
                && (self.recipients.len() != self.count as usize
                    || self.recipients.iter().enumerate().any(|(i, key)| self.recipients[..i].contains(key))))
            || (!self.recipient_goals.is_empty()
                && (self.kind != Kind::Deliver
                    || self.recipient_goals.len() != self.recipients.len()
                    || self.recipient_goals.contains(&0)))
    }
}

/// A bonus goal: winning inside `within_seconds`, or taking every one of `collect`'s things (they
/// stand for the whole run beside the stages' things). Its `coins` are paid on top of the row's
/// when the run is won with the bonus made.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bonus {
    pub name_id: u32,
    /// A timed bonus; 0 for a collect bonus.
    #[serde(default)]
    pub within_seconds: u32,
    /// “Less than” excludes the boundary; “or less” includes it.
    #[serde(default)]
    pub exclusive: bool,
    #[serde(default)]
    pub collect: Option<BonusCollect>,
    #[serde(default)]
    pub coins: u32,
}

/// What a collect bonus lays out.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BonusCollect {
    pub count: u32,
    pub radius: f32,
    pub model_id: i32,
}

impl Bonus {
    /// Shared by content loading and Studio's bonus editor.
    pub fn is_bad(&self) -> bool {
        if self.name_id == 0 || self.coins > MAX_PAYOUT {
            return true;
        }
        match self.collect {
            None => !(1..=MAX_SECONDS).contains(&self.within_seconds),
            Some(collect) => {
                self.within_seconds != 0
                    || self.exclusive
                    || !(1..=MAX_COUNT).contains(&collect.count)
                    || !collect.radius.is_finite()
                    || collect.radius <= 0.0
                    || collect.radius > MAX_DISTANCE
                    || collect.model_id <= 0
            }
        }
    }
}

/// One challenge row.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    /// The client's `MiniGameData.txt` id.
    pub id: u32,
    pub title: String,
    /// The NPC content key whose menu offers it.
    pub giver: u64,
    pub name_id: u32,
    pub description_id: u32,
    pub icon_id: u32,
    pub difficulty: u32,
    /// The job it belongs to and pays; 0 pays whichever job is active.
    #[serde(default)]
    pub profile: i32,
    /// The deadline, in seconds. A race is won inside it.
    pub time_limit_seconds: u32,
    /// The text of the "Win the Game" line on the results board.
    pub win_goal_id: u32,
    pub stages: Vec<Stage>,
    /// A click is required on both required and bonus pickups, even at contact distance.
    #[serde(default)]
    pub click_pickups: bool,
    /// Optional measured [dx, dz] sites relative to the giver, shared by all collect goals.
    #[serde(default)]
    pub collect_sites: Vec<[f32; 2]>,
    #[serde(default)]
    pub bonuses: Vec<Bonus>,
    pub coins: u32,
    /// The XP when the job has no `activity_xp` rate.
    pub xp: u32,
    /// C9: `xp` is the wiki's own figure for this challenge (its goal row's stars), so it pays in
    /// every job instead of the job's `activity_xp` rate.
    #[serde(default)]
    pub pays_own_xp: bool,
    pub source: Vec<String>,
}

impl Challenge {
    pub(crate) fn pursuit(&self) -> Option<&Pursuit> {
        self.stages.first()?.pursuit.as_ref()
    }

    fn check(&self, tuning: &Tuning) -> io::Result<()> {
        let bad = self.id == 0
            || self.title.trim().is_empty()
            || self.giver == 0
            || self.name_id == 0
            || self.description_id == 0
            || self.win_goal_id == 0
            || !(1..=5).contains(&self.difficulty)
            || self.profile < 0
            || !(1..=MAX_SECONDS).contains(&self.time_limit_seconds)
            || self.coins > MAX_PAYOUT
            || self.xp > MAX_PAYOUT
            || self.source.is_empty()
            || self.stages.is_empty()
            || self.stages.len() > MAX_STAGES
            || self.bonuses.len() > MAX_BONUSES
            || self.stages.iter().any(Stage::is_bad)
            || self.stages.iter().any(|s| s.pursuit.is_some())
                && (self.stages.len() != 1 || !self.bonuses.is_empty())
            || self.pursuit().is_some_and(|p| {
                let waits = self.stages[0].count.saturating_sub(1);
                p.reappear_ms.saturating_mul(u64::from(waits))
                    >= u64::from(self.time_limit_seconds) * 1_000
            })
            || self.stages.iter().any(|s| s.bucket.is_some()) && !self.valid_bucket_layout()
            || self.first_goal_id(self.stages.len()) as usize - 1 + self.bonuses.len()
                + usize::from(self.stages[0].bucket.is_some() || self.pursuit().is_some())
                > crate::minigame::MAX_GOALS
            || self.bonuses.iter().any(Bonus::is_bad);
        if bad {
            return Err(invalid(format!("world challenge {} is malformed", self.id)));
        }
        if !self.collect_sites.is_empty() {
            // Every site must work for any draw, including the smallest-radius bonus.
            let (mut count, mut radius) = (0, MAX_DISTANCE);
            for stage in &self.stages {
                match stage.kind {
                    Kind::Return => continue,
                    Kind::Collect => {
                        count += stage.count;
                        radius = radius.min(stage.radius);
                    }
                    _ => return Err(invalid("collect_sites requires collect and return stages")),
                }
            }
            for goal in self.bonuses.iter().filter_map(|b| b.collect) {
                count += goal.count;
                radius = radius.min(goal.radius);
            }
            if count == 0 || !(count as usize..=256).contains(&self.collect_sites.len()) {
                return Err(invalid(format!(
                    "world challenge {} needs {count} to 256 collect_sites", self.id
                )));
            }
            for (i, &[x, z]) in self.collect_sites.iter().enumerate() {
                if !(tuning.min_center_distance..=radius).contains(&x.hypot(z))
                    || self.collect_sites[..i].iter().any(|[a, b]| (x - a).hypot(z - b) < tuning.min_spacing)
                {
                    return Err(invalid(format!(
                        "world challenge {} collect_sites[{i}] violates radius or spacing", self.id
                    )));
                }
            }
        }
        Ok(())
    }

    fn first_goal_id(&self, stage: usize) -> u32 {
        2 + self.stages[..stage].iter().map(Stage::goal_count).sum::<u32>()
    }

    fn bonus_goal_id(&self, bonus: usize) -> u32 {
        self.first_goal_id(self.stages.len()) + bonus as u32
    }

    /// Keep the offer, live tracker, pins and verdict on the same goal IDs.
    fn stage_goals(&self, index: usize, total: u32) -> impl Iterator<Item = crate::minigame::Goal> {
        let stage = &self.stages[index];
        let first = self.first_goal_id(index);
        (0..stage.goal_count()).map(move |i| {
            let name_id = match stage.bucket {
                Some(b) if b.return_first == (i == 0) => b.return_goal,
                _ => stage.recipient_goals.get(i as usize).copied().unwrap_or(stage.name_id),
            };
            crate::minigame::Goal {
                id: first + i,
                name_id,
                description_id: name_id,
                category: 2,
                bonus: false,
                stars: 0,
                coins: 0,
                total: if stage.recipient_goals.is_empty() { total } else { 1 },
                failure_condition: false,
                members_only: false,
            }
        })
    }

    /// The 39/16 offer. The prize preview shows the coins and the stars; the goals are what the
    /// results board lists: the win, each stage, and the bonuses.
    pub fn run_spec(&self, stars: u32) -> crate::minigame::RunSpec {
        use crate::minigame::{Goal, RunMode, RunSpec};
        let mut spec = RunSpec::empty(self.id as i32, TYPE_ID, RunMode::InWorld);
        spec.name_id = self.name_id as i32;
        spec.icon_id = self.icon_id as i32;
        spec.description_id = self.description_id as i32;
        spec.difficulty = self.difficulty as i32;
        spec.profile_type = self.profile;
        spec.reward_bundles = self.bundles(None, stars);
        let plain = |id, name_id, category, bonus| Goal {
            id,
            name_id,
            description_id: name_id,
            category,
            bonus,
            stars: 0,
            coins: 0,
            total: 1,
            failure_condition: false,
            members_only: false,
        };
        let mut goals = vec![Goal {
            stars: stars as i32,
            coins: self.coins as i32,
            ..plain(WIN_GOAL_ID, self.win_goal_id, 1, false)
        }];
        for (i, stage) in self.stages.iter().enumerate() {
            goals.extend(self.stage_goals(i, stage.count));
        }
        goals.extend((self.bonuses.iter().enumerate()).map(|(i, b)| {
            let mut goal = plain(self.bonus_goal_id(i), b.name_id, 4, true);
            if let Some(collect) = b.collect {
                goal.total = collect.count;
            }
            goal.coins = b.coins as i32;
            goal
        }));
        if self.stages[0].bucket.is_some() || self.pursuit().is_some() {
            // "Complete the task in time!" is a condition, not another visible counter.
            let timer = if self.pursuit().is_some() { 92034 } else { 93510 };
            goals.push(Goal {
                failure_condition: true,
                ..plain(self.first_goal_id(self.stages.len()), timer, 5, false)
            });
        }
        spec.objectives = goals;
        spec
    }

    /// Reward, member reward and preview bundles. `won` fills the first with what was paid.
    pub fn bundles(&self, paid: Option<(u32, u32)>, stars: u32) -> Vec<u8> {
        let (coins, paid_stars) = paid.unwrap_or_default();
        let mut bytes = wire::bundle(paid.is_some(), coins, paid_stars);
        bytes.extend(wire::bundle(false, 0, 0));
        bytes.extend(wire::bundle(true, self.coins, stars));
        bytes
    }
}

/// The loaded content.
#[derive(Clone, Debug)]
pub struct Challenges {
    tuning: Tuning,
    rows: BTreeMap<u32, Arc<Challenge>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema_version: u32,
    #[allow(dead_code)]
    #[serde(default)]
    source: serde_json::Value,
    tuning: Tuning,
    challenges: Vec<Challenge>,
}

impl Challenges {
    /// `None` when the content set has no `world_challenges.json`.
    pub fn load(directory: &Path) -> io::Result<Option<Self>> {
        let path = directory.join(CONTENT_FILE);
        if !path.is_file() {
            return Ok(None);
        }
        if fs::metadata(&path)?.len() > MAX_FILE_BYTES {
            return Err(invalid("world challenge file exceeds bounds"));
        }
        Self::parse(&fs::read(path)?).map(Some)
    }

    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let file: File = serde_json::from_slice(bytes).map_err(invalid)?;
        if file.schema_version != 2 || file.challenges.len() > MAX_ROWS {
            return Err(invalid("unsupported world challenge file"));
        }
        file.tuning.check()?;
        let mut rows = BTreeMap::new();
        for row in file.challenges {
            row.check(&file.tuning)?;
            let id = row.id;
            if rows.insert(id, Arc::new(row)).is_some() {
                return Err(invalid(format!("world challenge {id} is listed twice")));
            }
        }
        Ok(Self {
            tuning: file.tuning,
            rows,
        })
    }

    pub fn tuning(&self) -> &Tuning {
        &self.tuning
    }

    pub fn get(&self, id: u32) -> Option<&Arc<Challenge>> {
        self.rows.get(&id)
    }

    pub fn rows(&self) -> impl Iterator<Item = &Arc<Challenge>> {
        self.rows.values()
    }
}

/// What a run needs from its surroundings.
pub struct Setup<'a> {
    pub instance: i32,
    pub zone_id: u32,
    pub giver: [f32; 3],
    /// `Deliver`: where each recipient stands, with the key the pin names.
    pub recipients: Vec<(u64, [f32; 3])>,
    /// What a win pays in XP (resolved once, so the star counter matches the payout).
    pub xp: u32,
    pub now_ms: u64,
    pub seed: u64,
    pub ground: &'a dyn Fn(f32, f32) -> Option<f32>,
    /// Whether a placed prop (a tree, a wall) stands between two points on the ground.
    pub blocked: &'a dyn Fn([f32; 3], [f32; 3]) -> bool,
    /// A placed prop's floor (a deck, a cave) at (x, z), within a step of the height given.
    pub prop_floor: &'a dyn Fn(f32, f32, f32) -> Option<f32>,
    /// The zone has no height grid.
    pub flat: bool,
}

#[derive(Clone, Debug)]
struct Thing {
    /// The actor guid; for a `Deliver` stop, the recipient's NPC key.
    guid: u64,
    position: [f32; 3],
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Won,
    TimedOut,
    /// The player left the zone or the challenge's area.
    Left,
}

/// Packets to send now, and the end if this step was the last.
#[derive(Debug, Default)]
pub struct Step {
    pub packets: Vec<Vec<u8>>,
    pub end: Option<End>,
}

/// One live run.
#[derive(Clone, Debug)]
pub struct Session {
    challenge: Arc<Challenge>,
    tuning: Tuning,
    instance: i32,
    zone_id: u32,
    giver: [f32; 3],
    reach: f32,
    xp: u32,
    started_ms: u64,
    ends_ms: u64,
    next_throw_ms: u64,
    /// A caught actor stays for its line, then vanishes until the next appearance.
    caught_at_ms: Option<u64>,
    /// Which stage is open, and its things.
    stage: usize,
    things: Vec<Thing>,
    /// Every stage's things, laid out at the start so a stage cannot fail to fit half-way.
    laid: Vec<Vec<Thing>>,
    taken: BTreeSet<usize>,
    /// What each collect bonus lays out, beside the stages' things (empty for a timed bonus).
    bonus_laid: Vec<Vec<Thing>>,
    /// The indices taken of each bonus's things.
    bonus_taken: Vec<BTreeSet<usize>>,
    done: u32,
    total: u32,
    /// Everything done across the stages: the 39/18 score.
    score: u32,
    carrying: bool,
    buckets: Option<BucketRun>,
}

impl Session {
    /// Lay a run out, or `None` when the ground around the giver has no room for it.
    pub fn plan(challenge: &Arc<Challenge>, tuning: &Tuning, setup: Setup) -> Option<Self> {
        let mut rng = Rng::new(setup.seed);
        let widest = challenge
            .stages
            .iter()
            .filter(|stage| stage.places())
            .map(|stage| stage.radius)
            .chain(
                challenge
                    .bonuses
                    .iter()
                    .filter_map(|bonus| bonus.collect)
                    .map(|collect| collect.radius),
            )
            .fold(0.0_f32, f32::max);
        let field = Field::new(
            setup.giver,
            setup.ground,
            setup.blocked,
            setup.prop_floor,
            // Authored pursuits use the measured floors below, not a random scatter.
            setup.flat || challenge.pursuit().is_some(),
            tuning,
            widest,
        );
        let mut reach = 0.0_f32;
        // These sites were measured with the obstacle mesh, which a heights-only install lacks.
        // Never fill a short pool with unverified scatter or leave a bonus impossible.
        let mut sites: Vec<_> = challenge.collect_sites.iter().filter_map(|[dx, dz]| {
            field.point(setup.giver[0] + dx, setup.giver[2] + dz)
        }).collect();
        rng.shuffle(&mut sites);
        let mut scatter = |radius, count: u32, rng: &mut Rng| {
            if challenge.collect_sites.is_empty() {
                return Some(layout::scatter(&field, radius, count, rng));
            }
            let start = sites.len().checked_sub(count as usize)?;
            Some(sites.split_off(start))
        };
        let mut laid = Vec::with_capacity(challenge.stages.len());
        // One shared scatter keeps different pickup types apart, including in Combo.
        let mut points = None;
        let buckets = if challenge.stages[0].bucket.is_some() {
            let total = challenge.stages.iter().map(|s| s.count).sum();
            points = Some(layout::scatter(&field, widest, total, &mut rng).into_iter());
            Some(BucketRun::new(challenge, &setup.recipients)?)
        } else {
            None
        };
        for (s, stage) in challenge.stages.iter().enumerate() {
            let tagged = |points: Vec<[f32; 3]>| -> Vec<(u64, [f32; 3])> {
                (points.into_iter().enumerate())
                    .map(|(i, p)| (guid(setup.instance, s, i), p))
                    .collect()
            };
            let positions = match stage.kind {
                Kind::Carry if stage.bucket.is_some() => {
                    tagged(points.as_mut()?.take(stage.count as usize).collect())
                }
                // Never lower a delivery count or turn a missing click target into a walk-in.
                Kind::Deliver | Kind::Return => stage.recipients.iter()
                    .map(|key| setup.recipients.iter().find(|(id, _)| id == key).copied())
                    .collect::<Option<Vec<_>>>()?,
                Kind::Catch if stage.pursuit.is_some() => {
                    let route = stage.pursuit.as_ref()?;
                    let mut spots = Vec::with_capacity(route.spots.len());
                    for (i, &[x, mut y, z]) in route.spots.iter().enumerate() {
                        if flat_distance(setup.giver, [x, y, z]) > stage.radius {
                            return None;
                        }
                        if !setup.flat {
                            let floor = (setup.ground)(x, z)?;
                            if (floor - y).abs() > tuning.walk_step {
                                return None;
                            }
                            y = floor;
                        }
                        spots.push((guid(setup.instance, s, i), [x, y, z]));
                    }
                    spots
                }
                Kind::Race => tagged(layout::race_loop(&field, stage.radius, stage.count, &mut rng)),
                Kind::Volley => tagged(layout::scatter(&field, stage.radius, 1, &mut rng)),
                _ => tagged(scatter(stage.radius, stage.count, &mut rng)?),
            };
            let minimum = match stage.kind {
                Kind::Return => 0,
                Kind::Volley => 1,
                // Chloe's timed return opens only after all six bags, even on rough ground.
                _ if challenge.id == 234 || snowball_round(challenge.id) || stage.bucket.is_some() => {
                    stage.count
                }
                _ => stage.count.min(2),
            };
            if positions.len() < minimum as usize {
                return None;
            }
            // Include distant recipients in the bounds used by the abandonment check.
            reach = (positions.iter())
                .map(|(_, p)| flat_distance(setup.giver, *p))
                .fold(reach.max(stage.radius), f32::max);
            laid.push(
                positions
                    .into_iter()
                    .map(|(guid, position)| Thing { guid, position })
                    .collect::<Vec<_>>(),
            );
        }
        let mut bonus_laid = Vec::with_capacity(challenge.bonuses.len());
        for (b, bonus) in challenge.bonuses.iter().enumerate() {
            let mut laid_out = Vec::new();
            if let Some(collect) = bonus.collect {
                reach = reach.max(collect.radius);
                // A short scatter never qualifies for its full payout.
                let points = scatter(collect.radius, collect.count, &mut rng)?;
                for (i, position) in points.into_iter().enumerate() {
                    laid_out.push(Thing {
                        guid: guid(setup.instance, MAX_STAGES + b, i),
                        position,
                    });
                }
            }
            bonus_laid.push(laid_out);
        }
        let (things, total) = if buckets.is_some() {
            (Vec::new(), challenge.stages.iter().map(|s| s.count).sum())
        } else {
            let first = laid.first()?;
            let total = goal_total(&challenge.stages[0], first);
            let things = if challenge.pursuit().is_some() {
                vec![first.first()?.clone()]
            } else {
                first.clone()
            };
            (things, total)
        };
        Some(Self {
            challenge: Arc::clone(challenge),
            tuning: *tuning,
            instance: setup.instance,
            zone_id: setup.zone_id,
            giver: setup.giver,
            reach,
            xp: setup.xp,
            started_ms: setup.now_ms,
            ends_ms: setup
                .now_ms
                .saturating_add(u64::from(challenge.time_limit_seconds) * 1_000),
            next_throw_ms: 0,
            caught_at_ms: None,
            stage: 0,
            total,
            things,
            laid,
            taken: BTreeSet::new(),
            bonus_taken: (0..bonus_laid.len()).map(|_| BTreeSet::new()).collect(),
            bonus_laid,
            done: 0,
            score: 0,
            carrying: false,
            buckets,
        })
    }

    pub fn challenge(&self) -> &Arc<Challenge> {
        &self.challenge
    }

    /// Where every stage's things went, for the server log.
    pub fn laid_positions(&self) -> Vec<Vec<[f32; 3]>> {
        (self.laid.iter())
            .map(|things| things.iter().map(|t| t.position).collect())
            .collect()
    }

    /// Everything done so far, over all the stages.
    pub fn done(&self) -> u32 {
        self.score
    }

    pub fn total(&self) -> u32 {
        self.total
    }

    pub fn xp(&self) -> u32 {
        self.xp
    }

    fn current(&self) -> &Stage {
        &self.challenge.stages[self.stage]
    }

    fn goal_id(&self, index: usize) -> u32 {
        let first = self.challenge.first_goal_id(self.stage);
        if self.current().recipient_goals.is_empty() { first } else { first + index as u32 }
    }

    fn spawns(&self) -> bool {
        self.current().places()
    }

    fn model_for(&self, index: usize) -> i32 {
        match self.current().kind {
            Kind::Race if index + 1 == self.things.len() => RED_FLAG_MODEL,
            Kind::Race => GREEN_FLAG_MODEL,
            _ => self.current().model_id,
        }
    }

    /// The seconds elapsed at `now_ms`, never past the deadline.
    pub fn elapsed_seconds(&self, now_ms: u64) -> u32 {
        (now_ms.min(self.ends_ms).saturating_sub(self.started_ms) / 1_000) as u32
    }

    /// The bonus thing of actor `guid`, as `(bonus, index)`, when it is one of this run's.
    fn bonus_at(&self, guid: u64) -> Option<(usize, usize)> {
        (self.bonus_laid.iter().enumerate()).find_map(|(b, laid)| {
            (laid.iter().position(|thing| thing.guid == guid)).map(|index| (b, index))
        })
    }

    /// The first untaken thing of a collect bonus within `range` of `position`.
    fn bonus_within(&self, range: f32, position: [f32; 3]) -> Option<(usize, usize)> {
        (0..self.bonus_laid.len()).find_map(|b| {
            let (Some(laid), Some(taken)) = (self.bonus_laid.get(b), self.bonus_taken.get(b))
            else {
                return None;
            };
            (laid.iter().enumerate())
                .find(|(index, thing)| {
                    !taken.contains(index) && flat_distance(position, thing.position) <= range
                })
                .map(|(index, _)| (b, index))
        })
    }

    /// Whether bonus `b` is made at `now_ms`: a collect bonus once every one of its things has
    /// been taken, a timed one when the win came inside its seconds.
    fn bonus_made(&self, b: usize, now_ms: u64) -> bool {
        let Some(bonus) = self.challenge.bonuses.get(b) else {
            return false;
        };
        match bonus.collect {
            Some(collect) => self.bonus_taken[b].len() == collect.count as usize,
            None => {
                let elapsed = now_ms.saturating_sub(self.started_ms);
                let limit = u64::from(bonus.within_seconds) * 1_000;
                elapsed < limit || (!bonus.exclusive && elapsed == limit)
            }
        }
    }

    /// The coins of the bonuses made, paid on top of the row's when the run is won.
    pub fn bonus_coins(&self, now_ms: u64) -> u32 {
        (self.challenge.bonuses.iter().enumerate())
            .filter(|(b, _)| self.bonus_made(*b, now_ms))
            .map(|(_, bonus)| bonus.coins)
            .fold(0_u32, u32::saturating_add)
    }

    /// Take one of a collect bonus's things: it goes with a sparkle and the bonus goal's count
    /// moves; the last one completes the goal. Neither ends the run.
    fn take_bonus(&mut self, mut b: usize, mut index: usize, position: [f32; 3]) -> Step {
        // Identical actors have no visible tier. Credit the earliest unfinished matching
        // goal, swapping whole actors so the clicked GUID disappears and cannot pay twice.
        let Some(mut collect) = self.challenge.bonuses[b].collect else {
            return Step::default();
        };
        if matches!(self.current().kind, Kind::Collect | Kind::Catch)
            && self.current().model_id == collect.model_id
            && let Some(i) = (0..self.things.len()).find(|i| !self.taken.contains(i))
        {
            std::mem::swap(&mut self.things[i], &mut self.bonus_laid[b][index]);
            return self.touch(i, position);
        }
        for earlier in 0..b {
            let Some(goal) = self.challenge.bonuses[earlier].collect else { continue };
            if goal.model_id != collect.model_id {
                continue;
            }
            let Some(i) = (0..self.bonus_laid[earlier].len())
                .find(|i| !self.bonus_taken[earlier].contains(i)) else { continue };
            let (before, after) = self.bonus_laid.split_at_mut(b);
            std::mem::swap(&mut before[earlier][i], &mut after[0][index]);
            (b, index, collect) = (earlier, i, goal);
            break;
        }
        let guid = self.bonus_laid[b][index].guid;
        let taken = &mut self.bonus_taken[b];
        taken.insert(index);
        let goal = self.challenge.bonus_goal_id(b) as i32;
        let mut step = Step::default();
        step.packets.push(wire::remove_with_sparkle(guid));
        step.packets.push(wire::objective_update(goal, taken.len() as i32));
        if taken.len() == collect.count as usize {
            step.packets.push(wire::objective_complete(goal, 0));
        }
        step
    }

    fn spawn(&self, index: usize, thing: &Thing) -> Option<Vec<u8>> {
        let [x, _, z] = thing.position;
        let yaw = if self.challenge.pursuit().is_some() {
            (self.giver[0] - x).atan2(self.giver[2] - z)
        } else {
            ((thing.guid & 0xff) as f32 * 0.618).fract() * std::f32::consts::TAU
        };
        wire::spawn(
            thing.guid, self.model_for(index), self.current().label_id, thing.position,
            yaw, self.tuning.click_range,
        )
    }

    /// The current stage's things going up, and its panel row.
    fn stage_packets(&self) -> Vec<Vec<u8>> {
        if let Some(buckets) = &self.buckets {
            return buckets.start(self);
        }
        let mut packets = Vec::new();
        if self.spawns() {
            for (index, thing) in self.things.iter().enumerate() {
                packets.extend(self.spawn(index, thing));
            }
        }
        // A rough spot can lay out fewer than the row asks for: the panel counts what is there.
        for goal in self.challenge.stage_goals(self.stage, self.total) {
            packets.push(crate::minigame::goal_row_packet(&goal));
            packets.push(crate::minigame::goal_activate_packet(&goal));
        }
        packets
    }

    /// What goes out before the client's 39/17 (the HUD reads the tracker row when it opens) and
    /// what goes out after it.
    pub fn start_packets(&self) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let mut before = self.stage_packets();
        // Every collect bonus's things stand beside the stages' things for the whole run.
        for (b, laid) in self.bonus_laid.iter().enumerate() {
            let model_id = self
                .challenge
                .bonuses
                .get(b)
                .and_then(|bonus| bonus.collect)
                .map_or(0, |collect| collect.model_id);
            for thing in laid {
                let yaw = ((thing.guid & 0xff) as f32 * 0.618).fract() * std::f32::consts::TAU;
                before.extend(wire::spawn(
                    thing.guid,
                    model_id,
                    0,
                    thing.position,
                    yaw,
                    self.tuning.click_range,
                ));
            }
        }
        let mut after = vec![wire::start_timer(
            self.challenge.time_limit_seconds as i32,
        )];
        after.extend(self.pin_next([self.giver[0], self.giver[1], self.giver[2]]));
        (before, after)
    }

    /// The target arrow to the next thing from `from`, or to the giver while carrying.
    fn pin_next(&self, from: [f32; 3]) -> Option<Vec<u8>> {
        if self.buckets.is_some() || self.challenge.pursuit().is_some() {
            return None; // No arrow gives away the hiding spot. Buckets pin only on pickup.
        }
        let open = |i: usize| !self.taken.contains(&i);
        let target = if self.current().kind == Kind::Return {
            self.things.first().map_or((0, self.giver, 0), |t| (t.guid, t.position, 0))
        } else if self.carrying {
            (0, self.giver, 0)
        } else {
            let index = match self.current().kind {
                Kind::Race => (self.done as usize).min(self.things.len().checked_sub(1)?),
                _ => layout::nearest(
                    from,
                    &self.things.iter().map(|t| t.position).collect::<Vec<_>>(),
                    open,
                )?,
            };
            let thing = self.things.get(index)?;
            let guid = if self.spawns() { 0 } else { thing.guid };
            (guid, thing.position, index)
        };
        Some(Pin::encode(Some(&Pin {
            quest_id: self.challenge.id,
            objective_id: self.goal_id(target.2),
            guid: target.0,
            zone_id: self.zone_id,
            position: target.1,
        })))
    }

    /// Time, distance and walk-over checks for the player at `position`.
    pub fn tick(&mut self, zone_id: u32, position: [f32; 3], now_ms: u64) -> Step {
        if zone_id != self.zone_id
            || flat_distance(position, self.giver) > self.reach + self.tuning.abandon_margin
        {
            return Step::ended(End::Left);
        }
        if now_ms >= self.ends_ms {
            return Step::ended(End::TimedOut);
        }
        if self.buckets.is_some() {
            return Step::default(); // Visiting either end without clicking does not count.
        }
        if let Some(route) = self.challenge.pursuit() {
            let mut step = Step::default();
            if let Some(caught) = self.caught_at_ms {
                let elapsed = now_ms.saturating_sub(caught);
                if elapsed >= route.vanish_ms && let Some(old) = self.things.pop() {
                    step.packets.push(crate::abilities::effect_packets::encode_remove_gracefully(
                        old.guid, crate::endless_effects::parting(self.current().effect_id),
                    ));
                }
                // A late tick can cross both deadlines. Remove before adding, even on a revisit.
                if elapsed >= route.reappear_ms
                    && let Some(next) = self.laid[self.stage].get(self.done as usize)
                {
                    step.packets.extend(self.spawn(0, next));
                    self.things.push(next.clone());
                    self.caught_at_ms = None;
                }
            }
            return step;
        }
        let t = self.tuning;
        let near = |thing: &Thing, range: f32| flat_distance(position, thing.position) <= range;
        if !self.challenge.click_pickups
            && let Some((b, index)) = self.bonus_within(t.touch_range, position)
        {
            return self.take_bonus(b, index, position);
        }
        match self.current().kind {
            Kind::Race => {
                let next = self.done as usize;
                if self.things.get(next).is_some_and(|f| near(f, t.flag_range)) {
                    return self.touch(next, position);
                }
            }
            Kind::Use | Kind::Volley => {}
            Kind::Collect | Kind::Catch if self.challenge.click_pickups => {}
            Kind::Return if !self.things.is_empty() => {}
            kind if kind == Kind::Return || self.carrying => {
                if flat_distance(position, self.giver) <= t.return_range {
                    self.carrying = false;
                    return self.progress(0, position, Step::default());
                }
            }
            kind => {
                let range = if kind == Kind::Deliver {
                    t.deliver_range
                } else {
                    t.touch_range
                };
                if let Some(index) = (0..self.things.len()).find(|&i| {
                    let thing = &self.things[i];
                    // A player on the boardwalk cannot deliver to someone on the sand below.
                    !self.taken.contains(&i) && near(thing, range)
                        && (kind != Kind::Deliver || (position[1] - thing.position[1]).abs() <= range)
                }) {
                    return self.touch(index, position);
                }
            }
        }
        Step::default()
    }

    fn in_click_range(&self, position: [f32; 3], target: [f32; 3]) -> bool {
        let distance = flat_distance(position, target);
        let range = self.tuning.click_range;
        // The actor on another floor is not in reach from directly above or below.
        if self.challenge.click_pickups || self.current().kind == Kind::Return {
            distance.hypot(position[1] - target[1]) <= range
        } else {
            distance <= range
        }
    }

    /// A click on actor `guid`: `None` when it is not one of this run's things.
    pub fn click(&mut self, guid: u64, position: [f32; 3], now_ms: u64) -> Option<Step> {
        if self.buckets.is_some() {
            return self.bucket_click(guid, position, now_ms);
        }
        if let Some(route) = self.challenge.pursuit() {
            if !is_challenge_prop(guid) {
                return None;
            }
            if now_ms >= self.ends_ms {
                return Some(Step::ended(End::TimedOut));
            }
            let mut step = Step::default();
            if self.caught_at_ms.is_none() && let Some(target) = self.things.first()
                && target.guid == guid
                && (0..3).map(|i| (position[i] - target.position[i]).powi(2)).sum::<f32>()
                    <= self.tuning.click_range.powi(2)
            {
                self.caught_at_ms = Some(now_ms);
                step.packets.push(crate::chat::string_say(guid, route.taunt_id));
                step = self.progress(0, position, step);
            }
            return Some(step);
        }
        // Bonus things stay clickable even during a `Return` stage, which spawns nothing.
        if let Some((b, index)) = self.bonus_at(guid) {
            if now_ms >= self.ends_ms {
                return Some(Step::ended(End::TimedOut));
            }
            let taken = self
                .bonus_taken
                .get(b)
                .is_some_and(|taken| taken.contains(&index));
            let far = self
                .bonus_laid
                .get(b)
                .and_then(|laid| laid.get(index))
                .is_some_and(|thing| {
                    !self.in_click_range(position, thing.position)
                });
            if taken || far {
                return Some(Step::default());
            }
            return Some(self.take_bonus(b, index, position));
        }
        let returning = self.current().kind == Kind::Return;
        if !returning && !self.spawns() {
            return None;
        }
        let index = self.things.iter().position(|t| t.guid == guid)?;
        if now_ms >= self.ends_ms {
            return Some(Step::ended(End::TimedOut));
        }
        if !self.in_click_range(position, self.things[index].position) {
            return Some(Step::default());
        }
        if returning {
            return Some(self.progress(index, position, Step::default()));
        }
        if self.current().kind == Kind::Volley {
            if now_ms < self.next_throw_ms {
                return Some(Step::default());
            }
            // (R) Half a second between throws: one interaction burst is not ten hits.
            self.next_throw_ms = now_ms.saturating_add(500);
        }
        Some(self.touch(index, position))
    }

    /// Both motion and clicks enter here. An invalid contact must not consume a waypoint.
    fn touch(&mut self, index: usize, position: [f32; 3]) -> Step {
        let mut step = Step::default();
        let stage = self.current();
        let kind = stage.kind;
        let effect = stage.effect_id;
        if self.taken.contains(&index) || (kind == Kind::Race && self.done as usize != index) {
            return step;
        }
        let thing = &self.things[index];
        match kind {
            Kind::Carry if self.carrying => {
                return Step::say("Deliver your current pickup before collecting another.");
            }
            Kind::Use | Kind::Volley if effect != 0 => {
                step.packets.push(wire::play_effect(thing.guid, effect, thing.position));
            }
            Kind::Use | Kind::Volley | Kind::Deliver => {}
            Kind::Return => unreachable!("return clicks are handled before pickup contact"),
            Kind::Collect | Kind::Catch | Kind::Carry | Kind::Race => {
                step.packets.push(wire::remove_with_sparkle(thing.guid));
            }
        }
        if kind != Kind::Volley {
            self.taken.insert(index);
        }
        self.carrying = kind == Kind::Carry;
        if self.carrying {
            step.packets.extend(self.pin_next(position));
            step
        } else {
            self.progress(index, position, step)
        }
    }

    /// Append HUD updates after any actor effects, then advance the stage or end the run.
    fn progress(&mut self, index: usize, from: [f32; 3], mut step: Step) -> Step {
        self.done += 1;
        self.score += 1;
        let goal = self.goal_id(index) as i32;
        let individual = !self.current().recipient_goals.is_empty();
        let count = if individual { 1 } else { self.done as i32 };
        step.packets.push(wire::task_update(goal, count));
        step.packets.push(wire::objective_update(goal, count));
        step.packets.push(wire::stars_earned(
            self.instance,
            self.challenge.id as i32,
            self.stars_so_far() as i32,
        ));
        if individual || self.done == self.total {
            step.packets.push(wire::task_complete(goal));
            step.packets.push(wire::objective_complete(goal, 0));
        }
        if self.done < self.total {
            step.packets.extend(self.pin_next(from));
            return step;
        }
        if self.stage + 1 == self.challenge.stages.len() {
            step.end = Some(End::Won);
            return step;
        }
        step.packets.extend(self.clear_things());
        self.stage += 1;
        self.things = self.laid[self.stage].clone();
        self.total = goal_total(self.current(), &self.things);
        self.done = 0;
        self.taken.clear();
        self.carrying = false;
        step.packets.extend(self.stage_packets());
        step.packets.extend(self.pin_next(from));
        step
    }

    /// The stars shown so far: the XP a win pays, in proportion over the stages.
    fn stars_so_far(&self) -> u32 {
        let stages = self.challenge.stages.len() as u64;
        let total = u64::from(self.total.max(1));
        let part = self.stage as u64 * total + u64::from(self.done);
        (u64::from(self.xp) * part / (stages * total)) as u32
    }

    /// Whatever of this stage's things is still standing.
    fn clear_things(&self) -> Vec<Vec<u8>> {
        if let Some(buckets) = &self.buckets {
            return buckets.cleanup(self);
        }
        if !self.spawns() {
            return Vec::new();
        }
        if self.challenge.pursuit().is_some() {
            // Only the current appearance, if any. Never leave a speaking actor on quit.
            return self.things.iter().map(|t| wire::remove_after(t.guid, 0)).collect();
        }
        let used = matches!(self.current().kind, Kind::Use | Kind::Volley);
        // A target going off stays up while its effect plays.
        let linger = if self.current().effect_id != 0 { EFFECT_LINGER_MS } else { 0 };
        (self.things.iter().enumerate())
            // A target that was used is still standing.
            .filter(|(index, _)| used || !self.taken.contains(index))
            .map(|(_, thing)| wire::remove_after(thing.guid, linger))
            .collect()
    }

    /// The HUD teardown that closes a run, without a verdict: the timer, the arrow and whatever
    /// is still standing about.
    pub fn cleanup_packets(&self) -> Vec<Vec<u8>> {
        let mut packets = vec![wire::stop_timer(), Pin::encode(None)];
        packets.extend(self.clear_things());
        for (b, laid) in self.bonus_laid.iter().enumerate() {
            let taken = self.bonus_taken.get(b);
            packets.extend(
                (laid.iter().enumerate())
                    .filter(|(index, _)| taken.is_none_or(|taken| !taken.contains(index)))
                    .map(|(_, thing)| wire::remove_after(thing.guid, 0)),
            );
        }
        packets
    }

    /// [`Self::cleanup_packets`] and the verdict: the win goal, the bonuses made, or the goal that
    /// was open when it was lost.
    pub fn ending_packets(&self, win_stars: Option<u32>, now_ms: u64) -> Vec<Vec<u8>> {
        let mut packets = self.cleanup_packets();
        if let Some(buckets) = &self.buckets {
            buckets.finish(self, win_stars.is_some(), &mut packets);
        }
        if self.challenge.pursuit().is_some() {
            let timer = self.challenge.first_goal_id(self.challenge.stages.len()) as i32;
            packets.push(if win_stars.is_some() {
                wire::objective_complete(timer, 0)
            } else {
                wire::objective_fail(timer)
            });
        }
        if let Some(stars) = win_stars {
            if stars != self.xp {
                packets.push(wire::stars_earned(self.instance, self.challenge.id as i32, stars as i32));
            }
            packets.push(wire::objective_complete(WIN_GOAL_ID as i32, stars as i32));
            for i in 0..self.challenge.bonuses.len() {
                let id = self.challenge.bonus_goal_id(i) as i32;
                packets.push(if self.bonus_made(i, now_ms) {
                    wire::objective_complete(id, 0)
                } else {
                    wire::objective_fail(id)
                });
            }
        } else if self.buckets.is_none() {
            for (i, goal) in self.challenge.stage_goals(self.stage, self.total).enumerate() {
                if self.current().recipient_goals.is_empty() || !self.taken.contains(&i) {
                    packets.push(wire::task_fail(goal.id as i32));
                    packets.push(wire::objective_fail(goal.id as i32));
                }
            }
            packets.push(wire::objective_fail(WIN_GOAL_ID as i32));
        }
        packets
    }

    /// Whether the player is close enough to the giver to press Go.
    pub fn within_start_range(tuning: &Tuning, giver: [f32; 3], position: [f32; 3]) -> bool {
        flat_distance(giver, position) <= tuning.start_range
    }
}

fn goal_total(stage: &Stage, things: &[Thing]) -> u32 {
    match stage.kind {
        Kind::Return => 1,
        Kind::Volley => stage.count,
        _ => things.len() as u32,
    }
}

impl Step {
    fn ended(end: End) -> Self {
        Self {
            end: Some(end),
            ..Self::default()
        }
    }

    fn say(text: &str) -> Self {
        Self {
            packets: vec![crate::chat::system(text)],
            end: None,
        }
    }
}

fn guid(instance: i32, stage: usize, index: usize) -> u64 {
    THING_GUID_TAG
        | (u64::from(instance as u32) << 12)
        | ((stage as u64 & 0xf) << 8)
        | (index as u64 & 0xff)
}

fn invalid(error: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minigame::MinigameRuns;

    const GIVER: [f32; 3] = [0.0, 10.0, 0.0];

    fn tuning() -> Tuning {
        Tuning {
            start_range: 30.0,
            abandon_margin: 60.0,
            touch_range: 2.2,
            flag_range: 4.0,
            return_range: 4.5,
            deliver_range: 3.5,
            click_range: 6.0,
            min_center_distance: 6.0,
            min_spacing: 4.0,
            max_rise: 8.0,
            attempts_per_point: 12,
            walk_cell: 2.0,
            walk_step: 1.4,
            prop_clearance: 0.5,
            body_height: 1.8,
        }
    }

    fn stage(kind: Kind, count: u32) -> Stage {
        Stage {
            kind,
            count,
            radius: 30.0,
            model_id: 5,
            recipients: Vec::new(),
            recipient_goals: Vec::new(),
            bucket: None,
            pursuit: None,
            name_id: 1,
            label_id: 0,
            effect_id: 0,
        }
    }

    fn row(kind: Kind, count: u32) -> Arc<Challenge> {
        Arc::new(Challenge {
            id: 900,
            title: "Test".into(),
            giver: 1,
            name_id: 1,
            description_id: 1,
            icon_id: 1,
            difficulty: 1,
            profile: 0,
            time_limit_seconds: 60,
            win_goal_id: 1,
            stages: vec![stage(kind, count)],
            click_pickups: false,
            collect_sites: Vec::new(),
            bonuses: Vec::new(),
            coins: 10,
            xp: 20,
            pays_own_xp: false,
            source: vec!["test".into()],
        })
    }

    fn plan_with(
        row: &Arc<Challenge>,
        recipients: Vec<(u64, [f32; 3])>,
        ground: &dyn Fn(f32, f32) -> Option<f32>,
        flat: bool,
    ) -> Option<Session> {
        Session::plan(
            row,
            &tuning(),
            Setup {
                instance: 7,
                zone_id: 0,
                giver: GIVER,
                recipients,
                xp: 20,
                now_ms: 1_000,
                seed: 42,
                ground,
                blocked: &|_, _| false,
                prop_floor: &|_, _, _| None,
                flat,
            },
        )
    }

    fn plan(row: &Arc<Challenge>) -> Session {
        plan_with(row, Vec::new(), &|_, _| None, true).expect("room for the run")
    }

    fn has(packets: &[Vec<u8>], prefix: &[u8]) -> bool {
        packets.iter().any(|p| p.starts_with(prefix))
    }

    #[test]
    fn measured_sites_are_shared_without_replacement_and_never_backfilled() {
        let mut c = (*row(Kind::Collect, 2)).clone();
        c.bonuses.push(Bonus {
            name_id: 7,
            coins: 3,
            collect: Some(BonusCollect { count: 1, radius: 20.0, model_id: 99 }),
            ..Bonus::default()
        });
        c.collect_sites = vec![[8.0, 0.0], [16.0, 0.0]];
        assert!(c.check(&tuning()).is_err());
        c.collect_sites.push([17.0, 0.0]);
        assert!(c.check(&tuning()).is_err());
        c.collect_sites[2] = [24.0, 0.0];
        assert!(c.check(&tuning()).is_err());
        c.collect_sites[2] = [-8.0, 0.0];
        c.check(&tuning()).unwrap();
        let c = Arc::new(c);
        let run = plan_with(&c, vec![], &|_, _| Some(10.5), false).unwrap();
        let mut sites: Vec<_> = run.things.iter().chain(&run.bonus_laid[0]).map(|p| p.position).collect();
        sites.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(sites, [[-8.0, 10.5, 0.0], [8.0, 10.5, 0.0], [16.0, 10.5, 0.0]]);
        assert!(plan_with(&c, vec![], &|x, _| (x < 14.0).then_some(10.0), false).is_none());
    }

    #[test]
    fn walking_over_every_collect_thing_wins() {
        let mut run = plan(&row(Kind::Collect, 4));
        assert_eq!((run.done(), run.total()), (0, 4));
        let spots: Vec<_> = run.things.iter().map(|t| t.position).collect();
        for (n, spot) in spots.iter().enumerate() {
            let step = run.tick(0, *spot, 2_000);
            assert!(has(&step.packets, &[47, 0, 2]), "tracker count");
            assert!(has(&step.packets, &[45, 0, 2]), "goal count");
            assert!(has(&step.packets, &[39, 0, 21]), "star counter");
            assert!(has(&step.packets, &[35, 0, 3]), "the thing goes");
            assert_eq!(step.end.is_some(), n == 3);
        }
        assert_eq!(run.done(), 4);
    }

    #[test]
    fn chloes_six_bags_and_return_share_one_deadline() {
        let games = Challenges::load(&crate::content::bundled_content()).unwrap().unwrap();
        let chloe = games.get(234).unwrap();
        let mut run = plan(chloe);
        let spots = run.laid_positions();
        let bags = &spots[0];
        assert_eq!(bags.len(), 6);
        for &spot in &bags[..5] {
            assert_eq!(run.tick(0, spot, 2_000).end, None);
        }
        assert_eq!(run.tick(0, GIVER, 3_000).end, None, "five bags are not enough");
        assert_eq!(run.tick(0, bags[5], 4_000).end, None, "still have to return");
        assert_eq!(run.clone().tick(0, GIVER, 40_000).end, Some(End::TimedOut));
        assert_eq!(run.tick(0, GIVER, 39_999).end, Some(End::Won));

        // Repeat the seeded scatter with floor only at the giver and two bags.
        let ground = |x, z| {
            let spot = [x, GIVER[1], z];
            (spot == GIVER || bags[..2].contains(&spot)).then_some(GIVER[1])
        };
        assert!(plan_with(chloe, vec![], &ground, false).is_none());
    }

    #[test]
    fn a_pursuit_never_shortens_its_goal_to_fit_the_ground_or_clock() {
        let games = Challenges::load(&crate::content::bundled_content()).unwrap().unwrap();
        let game = games.get(MASTERLESS_NINJA).unwrap();
        let route = game.pursuit().unwrap();
        let [x, _, z] = *route.spots.last().unwrap();
        let ground = |a, b| route.spots.iter()
            .find(|p| p[0] == a && p[2] == b).map(|p| p[1]);
        let setup = |floor: &dyn Fn(f32, f32) -> Option<f32>| {
            let mut row = game.as_ref().clone();
            // The test giver is the origin; retain the real fitted spot heights and separations.
            row.stages[0].radius = MAX_DISTANCE;
            plan_with(&Arc::new(row), vec![], floor, false)
        };
        assert_eq!(setup(&ground).unwrap().total(), game.stages[0].count);
        assert!(setup(&|a, b| if (a, b) == (x, z) { None } else { ground(a, b) }).is_none());

        let mut invalid = game.as_ref().clone();
        invalid.time_limit_seconds = 1;
        assert!(invalid.check(games.tuning()).is_err(), "not enough time even with instant catches");
        invalid.time_limit_seconds = game.time_limit_seconds;
        invalid.stages[0].pursuit.as_mut().unwrap().spots.pop();
        assert!(invalid.check(games.tuning()).is_err(), "each catch needs an appearance");
    }

    #[test]
    fn a_click_needs_range_and_a_thing_of_the_run() {
        let mut run = plan(&row(Kind::Collect, 3));
        let first = run.things[0].clone();
        assert!(run.click(0xdead, GIVER, 2_000).is_none(), "a stranger's actor");
        let far = run.click(first.guid, [500.0, 10.0, 500.0], 2_000).unwrap();
        assert!(
            far.packets.is_empty() && run.done() == 0,
            "too far to click"
        );
        let near = run.click(first.guid, first.position, 2_000).unwrap();
        assert!(!near.packets.is_empty() && run.done() == 1);
        let again = run.click(first.guid, first.position, 2_000).unwrap();
        assert!(again.packets.is_empty() && run.done() == 1, "taken once");
    }

    #[test]
    fn a_return_run_wants_each_pickup_brought_to_the_giver() {
        let mut run = plan(&row(Kind::Carry, 2));
        let (a, b) = (run.things[0].clone(), run.things[1].clone());
        run.tick(0, a.position, 2_000);
        assert_eq!(run.done(), 0, "carried, not yet handed in");
        let step = run.tick(0, b.position, 2_100);
        assert!(step.packets.is_empty(), "no second pickup while carrying");
        let said = run.click(b.guid, b.position, 2_000).unwrap();
        assert!(has(&said.packets, &[15, 0, 3]), "the player is told why");
        run.tick(0, GIVER, 2_200);
        assert_eq!(run.done(), 1);
        run.tick(0, b.position, 2_300);
        let last = run.tick(0, GIVER, 2_400);
        assert_eq!(last.end, Some(End::Won));
    }

    #[test]
    fn a_chain_opens_each_goal_in_turn_and_wins_at_the_end() {
        let mut challenge = (*row(Kind::Collect, 2)).clone();
        challenge.stages.push(Stage {
            count: 1,
            radius: 0.0,
            model_id: 0,
            ..stage(Kind::Return, 1)
        });
        challenge.stages.push(stage(Kind::Use, 1));
        let mut run = plan(&Arc::new(challenge));
        let spots: Vec<_> = run.things.iter().map(|t| t.position).collect();
        run.tick(0, spots[0], 2_000);
        let filled = run.tick(0, spots[1], 2_100);
        assert!(has(&filled.packets, &[45, 0, 3]), "the first goal is complete");
        assert!(has(&filled.packets, &[47, 0, 1]), "the next goal's panel row");
        assert_eq!(run.total(), 1);
        assert!(run.tick(0, spots[1], 2_200).packets.is_empty(), "not back yet");
        let back = run.tick(0, GIVER, 2_300);
        assert!(has(&back.packets, &[35, 0, 2]), "the target goes up");
        let target = run.things[0].clone();
        let won = run.click(target.guid, target.position, 2_000).unwrap();
        assert_eq!(won.end, Some(End::Won));
        assert_eq!(run.done(), 4, "the score counts every stage");
    }

    #[test]
    fn a_bonus_goal_needs_the_win_inside_its_time() {
        let mut challenge = (*row(Kind::Collect, 1)).clone();
        challenge.bonuses.push(Bonus {
            name_id: 7,
            within_seconds: 5,
            coins: 1,
            ..Bonus::default()
        });
        let run = plan(&Arc::new(challenge));
        let id = 3_i32.to_le_bytes();
        let done = |packets: &[Vec<u8>], sub: u8| {
            packets.iter().any(|p| p.starts_with(&[45, 0, sub]) && p[3..7] == id)
        };
        assert_eq!(run.bonus_coins(6_000), 1);
        assert_eq!(run.bonus_coins(6_001), 0);
        let quick = run.ending_packets(Some(run.xp()), 2_000);
        assert!(done(&quick, 3) && !done(&quick, 4));
        let slow = run.ending_packets(Some(run.xp()), 30_000);
        assert!(done(&slow, 4) && !done(&slow, 3));

        let mut strict = (*run.challenge).clone();
        strict.bonuses[0].exclusive = true;
        let strict = plan(&Arc::new(strict));
        assert_eq!(strict.bonus_coins(5_999), 1);
        assert_eq!(strict.bonus_coins(6_000), 0);
        assert!(done(&strict.ending_packets(Some(strict.xp()), 5_999), 3));
        assert!(done(&strict.ending_packets(Some(strict.xp()), 6_000), 4));
    }

    #[test]
    fn a_collect_bonus_is_made_by_taking_all_its_things() {
        let mut challenge = (*row(Kind::Collect, 1)).clone();
        challenge.bonuses.push(Bonus {
            name_id: 7,
            coins: 5,
            collect: Some(BonusCollect {
                count: 2,
                radius: 20.0,
                model_id: 99,
            }),
            ..Bonus::default()
        });
        let challenge = Arc::new(challenge);
        let mut run = plan(&challenge);
        let spawned = run
            .start_packets()
            .0
            .iter()
            .filter(|p| p.starts_with(&[35, 0, 2, 0]))
            .count();
        assert_eq!(spawned, 3, "the stage's thing and both bonus things go up at Go");
        let bonus: Vec<Thing> = run.bonus_laid[0].clone();
        for thing in &bonus {
            run.click(thing.guid, thing.position, 2_000)
                .expect("a thing of the run");
        }
        let stage_thing = run.things[0].clone();
        let won = run
            .click(stage_thing.guid, stage_thing.position, 2_000)
            .expect("a thing of the run");
        assert_eq!(won.end, Some(End::Won), "the last click wins");
        assert_eq!(run.bonus_coins(2_000), 5, "the made bonus pays its coins");
        let id = 3_i32.to_le_bytes();
        let done = |packets: &[Vec<u8>], sub: u8| {
            packets
                .iter()
                .any(|p| p.starts_with(&[45, 0, sub]) && p[3..7] == id)
        };
        let ending = run.ending_packets(Some(run.xp()), 2_000);
        assert!(done(&ending, 3) && !done(&ending, 4), "the bonus goal completes");
    }

    #[test]
    fn a_collect_bonus_left_short_pays_nothing_and_fails() {
        let mut challenge = (*row(Kind::Collect, 1)).clone();
        challenge.bonuses.push(Bonus {
            name_id: 7,
            coins: 5,
            collect: Some(BonusCollect {
                count: 2,
                radius: 20.0,
                model_id: 99,
            }),
            ..Bonus::default()
        });
        let challenge = Arc::new(challenge);
        let mut run = plan(&challenge);
        let mut short = plan(&challenge);
        short.bonus_laid[0].truncate(1);
        let only = short.bonus_laid[0][0].clone();
        short.tick(0, only.position, 2_000);
        assert_eq!(short.bonus_coins(2_000), 0, "a short layout is not a full set");
        let thing = run.bonus_laid[0][0].clone();
        run.click(thing.guid, thing.position, 2_000)
            .expect("a thing of the run");
        let stage_thing = run.things[0].clone();
        let won = run
            .click(stage_thing.guid, stage_thing.position, 2_000)
            .expect("a thing of the run");
        assert_eq!(won.end, Some(End::Won));
        assert_eq!(run.bonus_coins(2_000), 0, "one thing short pays nothing");
        let id = 3_i32.to_le_bytes();
        let failed = run
            .ending_packets(Some(run.xp()), 2_000)
            .iter()
            .any(|p| p.starts_with(&[45, 0, 4]) && p[3..7] == id);
        assert!(failed, "the shorted bonus goal fails");
    }

    #[test]
    fn a_malformed_bonus_is_refused() {
        let shipped = fs::read(crate::content::bundled_content().join(CONTENT_FILE)).unwrap();
        let good: serde_json::Value = serde_json::from_slice(&shipped).unwrap();
        assert!(Challenges::parse(&shipped).is_ok());
        let collect = serde_json::json!({
            "count": 2,
            "radius": 20.0,
            "model_id": 99
        });
        let refuse = |bonus: serde_json::Value| {
            let mut value = good.clone();
            value["challenges"][0]["bonuses"] = serde_json::json!([bonus]);
            Challenges::parse(&serde_json::to_vec(&value).unwrap()).is_err()
        };
        let mut valid = good.clone();
        valid["challenges"][0]["bonuses"] =
            serde_json::json!([{ "name_id": 7, "coins": 5, "collect": collect }]);
        assert!(
            Challenges::parse(&serde_json::to_vec(&valid).unwrap()).is_ok(),
            "the collect bonus's shape itself is accepted"
        );
        let mut timed_and_collect = serde_json::json!({ "name_id": 7, "coins": 5 });
        timed_and_collect["within_seconds"] = 5.into();
        timed_and_collect["collect"] = collect.clone();
        assert!(refuse(timed_and_collect), "a collect bonus carries no seconds");
        let mut short = serde_json::json!({ "name_id": 7, "coins": 5 });
        short["collect"] =
            serde_json::json!({ "count": 0, "radius": 20.0, "model_id": 99 });
        assert!(refuse(short), "nothing to collect");
        let mut modelless = serde_json::json!({ "name_id": 7, "coins": 5 });
        modelless["collect"] =
            serde_json::json!({ "count": 2, "radius": 20.0, "model_id": 0 });
        assert!(refuse(modelless), "no model to spawn");
    }

    #[test]
    fn race_reserves_a_reachable_finish_and_keeps_the_full_course_on_open_ground() {
        let tune = tuning();
        let field = Field::new(GIVER, &|_, _| None, &|_, _| false, &|_, _, _| None, true, &tune, 75.0);
        for seed in 0..32 {
            let flags = layout::race_loop(&field, 75.0, 12, &mut Rng::new(seed));
            assert_eq!(flags.len(), 12);
            assert!(flat_distance(flags[11], GIVER) <= tune.min_center_distance + tune.flag_range);
            for (i, flag) in flags.iter().enumerate() {
                assert!(flat_distance(*flag, GIVER) >= tune.min_center_distance);
                assert!(flags[..i].iter().all(|p| flat_distance(*flag, *p) >= tune.min_spacing));
            }
        }
    }

    #[test]
    fn a_race_takes_its_flags_in_order() {
        let mut run = plan(&row(Kind::Race, 4));
        let flags: Vec<_> = run.things.clone();
        assert!(flags.len() >= 2);
        let wrong = run.click(flags[1].guid, flags[1].position, 2_000).unwrap();
        assert!(
            wrong.packets.is_empty() && run.done() == 0,
            "second flag first"
        );
        let mut last = Step::default();
        for flag in &flags {
            last = run.tick(0, flag.position, 3_000);
        }
        assert_eq!(last.end, Some(End::Won));
        assert_eq!(run.model_for(0), GREEN_FLAG_MODEL);
        assert_eq!(run.model_for(flags.len() - 1), RED_FLAG_MODEL);
    }

    #[test]
    fn a_use_target_stays_standing_and_counts_once() {
        let mut run = plan(&row(Kind::Use, 3));
        let spots: Vec<_> = run.things.clone();
        let walked = run.tick(0, spots[0].position, 2_000);
        assert!(
            walked.packets.is_empty(),
            "targets are clicked, not walked over"
        );
        let step = run.click(spots[0].guid, spots[0].position, 2_000).unwrap();
        assert_eq!(run.done(), 1);
        assert!(
            !has(&step.packets, &[35, 0, 3]),
            "a used target is not removed"
        );
        let again = run.click(spots[0].guid, spots[0].position, 2_000).unwrap();
        assert!(again.packets.is_empty() && run.done() == 1);
        let removed = run
            .cleanup_packets()
            .iter()
            .filter(|p| p.starts_with(&[35, 0, 3]))
            .count();
        assert_eq!(removed, 3, "the end clears every target, used or not");
    }

    #[test]
    fn a_volley_requires_ten_spaced_hits_on_one_target() {
        let mut run = plan(&row(Kind::Volley, 10));
        assert_eq!((run.things.len(), run.total()), (1, 10));
        let boss = run.things[0].clone();
        run.tick(0, boss.position, 1_000);
        run.click(boss.guid, [900.0, 10.0, 900.0], 1_000).unwrap();
        assert_eq!(run.done(), 0);
        for i in 0..9 {
            let now = 2_000 + i * 500;
            assert!(run.click(boss.guid, boss.position, now).unwrap().end.is_none());
            assert!(run.click(boss.guid, boss.position, now).unwrap().packets.is_empty());
        }
        assert_eq!(run.done(), 9);
        assert_eq!(run.click(boss.guid, boss.position, 6_500).unwrap().end, Some(End::Won));
    }

    #[test]
    fn named_deliveries_keep_their_ids_when_stops_arrive_out_of_order() {
        let mut challenge = (*row(Kind::Deliver, 2)).clone();
        challenge.stages[0].recipients = vec![11, 12];
        challenge.stages[0].recipient_goals = vec![101195, 101197];
        challenge.stages.push(stage(Kind::Return, 1));
        let challenge = Arc::new(challenge);
        let a = [20.0, 10.0, 0.0];
        let b = [0.0, 10.0, 30.0];
        let mut run = plan_with(&challenge, vec![(12, b), (11, a)], &|_, _| None, true).unwrap();
        let first = run.tick(0, b, 2_000);
        assert!(first.packets.contains(&wire::task_complete(3)));
        assert!(!first.packets.contains(&wire::task_complete(2)));
        let failed = run.ending_packets(None, 3_000);
        assert!(failed.contains(&wire::task_fail(2)));
        assert!(!failed.contains(&wire::task_fail(3)));
        let next = run.tick(0, a, 4_000);
        assert!(next.packets.contains(&wire::task_complete(2)));
        assert!(has(&next.packets, &[47, 0, 1, 4, 0, 0, 0]));
        assert_eq!(run.tick(0, GIVER, 5_000).end, Some(End::Won));
    }

    #[test]
    fn a_delivery_visits_each_recipient_once_in_any_order() {
        let mut challenge = (*row(Kind::Deliver, 2)).clone();
        challenge.stages[0].recipients = vec![11, 12];
        challenge.stages[0].radius = 0.0;
        let challenge = Arc::new(challenge);
        let stops = vec![(11, [20.0, 10.0, 0.0]), (12, [0.0, 10.0, 30.0])];
        assert!(plan_with(&challenge, stops[..1].to_vec(), &|_, _| None, true).is_none());
        let mut run = plan_with(&challenge, stops, &|_, _| None, true).unwrap();
        assert!(run.reach >= 30.0, "the far stop is inside the area");
        let first = run.tick(0, [0.0, 10.0, 30.0], 2_000);
        assert_eq!(run.done(), 1);
        assert!(has(&first.packets, &[47, 0, 14]), "the arrow moves on");
        assert!(run.tick(0, [0.0, 10.0, 30.0], 2_100).packets.is_empty());
        let last = run.tick(0, [20.0, 10.0, 0.0], 2_200);
        assert_eq!(last.end, Some(End::Won));
        assert!(
            !has(&run.cleanup_packets(), &[35, 0, 3]),
            "nothing was spawned"
        );
    }

    #[test]
    fn the_deadline_the_zone_and_the_distance_end_a_run() {
        let mut run = plan(&row(Kind::Collect, 3));
        assert_eq!(run.tick(0, GIVER, 61_000).end, Some(End::TimedOut));
        assert_eq!(run.tick(5, GIVER, 2_000).end, Some(End::Left));
        let far = [GIVER[0] + 500.0, 10.0, GIVER[2]];
        assert_eq!(run.tick(0, far, 2_000).end, Some(End::Left));
        assert_eq!(
            run.elapsed_seconds(400_000),
            60,
            "elapsed stops at the deadline"
        );
    }

    #[test]
    fn the_layout_keeps_its_distances() {
        let tune = tuning();
        let mut rng = Rng::new(3);
        let ground = |_: f32, _: f32| None;
        let field = Field::new(GIVER, &ground, &|_, _| false, &|_, _, _| None, true, &tune, 30.0);
        let points = layout::scatter(&field, 30.0, 10, &mut rng);
        assert_eq!(points.len(), 10);
        for (i, p) in points.iter().enumerate() {
            assert!(flat_distance(*p, GIVER) >= tune.min_center_distance);
            assert!(flat_distance(*p, GIVER) <= 30.0 + 0.01);
            for q in &points[i + 1..] {
                assert!(flat_distance(*p, *q) >= tune.min_spacing);
            }
        }
    }

    #[test]
    fn a_cliff_or_a_hole_is_never_planted() {
        let tune = tuning();
        let mut rng = Rng::new(9);
        // East of the giver the ground is a plateau 100 m up; north-west is a hole.
        let ground = |x: f32, z: f32| {
            if x > 0.0 {
                Some(110.0)
            } else if z > 0.0 {
                None
            } else {
                Some(10.0)
            }
        };
        let field = Field::new(GIVER, &ground, &|_, _| false, &|_, _, _| None, false, &tune, 30.0);
        let points = layout::scatter(&field, 30.0, 6, &mut rng);
        assert!(!points.is_empty());
        assert!(
            points
                .iter()
                .all(|p| p[0] <= 0.0 && p[2] <= 0.0 && p[1] == 10.0)
        );
    }

    #[test]
    fn a_rock_top_behind_a_steep_side_is_never_planted() {
        let tune = tuning();
        let mut rng = Rng::new(11);
        // A flat top 5 m up, inside the area and within max_rise, with a sheer side.
        let ground = |x: f32, _: f32| Some(if x > 8.0 { 15.0 } else { 10.0 });
        let field = Field::new(GIVER, &ground, &|_, _| false, &|_, _, _| None, false, &tune, 30.0);
        let points = layout::scatter(&field, 30.0, 8, &mut rng);
        assert!(!points.is_empty());
        assert!(points.iter().all(|p| p[0] <= 9.0), "{points:?}");
    }

    #[test]
    fn nothing_is_planted_inside_or_behind_a_prop() {
        let tune = tuning();
        let mut rng = Rng::new(13);
        let ground = |_: f32, _: f32| Some(10.0);
        // A tree on the giver's east side, and a long wall north of it.
        let hit = |p: [f32; 3]| p[0].hypot(p[2] - 12.0) < 2.0 || (p[2] > 18.0 && p[2] < 20.0);
        let blocked = |a: [f32; 3], b: [f32; 3]| hit(a) || hit(b);
        let field = Field::new(GIVER, &ground, &blocked, &|_, _, _| None, false, &tune, 30.0);
        let points = layout::scatter(&field, 30.0, 12, &mut rng);
        assert!(!points.is_empty());
        assert!(points.iter().all(|p| !hit(*p)), "inside a prop: {points:?}");
        assert!(points.iter().all(|p| p[2] < 20.0), "behind the wall: {points:?}");
    }

    #[test]
    fn a_boxed_in_giver_or_a_cave_still_gets_a_game() {
        let tune = tuning();
        let mut rng = Rng::new(14);
        // A wall all round, three metres off.
        let ground = |_: f32, _: f32| Some(10.0);
        let walled = |a: [f32; 3], b: [f32; 3]| a[0].hypot(a[2]) > 3.0 || b[0].hypot(b[2]) > 3.0;
        let field = Field::new(GIVER, &ground, &walled, &|_, _, _| None, false, &tune, 30.0);
        assert!(!field.walkable_is_filtering());
        // The grid is a hillside 50 m over the giver's cave.
        let hill = |_: f32, _: f32| Some(60.0);
        let cave = Field::new(GIVER, &hill, &|_, _| false, &|_, _, _| None, false, &tune, 30.0);
        let points = layout::scatter(&cave, 30.0, 6, &mut rng);
        assert_eq!(points.len(), 6);
        assert!(points.iter().all(|p| p[1] == GIVER[1]), "at the giver's height");
    }

    #[test]
    fn a_floor_the_grid_does_not_know_is_walked_on() {
        let tune = tuning();
        let mut rng = Rng::new(15);
        // The grid is a hillside 50 m up; a mesh floor runs out to x = 15 at the giver's height.
        let hill = |_: f32, _: f32| Some(60.0);
        let deck = |x: f32, _: f32, from: f32| ((from - 10.0).abs() < 2.0 && x < 15.0).then_some(10.0);
        let field = Field::new(GIVER, &hill, &|_, _| false, &deck, false, &tune, 30.0);
        assert!(field.walkable_is_filtering(), "walked, not planned flat");
        let points = layout::scatter(&field, 30.0, 8, &mut rng);
        assert!(!points.is_empty());
        assert!(points.iter().all(|p| p[1] == 10.0 && p[0] < 16.0), "{points:?}");
    }

    #[test]
    fn a_gentle_slope_is_walked_up() {
        let tune = tuning();
        let mut rng = Rng::new(12);
        let ground = |x: f32, _: f32| Some(10.0 + x.max(0.0) * 0.3);
        let field = Field::new(GIVER, &ground, &|_, _| false, &|_, _, _| None, false, &tune, 20.0);
        let points = layout::scatter(&field, 20.0, 12, &mut rng);
        assert!(points.iter().any(|p| p[0] > 8.0), "{points:?}");
    }

    #[test]
    fn the_star_counter_follows_progress_toward_the_payout() {
        let mut run = plan(&row(Kind::Collect, 4));
        let spots: Vec<_> = run.things.iter().map(|t| t.position).collect();
        run.tick(0, spots[0], 2_000);
        let step = run.tick(0, spots[1], 2_100);
        let stars = step
            .packets
            .iter()
            .find(|p| p.starts_with(&[39, 0, 21]))
            .unwrap();
        assert_eq!(&stars[3..7], &7_i32.to_le_bytes(), "instance");
        assert_eq!(&stars[7..11], &10_i32.to_le_bytes(), "2 of 4 of 20 stars");
        assert_eq!(&stars[11..15], &900_i32.to_le_bytes(), "game id");
    }

    #[test]
    fn the_offer_is_a_valid_info_record_with_no_score_screen_type() {
        let challenge = row(Kind::Collect, 4);
        let spec = challenge.run_spec(20);
        assert_eq!(spec.objectives.len(), 2, "the win goal and one stage");
        assert_eq!(spec.objectives[0].category, 1);
        assert_eq!(spec.objectives[1].category, 2);
        assert_eq!(spec.reward_bundles.len(), 3 * 69);
        let mut runs = MinigameRuns::new(FIRST_INSTANCE_ID).unwrap();
        let offered = runs.offer(spec).unwrap();
        assert!(offered.accepted);
        assert!(offered.replies[0].starts_with(&[39, 0, 16]));
    }

    #[test]
    fn malformed_content_is_refused() {
        let shipped = fs::read(crate::content::bundled_content().join(CONTENT_FILE)).unwrap();
        let good: serde_json::Value = serde_json::from_slice(&shipped).unwrap();
        assert!(Challenges::parse(&shipped).is_ok());
        let refuse = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut value = good.clone();
            edit(&mut value);
            Challenges::parse(&serde_json::to_vec(&value).unwrap()).is_err()
        };
        assert!(refuse(
            &|v| v["challenges"][1]["id"] = v["challenges"][0]["id"].clone()
        ));
        assert!(refuse(&|v| v["challenges"][0]["stages"][0]["count"] = 0.into()));
        assert!(refuse(
            &|v| v["challenges"][0]["time_limit_seconds"] = 99_999.into()
        ));
        assert!(refuse(&|v| v["challenges"][0]["stages"][0]["kind"] = "swim".into()));
        assert!(refuse(&|v| v["challenges"][0]["stages"] = serde_json::json!([])));
        assert!(refuse(&|v| v["tuning"]["touch_range"] = (-1.0).into()));
        assert!(refuse(&|v| v["schema_version"] = 9.into()));
        // A delivery names exactly as many people as it visits.
        let deliver = good["challenges"]
            .as_array()
            .unwrap()
            .iter()
            .position(|r| r["stages"][0]["kind"] == "deliver")
            .unwrap();
        assert!(refuse(
            &|v| v["challenges"][deliver]["stages"][0]["count"] = 9.into()
        ));
    }

    #[test]
    fn the_shipped_challenges_resolve_against_the_npc_content() {
        let dir = crate::content::bundled_content();
        let content = Challenges::load(&dir).unwrap().expect("the shipped file");
        let ids: Vec<u32> = content.rows().map(|r| r.id).collect();
        for want in [126, 224, 241, 587, 588] {
            assert!(ids.contains(&want), "challenge {want} is missing");
        }
        let npcs = crate::npc_interaction::NpcInteraction::load(
            &dir.join("npcs"),
            &dir.join("stores.json"),
        )
        .unwrap();
        let actors = crate::world::NpcVisibility::load(&dir).unwrap();
        for row in content.rows() {
            assert!(npcs.location(row.giver).is_some(), "{}: giver", row.id);
            for bucket in row.stages.iter().filter_map(|s| s.bucket) {
                assert!(npcs.location(bucket.key).is_some(), "{}: bucket {}", row.id, bucket.key);
            }
            for stop in row.stages.iter().flat_map(|s| &s.recipients) {
                assert!(npcs.location(*stop).is_some() || actors.actor_position(*stop).is_some(),
                    "{}: recipient {stop}", row.id);
            }
        }
    }
}
