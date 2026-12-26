//! Realm events: what keeps the world lively, as data (`realm_events.json`, which only packs
//! bring; without the file nothing here runs and the game is the restored original).
//!
//! - **Rotating events** (`run`): a clock slot, a player at an event's bell or a host's
//!   `realm event start <key>` opens one at one of its places. A goal is `waves` of field enemies (one wave of one enemy
//!   is a world boss), `collect`, `sneak` or `leader` (follow the leader); it grows with the
//!   players who helped, each of them is paid the same, and an empty place starts over. No two
//!   run within reach of each other.
//! - **Goals** (`ledger`): one weekly goal the whole realm shares, one per club, and a task board
//!   per account. They count `Deed`s (`gameplay` reports them where quests are credited).
//! - **Pay** goes to the account's gift box, written down as owed before it is delivered, so a
//!   restart pays nobody twice and forgets nobody.
//!
//! This module is pure: the gateway (`osfr_gateway/realm_routing.rs`) feeds it the players, the
//! deeds and the fallen enemies once a tick and carries out what it answers. Everything a player
//! must read is literal text, so a player without the pack takes part like anyone else.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

pub mod ledger;
pub mod run;
#[cfg(test)]
mod tests;

pub const FILE: &str = "realm_events.json";
const MAX_BYTES: u64 = 1 << 20;
/// Actors of one wave, whatever the row asks for.
const MAX_BODIES: u32 = 24;
/// How often one player's noise hurts a foe with `cheer`.
const CHEER_MS: u64 = 2_500;
/// (R) A foe that only minds noise tells the same player so this often.
const HINT_MS: u64 = 10_000;
/// Every stage key starts with this; the colon keeps it apart from the calendar's keys.
pub const STAGE_PREFIX: &str = "realm:";

fn invalid(message: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{FILE}: {}", message.to_string()))
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Content {
    pub schema_version: u32,
    pub note: String,
    pub events: Vec<Event>,
    pub rotations: Vec<Rotation>,
    /// The realm's weekly goals, one a week in turn.
    pub realm_goals: Vec<Goal>,
    /// The clubs' weekly goals, one a week in turn; every club has its own count.
    pub club_goals: Vec<Goal>,
    pub boards: Vec<Board>,
    /// Items that nobody can hold two of: a reward brings an account each of them once, and later
    /// ones come without it.
    pub once: BTreeSet<i32>,
    pub daily: Tasks,
    pub weekly: Tasks,
}

/// Slots of `every_minutes`; each opens the next event of the list at its next place.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotation {
    pub key: String,
    pub every_minutes: u32,
    #[serde(default)]
    pub offset_minutes: u32,
    pub events: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub key: String,
    pub title: String,
    /// An `event_calendar.json` key: the event is left out of its rotation outside it.
    #[serde(default)]
    pub season: Option<String>,
    pub length_s: u32,
    /// Warnings this long before a rotation's slot.
    #[serde(default)]
    pub soon_s: Vec<u32>,
    /// With nobody at the place this long, or none of its helpers, the event starts over.
    #[serde(default = "minute")]
    pub empty_s: u32,
    pub places: Vec<Place>,
    pub goal: EventGoal,
    pub reward: Reward,
    /// For helpers when the time ran out: nobody leaves empty-handed.
    #[serde(default)]
    pub try_reward: Option<Reward>,
    pub text: Texts,
    #[serde(default)]
    pub show: Option<Show>,
    #[serde(default)]
    pub bell: Option<Bell>,
    /// A quest's `defeat` goal may name this number: when the event is won, everyone who helped
    /// counts one, however they helped. 0 for none.
    #[serde(default)]
    pub quest_kind: u32,
    /// Where the idea comes from; never sent.
    pub source: String,
}

fn minute() -> u32 {
    60
}

/// A thing at each place with a `bell` spot; a click on it starts the event there. A run it
/// started pays as any other.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bell {
    pub prop: Prop,
    /// This long from one such start to the next, for the whole world.
    pub every_minutes: u32,
    /// The answer until then; `{minutes}` is filled in.
    pub wait: String,
}

