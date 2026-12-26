//! Fights as data: waves, objectives, the fight script, the exit door and the knockout limit
//! (combat design sections 10 and 11). Piece P5 (`combat-director`).
//!
//! - `director/fight.rs`: one `fights/<id>.json` file, its checks and its roster;
//! - `director/run.rs`: a fight in progress as a pure state machine;
//! - `director/bind.rs`: the engine side (loading, spawning, goal rows, score, knockouts).
//!
//! Frozen by the combat seam: `begin`, `on_fact`, `tick`, the types below and the hook names
//! `encounter.rs` and `arena.rs` call. A row of `field_battles.json` or the cave that has no
//! fight file runs as before; its run is a `legacy` one that only reports.
use super::brain::Act;
use super::*;

mod bind;
pub mod entrances;
pub mod fight;
pub(crate) mod grexan;
mod rehearsal;
pub mod run;

pub use self::fight::{Catalogue, Fight};
pub use self::run::{Life, Run, ScoreCard};

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub guid: u64,
    pub profile: u32,
    pub level: u8,
}

/// Who starts the fight; the group factor and the shared knockout allowance follow it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Party {
    pub members: Vec<Member>,
}

/// What the engine and the brain tell a run.
#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    /// A signal raised by a behaviour rule (`signal: {name}`). `arrived:<actor>` is the
    /// engine's word that an escorted actor reached the end of its route.
    Named(String),
    Died {
        guid: u64,
        kind: u32,
        tags: Vec<String>,
    },
    Talked {
        guid: u64,
    },
    PlayerDown {
        guid: u64,
    },
    /// A player crossed into a named point or room; `left:<place>` when the last one left,
    /// `exit` at the open exit door.
    Reached {
        place: String,
    },
    Collected {
        pickup: String,
    },
}

/// What a run asks the engine to do on a tick.
#[derive(Clone, Debug, PartialEq)]
pub enum DirectorAct {
    /// Spawn the named wave.
    Wave(String),
    /// One act for one actor of the fight; guid 0 is the fight itself (a line, a drop, a
    /// wake by tag).
    Actor {
        guid: u64,
        act: Act,
    },
    /// Roll a pickup table at each location in a fight's named point list.
    DropPowerUps { table: String, at: String },
    /// Play a one-shot animation, including the model's own timed sound events.
    Animation { slot: usize, id: i32 },
    /// Play once at the actor's position or attach to its skeleton for a body-bound cast.
    Effect { slot: usize, id: i32, attach: bool },
    /// A signal for every actor's rules.
    Signal(String),
    OpenExit,
    Fact(FightFact),
    Win,
    Lose,
}

/// Start a run of `fight` for `party`.
pub fn begin(fight: &Fight, party: &Party) -> Run {
    Run::new(fight, party)
}

/// Something happened; push the acts the fight's script answers with at once and that need
/// no actor (a line, a signal, a wake). Everything else comes out of the next `tick`.
pub fn on_fact(run: &mut Run, fact: &Signal, out: &mut Vec<Act>) {
    run.fact_in(fact, out);
}

/// A live fact can arrive between ticks. Date its wave and queued actions from the
/// event itself, without settling timers ahead of the event (e.g. a lethal hit).
pub(super) fn on_fact_at(run: &mut Run, fact: &Signal, now_ms: u64, out: &mut Vec<Act>) {
    run.now = run.now.max(now_ms);
    on_fact(run, fact, out);
}

/// Advance waves, objectives and timers to `now_ms`.
pub fn tick(run: &mut Run, now_ms: u64, out: &mut Vec<DirectorAct>) {
    run.tick_to(now_ms, out);
}

/// Every fight file of a content directory (`<directory>/fights/*.json`), checked. A
/// directory without the folder has none. Studio's save check and the tests call this; the
/// engine's own load goes through it too.
pub fn load_dir(directory: &Path) -> io::Result<Vec<Fight>> {
    let folder = directory.join("fights");
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    let catalogue = Catalogue::load(directory)?;
    let pacing = super::pacing::PacingTable::load(directory)?;
    let mut paths: Vec<_> = fs::read_dir(&folder)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    if paths.len() > fight::MAX_FIGHTS {
        return Err(invalid("too many fight files"));
    }
    let mut fights: Vec<Fight> = Vec::new();
    for path in paths {
        let fight = load_file(&path, &catalogue, &pacing)?;
        if fights.iter().any(|other| other.id == fight.id) {
            return Err(invalid(&format!("fights/{}.json: duplicate fight id", fight.id)));
        }
        fights.push(fight);
    }
    Ok(fights)
}