/// What makes it a party: music everyone in the world hears, and effects (fireworks) on the
/// place's actors in turn.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Show {
    /// A switchable music area of `client_areas.json`, 0 for none.
    pub music_area: i32,
    pub effects: Vec<i32>,
    pub every_ms: u64,
}

/// The event's lines. `{place}`, `{done}`, `{target}`, `{minutes}` and `{helpers}` are filled in.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Texts {
    pub soon: String,
    pub start: String,
    pub progress: String,
    pub win: String,
    pub lose: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub name: String,
    pub position: [f32; 3],
    /// Who stands inside can take part. Events whose circles touch never run together.
    pub radius: f32,
    /// Where enemies and pickups appear.
    pub spots: Vec<[f32; 3]>,
    #[serde(default)]
    pub props: Vec<Prop>,
    /// Where the event's bell stands.
    #[serde(default)]
    pub bell: Option<[f32; 3]>,
}

/// One actor, by numbers every client already has. A name is literal text.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Prop {
    pub model_id: i32,
    pub name: String,
    pub texture_alias: String,
    /// A colour its model file names, for one drawn grey without it.
    pub tint_alias: String,
    pub position: [f32; 3],
    pub heading: f32,
    pub scale: Option<f32>,
    pub animation: i32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum EventGoal {
    Waves(Waves),
    Collect(Collect),
    Sneak(Sneak),
    Leader(Leader),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waves {
    /// The first field-enemy guid; every place and wave takes the next ones.
    pub guid_base: u64,
    #[serde(default)]
    pub rest_s: u32,
    pub waves: Vec<Wave>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wave {
    pub say: String,
    pub enemies: Vec<Foe>,
}

/// A kind of `enemies.json`, dressed for the event. Its health follows the levels of the players
/// taking part and its hits the lowest of them, so it is a fair fight for whoever comes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Foe {
    pub enemy: String,
    pub name: String,
    pub behaviour: String,
    #[serde(default = "one")]
    pub count: u32,
    /// More of them for each helper after the first.
    #[serde(default)]
    pub count_per_player: f32,
    /// Times the kind's own health and hit.
    #[serde(default = "whole")]
    pub health: f32,
    #[serde(default = "whole")]
    pub hit: f32,
    /// This much more health for each helper after the first; it grows during the fight too.
    #[serde(default)]
    pub health_per_player: f32,
    /// Noise beside it (an emote, chat, a boombox) takes this share of its health for one player,
    /// so a player who does not fight helps too. A player counts once every `CHEER_MS`.
    #[serde(default)]
    pub cheer: f32,
    /// Set: a hit does nothing, and its player reads this, at most every `HINT_MS`.
    #[serde(default)]
    pub only_noise: Option<String>,
    #[serde(default)]
    pub scale: Option<f32>,
    #[serde(default)]
    pub model_id: Option<i32>,
    #[serde(default = "aggro")]
    pub aggro_range: f32,
    #[serde(default = "leash")]
    pub leash_radius: f32,
    #[serde(default)]
    pub power_up_table: Option<String>,
}

fn one() -> u32 {
    1
}
fn whole() -> f32 {
    1.0
}
fn aggro() -> f32 {
    25.0
}
fn leash() -> f32 {
    50.0
}

/// Walk over them to pick them up.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collect {
    pub looks: Vec<Prop>,
    /// What one counts as on the boards and goals.
    pub token: String,
    pub live: u32,
    #[serde(default)]
    pub live_per_player: f32,
    pub reach_m: f32,
    /// Seconds until the next one appears elsewhere.
    #[serde(default)]
    pub again_s: u32,
    pub target: u32,
    #[serde(default)]
    pub target_per_player: f32,
    /// An effect (composite effect id) where one is picked up.
    #[serde(default)]
    pub effect: i32,
}

/// Creep to the prize while the watcher sleeps, freeze while he looks, and carry it out.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sneak {
    /// The watcher stands on the place's position.
    pub watcher: Prop,
    pub token: String,
    /// The prize is within this of the watcher; beyond `home_m` it is safe.
    pub reach_m: f32,
    pub home_m: f32,
    pub asleep_ms: [u64; 2],
    pub stir_ms: u64,
    pub awake_ms: u64,
    /// Moving more than this while he looks is being seen.
    pub move_m: f32,
    pub asleep: Mood,
    pub stir: Mood,
    pub awake: Mood,
    /// To a player: they have the prize, were seen, or brought it home.
    pub got: String,
    pub seen: String,
    pub home: String,
    pub target: u32,
    #[serde(default)]
    pub target_per_player: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mood {
    pub animation: i32,
    pub say: Vec<String>,
}

/// The leader calls an emote; whoever does it in time scores one. Quick chat is enough, so a
/// player who may not type takes part. With `lots`, every home lot and party plays along: the calls
/// are not heard there, so any of the emotes scores one for each call.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leader {
    pub leader: Prop,
    pub calls: Vec<Call>,
    pub every_s: u32,
    pub answer_s: u32,
    #[serde(default)]
    pub lots: bool,
    pub well_done: String,
    pub target: u32,
    #[serde(default)]
    pub target_per_player: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub say: String,
    /// The quick-chat emotes that answer it.
    pub phrase_ids: Vec<u32>,
    #[serde(default)]
    pub animation: i32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reward {
    /// What the Claim window calls it.
    pub name: String,
    #[serde(default)]
    pub coins: u32,
    /// `[item id, count]`, items every client has.
    pub items: Vec<(i32, u32)>,
}

/// Something a player did that boards and goals may count.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Deed {
    Defeat,
    Gather,
    Craft,
    Minigame,
    Dungeon,
    Emote,
    PetTrick,
    /// A pickup of an event; `token` names it.
    Pickup,
    /// An event finished as a helper; `token` is its key.
    Event,
}

/// One counted deed: the kind's own number (enemy, resource, recipe, game, phrase) and how often.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub deed: Deed,
    pub id: u32,
    pub token: String,
    pub count: u32,
}

impl Done {
    pub fn new(deed: Deed, id: u32, count: u32) -> Self {
        Self { deed, id, token: String::new(), count }
    }

    /// What `event` counts as. A kill reports once (`Kill`), never through its other events.
    pub fn of(event: &crate::quest_engine::QuestEvent) -> Option<Self> {
        use crate::quest_engine::QuestEvent as Q;
        Some(match *event {
            Q::Kill { ref fact } => Self::new(Deed::Defeat, fact.kind, 1),
            Q::GatherResource { resource_id, quantity, .. } => Self::new(Deed::Gather, resource_id, quantity),
            Q::CraftRecipe { recipe_id, quantity } => Self::new(Deed::Craft, recipe_id, quantity),
            Q::FinishMinigame { minigame_id } => Self::new(Deed::Minigame, minigame_id, 1),
            Q::CompleteDungeon { encounter_id } => Self::new(Deed::Dungeon, encounter_id, 1),
            Q::PetTrick { trick_id } => Self::new(Deed::PetTrick, trick_id, 1),
            Q::Emote { phrase_id, .. } => Self::new(Deed::Emote, phrase_id, 1),
            _ => return None,
        })
    }
}

/// Which deeds count: the kind, then any of `ids` or `tokens` when given.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    pub deed: Deed,
    #[serde(default)]
    pub ids: Vec<u32>,
    #[serde(default)]
    pub tokens: Vec<String>,
}