fn load_file(path: &Path, catalogue: &Catalogue, pacing: &pacing::PacingTable) -> io::Result<Fight> {
    let name = format!("fights/{}", path.file_name().unwrap_or_default().to_string_lossy());
    if fs::metadata(path)?.len() > fight::MAX_FILE_BYTES {
        return Err(invalid(&format!("{name}: file too large")));
    }
    let fight = Fight::parse_paced(&fs::read(path)?, catalogue, &name, pacing)?;
    if path.file_stem().and_then(|s| s.to_str()) != Some(fight.id.to_string().as_str()) {
        return Err(invalid(&format!("{name}: the file is named after its id")));
    }
    Ok(fight)
}

/// Personal display totals, never an instruction to grant more coins.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct PaidCoins {
    pub(super) piles: u32,
    pub(super) member: u32,
}

impl PaidCoins {
    fn empty(&self) -> bool {
        *self == Self::default()
    }
}

/// What this player's client has been told about the run, so each member of a shared run
/// gets their own goal rows, facts and results.
#[derive(Clone, Debug, Default)]
pub(super) struct Seen {
    pub(super) paid: PaidCoins,
    goals: Vec<(fight::GoalState, u32, u32)>,
    knockouts: u32,
    settings: bool,
}

/// The engine's own slot for the run in progress (session only, like the arena clocks). A
/// shared arena carries it: `enter_arena` copies the arena's slot in, `leave_arena` copies it
/// back, so every member's action runs against the one run.
#[derive(Clone, Debug, Default)]
pub struct RunSlot {
    pub run: Option<Run>,
    /// Signals the fight raised for the actors' rules since the brain last took them.
    pub signals: Vec<String>,
}

/// What of a run is saved with the character (`ActiveEncounter::run_save`), so a relog resumes
/// the fight: `run::Saved` as JSON. A save that does not fit the fight is dropped.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct RunSave {
    // Keep the director's existing save keys at the top level for older builds.
    #[serde(flatten)]
    run: serde_json::Value,
    #[serde(default, skip_serializing_if = "PaidCoins::empty")]
    paid: PaidCoins,
}

/// The engine field `fight_state`: the loaded fights and what this player alone holds of a
/// run (it outlives `reset_session`, and a shared arena never carries it).
#[derive(Clone, Debug, Default)]
pub struct FightState {
    pub(super) fights: Arc<BTreeMap<u32, Arc<Fight>>>,
    pub(super) rehearsal: Option<rehearsal::Rehearsal>,
    pub(super) rehearsal_generation: u64,
    /// Chance drops of the fights that are not `field_battles.json` rows.
    pub(super) drops: Arc<BTreeMap<u32, Vec<battle_drops::BattleDrop>>>,
    /// The placed entrances of `entrances.json` (`director/entrances.rs`).
    pub(super) doors: Arc<entrances::Doors>,
    pub(super) seen: Seen,
    /// When this player went down inside the fight.
    pub(super) down_since: Option<u64>,
    /// Enemies cannot hurt this player before then: they stood up from a knockout (the fight
    /// grace of `combat_rules.json` `revive.fight_grace_ms`).
    pub(super) guarded_until: u64,
    /// When the tick first saw this player's run over with its results card up (the fallback
    /// returns `revive.lost_exit_ms` and `won_exit_ms` count from it).
    pub(super) over_since: Option<u64>,
    /// The results card on screen was opened by script after the client's own Leave
    /// (`EncounterEngine::leave`): its battle ends as that Leave's does.
    pub(super) leave_card: bool,
    /// Session-only lower bound after cancelling a card. A preview never advances the save.
    pub(super) card_instance_floor: i32,
    /// Reconfigure Atlas after a refused Go's 39/7 confirms hub removal.
    pub(super) dismissed_battle: Option<u32>,
    /// Where the player stood when a linked enemy's click opened the waiting card: Go is
    /// measured from here, since the enemy wanders while the card is read.
    pub(super) card_from: Option<[f32; 3]>,
    /// The run as last written to the save.
    pub(super) saved: Option<run::Saved>,
    /// The overworld instance fights' pacing (`instance_pacing.json`, `pacing.rs`).
    pub(super) pacing: Arc<super::pacing::PacingTable>,
    /// A40: coins this player picked up from coin piles this session, before any booster.
    pub(super) pile_coins: u32,
    /// L1212 (A42): this player's own guid, as gameplay names it before each message and tick.
    /// 0 until then, which reads as 1 (`EncounterEngine::solo_guid`).
    pub(super) player_guid: u64,
    /// L1234 (A52): the player's health regeneration (`EncounterEngine::regenerate_health`).
    pub(super) regen: HealthRegen,
}

/// The player's health as the last tick saw it, when it last fell, and when the next
/// regeneration step is due.
#[derive(Clone, Copy, Debug, Default)]
pub struct HealthRegen {
    pub(super) seen: u32,
    pub(super) hit_at: u64,
    pub(super) next_at: u64,
}