impl Counts {
    fn of(&self, done: &Done) -> u32 {
        let fits = self.deed == done.deed
            && (self.ids.is_empty() || self.ids.contains(&done.id))
            && (self.tokens.is_empty() || self.tokens.contains(&done.token));
        if fits { done.count } else { 0 }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub key: String,
    /// "Bring home {target} runaway cupcakes"
    pub text: String,
    pub counts: Vec<Counts>,
    /// The goal for one helper, more for each further one, and never more than `most`: a quiet
    /// realm can reach it too.
    pub target: u32,
    #[serde(default)]
    pub per_helper: u32,
    pub most: u32,
    pub reward: Reward,
}

impl Goal {
    pub fn target_for(&self, helpers: usize) -> u32 {
        let more = u32::try_from(helpers.saturating_sub(1)).unwrap_or(u32::MAX);
        self.target.saturating_add(self.per_helper.saturating_mul(more)).min(self.most)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tasks {
    /// So many of `tasks` each day or week, the same for everyone.
    pub pick: usize,
    pub tasks: Vec<Task>,
}

impl Tasks {
    /// The tasks of period `number`, walking the list so every task gets its turn.
    pub fn of(&self, number: i64) -> impl Iterator<Item = &Task> {
        let count = self.tasks.len();
        let pick = self.pick.min(count);
        let first = number.rem_euclid(count.max(1) as i64) as usize * pick;
        (0..pick).map(move |i| &self.tasks[(first + i) % count])
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub key: String,
    pub text: String,
    pub counts: Vec<Counts>,
    pub target: u32,
    pub reward: Reward,
}

/// A board in the world: click it to read the tasks and goals.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub key: String,
    pub prop: Prop,
}

/// One field enemy an event may show, with its guid and the key that shows it.
#[derive(Clone, Debug)]
pub struct Body<'a> {
    pub guid: u64,
    pub stage: String,
    pub place: usize,
    pub wave: usize,
    pub foe: usize,
    pub row: &'a Foe,
    pub position: [f32; 3],
}

impl Event {
    /// The slot name its bell's starts are remembered under; no rotation key has a slash.
    fn bell_slot(&self) -> String {
        format!("bell/{}", self.key)
    }

    /// What the bell answers while it cannot start the event; `None` when a ring would.
    pub fn bell_waits(&self, slots: &BTreeMap<String, u64>, unix_ms: u64) -> Option<String> {
        let bell = self.bell.as_ref()?;
        let again = slots.get(&self.bell_slot())? + u64::from(bell.every_minutes);
        let minutes = again.checked_sub(unix_ms / 60_000).filter(|left| *left > 0)?;
        Some(fill(&bell.wait, &[("minutes", &minutes)]))
    }

    /// Every body of a `waves` event, always in the same order with the same guids: the
    /// encounter engine loads them hidden, the run shows them.
    pub fn bodies(&self) -> Vec<Body<'_>> {
        let EventGoal::Waves(waves) = &self.goal else {
            return Vec::new();
        };
        let mut guid = waves.guid_base;
        let mut bodies = Vec::new();
        for (place, spots) in self.places.iter().map(|p| &p.spots).enumerate() {
            for (number, wave) in waves.waves.iter().enumerate() {
                let mut spot = number;
                for (foe, row) in wave.enemies.iter().enumerate() {
                    for _ in 0..row.most() {
                        bodies.push(Body {
                            guid,
                            stage: format!("{STAGE_PREFIX}{guid}"),
                            place,
                            wave: number,
                            foe,
                            row,
                            position: spots[spot % spots.len()],
                        });
                        (guid, spot) = (guid + 1, spot + 1);
                    }
                }
            }
        }
        bodies
    }
}

impl Foe {
    fn most(&self) -> u32 {
        if self.count_per_player > 0.0 { MAX_BODIES } else { self.count }
    }

    /// How many appear for so many players.
    pub fn count_for(&self, players: usize) -> u32 {
        grown(self.count, self.count_per_player, players).min(self.most())
    }

    pub fn health_for(&self, players: usize) -> f32 {
        self.health * (1.0 + self.health_per_player * players.saturating_sub(1) as f32)
    }
}

/// `base` for one player and `more` for each further one, rounded down.
fn grown(base: u32, more: f32, players: usize) -> u32 {
    base.saturating_add((more * players.saturating_sub(1) as f32) as u32)
}

/// `{name}` in `text` replaced by its value.
fn fill(text: &str, values: &[(&str, &dyn std::fmt::Display)]) -> String {
    values.iter().fold(text.to_owned(), |line, (name, value)| {
        line.replace(&format!("{{{name}}}"), &value.to_string())
    })
}

impl Content {
    /// The directory's `realm_events.json`; `None` without one.
    pub fn load(directory: &Path) -> io::Result<Option<Self>> {
        let path = directory.join(FILE);
        match std::fs::metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
            Ok(meta) if meta.len() > MAX_BYTES => return Err(invalid("larger than 1 MB")),
            Ok(_) => {}
        }
        let content: Self = serde_json::from_slice(&std::fs::read(path)?).map_err(invalid)?;
        content.check().map_err(invalid)?;
        Ok(Some(content))
    }

    pub fn event(&self, key: &str) -> Option<&Event> {
        self.events.iter().find(|event| event.key == key)
    }

    fn check(&self) -> Result<(), String> {
        let key_ok = |key: &str| {
            (1..=40).contains(&key.len())
                && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        };
        let mut keys = BTreeSet::new();
        let mut unique = |kind: &str, key: &str| match key_ok(key) && keys.insert(format!("{kind}/{key}")) {
            true => Ok(()),
            false => Err(format!("{kind} {key:?}: a key is used once and is a-z, 0-9, _ or -")),
        };
        if self.schema_version != 1 || self.events.len() > 64 {
            return Err("schema_version 1 and at most 64 events".into());
        }
        let mut guids = BTreeMap::new();
        for event in &self.events {
            unique("event", &event.key)?;
            event.check().map_err(|e| format!("event {}: {e}", event.key))?;
            for body in event.bodies() {
                if let Some(other) = guids.insert(body.guid, &event.key) {
                    return Err(format!("event {}: guid {} is taken by {other}", event.key, body.guid));
                }
            }
        }
        for rotation in &self.rotations {
            unique("rotation", &rotation.key)?;
            if rotation.every_minutes == 0 || rotation.events.is_empty() {
                return Err(format!("rotation {}: it needs a slot length and events", rotation.key));
            }
            for key in &rotation.events {
                let event = self.event(key).ok_or(format!("rotation {}: no event {key}", rotation.key))?;
                if event.length_s >= rotation.every_minutes * 60 {
                    return Err(format!("rotation {}: {key} is longer than its slot", rotation.key));
                }
            }
        }
        for goal in self.realm_goals.iter().chain(&self.club_goals) {
            unique("goal", &goal.key)?;
            goal.reward.check()?;
            if goal.target == 0 || goal.most < goal.target || goal.counts.is_empty() {
                return Err(format!("goal {}: it needs counts, a target and `most` above it", goal.key));
            }
        }
        for task in self.daily.tasks.iter().chain(&self.weekly.tasks) {
            unique("task", &task.key)?;
            task.reward.check()?;
            if task.target == 0 || task.counts.is_empty() {
                return Err(format!("task {}: it needs counts and a target", task.key));
            }
        }
        let events = self.events.iter().flat_map(|event| event.try_reward.iter().chain([&event.reward]));
        let goals = self.realm_goals.iter().chain(&self.club_goals).map(|goal| &goal.reward);
        let tasks = self.daily.tasks.iter().chain(&self.weekly.tasks).map(|task| &task.reward);
        for reward in events.chain(goals).chain(tasks) {
            if reward.items.iter().all(|(id, _)| self.once.contains(id)) {
                return Err(format!("reward {:?}: it needs an item that is not in `once`", reward.name));
            }
        }
        for board in &self.boards {
            unique("board", &board.key)?;
            board.prop.check()?;
        }
        Ok(())
    }
}

impl Event {
    fn check(&self) -> Result<(), String> {
        if !(10..=7200).contains(&self.length_s) || self.places.is_empty() || self.title.is_empty() {
            return Err("it needs a title, a place and 10 s to 2 h".into());
        }
        self.reward.check()?;
        self.try_reward.as_ref().map_or(Ok(()), Reward::check)?;
        for place in &self.places {
            let near = |p: &[f32; 3]| p.iter().all(|v| v.is_finite());
            if !(1.0..=500.0).contains(&place.radius) || !near(&place.position) || !place.spots.iter().all(near) {
                return Err(format!("place {}: a radius of 1-500 m and real positions", place.name));
            }
            place.props.iter().try_for_each(Prop::check)?;
            if !place.bell.iter().all(near) {
                return Err(format!("place {}: a real position for its bell", place.name));
            }
        }
        if let Some(bell) = &self.bell {
            bell.prop.check()?;
            if bell.every_minutes == 0 || self.places.iter().all(|p| p.bell.is_none()) {
                return Err("a bell needs every_minutes and a place with a bell spot".into());
            }
        }
        let shown = self.show.iter().flat_map(|show| show.effects.iter().copied());
        if let EventGoal::Collect(collect) = &self.goal {
            crate::endless_effects::warn_parting(&format!("realm event {}", self.key), collect.effect);
        }
        crate::endless_effects::warn_placed(&format!("realm event {}", self.key), shown);
        if self.show.as_ref().is_some_and(|show| !show.effects.is_empty() && show.every_ms < 250) {
            return Err("a show's effects need every_ms of at least 250".into());
        }
        let spots = self.places.iter().all(|p| !p.spots.is_empty());
        let good = match &self.goal {
            EventGoal::Waves(waves) => {
                spots
                    && waves.guid_base > 0
                    && !waves.waves.is_empty()
                    && waves.waves.iter().all(|wave| {
                        !wave.enemies.is_empty()
                            && wave.enemies.iter().all(|foe| {
                                (1..=MAX_BODIES).contains(&foe.count)
                                    && (0.01..=1000.0).contains(&foe.health)
                                    && (0.0..=100.0).contains(&foe.hit)
                                    && (0.0..=1.0).contains(&foe.cheer)
                                    && (foe.only_noise.is_none() || foe.cheer > 0.0)
                                    && (0.0..=24.0).contains(&foe.count_per_player)
                                    && (0.0..=100.0).contains(&foe.health_per_player)
                            })
                    })
            }
            EventGoal::Collect(c) => {
                c.looks.iter().try_for_each(Prop::check)?;
                spots && !c.looks.is_empty() && c.live > 0 && c.target > 0 && c.reach_m > 0.0
            }
            EventGoal::Sneak(s) => {
                s.watcher.check()?;
                let lines = [&s.asleep, &s.stir, &s.awake].iter().all(|mood| !mood.say.is_empty());
                lines && s.reach_m > 0.0 && s.home_m > s.reach_m && s.move_m > 0.0 && s.target > 0
                    && s.asleep_ms[0] >= 500 && s.asleep_ms[1] >= s.asleep_ms[0] && s.awake_ms >= 500
            }
            EventGoal::Leader(l) => {
                l.leader.check()?;
                l.answer_s > 0 && l.every_s >= l.answer_s && l.target > 0
                    && !l.calls.is_empty() && l.calls.iter().all(|call| !call.phrase_ids.is_empty())
            }
        };
        good.then_some(()).ok_or_else(|| "the goal's numbers are out of range".into())
    }
}

impl Prop {
    fn check(&self) -> Result<(), String> {
        let placed = self.position.iter().chain([&self.heading]).all(|v| v.is_finite());
        let sized = self.scale.is_none_or(|s| (0.05..=20.0).contains(&s));
        (self.model_id > 0 && self.name.len() <= 64 && placed && sized)
            .then_some(())
            .ok_or_else(|| format!("actor {:?}: a model, a short name and a real place", self.name))
    }
}

impl Reward {
    /// The gift box shows a gift by its first item, so there is one.
    fn check(&self) -> Result<(), String> {
        let items = (1..=crate::gifts::MAX_GIFT_ITEMS).contains(&self.items.len())
            && self.items.iter().all(|(id, count)| *id > 0 && *count > 0);
        (items && !self.name.is_empty() && self.coins <= crate::gifts::MAX_GIFT_COINS)
            .then_some(())
            .ok_or_else(|| format!("reward {:?}: a name and at least one item", self.name))
    }
}
