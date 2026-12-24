//! Mining18 (TYPE8) shared match-three engine for the original
//! `game_mining.gfx` movie.
//!
//! Recovered from the frozen client assets (provenance outside Git):
//! - outer `39/<sub>` envelope, `39/14` tab-delimited payloads, `26/12`
//!   `MiniGameFlash` launcher, `39/16` info, `39/17` start, `39/18` game
//!   over, `39/19` removal and `39/47` score rows;
//! - server messages `OnServerReadyMsg`, `OnNextLevelMsg`, `OnBuildMapMsg`,
//!   `OnTileQueueMsg`, `OnRandomQueueMsg`, `OnLevelInitMsg`,
//!   `OnQuotaInitMsg`, `OnQuotaUpdateMsg`, `OnLevelEventMsg`,
//!   `OnPowerupInitMsg`, `OnStopLevel`, `OnGameWonMsg`, `OnGameLostMsg`;
//! - `aMyGrid` shape codes `0` empty, `1` regular random, `2` any random,
//!   `3` blocker, `4` dropzone, negative = specific value, positive =
//!   category with random value;
//! - chain rules: at least three orthogonally adjacent, distinct idle
//!   selectable tiles of one value, `200` wildcards match and adopt the
//!   chain value;
//! - queue discipline 50 minimum / 20 batch / 70 target, random queue
//!   `0..=999`;
//! - quota math: `OnQuotaInitMsg(index,value,quotaTiles,perReward,iconId)`,
//!   collected tiles drop into the bin, clusters are
//!   `floor(collected / perReward)`, a goal completes at
//!   `collected >= quotaTiles`.
//!
//! Reconstructed (explicitly not original): every concrete board layout,
//! quota, spawn percentage, seed, RNG-to-tile mapping, output mapping, the
//! instance-id namespace and the operational caps (board cells, level timer).
//! The original MatchThree server level tables were not recovered; see
//! `notes/Research/Mining Restoration.md`.
//!
//! The engine is data driven: load a `mining.json` content file and drive it
//! with the real client. It owns board, queue, RNG mapping, score, timer,
//! goal progress and the win/loss lifecycle; the caller persists the whole
//! [`Type8State`] before committing replies or any reward transaction.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "mining_lifecycle.rs"]
#[allow(dead_code)] // Mining engine tests include this file without exercising the adapter.
pub mod lifecycle;

pub const TYPE8_GAME_FAMILY: u16 = 39;
pub const MINING_GAME_ID: i32 = 18;
pub const COPPER_MINING_GAME_ID: i32 = 91;

/// L934: the Miner rank a Games window ore row asks. The live rows carried RequirementSets
/// 15-18 (Tin 93, Iron 95, Silver 97, Gold 99), client Requirements 17-20 =
/// `CheckRankLastProfileByType` profile type 9 at rank 5/9/13/17. (R) Type 9 is the Miner's own
/// profile type (the fourth dword of its profile record). Copper 91, Mining Practice 375 and the
/// node game 18 carried none. (R) P-quest-games: a rich vein's row (94, 96, 98, 100) asks its
/// ore's rank; the rich copper vein 92, like Copper 91, asks none.
pub fn rank_floor(game: i32) -> u32 {
    match game {
        93 | 94 => 5,
        95 | 96 => 9,
        97 | 98 => 13,
        99 | 100 => 17,
        _ => 0,
    }
}

/// Last of the original non-Valley ore rows (MiniGameData 100, Rich Gold Mining).
pub const RICH_GOLD_MINING_GAME_ID: i32 = 100;

/// MiniGameData 335 and 336 are the normal and rare valley copper veins.
pub fn is_sunstone_copper(game: i32) -> bool {
    matches!(game, 335 | 336)
}

/// Only the ordinary ore rows have Games-window entries. Rich and Valley rows
/// are node starts; the loaded mining table must also offer the requested board.
pub fn is_ore_row(game: i32) -> bool {
    (COPPER_MINING_GAME_ID..=RICH_GOLD_MINING_GAME_ID).contains(&game) || is_sunstone_copper(game)
}

/// Gateway content file name for the reconstructed Mining18 board.
pub const CONTENT_FILE: &str = "mining.json";
/// ORIGINAL: the opening content binds the accepted Miner job to profile 14.
pub const MINER_PROFILE_ID: i32 = 14;
/// ORIGINAL: client locale ids recovered for the Mining activity.
pub const MINING_NAME_ID: i32 = 7910;
pub const MINING_DESCRIPTION_ID: i32 = 7911;
/// Client icon index carried in the recovered info packet and ore goals.
pub const MINING_ICON_ID: i32 = 909;
pub const SIDE: usize = 14;
/// Bound for `Type8Run::order` in a saved run.
const MAX_TILE_ORDER: u32 = 1 << 30;
pub(crate) const NO_REST: u32 = u32::MAX;
/// (R) The movie takes no input while it lays a board out, 0.13 s a row (`Grid.buildMap`), so
/// input that comes sooner after a resent board was made on the board before it.
pub(crate) const BOARD_LAID_MS: u32 = 1_500;
/// (R) A move with the text of the last one is that packet again if it comes this soon. A second
/// tile takes longer to drop out of the same cell (`GameData.nTIME_TO_GET_OFF_GRID`).
pub(crate) const SAME_PACKET_MS: u32 = 100;
pub const TILE_EMPTY: u16 = 0;
pub const TILE_DROPZONE: u16 = 100;
pub const TILE_WILDCARD: u16 = 200;
pub const TILE_SELECTABLE_START: u16 = 400;
/// ORIGINAL `GameData.TILE_LOCKED`: a locked selectable travels as its value plus
/// `TILE_LOCK_DELTA` (100). A chain through it unlocks it in place (`ServerGrid.doMatch3`).
pub const TILE_LOCKED_START: u16 = 500;
const TILE_LOCK_DELTA: u16 = TILE_LOCKED_START - TILE_SELECTABLE_START;
pub const TILE_COLLECTABLE_START: u16 = 600;
/// Ores are the 600 block and gems the 700 block (`TILE_BONUS`); both fall and are collected.
const TILE_COLLECTABLE_END: u16 = 800;
pub const TILE_BLOCKER: u16 = 800;
/// ORIGINAL: `GameData.TILE_POWERUP`; `900..=949` is the collected range, at
/// `GameData.TILE_POWERUP_PRESSME` (950) the four clickable originals begin
/// (`core/TileGenerator.generate_powerup`).
pub const TILE_POWERUP_START: u16 = 900;
pub const TILE_POWERUP_PRESSME: u16 = 950;
/// ORIGINAL: `TILE_POWERUP_DYNAMITE`, `_WILDTILE`, `_DESTRUCT`, `_SHUFFLE`.
pub const TILE_POWERUP_DYNAMITE: u16 = 950;
pub const TILE_POWERUP_WILDTILE: u16 = 951;
pub const TILE_POWERUP_DESTRUCT: u16 = 952;
pub const TILE_POWERUP_SHUFFLE: u16 = 953;

/// Recovered mining preload asset list (`Assets_005.pack` entry 3842; 129
/// names ending in `game_mining.gfx`), sent in `39/16`.
pub const MINING_PRELOAD_FILE: &str = "MiningAssets.txt";
/// Recovered mining movie (`AssetsW_008.pack` entry 1399; `.lst` srcfilename
/// `.../Minigames/MatchThree/Mining/game_mining.swf`), launched through `26/12`.
pub const MINING_LAUNCH_MOVIE: &str = "game_mining.gfx";

fn default_difficulty() -> i32 {
    1
}

fn first_level() -> u32 {
    1
}

fn default_preload_file() -> String {
    MINING_PRELOAD_FILE.to_string()
}

fn default_launch_movie() -> String {
    MINING_LAUNCH_MOVIE.to_string()
}

/// RECONSTRUCTED: first instance id of the mining namespace (18_000_001).
pub const FIRST_MINING_INSTANCE: i32 = 18_000_001;
const MIN_INSTANCE_ID: i32 = 1_000_000;
const MAX_CONTENT: u64 = 64 * 1024;
const MAX_PAYLOAD: usize = 4096;
const MAX_WALL_MS: u32 = 1_800_000;
const MAX_GOALS: usize = 8;
/// Reconstructed operational bound shared by the content validator and the
/// run validator: one run never holds more than this many board cells.
const MAX_BOARD_CELLS: usize = SIDE * 32;
/// Reconstructed operational bound shared by the content validator and the
/// run validator: the level timer, including chain bonuses, stays under ten
/// minutes.
const MAX_REMAINING_MS: u32 = 600_000;
const QUEUE_MIN: usize = 50;
const QUEUE_BATCH: usize = 20;
const QUEUE_TARGET: usize = QUEUE_MIN + QUEUE_BATCH;
/// Reconstructed bound on one clickable powerup's reach; the original level
/// table supplied the real `power` values and they were not recovered.
const MAX_POWERUP_POWER: u32 = 64;
const MAX_POWERUP_DEFINITIONS: usize = 4;
const RANDOM_MAX_VALUE: u32 = 999;
const CHAIN_SCORE: u32 = 400;
const CHAIN_TILE_SCORE: u32 = 200;
const COLLECTABLE_SCORE: u32 = 500;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8Kind {
    pub value: u16,
    pub category: u16,
    pub icon_id: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8Goal {
    pub index: i32,
    pub value: u16,
    /// Quota in tiles, as sent by `OnQuotaInitMsg`.
    pub quota: u32,
    pub per_reward: u32,
    pub icon_id: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8Output {
    pub value: u16,
    pub definition_id: i32,
    /// Reconstructed grant per completed cluster of `value`.
    pub cluster_quantity: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8BoardSpec {
    pub width: usize,
    pub height: usize,
    /// Flattened original `aMyGrid`, `width * height` row-major entries.
    pub shape: Vec<i32>,
    pub selectable: Vec<u16>,
    pub collectable: Vec<u16>,
    pub tiles: Vec<Type8Kind>,
    pub goals: Vec<Type8Goal>,
    pub outputs: Vec<Type8Output>,
    pub duration_seconds: u32,
    pub seed: u32,
    pub wildcard_percent: u32,
    pub collectable_percent: u32,
    pub blocker_percent: u32,
    pub powerup_percent: u32,
    /// `OnLevelEventMsg 32` meter type; `0` means no mold meter.
    pub meter_id: u32,
    pub reconstructed_rules: bool,
    pub rule_notice: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Type8Phase {
    Offered,
    Launched,
    Connected,
    LevelOffered,
    Playing,
    LevelComplete,
    Won,
    Lost,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8Run {
    pub instance_id: i32,
    pub phase: Type8Phase,
    pub board: Vec<u16>,
    pub idle: Vec<bool>,
    /// When each cell's tile was made, as a rising number. Both `ServerGrid` and
    /// `core/Grid` keep their tiles in one list, append new ones and draw power-up
    /// targets by list index, so a tile keeps its place in it when it falls.
    /// Empty in runs saved before this field: those count as board order.
    #[serde(default)]
    pub order: Vec<u32>,
    /// For a tile still falling, the cell it last rested in: the movie names it by that
    /// cell until it lands (`Tile.getPositionString`). `NO_REST` for a tile that never
    /// rested; without meaning while the cell is idle.
    #[serde(default)]
    pub rest: Vec<u32>,
    #[serde(skip)]
    pub past: PastBoards,
    pub tile_queue: Vec<u16>,
    pub random_queue: Vec<u16>,
    pub rng: u32,
    /// Collected tiles per goal, same order as `Type8BoardSpec::goals`.
    pub collected: Vec<u32>,
    pub score: u32,
    pub remaining_ms: u32,
    pub wall_ms: u32,
    pub paused: bool,
    pub chains: u32,
    pub reshuffles: u32,
    pub end_sent: bool,
    /// The longest chain so far, for the Goals panel.
    #[serde(default)]
    pub best_chain: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8State {
    pub version: u32,
    pub next_instance_id: i32,
    pub completed: u32,
    #[serde(default)]
    pub active: Option<Type8Run>,
}

impl Default for Type8State {
    fn default() -> Self {
        Self {
            version: 1,
            next_instance_id: FIRST_MINING_INSTANCE,
            completed: 0,
            active: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Type8Transaction {
    pub consumes: Vec<(i32, u32)>,
    pub grants: Vec<(i32, u32)>,
}

#[derive(Debug, Default)]
pub struct Type8Outcome {
    pub replies: Vec<Vec<u8>>,
    pub changed: bool,
    pub completed: bool,
    pub transaction: Option<Type8Transaction>,
    /// A win's goal payouts and wheel slot (`minigame_rewards.json`); `None` for a game the table
    /// does not list, which keeps the job's own per-win rate.
    pub payout: Option<Type8Payout>,
}

/// What a won board pays besides its outputs: each met goal's coins and stars, and the wheel slot.
pub type Type8Payout = osfr_tools::minigame::WinPayout;

#[derive(Clone, Debug, Deserialize)]
struct Content {
    schema_version: u32,
    game_id: i32,
    profile_id: i32,
    name_id: i32,
    description_id: i32,
    icon_id: i32,
    /// Difficulty shown on the `39/16` offer (`MiniGameData.txt`). Defaults to the 1 every older
    /// file has always sent.
    #[serde(default = "default_difficulty")]
    difficulty: i32,
    /// Preload asset-list name advertised in `39/16`. Defaults to the
    /// recovered mining list so existing `mining.json` files keep their bytes.
    #[serde(default = "default_preload_file")]
    preload_file: String,
    /// Movie requested through `26/12 MiniGameFlash`. Defaults to the
    /// recovered mining movie.
    #[serde(default = "default_launch_movie")]
    launch_movie: String,
    /// RECONSTRUCTED private authoring surface for the four clickable powerups
    /// (`950..=953`). Kept off `Type8BoardSpec` so the public board API, the
    /// writer bytes and every existing content file stay unchanged; a content
    /// file without this key behaves exactly like the pre-powerup engine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    powerup_definitions: Vec<Type8PowerupDefinition>,
    /// RECONSTRUCTED share (percent) of new selectable tiles that arrive locked
    /// (`GameData.TILE_HAZARD_LOCK`, `ServerTileGenerator.generate_hazard`: a selectable sent as
    /// value + 100, `ServerTile.getNetworkValue`). The level tables held the real chance
    /// (`LD_HAZARD_SPAWN`); 0, the movie's own default, spawns none.
    #[serde(default)]
    locked_percent: u32,
    /// Farming: the bins determine success at expiry, not when to stop playing.
    /// The client level table calls the opposite mode M3LEVEL_STOPATQUOTA.
    #[serde(default)]
    timed_harvest: bool,
    /// T553 (R): further games that share this file's movie, board shape and tuning and differ
    /// only in the produce they ask for (the regional Harvesting games). L100 (R): Mining offers
    /// Copper Mining (client MiniGameData 91, the live Games window row 400) on the copper board
    /// of its own game 18. Empty for every older file.
    #[serde(default)]
    games: Vec<GameVariant>,
    /// The levels after the first, in order. Empty for a one-level game.
    #[serde(default)]
    levels: Vec<LevelVariant>,
    /// The Goals panel. Empty, no panel.
    #[serde(default)]
    objectives: Vec<Objective>,
    /// This content's level, from 1; `next_level` counts it, the file never sets it.
    #[serde(skip, default = "first_level")]
    level: u32,
    spec: Type8BoardSpec,
}

/// What moves a row of the Goals panel. The engine owns every fact.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Counts {
    /// Whole bundles in a bin, by goal index.
    Bin(usize),
    Score,
    /// The longest chain of the run.
    Chain,
    /// Levels cleared.
    Levels,
    /// ponytail: locked tiles are not in the engine, so this row stays at nothing until they are.
    Locked,
}

/// One row of the Goals panel, under the client's own text.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Objective {
    name_id: u32,
    /// `ObjectiveCategoryPrefix*`: 1 Primary, 2 Secondary, 4 Bonus, 5 Elite.
    category: u32,
    counts: Counts,
    target: u32,
}

/// What a later level replaces. The board and every other setting stay the first level's.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelVariant {
    /// This level's own board, on the file's grid.
    #[serde(default)]
    shape: Option<Vec<i32>>,
    selectable: Vec<u16>,
    tiles: Vec<Type8Kind>,
    goals: Vec<Type8Goal>,
    duration_seconds: u32,
}

/// T553: what one extra game of a content file replaces: its client name, description and icon
/// ids and the produce-dependent parts of the board. Everything else comes from the file.
#[derive(Clone, Debug, Deserialize)]
struct GameVariant {
    game_id: i32,
    /// This game's own board, on the file's grid.
    #[serde(default)]
    shape: Option<Vec<i32>>,
    /// This game's own Goals panel.
    #[serde(default)]
    objectives: Vec<Objective>,
    /// This game's own ore and gem, where it has them.
    #[serde(default)]
    collectable: Vec<u16>,
    name_id: i32,
    description_id: i32,
    icon_id: i32,
    /// This game's own difficulty, where the client gives it one.
    #[serde(default)]
    difficulty: Option<i32>,
    /// This game's own locked-tile share, where its Elite goal needs more unlocks than the
    /// file's rate gives (R). Absent keeps the file's `locked_percent`.
    #[serde(default)]
    locked_percent: Option<u32>,
    selectable: Vec<u16>,
    tiles: Vec<Type8Kind>,
    goals: Vec<Type8Goal>,
    outputs: Vec<Type8Output>,
}

/// What a new tile may be beyond the board's own kinds: a clickable powerup or a locked tile.
#[derive(Clone, Copy)]
struct Spawns<'a> {
    powerups: &'a [Type8PowerupDefinition],
    locked_percent: u32,
}

impl Content {
    fn spawns(&self) -> Spawns<'_> {
        Spawns {
            powerups: &self.powerup_definitions,
            locked_percent: self.locked_percent,
        }
    }

    fn chain_seconds(&self, run: &Type8Run, tiles: u32) -> u32 {
        let base = 2 * tiles;
        if !self.timed_harvest {
            return base;
        }
        // GameLevel.CalculateChainTimeBonus: add the per-wave timer adjustment,
        // minimum one second. (R) The progression rows are missing. Estimate the
        // decline from l8soLOZ8TwU (0:30-8:09): 904 tiles, 5:24 added to 2:15.
        let matched: u32 = run.collected.iter().sum();
        base.saturating_sub(5 + matched / 54).max(1)
    }

    /// The content of one extra game: this file's with the variant's rows swapped in.
    fn variant(&self, game: GameVariant) -> io::Result<Self> {
        let mut content = self.clone();
        content.games.clear();
        // A variant is one board: a dig site is not the home hunt's five levels.
        content.levels.clear();
        content.game_id = game.game_id;
        content.name_id = game.name_id;
        content.description_id = game.description_id;
        content.icon_id = game.icon_id;
        content.difficulty = game.difficulty.unwrap_or(content.difficulty);
        content.locked_percent = game.locked_percent.unwrap_or(content.locked_percent);
        if content.locked_percent > 100 {
            return Err(invalid("invalid mining spawn percentage"));
        }
        if let Some(shape) = game.shape {
            content.spec.shape = shape;
        }
        content.objectives = game.objectives;
        if !game.collectable.is_empty() {
            content.spec.collectable = game.collectable;
        }
        content.spec.selectable = game.selectable;
        content.spec.tiles = game.tiles;
        content.spec.goals = game.goals;
        content.spec.outputs = game.outputs;
        // A saved run keeps its goals under every other game's content; its board is checked at
        // load (`Type8Engine::load`).
        if content.spec.goals.len() != self.spec.goals.len() {
            return Err(invalid("game variant changes the goal count"));
        }
        validate_spec(&content.spec)?;
        Ok(content)
    }

    /// The next level's content, if the game has one.
    fn next_level(&self) -> Option<Self> {
        let (level, rest) = self.levels.split_first()?;
        let mut content = self.clone();
        content.levels = rest.to_vec();
        content.level += 1;
        if let Some(shape) = &level.shape {
            content.spec.shape.clone_from(shape);
        }
        content.spec.selectable.clone_from(&level.selectable);
        content.spec.tiles.clone_from(&level.tiles);
        content.spec.goals.clone_from(&level.goals);
        content.spec.duration_seconds = level.duration_seconds;
        Some(content)
    }

    /// Every later level is a valid board. Its goal count is the first level's, so a run saved
    /// on any level still validates against the file's own spec.
    fn validate_levels(&self) -> io::Result<()> {
        // A new level empties the bins, so a bin's goal would complete on every level.
        let bin = |row: &Objective| matches!(row.counts, Counts::Bin(_));
        if !self.levels.is_empty() && self.objectives.iter().any(bin) {
            return Err(invalid("a game with levels cannot have a bin goal"));
        }
        let mut at = self.clone();
        while let Some(level) = at.next_level() {
            if level.spec.goals.len() != self.spec.goals.len() {
                return Err(invalid("a level changes the goal count"));
            }
            validate_spec(&level.spec)?;
            at = level;
        }
        Ok(())
    }
}

/// RECONSTRUCTED per-powerup authoring row. The original table lived in the
/// server `SpawnData` rows (`category 3`) and was never shipped in the movie, so
/// every value here is caller-authored tuning, not recovered balance.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Type8PowerupDefinition {
    /// Tile value; only `950..=953` are currently honoured.
    pub value: u16,
    /// Spawn chance in percent (`SpawnData.GetSpawnChance`).
    #[serde(default)]
    pub spawn_chance: u32,
    /// `SpawnData.GetDuration`; carried to the client through
    /// `OnPowerupInitMsg` and advertised only.
    #[serde(default)]
    pub duration: u32,
    /// `SpawnData.GetPower`; the original cap on tiles an action may touch.
    #[serde(default)]
    pub power: u32,
}

#[derive(Clone, Debug)]
pub struct Type8Engine {
    /// The game the engine is set to: its file's own until [`Self::begin_game`] picks another.
    content: Arc<Content>,
    /// Every game the file offers, the file's own first (T553).
    games: Arc<BTreeMap<i32, Arc<Content>>>,
    /// The file's own game id, which a start with no game named selects.
    home: i32,
    game_id: i32,
    first_instance_id: i32,
    state: Type8State,
    /// `minigame_rewards.json` from the content directory; empty without it.
    rewards: Arc<osfr_tools::minigame::MinigameRewards>,
    /// The player's gender for the wheel's wearable slots, set before a start (0 shows all).
    wearer: i32,
    /// Actual play time across levels, excluding pauses and movie setup, not timer bonuses.
    played_ms: u32,
    /// The last move this board took, as sent, and the run's `wall_ms` then.
    last_move: (Vec<u8>, u32),
    /// The run's `wall_ms` when the movie was last sent a whole board in mid-level.
    resent_at: Option<u32>,
    /// Unsettled quest progress, session-local like the board itself on reconnect.
    pub(crate) banked_bowls: u32,
    /// Locked tiles this run has unlocked. A reconnect drops the run, so it is not saved.
    unlocked: u32,
}

impl Type8Engine {
    pub fn load(
        directory: &Path,
        content_file: &str,
        game_id: i32,
        first_instance_id: i32,
        state: Option<Type8State>,
    ) -> io::Result<Self> {
        Self::load_content(directory, content_file, game_id, first_instance_id)?.restore(state)
    }

    /// The parsed file with nobody's runs, which logins share.
    pub(crate) fn load_content(
        directory: &Path,
        content_file: &str,
        game_id: i32,
        first_instance_id: i32,
    ) -> io::Result<Self> {
        if content_file.is_empty() || content_file.contains(['/', '\\']) {
            return Err(invalid("invalid content file name"));
        }
        let path = directory.join(content_file);
        if fs::metadata(&path)?.len() > MAX_CONTENT {
            return Err(invalid("mining content too large"));
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_CONTENT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_CONTENT {
            return Err(invalid("mining content too large"));
        }
        let content: Content = serde_json::from_slice(&bytes).map_err(invalid)?;
        if content.schema_version != 1 || content.game_id != game_id {
            return Err(invalid("mining content game binding mismatch"));
        }
        validate_asset_name(&content.preload_file, "preload file")?;
        validate_asset_name(&content.launch_movie, "launch movie")?;
        validate_spec(&content.spec)?;
        validate_powerup_definitions(&content)?;
        if content.locked_percent > 100 {
            return Err(invalid("invalid mining spawn percentage"));
        }
        content.validate_levels()?;
        let mut games = BTreeMap::new();
        for game in content.games.clone() {
            if game.game_id == game_id || games.contains_key(&game.game_id) {
                return Err(invalid("duplicate game id in mining content"));
            }
            games.insert(game.game_id, Arc::new(content.variant(game)?));
        }
        let content = Arc::new(content);
        games.insert(game_id, content.clone());
        let rewards = Arc::new(osfr_tools::minigame::MinigameRewards::load(directory)?);
        Ok(Self {
            content,
            games: Arc::new(games),
            home: game_id,
            game_id,
            first_instance_id,
            state: Type8State {
                version: 1,
                next_instance_id: first_instance_id,
                completed: 0,
                active: None,
            },
            rewards,
            wearer: 0,
            played_ms: 0,
            last_move: Default::default(),
            resent_at: None,
            banked_bowls: 0,
            unlocked: 0,
        })
    }

    /// This content with one player's saved runs, checked against it.
    pub(crate) fn restore(mut self, state: Option<Type8State>) -> io::Result<Self> {
        let Some(mut state) = state else {
            return Ok(self);
        };
        // A board saved on another shape cannot go on, and must not stop the character loading.
        // Games and levels each have their own, and a saved run does not say which, so a board
        // that fits none of them goes.
        let shapes = std::iter::once(&self.content.spec.shape)
            .chain(self.games.values().map(|game: &Arc<Content>| &game.spec.shape))
            .chain(self.content.levels.iter().filter_map(|level| level.shape.as_ref()));
        let shapes: Vec<&Vec<i32>> = shapes.collect();
        if (state.active.as_ref())
            .is_some_and(|run| !run.board.is_empty() && !shapes.iter().any(|shape| fits(&run.board, shape)))
        {
            state.active = None;
        }
        Self::validate_state(&state)?;
        if state.next_instance_id < self.first_instance_id
            || state.completed > (state.next_instance_id - self.first_instance_id) as u32
        {
            return Err(invalid("mining state outside its instance namespace"));
        }
        if let Some(run) = &state.active {
            validate_run(run, &self.content.spec)?;
        }
        self.state = state;
        Ok(self)
    }

    /// The player's gender (1 boy, 2 girl), so the next run's wheel shows and lands on what they
    /// can wear. 0 shows every slot.
    pub fn set_wearer(&mut self, gender: i32) {
        self.wearer = gender;
    }

    /// The current game's wheel as this wearer sees it.
    fn wheel(&self) -> Option<osfr_tools::minigame::Wheel> {
        let game = self.rewards.game(self.game_id)?;
        Some(game.wheel.for_wearer(self.wearer)).filter(osfr_tools::minigame::Wheel::shows)
    }

    /// A won run's payout: every met goal's coins and stars (the primary goal is met by the win)
    /// and the wheel slot. `None` when the table does not list the game.
    fn payout(&self, run: &Type8Run, unlocked: u32) -> Option<Type8Payout> {
        let game = self.rewards.game(self.game_id)?;
        let facts = self.facts(run, unlocked);
        let mut payout = Type8Payout::default();
        for (index, reward) in game.goals.iter().enumerate() {
            let met = match (self.content.objectives.get(index), facts.get(index)) {
                (Some(row), _) if row.category == 1 => true,
                (Some(row), Some(fact)) => *fact >= row.target,
                // A row the panel does not show is the win's own (R).
                (None, _) => index == 0,
                (Some(_), None) => false,
            };
            if met {
                payout.coins = payout.coins.saturating_add(reward.coins);
                payout.stars = payout.stars.saturating_add(reward.stars);
            }
        }
        if let Some(prize) = self.wheel().and_then(|wheel| wheel.prize(run.instance_id)) {
            payout.add_prize(&prize);
        }
        Some(payout)
    }

    /// 39/45 for a won run whose game has a wheel.
    fn wheel_packet(&self, run: &Type8Run) -> Option<Vec<u8>> {
        let prize = self.wheel()?.prize(run.instance_id)?;
        Some(osfr_tools::minigame::wheel_land_packet(run.instance_id, self.game_id, &prize))
    }

    pub fn state(&self) -> &Type8State {
        &self.state
    }

    pub fn spec(&self) -> &Type8BoardSpec {
        &self.content.spec
    }

    pub(crate) fn level(&self) -> u32 {
        self.content.level
    }

    pub(crate) fn quota_met(&self) -> bool {
        self.state.active.as_ref().is_some_and(|run| quotas_met(run, self.spec()))
    }

    /// Time actually played, across levels and without setup, pauses or timer bonuses.
    pub fn elapsed_seconds(&self) -> u32 {
        self.played_ms / 1000
    }

    /// Preload asset-list name advertised to the client in `39/16`.
    pub fn preload_file(&self) -> &str {
        &self.content.preload_file
    }

    /// Movie requested through `26/12 MiniGameFlash` for this content.
    pub fn launch_movie(&self) -> &str {
        &self.content.launch_movie
    }

    /// The job profile this content binds; `begin` refuses every other id.
    pub fn profile_id(&self) -> i32 {
        self.content.profile_id
    }

    pub fn active(&self) -> bool {
        self.state.active.is_some()
    }

    /// The game the engine is currently set to (the one a paid run belongs to).
    pub fn game_id(&self) -> i32 {
        self.game_id
    }

    /// T553: every game this file offers and its board, in id order.
    pub fn games(&self) -> impl Iterator<Item = (i32, &Type8BoardSpec)> {
        self.games.iter().map(|(id, content)| (*id, &content.spec))
    }

    /// T553: the board of `game` (`None` is the file's own game); `None` when not offered.
    pub fn spec_for(&self, game: Option<i32>) -> Option<&Type8BoardSpec> {
        Some(&self.games.get(&game.unwrap_or(self.home))?.spec)
    }

    /// T553: [`Self::begin`] on `game` (`None` is the file's own game), set while the engine is
    /// idle. A refusal changes nothing: the switch is made on a copy.
    pub fn begin_game(&mut self, game: Option<i32>, profile: i32) -> io::Result<Type8Outcome> {
        let id = game.unwrap_or(self.home);
        let content = self
            .games
            .get(&id)
            .ok_or_else(|| invalid("game is not offered by this content"))?
            .clone();
        let mut next = self.clone();
        next.content = content;
        next.game_id = id;
        let out = next.begin(profile)?;
        *self = next;
        Ok(out)
    }

    /// Test-only board seeding so a powerup fixture does not depend on the RNG
    /// rolling the exact tile it wants to exercise. Refuses anything the run
    /// validator would reject.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn seed_board(&mut self, cells: &[(usize, usize, u16)]) -> io::Result<()> {
        let Some(run) = self.state.active.as_mut() else {
            return Err(invalid("mining has no active run"));
        };
        if run.phase != Type8Phase::Playing {
            return Err(invalid("mining is not playing"));
        }
        for &(x, y, value) in cells {
            if !in_board(x, y, &self.content.spec) || !valid_value(value) {
                return Err(invalid("invalid mining seed"));
            }
            let i = board_index(&self.content.spec, (x, y));
            run.board[i] = value;
            run.idle[i] = true;
        }
        Ok(())
    }

    /// Test-only random-number-queue seeding so forge/order fixtures can make
    /// the recovered server draw deterministic without a live client.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn seed_random_queue(&mut self, values: &[u16]) -> io::Result<()> {
        let Some(run) = self.state.active.as_mut() else {
            return Err(invalid("mining has no active run"));
        };
        if run.phase != Type8Phase::Playing {
            return Err(invalid("mining is not playing"));
        }
        if values.is_empty() || values.len() > QUEUE_TARGET * 2 {
            return Err(invalid("mining random queue outside its bounds"));
        }
        run.random_queue = values.to_vec();
        Ok(())
    }

    /// Test-only replacement-tile-queue seeding so a fixture can keep its exact
    /// board after the post-action `gravity` pass.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn seed_tile_queue(&mut self, values: &[u16]) -> io::Result<()> {
        let Some(run) = self.state.active.as_mut() else {
            return Err(invalid("mining has no active run"));
        };
        if run.phase != Type8Phase::Playing {
            return Err(invalid("mining is not playing"));
        }
        if values.len() > QUEUE_TARGET * 2 || values.iter().any(|value| !valid_value(*value)) {
            return Err(invalid("invalid mining tile queue seed"));
        }
        run.tile_queue = values.to_vec();
        Ok(())
    }

    /// Test-only view of the recovered future-move rule.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn has_future_move(&self) -> bool {
        match &self.state.active {
            Some(run) => has_move(run, &self.content.spec),
            None => false,
        }
    }

    pub fn validate_state(s: &Type8State) -> io::Result<()> {
        if s.version != 1 || s.next_instance_id < MIN_INSTANCE_ID || s.completed > 1_000_000 {
            return Err(invalid("invalid mining state"));
        }
        if let Some(a) = &s.active {
            if a.instance_id < 1
                || a.instance_id >= s.next_instance_id
                || a.board.len() > MAX_BOARD_CELLS
                || a.idle.len() != a.board.len()
                || (!a.order.is_empty() && a.order.len() != a.board.len())
                || a.order.iter().any(|n| *n > MAX_TILE_ORDER)
                || (!a.rest.is_empty() && a.rest.len() != a.board.len())
                || a.tile_queue.len() > QUEUE_TARGET * 2
                || a.random_queue.len() > QUEUE_TARGET * 2
                || a.rng == 0
                || a.collected.len() > MAX_GOALS
                || a.score > 1_000_000_000
                || a.remaining_ms > MAX_REMAINING_MS
                || a.wall_ms > MAX_WALL_MS
                || a.chains > 100_000
                || a.reshuffles > 1024
                || a.board.iter().any(|v| !valid_value(*v))
                || (a.phase == Type8Phase::Won && s.completed == 0)
                || (a.end_sent && !matches!(a.phase, Type8Phase::Won | Type8Phase::Lost))
            {
                return Err(invalid("invalid mining run"));
            }
        }
        Ok(())
    }

    /// The caller checks the accepted Miner job, proximity and any content
    /// prerequisite before offering a run.
    pub fn begin(&mut self, profile: i32) -> io::Result<Type8Outcome> {
        if profile != self.content.profile_id || self.active() {
            return Err(invalid("mining requires an idle Miner"));
        }
        let id = self.state.next_instance_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| invalid("mining IDs exhausted"))?;
        if id < self.first_instance_id {
            return Err(invalid("mining instance below its namespace"));
        }
        let rng = self.content.spec.seed ^ (id as u32).wrapping_mul(0x9e37_79b9);
        let run = Type8Run {
            instance_id: id,
            phase: Type8Phase::Offered,
            board: Vec::new(),
            idle: Vec::new(),
            order: Vec::new(),
            rest: Vec::new(),
            past: Default::default(),
            tile_queue: Vec::new(),
            random_queue: Vec::new(),
            rng: rng.max(1),
            collected: vec![0; self.content.spec.goals.len()],
            score: 0,
            remaining_ms: self.content.spec.duration_seconds * 1000,
            wall_ms: 0,
            paused: true,
            chains: 0,
            reshuffles: 0,
            end_sent: false,
            best_chain: 0,
        };
        self.state.next_instance_id = next;
        self.state.active = Some(run);
        self.unlocked = 0;
        self.played_ms = 0;
        self.last_move = Default::default();
        self.resent_at = None;
        self.banked_bowls = 0;
        Ok(Type8Outcome {
            replies: vec![self.info_packet(id)],
            changed: true,
            ..Default::default()
        })
    }

    /// Reconnect cannot resume an old client tile queue: drop the run. The
    /// actual native results close is `26/42`, not the `39/7` removal ACK.
    pub fn cancel(&mut self) -> Type8Outcome {
        let Some(run) = self.state.active.take() else {
            return Type8Outcome::default();
        };
        let replies = if run.end_sent {
            Vec::new()
        } else {
            vec![header(19, run.instance_id, self.game_id)]
        };
        self.banked_bowls = 0;
        Type8Outcome {
            replies,
            changed: true,
            ..Default::default()
        }
    }

    /// Elapsed server time in milliseconds. Never client-reported.
    pub fn tick(&mut self, elapsed_ms: u32) -> io::Result<Type8Outcome> {
        let Some(current) = &self.state.active else {
            return Ok(Type8Outcome::default());
        };
        if elapsed_ms == 0 || matches!(current.phase, Type8Phase::Won | Type8Phase::Lost)
            || (current.phase == Type8Phase::LevelComplete && current.wall_ms == MAX_WALL_MS)
        {
            return Ok(Type8Outcome::default());
        }
        let mut next = self.state.clone();
        let Some(run) = next.active.as_mut() else {
            return Ok(Type8Outcome::default());
        };
        run.wall_ms = run.wall_ms.saturating_add(elapsed_ms).min(MAX_WALL_MS);
        let mut out = Type8Outcome {
            changed: true,
            ..Default::default()
        };
        if run.phase == Type8Phase::Playing && !run.paused {
            self.played_ms += elapsed_ms.min(run.remaining_ms);
            run.remaining_ms = run.remaining_ms.saturating_sub(elapsed_ms);
        }
        if run.wall_ms == MAX_WALL_MS || (run.phase == Type8Phase::Playing && run.remaining_ms == 0)
        {
            // The wall guard is not a confirmation of a pending level or an unstarted game.
            if run.phase != Type8Phase::Playing {
                return Ok(self.cancel());
            }
            // (R) Retail's primary goal is the first level (f3ZJ9i5YnaI 2:28). Timing out
            // later keeps that win, but does not count the unfinished level as cleared.
            let timed = self.content.timed_harvest;
            let cleared = self.content.level > 1 || (timed && quotas_met(run, &self.content.spec));
            run.phase = if cleared {
                Type8Phase::LevelComplete
            } else {
                Type8Phase::Lost
            };
            if cleared && !timed {
                let mut last = (*self.content).clone();
                last.levels.clear();
                self.content = Arc::new(last);
            }
            // Whole-movie pause suppresses the native end-stage timers, so a
            // paused loss resumes the movie before StopLevel, and `OnActiveMsg false`,
            // which pauses it too, is never sent.
            if run.paused {
                message(&mut out, run.instance_id, self.game_id, "OnPauseMsg\ttrue")?;
                run.paused = false;
            }
            message(
                &mut out,
                run.instance_id,
                self.game_id,
                &format!("OnStopLevel\t{}\t{cleared}", self.content.level),
            )?;
            if timed && cleared {
                let before = self.panel_facts();
                self.state = next;
                self.report_goals(&before, &mut out);
                return Ok(out);
            }
        }
        self.state = next;
        Ok(out)
    }

    pub fn handle(&mut self, inner: &[u8]) -> io::Result<Type8Outcome> {
        self.handle_elapsed(inner, 0)
    }

    /// Charge the interval since the last committed input or tick. Inert and rejected
    /// packets do not restamp the clock. An expired board stops before a move can save it.
    pub(crate) fn handle_elapsed(&mut self, inner: &[u8], elapsed_ms: u32) -> io::Result<Type8Outcome> {
        if inner.len() < 2 || inner[..2] != TYPE8_GAME_FAMILY.to_le_bytes() {
            return Ok(Type8Outcome::default());
        }
        if inner.len() < 15 {
            return Err(invalid("truncated minigame header"));
        }
        let sub = inner[2];
        if !matches!(sub, 5 | 6 | 7 | 14) {
            return Ok(Type8Outcome::default());
        }
        let msg = if sub == 14 {
            Some(decode_payload(inner)?)
        } else {
            if inner.len() != 15 {
                return Err(invalid("invalid mining request length"));
            }
            None
        };
        let Some(run) = &self.state.active else {
            return Ok(Type8Outcome::default());
        };
        if sub == 7 {
            // Removal ACK; the native results close is 26/42.
            return Ok(Type8Outcome::default());
        }
        if sub == 6 {
            // Shared original Ui.QuitMiniGame serializes the current instance
            // with both sentinels. Ordinary Quit cancels only a pre-win run.
            if matches!(run.phase, Type8Phase::Won | Type8Phase::Lost)
                || read_i32(inner, 3) != run.instance_id
                || read_i32(inner, 7) != -1
                || read_i32(inner, 11) != -1
            {
                return Ok(Type8Outcome::default());
            }
            return Ok(self.cancel());
        }
        let game = read_i32(inner, 11);
        let native_offer_start = sub == 5 && run.phase == Type8Phase::Offered && game == -1;
        let native_payload = sub == 14 && run.phase != Type8Phase::Offered && game == -1;
        if read_i32(inner, 3) != run.instance_id
            || read_i32(inner, 7) != -1
            || (game != self.game_id && !native_offer_start && !native_payload)
        {
            return Ok(Type8Outcome::default());
        }
        if msg == Some("FRServer_GameClose") {
            return Ok(self.cancel());
        }
        let terminal = matches!(run.phase, Type8Phase::Won | Type8Phase::Lost);
        let playing = run.phase == Type8Phase::Playing && !run.paused;
        let wall_left = MAX_WALL_MS - run.wall_ms;
        if elapsed_ms != 0 && !terminal
            && ((wall_left != 0 && elapsed_ms >= wall_left) || (playing && elapsed_ms >= run.remaining_ms))
        {
            return self.tick(elapsed_ms);
        }
        let played = if playing { elapsed_ms } else { 0 };
        let before = self.panel_facts();
        let mut next = self.state.clone();
        let Some(run) = next.active.as_mut() else {
            return Ok(Type8Outcome::default());
        };
        let id = run.instance_id;
        let mut out = Type8Outcome::default();
        let mut advanced = None;
        let mut unlocked = self.unlocked;
        if sub == 5 {
            if run.phase == Type8Phase::Offered {
                // (R) Ahead of 39/17, as `MinigameRuns::start`: the HUD opens on the rows it finds.
                for goal in &self.panel_goals() {
                    out.replies.push(osfr_tools::minigame::goal_row_packet(goal));
                    out.replies.push(osfr_tools::minigame::goal_activate_packet(goal));
                }
                out.replies.push(header(17, id, self.game_id));
                out.replies.push(launch_packet(&self.content.launch_movie));
                run.phase = Type8Phase::Launched;
            }
        } else if let Some(msg) = msg {
            let fields: Vec<_> = msg.split('\t').collect();
            match fields.as_slice() {
                ["OnConnectMsg"] => {
                    if run.phase == Type8Phase::Launched {
                        run.phase = Type8Phase::Connected;
                        message(&mut out, id, self.game_id, "OnServerReadyMsg")?;
                    }
                }
                ["FRServer_Connect"] | ["FRServer_ReadyForGameData"] => {
                    // Wait for the match-three network callback to install and
                    // send OnConnectMsg before ServerReady.
                }
                ["OnStartGameMsg"] | ["OnStartGameMsg", "0"] => {
                    if run.phase == Type8Phase::Connected {
                        run.phase = Type8Phase::LevelOffered;
                        message(&mut out, id, self.game_id, "OnNextLevelMsg\t1\t0\t0")?;
                    }
                }
                ["OnStartLevelMsg"] | ["OnStartLevelMsg", "0"] => {
                    if run.phase == Type8Phase::LevelOffered {
                        run.phase = Type8Phase::Playing;
                        run.paused = false;
                        initialize_board(
                            run,
                            &self.content.spec,
                            &mut out,
                            self.game_id,
                            false,
                            self.content.spawns(),
                        )?;
                        message(
                            &mut out,
                            id,
                            self.game_id,
                            &format!(
                                "OnLevelInitMsg\t{}\t{}\t3",
                                self.content.level, self.content.spec.duration_seconds
                            ),
                        )?;
                        for (index, goal) in self.content.spec.goals.iter().enumerate() {
                            message(
                                &mut out,
                                id,
                                self.game_id,
                                &format!(
                                    "OnQuotaInitMsg\t{index}\t{}\t{}\t{}\t{}",
                                    goal.value, goal.quota, goal.per_reward, goal.icon_id
                                ),
                            )?;
                        }
                        let total: u32 = self.content.spec.goals.iter().map(|g| g.quota).sum();
                        message(
                            &mut out,
                            id,
                            self.game_id,
                            &format!(
                                "OnLevelEventMsg\t32\t{}\t{}",
                                self.content.spec.meter_id, total
                            ),
                        )?;
                        message(&mut out, id, self.game_id, "OnActiveMsg\ttrue")?;
                    }
                }
                ["OnChainMsg", list] => {
                    let chain = coordinates(list)?;
                    if run.phase == Type8Phase::Playing {
                        if run.paused {
                            return Err(invalid("mining is paused"));
                        }
                        let (chain, chain_value) =
                            validate_chain(run, &chain, &self.content.spec)?;
                        let width = self.content.spec.width;
                        // `ServerGrid.doMatch3` adopts the chain color into every wildcard
                        // before the collected tiles are handled, so a wildcard counts as
                        // the chain value too.
                        // A locked tile in the chain only unlocks and stays (`ServerGrid.doMatch3`
                        // and the movie's `Grid.doMatch3`): it neither empties nor fills a bin.
                        let mut collected_values = Vec::with_capacity(chain.len());
                        for &(x, y) in &chain {
                            let value = run.board[y * width + x];
                            if is_locked(value) {
                                run.board[y * width + x] = value - TILE_LOCK_DELTA;
                                unlocked = unlocked.saturating_add(1);
                                continue;
                            }
                            collected_values.push(if value == TILE_WILDCARD {
                                chain_value.unwrap_or(value)
                            } else {
                                value
                            });
                            run.board[y * width + x] = TILE_EMPTY;
                        }
                        run.best_chain = run.best_chain.max(chain.len() as u32);
                        run.chains = run
                            .chains
                            .checked_add(1)
                            .ok_or_else(|| invalid("chain count overflow"))?;
                        if run.chains > 100_000 {
                            return Err(invalid("too many mining chains"));
                        }
                        let score = CHAIN_SCORE + (chain.len() as u32 - 3) * CHAIN_TILE_SCORE;
                        run.score = run
                            .score
                            .checked_add(score)
                            .filter(|s| *s <= 1_000_000_000)
                            .ok_or_else(|| invalid("mining score overflow"))?;
                        message(
                            &mut out,
                            id,
                            self.game_id,
                            &format!("OnLevelEventMsg\t21\t{score}\t0"),
                        )?;
                        let bonus = self.content.chain_seconds(run, chain.len() as u32);
                        let applied = MAX_REMAINING_MS
                            .saturating_sub(run.remaining_ms - played)
                            .min(bonus * 1000)
                            / 1000;
                        run.remaining_ms += applied * 1000;
                        message(
                            &mut out,
                            id,
                            self.game_id,
                            &format!("OnLevelEventMsg\t25\t{applied}\t1"),
                        )?;
                        collect_chain_goals(
                            run,
                            &self.content.spec,
                            &mut out,
                            self.game_id,
                            &collected_values,
                        )?;
                        gravity(
                            run,
                            &self.content.spec,
                            &mut out,
                            self.game_id,
                            self.content.spawns(),
                        )?;
                        run.past.clear();
                        settle_after_collect(run, &self.content, &mut out, self.game_id)?;
                    }
                }
                ["OnActionMsg", index, list] => {
                    // Recovered client->server powerup action (`Grid.as`
                    // 1473/1554/1607/1690, `GameLevel.OnActionMsg` 507-542).
                    // Only the four clickable originals are serviced; the
                    // collected `900..=949` powerups are deferred, so a forged
                    // action for one is unsupported exactly like loot-drop.
                    let index = number(index)?;
                    if run.phase == Type8Phase::Playing {
                        if run.paused {
                            return Err(invalid("mining is paused"));
                        }
                        let index = u16::try_from(index)
                            .map_err(|_| invalid("unsupported mining action"))?;
                        apply_powerup_action(
                            run,
                            &self.content.spec,
                            self.content.spawns(),
                            index,
                            list,
                            &mut out,
                            self.game_id,
                        )?;
                    }
                }
                ["OnIdleMsg", list] => {
                    let points = idle_points(list)?;
                    if run.phase == Type8Phase::Playing {
                        for (x, y) in points {
                            if !in_board(x, y, &self.content.spec) {
                                return Err(invalid("idle outside mining area"));
                            }
                            let width = self.content.spec.width;
                            run.idle[y * width + x] = true;
                        }
                    }
                }
                ["OnVerifyMsg", list] => {
                    let values = number_list(list, 3)?;
                    if run.phase == Type8Phase::Playing {
                        let width = self.content.spec.width;
                        for triple in values.chunks_exact(3) {
                            let (x, y) = (triple[0] as usize, triple[1] as usize);
                            if x >= width || y >= self.content.spec.height {
                                return Err(invalid("mining verification outside map"));
                            }
                            // Zero means "do not check" in the original
                            // ServerGrid.CheckGrid.
                            if triple[2] != 0 && run.board[y * width + x] != triple[2] {
                                // GameLevel.OnVerifyMsg calls StopGame on a mismatched grid.
                                // A desync is not a timed loss and cannot settle any progress.
                                message(&mut out, id, self.game_id, "OnGameStoppedMsg")?;
                                out.replies.extend(self.cancel().replies);
                                out.changed = true;
                                return Ok(out);
                            }
                        }
                    }
                }
                ["OnLevelEventMsg", "50", x, y] => {
                    let (x, y) = (number(x)?, number(y)?);
                    if run.phase == Type8Phase::Playing {
                        if run.paused {
                            return Err(invalid("mining is paused"));
                        }
                        let cell = |n: i64| {
                            usize::try_from(n)
                                .map_err(|_| invalid("mining fall outside the bottom row"))
                        };
                        collect_fall(run, &self.content, &mut out, self.game_id, cell(x)?, cell(y)?)?;
                    }
                }
                ["OnLevelEventMsg", "51", x, y] => {
                    // Convert events are valid on transform-type boards; this
                    // reconstructed board has none.
                    let _ = (number(x)?, number(y)?);
                }
                ["OnLevelEventMsg", "60"] | ["OnLevelEventMsg", "61"] => {
                    // This bounded board only appends queue messages
                    // (reset = -1), so no untrusted ACK mutates the queue.
                }
                ["FRServer_Pause", v] | ["OnPauseMsg", v] => {
                    let paused = boolean(v)?;
                    if run.phase == Type8Phase::Playing && paused != run.paused {
                        run.paused = paused;
                        message(
                            &mut out,
                            id,
                            self.game_id,
                            if paused {
                                "OnPauseMsg\tfalse"
                            } else {
                                "OnPauseMsg\ttrue"
                            },
                        )?;
                    }
                }
                ["OnNextLevelMsg"] if run.phase == Type8Phase::LevelComplete
                    && !self.content.levels.is_empty() =>
                {
                    let level = self.content.next_level();
                    let level = level.ok_or_else(|| invalid("no next level"))?;
                    run.phase = Type8Phase::LevelOffered;
                    run.collected = vec![0; level.spec.goals.len()];
                    run.remaining_ms = level.spec.duration_seconds * 1000;
                    run.paused = true;
                    let text = format!("OnNextLevelMsg\t{}\t0\t0", level.level);
                    message(&mut out, id, self.game_id, &text)?;
                    advanced = Some(Arc::new(level));
                }
                ["OnNextLevelMsg"] => {
                    if run.phase == Type8Phase::LevelComplete {
                        run.phase = Type8Phase::Won;
                        next.completed = next
                            .completed
                            .checked_add(1)
                            .ok_or_else(|| invalid("completion overflow"))?;
                        message(&mut out, id, self.game_id, "OnGameWonMsg")?;
                        out.completed = true;
                        out.transaction = reward_transaction(run, &self.content.spec)?;
                        out.payout = self.payout(run, unlocked);
                    }
                }
                ["FRServer_GameOver"] => {
                    if terminal && !run.end_sent {
                        let won = run.phase == Type8Phase::Won;
                        let mut shown = results(run, won, self.elapsed_seconds(), self.game_id);
                        // The wheel's slot goes out with the results, ahead of 39/19 (C4).
                        if let Some(wheel) = self.wheel_packet(run).filter(|_| won) {
                            shown.insert(shown.len().saturating_sub(1), wheel);
                        }
                        out.replies.extend(shown);
                        run.end_sent = true;
                    }
                }
                ["FRServer_GameWon", score]
                | ["FRServer_GameWon", score, _]
                | ["FRServer_GameLost", score]
                | ["FRServer_GameQuit", score]
                | ["FRServer_ScoreSet", score] => {
                    // Client reports never affect authoritative score, board,
                    // quota progress, output or quantities.
                    let _ = number(score)?;
                    if fields.len() == 3 {
                        let _ = number(fields[2])?;
                    }
                }
                _ => return Err(invalid("unsupported or malformed mining message")),
            }
        }
        out.changed = next != self.state;
        if out.changed && !terminal && let Some(run) = next.active.as_mut() {
            run.wall_ms += elapsed_ms.min(wall_left);
            run.remaining_ms -= played;
        }
        Self::validate_state(&next)?;
        if let Some(run) = &next.active {
            validate_run(run, &self.content.spec)?;
        }
        if let Some(level) = advanced {
            self.content = level;
        }
        if out.changed {
            self.played_ms += played;
        }
        self.state = next;
        self.unlocked = unlocked;
        if out.changed {
            self.report_goals(&before, &mut out);
        }
        Ok(out)
    }

    /// [`Self::handle_elapsed`] for a live movie. The movie has already played a move this board
    /// refuses, so the two boards differ from then on and every later move is refused as well.
    /// The original ends the game there (`GameLevel.OnChainMsg`, `StopGame`); here the movie is
    /// sent this board again, as at a reshuffle: no new tiles, no score, and the clock runs on.
    pub(crate) fn handle_or_resend(&mut self, inner: &[u8], elapsed_ms: u32) -> io::Result<Type8Outcome> {
        let Some(draws) = self.move_draws(inner) else {
            return self.handle_elapsed(inner, elapsed_ms);
        };
        let now = self.state.active.as_ref().map_or(0, |run| run.wall_ms.saturating_add(elapsed_ms));
        let stale = self.resent_at.is_some_and(|at| now.checked_sub(at).is_some_and(|ms| ms < BOARD_LAID_MS));
        if !stale {
            let reshuffles = |engine: &Self| engine.state.active.as_ref().map_or(0, |run| run.reshuffles);
            let before = reshuffles(self);
            let refused = match self.handle_elapsed(inner, elapsed_ms) {
                Ok(out) => {
                    self.last_move = (inner.to_vec(), now);
                    if reshuffles(self) != before {
                        self.resent_at = Some(now);
                    }
                    return Ok(out);
                }
                Err(refused) => refused,
            };
            // The same packet twice over: the movie made the move once and the board has it.
            if self.last_move.0 == inner && now.saturating_sub(self.last_move.1) < SAME_PACKET_MS {
                return Err(refused);
            }
        }
        let before = self.panel_facts();
        let mut next = self.state.clone();
        let Some(run) = next.active.as_mut() else {
            return Ok(Type8Outcome::default());
        };
        let mut out = Type8Outcome { changed: true, ..Default::default() };
        // The movie drew this power-up's targets from its own copy of the random queue.
        for _ in 0..draws {
            action_draw(run, &mut out, self.game_id)?;
        }
        if !stale {
            resend_board(run, &self.content, &mut out, self.game_id)?;
        }
        let played = elapsed_ms.min(run.remaining_ms);
        run.wall_ms = run.wall_ms.saturating_add(elapsed_ms).min(MAX_WALL_MS);
        run.remaining_ms -= played;
        validate_run(run, &self.content.spec)?;
        if !stale {
            self.resent_at = Some(now);
        }
        self.played_ms += played;
        self.state = next;
        self.report_goals(&before, &mut out);
        Ok(out)
    }

    /// For a well-formed chain, power-up or bottom-row fall of the round in play: how many
    /// numbers the movie drew for it. `None` for every other packet.
    fn move_draws(&self, inner: &[u8]) -> Option<usize> {
        let run = self.state.active.as_ref()?;
        if inner.len() < 15 || inner[..2] != TYPE8_GAME_FAMILY.to_le_bytes() || inner[2] != 14
            || run.phase != Type8Phase::Playing || run.paused
            || read_i32(inner, 3) != run.instance_id || read_i32(inner, 7) != -1
            || !(read_i32(inner, 11) == -1 || read_i32(inner, 11) == self.game_id)
        {
            return None;
        }
        let fields: Vec<_> = decode_payload(inner).ok()?.split('\t').collect();
        match fields.as_slice() {
            ["OnChainMsg", list] => coordinates(list).ok().map(|_| 0),
            ["OnActionMsg", index, list] => {
                let index = number(index).ok()?;
                let mut known = self.content.spawns().powerups.iter();
                let power = known.find(|known| i64::from(known.value) == index)?.power as usize;
                // The pressed tile is named first and is not drawn.
                Some((powerup_points(list).ok()?.len() - 1).min(power))
            }
            ["OnLevelEventMsg", "50", x, y] => number(x).and(number(y)).ok().map(|_| 0),
            _ => None,
        }
    }

    /// The Goals panel's rows, numbered from 1.
    fn panel_goals(&self) -> Vec<osfr_tools::minigame::Goal> {
        // Each row shows what it pays (`minigame_rewards.json`, C9).
        let paid = |index: usize| {
            let game = self.rewards.game(self.game_id);
            game.and_then(|game| game.goals.get(index)).copied().unwrap_or_default()
        };
        let goal = |(index, row): (usize, &Objective)| osfr_tools::minigame::Goal {
            id: index as u32 + 1,
            name_id: row.name_id,
            description_id: row.name_id,
            category: row.category,
            bonus: osfr_tools::minigame::bonus_category(row.category),
            stars: i32::try_from(paid(index).stars).unwrap_or(0),
            coins: i32::try_from(paid(index).coins).unwrap_or(0),
            total: if matches!(row.counts, Counts::Bin(_)) { row.target } else { 0 },
            failure_condition: false,
            members_only: false,
        };
        self.content.objectives.iter().enumerate().map(goal).collect()
    }

    /// Where each Goals panel row stands; empty without a run.
    fn panel_facts(&self) -> Vec<u32> {
        match self.state.active.as_ref() {
            Some(run) => self.facts(run, self.unlocked),
            None => Vec::new(),
        }
    }

    /// Where each Goals panel row stands for `run`, with `unlocked` locked tiles opened.
    fn facts(&self, run: &Type8Run, unlocked: u32) -> Vec<u32> {
        let cleared = u32::from(matches!(run.phase, Type8Phase::LevelComplete | Type8Phase::Won)
            && quotas_met(run, &self.content.spec));
        let goals = &self.content.spec.goals;
        let fact = |row: &Objective| match row.counts {
            Counts::Bin(index) => match (goals.get(index), run.collected.get(index)) {
                (Some(goal), Some(count)) => count / goal.per_reward.max(1),
                _ => 0,
            },
            Counts::Score => run.score,
            Counts::Chain => run.best_chain,
            Counts::Levels => self.content.level - 1 + cleared,
            Counts::Locked => unlocked,
        };
        self.content.objectives.iter().map(fact).collect()
    }

    /// The panel's updates for what one message moved: a bin's new count, and a goal just met.
    fn report_goals(&self, before: &[u32], out: &mut Type8Outcome) {
        let after = self.panel_facts();
        if before.is_empty() || after.len() != before.len() {
            return;
        }
        for (index, row) in self.content.objectives.iter().enumerate() {
            let (was, now, id) = (before[index], after[index], index as u32 + 1);
            if now == was {
                continue;
            }
            if matches!(row.counts, Counts::Bin(_)) {
                out.replies.extend(osfr_tools::minigame::goal_progress_packets(id, now.min(row.target)));
            }
            if was < row.target && now >= row.target {
                out.replies.extend(osfr_tools::minigame::goal_done_packets(id));
            }
        }
    }

    fn info_packet(&self, id: i32) -> Vec<u8> {
        let c = &self.content;
        let mut b = header(16, id, self.game_id);
        let job_type = osfr_tools::minigame::offer_job_type(c.profile_id);
        for n in [
            c.name_id,
            c.icon_id,
            c.description_id,
            c.difficulty,
            job_type,
            8,
        ] {
            b.extend(n.to_le_bytes());
        }
        b.push(0);
        // The reward and member bundles stay empty; the preview lists the game's wheel (C4).
        match self.wheel() {
            Some(wheel) => b.extend(wheel.offer_bundles()),
            None => b.extend([0; 207]),
        }
        let goals = self.panel_goals();
        b.extend((goals.len() as i32).to_le_bytes());
        for goal in &goals {
            goal.encode(&mut b);
        }
        b.extend([1; 5]);
        let s = self.content.preload_file.as_bytes();
        b.extend((s.len() as i32).to_le_bytes());
        b.extend(s);
        b.extend(1_i32.to_le_bytes());
        b.push(1);
        b.extend(self.game_id.to_le_bytes());
        b.extend([0; 4]);
        b.extend([0; 8]);
        b
    }
}

/// Reconstructed default Mining18 content: 8x8 playable rectangle inside the
/// movie's 14x14 `aMyGrid` with a dropzone row underneath. Original server
/// level tables, quotas and outputs were not recovered.
pub fn mining_spec() -> Type8BoardSpec {
    let mut shape = vec![0_i32; SIDE * SIDE];
    for y in 3..3 + 8 {
        for x in 3..3 + 8 {
            shape[y * SIDE + x] = 1;
        }
    }
    for x in 3..3 + 8 {
        shape[11 * SIDE + x] = 4;
    }
    Type8BoardSpec {
        width: SIDE,
        height: SIDE,
        shape,
        selectable: vec![401, 402, 403, 404, 405],
        collectable: vec![601, 602],
        tiles: vec![
            Type8Kind {
                value: 401,
                category: 400,
                icon_id: 1,
            },
            Type8Kind {
                value: 402,
                category: 400,
                icon_id: 2,
            },
            Type8Kind {
                value: 403,
                category: 400,
                icon_id: 3,
            },
            Type8Kind {
                value: 404,
                category: 400,
                icon_id: 4,
            },
            Type8Kind {
                value: 405,
                category: 400,
                icon_id: 5,
            },
            Type8Kind {
                value: 601,
                category: 600,
                icon_id: 909,
            },
            Type8Kind {
                value: 602,
                category: 600,
                icon_id: 909,
            },
        ],
        goals: vec![
            Type8Goal {
                index: 0,
                value: 601,
                quota: 6,
                per_reward: 1,
                icon_id: 909,
            },
            Type8Goal {
                index: 1,
                value: 602,
                quota: 6,
                per_reward: 2,
                icon_id: 909,
            },
        ],
        // (R) The original Mining drop table is unknown. Reuse the catalogued
        // ore definition until Mining's intended output mapping is recovered.
        outputs: vec![
            Type8Output {
                value: 601,
                definition_id: 2739,
                cluster_quantity: 1,
            },
            Type8Output {
                value: 602,
                definition_id: 2739,
                cluster_quantity: 2,
            },
        ],
        duration_seconds: 180,
        seed: MINING_GAME_ID as u32,
        wildcard_percent: 5,
        collectable_percent: 40,
        blocker_percent: 0,
        powerup_percent: 0,
        meter_id: 0,
        reconstructed_rules: true,
        rule_notice: "Reconstructed Mining18 rules: board layout, 40% collectable rate, 6+6 quotas, seed, item mapping and Miner XP are local tuning. The envelope, message names, shape codes, chain rules, queue discipline and cluster math are recovered from game_mining.gfx.".into(),
    }
}

/// Write the reconstructed Mining18 content file (`mining.json`).
///
/// Only game 18 is bound: every other TYPE 8 variant still lacks recovered level
/// tables, so this refuses them instead of shipping the mining board under
/// another game id. The written file carries the recovered asset names and the
/// explicit `reconstructed_rules` notice.
pub fn write_content(directory: &Path, game_id: i32) -> io::Result<PathBuf> {
    if game_id != MINING_GAME_ID {
        return Err(invalid("mining content does not support this game id"));
    }
    let content = serde_json::json!({
        "schema_version": 1,
        "game_id": MINING_GAME_ID,
        "profile_id": MINER_PROFILE_ID,
        "name_id": MINING_NAME_ID,
        "description_id": MINING_DESCRIPTION_ID,
        "icon_id": MINING_ICON_ID,
        "preload_file": MINING_PRELOAD_FILE,
        "launch_movie": MINING_LAUNCH_MOVIE,
        "spec": mining_spec(),
    });
    let path = directory.join(CONTENT_FILE);
    fs::write(&path, serde_json::to_vec(&content).map_err(invalid)?)?;
    Ok(path)
}

/// Reconstructed clickable-powerup authoring guard. Refuses every configuration
/// the engine cannot service yet so no content can spawn an inert powerup:
/// `900..=949` collected powerups are explicitly deferred, and the four
/// clickable values need an authored `power` inside the operational bound.
fn validate_powerup_definitions(content: &Content) -> io::Result<()> {
    let spec = &content.spec;
    if spec.powerup_percent > 100 {
        return Err(invalid("invalid mining spawn percentage"));
    }
    if content.powerup_definitions.is_empty() {
        return if spec.powerup_percent == 0 {
            Ok(())
        } else {
            Err(invalid("mining powerup spawn chance needs definitions"))
        };
    }
    if content.powerup_definitions.len() > MAX_POWERUP_DEFINITIONS {
        return Err(invalid("too many mining powerup definitions"));
    }
    for definition in &content.powerup_definitions {
        if (TILE_POWERUP_START..TILE_POWERUP_PRESSME).contains(&definition.value) {
            return Err(invalid(
                "collected mining powerups 900..=949 are not implemented",
            ));
        }
        if !(TILE_POWERUP_PRESSME..=TILE_POWERUP_SHUFFLE).contains(&definition.value) {
            return Err(invalid("invalid mining powerup value"));
        }
        if definition.power == 0 || definition.power > MAX_POWERUP_POWER {
            return Err(invalid("invalid mining powerup power"));
        }
        if definition.spawn_chance > 100 || definition.duration > MAX_REMAINING_MS / 1000 {
            return Err(invalid("invalid mining powerup tuning"));
        }
    }
    let mut values: Vec<u16> = content
        .powerup_definitions
        .iter()
        .map(|definition| definition.value)
        .collect();
    values.sort_unstable();
    values.dedup();
    if values.len() != content.powerup_definitions.len() {
        return Err(invalid("duplicate mining powerup value"));
    }
    if spec.powerup_percent > 0
        && !content
            .powerup_definitions
            .iter()
            .any(|definition| definition.spawn_chance > 0)
    {
        return Err(invalid(
            "mining powerup spawn chance needs a weighted value",
        ));
    }
    Ok(())
}

fn validate_spec(spec: &Type8BoardSpec) -> io::Result<()> {
    if spec.width < 6
        || spec.height < 6
        || spec.width > 32
        || spec.height > 32
        || spec.width * spec.height > MAX_BOARD_CELLS
        || spec.shape.len() != spec.width * spec.height
    {
        return Err(invalid("invalid mining board dimensions"));
    }
    if spec.selectable.is_empty()
        || spec.selectable.len() > 16
        || spec
            .selectable
            .iter()
            .any(|v| !(TILE_SELECTABLE_START..TILE_SELECTABLE_START + 100).contains(v))
        || spec.collectable.len() > 16
        || spec
            .collectable
            .iter()
            .any(|v| !(TILE_COLLECTABLE_START..TILE_COLLECTABLE_END).contains(v))
    {
        return Err(invalid("invalid mining tile kinds"));
    }
    // A goal may sit on either spawn family: Mining18's baskets are 600-block
    // collectables (`HandleCollectableTile`), while the farming boards' produce
    // baskets are 400-block selectables (`HandleSelectableTile`). The recovered
    // client names them with `LookupString(sGAME + "Value" + value)`, so the
    // emitting content owns choosing a value that resolves.
    if spec.goals.len() > MAX_GOALS
        || spec.goals.iter().any(|g| {
            !(spec.selectable.contains(&g.value) || spec.collectable.contains(&g.value))
                || g.per_reward == 0
                || g.quota % g.per_reward != 0
        })
    {
        return Err(invalid("invalid mining goals"));
    }
    if spec.outputs.len() > 16
        || spec.outputs.iter().any(|o| {
            // Every proposed output must be tied to a goal of the same tile
            // value; an orphaned output would silently lose its grant.
            !(spec.selectable.contains(&o.value) || spec.collectable.contains(&o.value))
                || !spec.goals.iter().any(|g| g.value == o.value)
                || o.cluster_quantity == 0
                || o.definition_id == 0
        })
    {
        return Err(invalid("invalid mining outputs"));
    }
    if spec.duration_seconds == 0
        || spec.duration_seconds > MAX_REMAINING_MS / 1000
        || spec.seed == 0
    {
        return Err(invalid("invalid mining level timing"));
    }
    for percent in [
        spec.wildcard_percent,
        spec.collectable_percent,
        spec.blocker_percent,
        spec.powerup_percent,
    ] {
        if percent > 100 {
            return Err(invalid("invalid mining spawn percentage"));
        }
    }
    for code in &spec.shape {
        let code = *code;
        // Recovered `ServerGrid.buildMap` grammar, restricted to the shapes
        // this engine can actually execute: `0..=4` markers, a positive
        // category code with an available pool (`floor(v/100)*100` is 400 or
        // 600), or a negated specific value the board validator accepts.
        let valid = match code {
            0..=4 => true,
            100..=699 => matches!(code / 100 * 100, 400 | 600),
            -1002..=-100 => valid_value((-code) as u16),
            _ => false,
        };
        if !valid {
            return Err(invalid("invalid mining shape code"));
        }
    }
    // A shaped board is any set of unbroken columns, each ending on a dropzone. Row and column 0
    // stay empty: the client's fall loops (`Grid.checkFalls`) never visit them.
    let (mut left, mut right, mut top, mut bottom) = (usize::MAX, 0, usize::MAX, 0);
    let mut columns = 0;
    for x in 0..spec.width {
        let Some((first, last)) = column_span(spec, x) else {
            continue;
        };
        if x == 0 || first == 0 {
            return Err(invalid("mining board border: row and column 0 stay empty"));
        }
        if (first..=last).any(|y| !in_board(x, y, spec)) {
            return Err(invalid("mining column has a gap"));
        }
        if last + 1 >= spec.height || spec.shape[(last + 1) * spec.width + x] != 4 {
            return Err(invalid("mining column has no dropzone"));
        }
        columns += 1;
        (left, right) = (left.min(x), right.max(x));
        (top, bottom) = (top.min(first), bottom.max(last));
    }
    if columns == 0 {
        return Err(invalid("mining board has no playable tiles"));
    }
    if right - left + 1 < 6 || bottom - top + 1 < 6 {
        return Err(invalid("mining playable area too small"));
    }
    if spec.shape.iter().filter(|code| **code == 4).count() != columns {
        return Err(invalid("mining dropzone outside the playable area"));
    }
    Ok(())
}

fn validate_run(run: &Type8Run, spec: &Type8BoardSpec) -> io::Result<()> {
    let beyond_start = matches!(
        run.phase,
        Type8Phase::Playing | Type8Phase::LevelComplete | Type8Phase::Won | Type8Phase::Lost
    );
    if beyond_start && run.board.is_empty() {
        return Err(invalid("mining run without a board"));
    }
    if !run.board.is_empty() {
        if run.board.len() != spec.width * spec.height || run.idle.len() != run.board.len() {
            return Err(invalid("mining board size mismatch"));
        }
    }
    for v in &run.board {
        if !valid_value(*v) {
            return Err(invalid("mining board value out of range"));
        }
    }
    if run.collected.len() != spec.goals.len() {
        return Err(invalid("mining collected vector mismatch"));
    }
    if run.collected.iter().any(|c| *c > 1_000_000) {
        return Err(invalid("mining collected overflow"));
    }
    Ok(())
}

fn valid_value(v: u16) -> bool {
    v == TILE_EMPTY
        || v == TILE_DROPZONE
        || v == TILE_WILDCARD
        || (TILE_SELECTABLE_START..TILE_SELECTABLE_START + 100).contains(&v)
        || is_locked(v)
        || (TILE_COLLECTABLE_START..TILE_COLLECTABLE_END).contains(&v)
        || v == TILE_BLOCKER
        || (900..=953).contains(&v)
}

fn initialize_board(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    out: &mut Type8Outcome,
    game_id: i32,
    reshuffle: bool,
    spawns: Spawns<'_>,
) -> io::Result<()> {
    if reshuffle {
        run.reshuffles += 1;
        if run.reshuffles > 1024 {
            return Err(invalid("too many mining reshuffles"));
        }
        message(out, run.instance_id, game_id, "OnLevelEventMsg\t11\t1")?;
    }
    run.board = vec![TILE_EMPTY; spec.width * spec.height];
    run.tile_queue.clear();
    for y in 0..spec.height {
        for x in 0..spec.width {
            let code = spec.shape[y * spec.width + x];
            let value = match code {
                0 => TILE_EMPTY,
                // `1` is TILE_BUILDREGULAR: the original regular randomizer
                // excludes collectables (ServerTileGenerator.as 107-110, 126-137).
                1 => random_tile(run, spec, false, spawns)?,
                2 => random_tile(run, spec, true, spawns)?,
                3 => TILE_BLOCKER,
                4 => TILE_DROPZONE,
                code if code < 0 => (-code) as u16,
                code => category_tile(run, spec, (code / 100 * 100) as u16)?,
            };
            run.board[y * spec.width + x] = value;
        }
    }
    while run.tile_queue.len() < QUEUE_TARGET {
        let value = random_tile(run, spec, true, spawns)?;
        run.tile_queue.push(value);
    }
    if !reshuffle {
        for kind in &spec.tiles {
            // The recovered server sends `category + type` as the value and the
            // per-kind `type` as the second field (`core/ServerTileGenerator.as`
            // `SendTileInfo(400 + GetType(), GetType())`). The client resolves it
            // as `"SelectableTile" + type` / `aCollectableNames[type * 2]`, so
            // sending the category instead left every regular tile on the
            // combined clip's default frame (native run 121834, frames
            // 003562-003568). Refuse content whose value sits below its category
            // rather than wrapping.
            let index = kind
                .value
                .checked_sub(kind.category)
                .ok_or_else(|| invalid("mining tile value below its category"))?;
            message(
                out,
                run.instance_id,
                game_id,
                &format!("OnTileInfoMsg\t{}\t{}", kind.value, index),
            )?;
        }
        // Recovered original: one `OnPowerupInitMsg value, duration, power` per
        // authored spawn row, emitted at level start (GameLevel.as 120-128,
        // ServerNetwork 60-63). Ascending value keeps the order deterministic.
        let mut definitions = spawns.powerups.to_vec();
        definitions.sort_by_key(|definition| definition.value);
        for definition in &definitions {
            message(
                out,
                run.instance_id,
                game_id,
                &format!(
                    "OnPowerupInitMsg\t{}\t{}\t{}",
                    definition.value, definition.duration, definition.power
                ),
            )?;
        }
        run.random_queue.clear();
        while run.random_queue.len() < QUEUE_TARGET {
            let value = (rng(run) % (RANDOM_MAX_VALUE + 1)) as u16;
            run.random_queue.push(value);
        }
    }
    send_board(run, spec, out, game_id)?;
    if !reshuffle {
        message(
            out,
            run.instance_id,
            game_id,
            &format!("OnRandomQueueMsg\t{}", csv(&run.random_queue)),
        )?;
    }
    Ok(())
}

/// The movie lays out this board, every tile at rest, and takes over the tile queue.
fn send_board(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    run.idle = vec![true; run.board.len()];
    run.rest = vec![NO_REST; run.board.len()];
    run.past.clear();
    // `buildMap` appends row by row, which is the board order.
    run.order = (0..run.board.len() as u32).collect();
    message(
        out,
        run.instance_id,
        game_id,
        &format!("OnTileQueueMsg\t-1\t{}", csv(&run.board)),
    )?;
    message(
        out,
        run.instance_id,
        game_id,
        &format!(
            "OnBuildMapMsg\t{}\t{}\t{}",
            spec.width,
            spec.height,
            csv_i32(&spec.shape)
        ),
    )?;
    message(
        out,
        run.instance_id,
        game_id,
        &format!("OnTileQueueMsg\t-1\t{}", csv(&run.tile_queue)),
    )
}

fn category_tile(run: &mut Type8Run, spec: &Type8BoardSpec, category: u16) -> io::Result<u16> {
    let pool: Vec<u16> = match category {
        400 => spec.selectable.clone(),
        600 => spec.collectable.clone(),
        _ => return Err(invalid("unsupported mining category")),
    };
    if pool.is_empty() {
        return Err(invalid("empty mining tile pool"));
    }
    let pick = rng(run) as usize % pool.len();
    Ok(pool[pick])
}

/// Weighted clickable-powerup pick over the authored private definitions.
/// Returns `None` when no definition carries weight, which keeps a
/// `powerup_percent = 0` content byte- and draw-identical to the old engine.
fn weighted_powerup(
    run: &mut Type8Run,
    definitions: &[Type8PowerupDefinition],
) -> Option<Type8PowerupDefinition> {
    let total: u32 = definitions
        .iter()
        .map(|definition| definition.spawn_chance)
        .sum();
    if total == 0 {
        return None;
    }
    let mut roll = rng(run) % total;
    for definition in definitions {
        if roll < definition.spawn_chance {
            return Some(definition.clone());
        }
        roll -= definition.spawn_chance;
    }
    // Unreachable: `roll < total` always lands in a weighted definition.
    definitions.last().cloned()
}

fn random_tile(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    allow_collectable: bool,
    spawns: Spawns<'_>,
) -> io::Result<u16> {
    // `powerup_percent = 0` (the shipped default and every existing content
    // file) takes the original branch below and draws exactly as before.
    if spec.powerup_percent > 0 {
        if let Some(definition) = weighted_powerup(run, spawns.powerups) {
            if rng(run) % 100 < spec.powerup_percent {
                return Ok(definition.value);
            }
        }
    }
    // `ServerTileGenerator.generate_hazard`: a hazard is a selectable that arrives locked.
    if spawns.locked_percent > 0 && rng(run) % 100 < spawns.locked_percent {
        return Ok(category_tile(run, spec, 400)? + TILE_LOCK_DELTA);
    }
    let roll = rng(run) % 100;
    if spec.wildcard_percent > 0 && roll < spec.wildcard_percent {
        return Ok(TILE_WILDCARD);
    }
    if allow_collectable
        && spec.collectable_percent > 0
        && roll < spec.wildcard_percent + spec.collectable_percent
    {
        return category_tile(run, spec, 600);
    }
    category_tile(run, spec, 400)
}

/// A run saved without `order` starts from board order (R).
fn ensure_order(run: &mut Type8Run) {
    if run.order.len() != run.board.len() {
        run.order = (0..run.board.len() as u32).collect();
    }
    if run.rest.len() != run.board.len() {
        run.rest = vec![NO_REST; run.board.len()];
    }
}

/// The tile in this cell is new: it goes to the end of the original's list.
fn append_tile(run: &mut Type8Run, cell: usize) {
    if run.order.iter().any(|n| *n >= MAX_TILE_ORDER) {
        // Only the sequence matters, so a very long run is counted again from 0.
        let mut cells: Vec<usize> = (0..run.order.len()).collect();
        cells.sort_by_key(|&i| run.order[i]);
        for (n, i) in cells.into_iter().enumerate() {
            run.order[i] = n as u32;
        }
    }
    let last = run.order.iter().max().copied().unwrap_or(0);
    run.order[cell] = last + 1;
    run.rest[cell] = NO_REST;
    run.past.new_tile(cell);
}

/// `ServerGrid.doWildTiles`: the tile leaves the list and a wildcard, not idle
/// yet, is appended in its cell.
fn make_wildcard(run: &mut Type8Run, cell: usize) {
    run.board[cell] = TILE_WILDCARD;
    run.idle[cell] = false;
    append_tile(run, cell);
}

fn gravity(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    out: &mut Type8Outcome,
    game_id: i32,
    spawns: Spawns<'_>,
) -> io::Result<()> {
    ensure_order(run);
    run.past.keep(run.board.len());
    // AS2 scans columns right-to-left and holes bottom-to-top; the earliest
    // queued replacement ends lowest among the new top rows of that column.
    // Each column runs from its own first tile, which is where `Grid.checkFalls`
    // spawns: a shaped board's columns start and end on different rows.
    for x in (0..spec.width).rev() {
        let Some((top, bottom)) = column_span(spec, x) else {
            continue;
        };
        let mut target = bottom + 1;
        for y in (top..=bottom).rev() {
            let i = y * spec.width + x;
            let value = run.board[i];
            if value == TILE_EMPTY || value == TILE_BLOCKER {
                continue;
            }
            target -= 1;
            if target != y {
                run.board[target * spec.width + x] = value;
                run.board[i] = TILE_EMPTY;
                run.rest[target * spec.width + x] = if run.idle[i] { i as u32 } else { run.rest[i] };
                run.idle[target * spec.width + x] = false;
                run.past.fall(i, target * spec.width + x);
                run.order.swap(target * spec.width + x, i);
            }
        }
        while target > top {
            target -= 1;
            let value = *run
                .tile_queue
                .first()
                .ok_or_else(|| invalid("mining tile queue empty"))?;
            run.tile_queue.remove(0);
            run.board[target * spec.width + x] = value;
            run.idle[target * spec.width + x] = false;
            append_tile(run, target * spec.width + x);
            if run.tile_queue.len() < QUEUE_MIN {
                let mut add = Vec::new();
                for _ in 0..QUEUE_BATCH {
                    add.push(random_tile(run, spec, true, spawns)?);
                }
                run.tile_queue.extend(&add);
                message(
                    out,
                    run.instance_id,
                    game_id,
                    &format!("OnTileQueueMsg\t-1\t{}", csv(&add)),
                )?;
            }
        }
    }
    Ok(())
}

fn collect_fall(
    run: &mut Type8Run,
    content: &Content,
    out: &mut Type8Outcome,
    game_id: i32,
    x: usize,
    y: usize,
) -> io::Result<()> {
    let spec = &content.spec;
    if !in_board(x, y, spec) || column_span(spec, x).map(|(_, bottom)| bottom) != Some(y) {
        return Err(invalid("mining fall outside the bottom row"));
    }
    let value = run.board[y * spec.width + x];
    if (TILE_POWERUP_START..TILE_POWERUP_PRESSME).contains(&value) {
        // Recovered original: the three collected powerups are fall types
        // (`ServerGrid.isInFallType` defaults to 600..949), reach
        // `FallOffBottom`/`HandlePowerupTile` and are removed. Their timers and
        // score multipliers stay deferred, so no effect is applied yet.
        return Ok(());
    }
    if (TILE_POWERUP_PRESSME..).contains(&value) && value <= TILE_POWERUP_SHUFFLE {
        // Clickable powerups sit above the fall default; a native client should
        // never report one, so treat it as untrusted rather than inventing an
        // effect for it.
        return Err(invalid("mining clickable powerup cannot fall"));
    }
    // A selectable at the bottom still needs a validated chain, even if it has a bin.
    if !spec.collectable.contains(&value) {
        return Err(invalid("mining fall is not a collectable"));
    }
    let goal_index = spec
        .goals
        .iter()
        .position(|g| g.value == value)
        .ok_or_else(|| invalid("mining fall is not a goal collectable"))?;
    run.board[y * spec.width + x] = TILE_EMPTY;
    run.collected[goal_index] = run.collected[goal_index]
        .checked_add(1)
        .ok_or_else(|| invalid("mining collected overflow"))?;
    let goal = spec.goals[goal_index].clone();
    run.score = run
        .score
        .checked_add(COLLECTABLE_SCORE)
        .filter(|s| *s <= 1_000_000_000)
        .ok_or_else(|| invalid("mining score overflow"))?;
    message(
        out,
        run.instance_id,
        game_id,
        &format!(
            "OnQuotaUpdateMsg\t{goal_index}\t{}\t{}\t{}",
            run.collected[goal_index], goal.quota, goal.per_reward
        ),
    )?;
    message(
        out,
        run.instance_id,
        game_id,
        &format!("OnLevelEventMsg\t21\t{COLLECTABLE_SCORE}\t3"),
    )?;
    gravity(run, spec, out, game_id, content.spawns())?;
    settle_after_collect(run, content, out, game_id)
}

/// ORIGINAL `GameLevel.HandleCollected` through `HandleSelectableTile`: every
/// tile of an accepted chain feeds the bin whose quota value matches, so a
/// selectable-valued goal (the farming produce baskets) advances on the chain
/// itself. Mining18's 600-block goals never match a 400-block chain value, so
/// those stay fall-only. The original selectable handler adds no per-tile
/// score — only the chain score above.
fn collect_chain_goals(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    out: &mut Type8Outcome,
    game_id: i32,
    collected_values: &[u16],
) -> io::Result<()> {
    for value in collected_values {
        let Some((goal_index, goal)) = spec
            .goals
            .iter()
            .enumerate()
            .find(|(_, goal)| goal.value == *value)
        else {
            continue;
        };
        run.collected[goal_index] = run.collected[goal_index]
            .checked_add(1)
            .ok_or_else(|| invalid("mining collected overflow"))?;
        message(
            out,
            run.instance_id,
            game_id,
            &format!(
                "OnQuotaUpdateMsg\t{goal_index}\t{}\t{}\t{}",
                run.collected[goal_index], goal.quota, goal.per_reward
            ),
        )?;
    }
    Ok(())
}

/// Lays the movie's board out anew as this one, for a movie whose board has parted from it.
fn resend_board(
    run: &mut Type8Run,
    content: &Content,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let spec = &content.spec;
    let reshuffles = run.reshuffles;
    ensure_order(run);
    // Ore on the bottom row is on its way out, but the movie drops it only as it lands there:
    // laid out at rest it would stay for ever. So it is collected first.
    while let Some((x, y)) = (0..spec.width).find_map(|x| {
        let (_, y) = column_span(spec, x)?;
        let value = run.board[board_index(spec, (x, y))];
        let falls = spec.collectable.contains(&value) && spec.goals.iter().any(|g| g.value == value);
        falls.then_some((x, y))
    }) {
        collect_fall(run, content, out, game_id, x, y)?;
        // The level is over, or a dead board was just replaced, which sends the new one.
        if run.phase != Type8Phase::Playing || run.reshuffles != reshuffles {
            return Ok(());
        }
    }
    message(out, run.instance_id, game_id, "OnLevelEventMsg\t11\t1")?;
    send_board(run, spec, out, game_id)
}

fn quotas_met(run: &Type8Run, spec: &Type8BoardSpec) -> bool {
    spec.goals.iter().any(|g| g.quota > 0)
        && spec.goals.iter().zip(&run.collected).all(|(g, &n)| n >= g.quota)
}

/// The original Queensfields run is still playable with all five goals checked
/// at 7:26 (l8soLOZ8TwU). Even a full basket needs a reshuffle on a dead board.
fn settle_after_collect(
    run: &mut Type8Run,
    content: &Content,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let spec = &content.spec;
    if !content.timed_harvest && quotas_met(run, spec) {
        run.phase = Type8Phase::LevelComplete;
        message(out, run.instance_id, game_id, &format!("OnStopLevel\t{}\ttrue", content.level))?;
    } else if !has_move(run, spec) {
        initialize_board(run, spec, out, game_id, true, content.spawns())?;
    }
    Ok(())
}

/// Fail-closed reward proposal. An output without a matching goal is an error
/// (never a silent drop), and a zero bundle count for one goal no longer
/// discards the grants of the other goals.
fn reward_transaction(
    run: &Type8Run,
    spec: &Type8BoardSpec,
) -> io::Result<Option<Type8Transaction>> {
    if spec.outputs.is_empty() {
        return Ok(None);
    }
    let mut grants = Vec::new();
    for output in &spec.outputs {
        let Some((goal_index, goal)) = spec
            .goals
            .iter()
            .enumerate()
            .find(|(_, goal)| goal.value == output.value)
        else {
            // `validate_spec` refuses this at load; keep the runtime path
            // closed rather than dropping every grant.
            return Err(invalid("mining output has no matching goal"));
        };
        let clusters = run.collected[goal_index] / goal.per_reward;
        let quantity = clusters
            .checked_mul(output.cluster_quantity)
            .ok_or_else(|| invalid("mining grant overflow"))?;
        if quantity > 0 {
            grants.push((output.definition_id, quantity));
        }
    }
    if grants.is_empty() {
        return Ok(None);
    }
    Ok(Some(Type8Transaction {
        consumes: Vec::new(),
        grants,
    }))
}

/// Where each tile stood on the boards since the last chain or power-up, by the cell it is in now.
/// The movie joins two tiles only while they are neighbours, and a held tile can fall and land
/// before the finger lets go. Not saved: after a restart such a chain is refused and answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PastBoards(Vec<Vec<u32>>);

impl PastBoards {
    /// (R) More falls than one held chain sees.
    const MOST: usize = 16;

    /// The tiles of this board are about to fall.
    pub(crate) fn keep(&mut self, cells: usize) {
        if self.0.len() == Self::MOST {
            self.0.remove(0);
        }
        self.0.push((0..cells as u32).collect());
    }

    pub(crate) fn fall(&mut self, from: usize, to: usize) {
        self.0.iter_mut().for_each(|board| board[to] = board[from]);
    }

    pub(crate) fn new_tile(&mut self, cell: usize) {
        self.0.iter_mut().for_each(|board| board[cell] = NO_REST);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Whether the tiles in these cells are neighbours, or were on one of the boards before.
    pub(crate) fn beside(&self, a: (usize, usize), b: (usize, usize), width: usize) -> bool {
        let near = |a: usize, b: usize| (a % width).abs_diff(b % width) + (a / width).abs_diff(b / width) == 1;
        let (a, b) = (a.1 * width + a.0, b.1 * width + b.0);
        near(a, b)
            || self.0.iter().any(|board| {
                let (a, b) = (board[a], board[b]);
                a != NO_REST && b != NO_REST && near(a as usize, b as usize)
            })
    }
}

/// The tiles a chain can mean by these names, as the cells they stand in now, on a board `width`
/// wide; empty if a name has no tile. A tile already in the player's chain can fall before the
/// finger lets go, and the movie sends it with the cell it fell from. A held tile let go in
/// mid-fall keeps that name for good, so the next tile to rest there has the same one: then the
/// resting tile comes first and the other is in a later reading.
pub(crate) fn readings(
    idle: &[bool],
    rest: &[u32],
    width: usize,
    names: &[(usize, usize)],
) -> Vec<Vec<(usize, usize)>> {
    /// (R) Four doubled names in one chain; each doubles the work.
    const MOST: usize = 16;
    let mut all = vec![Vec::with_capacity(names.len())];
    for &at in names {
        let named = at.1 * width + at.0;
        let fallen = (named + width..idle.len())
            .step_by(width)
            .find(|&cell| !idle[cell] && rest.get(cell) == Some(&(named as u32)))
            .map(|cell| (at.0, cell / width));
        let (first, other) = if idle[named] { (Some(at), fallen) } else { (fallen, None) };
        let Some(first) = first else { return Vec::new() };
        let mut others = other.filter(|_| all.len() < MOST).map_or_else(Vec::new, |_| all.clone());
        all.iter_mut().for_each(|cells| cells.push(first));
        others.iter_mut().for_each(|cells| cells.extend(other));
        all.append(&mut others);
    }
    all
}

/// The cells of the chain's tiles on this board, and the value they match as.
fn validate_chain(
    run: &Type8Run,
    points: &[(usize, usize)],
    spec: &Type8BoardSpec,
) -> io::Result<(Vec<(usize, usize)>, Option<u16>)> {
    if points.len() < 3 {
        return Err(invalid("mining chain needs at least 3 tiles"));
    }
    if points.iter().any(|&(x, y)| !in_board(x, y, spec)) {
        return Err(invalid("mining chain outside board or repeated tile"));
    }
    let mut refused = None;
    for cells in readings(&run.idle, &run.rest, spec.width, points) {
        match chain_value(run, &cells, spec) {
            Ok(value) => return Ok((cells, value)),
            Err(why) => refused = refused.or(Some(why)),
        }
    }
    Err(refused.unwrap_or_else(|| invalid("mining chain tile is not idle")))
}

/// The value these tiles match as, if they are a chain.
fn chain_value(run: &Type8Run, cells: &[(usize, usize)], spec: &Type8BoardSpec) -> io::Result<Option<u16>> {
    let mut seen = HashSet::new();
    let mut value: Option<u16> = None;
    let mut previous = None;
    for &cell in cells {
        if previous.is_some_and(|last| !run.past.beside(last, cell, spec.width)) {
            return Err(invalid("mining chain is not orthogonal"));
        }
        if !seen.insert(cell) {
            return Err(invalid("mining chain outside board or repeated tile"));
        }
        previous = Some(cell);
        let v = unlocked_value(run.board[board_index(spec, cell)]);
        if v == TILE_WILDCARD {
            continue;
        }
        if !(TILE_SELECTABLE_START..TILE_SELECTABLE_START + 100).contains(&v) {
            return Err(invalid("mining chain tile is not selectable"));
        }
        if value.is_some_and(|old| old != v) {
            return Err(invalid("mining chain colors differ"));
        }
        value = Some(v);
    }
    // The chain's matching value (wildcards adopt it in `doMatch3`); `None` for a
    // chain made only of wildcards.
    Ok(value)
}

/// Applies one clickable-powerup action. The four effects mirror the originals
/// Applies one clickable-powerup action with the recovered selection ownership:
/// the server draws targets from `aRandomNumberQueue` and requires the client's
/// list to name exactly those tiles in order. `StartWildTiles` (ServerGrid
/// 988-1046), `StartDestruction` (1102-1165), `StartShuffle` (1166-1249) and
/// `StartShatter` (889-955) are the references; the press arm in
/// `Grid.PowerupPressed` (390-419) sends the pressed tile first.
fn apply_powerup_action(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    spawns: Spawns<'_>,
    index: u16,
    list: &str,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let Some(definition) = spawns
        .powerups
        .iter()
        .find(|definition| definition.value == index)
    else {
        return Err(invalid("unsupported mining action"));
    };
    let points = powerup_points(list)?;
    let power = definition.power as usize;
    ensure_order(run);
    if points.len() > power {
        return Err(invalid("mining action exceeds its power"));
    }
    let pressed = points[0];
    if !in_board(pressed.0, pressed.1, spec)
        || run.board[board_index(spec, pressed)] != index
        || !run.idle[board_index(spec, pressed)]
    {
        return Err(invalid("mining action does not match the pressed tile"));
    }
    match index {
        TILE_POWERUP_DYNAMITE => shatter(run, spec, &points, power, out, game_id)?,
        TILE_POWERUP_WILDTILE => wild_tiles(run, spec, &points, power, out, game_id)?,
        TILE_POWERUP_DESTRUCT => destruction(run, spec, &points, power, out, game_id)?,
        TILE_POWERUP_SHUFFLE => shuffle_tiles(run, spec, &points, power, out, game_id)?,
        _ => return Err(invalid("unsupported mining action")),
    }
    gravity(run, spec, out, game_id, spawns)?;
    // Pressing one lets go of every held tile (`Grid.PowerupPressed`).
    run.past.clear();
    if !has_move(run, spec) {
        initialize_board(run, spec, out, game_id, true, spawns)?;
    }
    Ok(())
}

/// ORIGINAL `ServerGrid.StartWildTiles` (988-1046): `nPower` draws from the idle
/// selectable pool, each verified against the client's list, then turned into a
/// `200` wildcard in place.
fn wild_tiles(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    points: &[(usize, usize)],
    power: usize,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let mut tiles = init_random_tiles(run, spec, is_selectable);
    // The pressed tile turns into a wildcard first (`doWildTiles`, 1035-1046)
    // and is popped out of the array, so it is never redrawn.
    make_wildcard(run, board_index(spec, points[0]));
    tiles.retain(|tile| *tile != points[0]);
    // The original loops the full `_nPower`, stopping early only when the array is
    // exhausted (1011-1031). The client list must name every implied tile, and a
    // pool shorter than `power` shortens the implied count.
    let expected = power.min(tiles.len() + 1);
    if points.len() != expected {
        return Err(invalid("mining action tile count does not match the spawn"));
    }
    for &(x, y) in points.iter().skip(1) {
        let Some(picked) = get_random_tile(run, out, game_id, &mut tiles)? else {
            break;
        };
        if picked != (x, y) || !run.idle[board_index(spec, (x, y))] {
            return Err(invalid("mining action tile mismatch"));
        }
        make_wildcard(run, board_index(spec, (x, y)));
    }
    Ok(())
}

/// ORIGINAL `ServerGrid.StartDestruction` (1102-1165): the same draw-and-verify
/// contract over idle selectables plus blockers, each removed in place.
fn destruction(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    points: &[(usize, usize)],
    power: usize,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let mut tiles = init_random_tiles(run, spec, |value| {
        is_selectable(value) || value == TILE_BLOCKER
    });
    // `StartDestruction` fills the pool with the selectables
    // (`InitRandomTileArray`), then appends the blockers (`RandomTileAddTiles`).
    tiles.sort_by_key(|&at| run.board[board_index(spec, at)] == TILE_BLOCKER);
    // `StartDestruction` 1102-1165 draws the pressed tile first and then loops
    // `_nPower` over the remaining idle selectables/blockers, stopping early only
    // when the pool is exhausted; the implied count must therefore be supplied.
    if power == 0 {
        return Err(invalid("mining action exceeds its power"));
    }
    run.board[board_index(spec, points[0])] = TILE_EMPTY;
    tiles.retain(|tile| *tile != points[0]);
    let expected = power.min(tiles.len() + 1);
    if points.len() != expected {
        return Err(invalid("mining action tile count does not match the spawn"));
    }
    for &(x, y) in points.iter().skip(1) {
        let Some(picked) = get_random_tile(run, out, game_id, &mut tiles)? else {
            break;
        };
        if picked != (x, y) || !run.idle[board_index(spec, (x, y))] {
            return Err(invalid("mining action tile mismatch"));
        }
        run.board[board_index(spec, (x, y))] = TILE_EMPTY;
    }
    Ok(())
}

/// ORIGINAL `ServerGrid.StartShuffle` (1166-1249): `doWildTiles` turns the
/// pressed tile into a wildcard and pops it out of the client list, `power - 1`
/// draws rotate the remaining tiles' values, and the pressed wildcard stays put.
fn shuffle_tiles(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    points: &[(usize, usize)],
    power: usize,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let mut candidates = init_random_tiles(run, spec, |value| {
        value >= TILE_WILDCARD && value != TILE_BLOCKER && value != TILE_DROPZONE
    });
    // Recovered `StartShuffle` 1166-1249: `doWildTiles(PRESSED)` first, then the
    // pressed coordinate is shifted out of the client list and `_nPower` drops by
    // one, so the rotation never includes it and a powerup can never be recycled.
    // `InitRandomTileArray(IDLE)` also excludes the freshly appeared wildcard.
    candidates.retain(|tile| *tile != points[0]);
    make_wildcard(run, board_index(spec, points[0]));
    if power == 0 {
        return Err(invalid("mining action exceeds its power"));
    }
    let cap = (power - 1).min(candidates.len());
    // The original shifts the pressed coordinate out of the list and loops the
    // reduced power over the drawn pool (1166-1217), so a forged short list
    // cannot pass and a short pool cannot demand missing coordinates.
    if points.len() != cap + 1 {
        return Err(invalid("mining action tile count does not match the spawn"));
    }
    let mut placements: Vec<(usize, usize)> = Vec::new();
    for &(x, y) in points.iter().skip(1) {
        let Some(picked) = get_random_tile(run, out, game_id, &mut candidates)? else {
            break;
        };
        if picked != (x, y) || !run.idle[board_index(spec, (x, y))] {
            return Err(invalid("mining action tile mismatch"));
        }
        placements.push((x, y));
    }
    let n = placements.len();
    // Snapshot the drawn values before any write; the pressed tile stays a
    // wildcard and is never part of the rotation.
    let drawn_values: Vec<u16> = placements
        .iter()
        .map(|&position| run.board[board_index(spec, position)])
        .collect();
    // The tiles themselves move, so each takes its place in the list along.
    let drawn_order: Vec<u32> = placements
        .iter()
        .map(|&position| run.order[board_index(spec, position)])
        .collect();
    // The walk compares `getValue()`, which leaves the lock out.
    let matching: Vec<u16> = drawn_values.iter().copied().map(unlocked_value).collect();
    let destinations = shuffle_placements(&matching, &placements);
    for index in 0..n {
        // The mover of index `i` is the tile drawn at `(i + n - 1) % n`, which
        // the recovered list parks for slot `i`.
        let mover = drawn_values[(index + n - 1) % n];
        run.board[board_index(spec, destinations[index])] = mover;
        // `setState(sSTATE_APPEAR)`: not a target again before the client says it rests.
        run.idle[board_index(spec, destinations[index])] = false;
        run.rest[board_index(spec, destinations[index])] = NO_REST;
        run.order[board_index(spec, destinations[index])] = drawn_order[(index + n - 1) % n];
    }
    Ok(())
}

/// ORIGINAL `ServerGrid.StartShatter` (889-955) plus `ShatterAddNeighbors`
/// (956-987). The pressed tile is entry 0 and is never drawn; every later entry
/// is a draw from the two-level BFS pool (`aShatterArray1`, then a refill from
/// `aShatterArray2`), where each confirmed tile contributes its four idle
/// selectable/wildcard/blocker neighbours in the original down/up/right/left
/// order (`ShatterAddNeighbors` 956-966: `_loc5_`, `_loc4_`, `_loc3_`, `_loc6_`).
fn shatter(
    run: &mut Type8Run,
    spec: &Type8BoardSpec,
    points: &[(usize, usize)],
    power: usize,
    out: &mut Type8Outcome,
    game_id: i32,
) -> io::Result<()> {
    let mut array1: Vec<(usize, usize)> = Vec::new();
    let mut array2: Vec<(usize, usize)> = Vec::new();
    let mut current = points[0];
    // The original loops `_loc4_` (the authored power) and stops early only when
    // both shatter arrays are exhausted (889-948), so a forged short list cannot
    // skip the implied tiles.
    let expected = power.max(1);
    let mut exploded = 0;
    while exploded < expected {
        if exploded != 0 {
            if array1.is_empty() {
                array1 = array2.clone();
                array2.clear();
            }
            let Some(picked) = get_random_tile(run, out, game_id, &mut array1)? else {
                break;
            };
            let Some(&expected_point) = points.get(exploded) else {
                return Err(invalid("mining action list is shorter than the spawn"));
            };
            if picked != expected_point {
                return Err(invalid("mining action tile mismatch"));
            }
            current = picked;
        }
        if !run.idle[board_index(spec, current)] {
            return Err(invalid("mining action tile not idle"));
        }
        run.board[board_index(spec, current)] = TILE_EMPTY;
        // Recovered `ShatterAddNeighbors` order: down, up, right, left.
        for offset in [(0, 1isize), (0, -1), (1, 0), (-1, 0)] {
            let Some(next) = neighbour(current.0, current.1, offset, spec) else {
                continue;
            };
            let value = run.board[board_index(spec, next)];
            let eligible = is_selectable(value) || value == TILE_WILDCARD || value == TILE_BLOCKER;
            if run.idle[board_index(spec, next)] && eligible && !array2.contains(&next) {
                array2.push(next);
            }
        }
        exploded += 1;
    }
    Ok(())
}

fn is_selectable(value: u16) -> bool {
    (TILE_SELECTABLE_START..TILE_SELECTABLE_START + 100).contains(&unlocked_value(value))
}

/// A locked selectable (`500..=599`).
fn is_locked(value: u16) -> bool {
    (TILE_LOCKED_START..TILE_LOCKED_START + 100).contains(&value)
}

/// The value a tile matches as: a locked tile matches its own selectable value
/// (`ServerTile.getValue`; only the network value carries the lock).
fn unlocked_value(value: u16) -> u16 {
    if is_locked(value) { value - TILE_LOCK_DELTA } else { value }
}

fn board_index(spec: &Type8BoardSpec, position: (usize, usize)) -> usize {
    position.1 * spec.width + position.0
}

/// Direct port of the `StartShuffle` placement walk (`ServerGrid.as` 1213-1245).
///
/// `drawn_values[i]` is the value carried by the tile drawn at index `i`, and
/// `positions[i]` is that tile's coordinate (`_loc6_[i]`, `_loc4_.getPosition()`
/// at 1213). The tile drawn at index `i` is parked for slot `(i + 1) % n`
/// (`_loc13_[(_loc2_ + 1) % _loc7_] = _loc4_`, 1214), so the second loop moves
/// the tile drawn at `(i + n - 1) % n` onto the slot it settles at.
///
/// The inner walk (1228-1242) reads positions from the *mutable* destination
/// list while reading values from the *static* grid, and when the destination
/// already carries the mover's value it advances and folds the skipped
/// destination back onto the current one (`_loc6_[_loc2_ + _loc5_] = _loc6_[_loc2_]`,
/// 1240). Running past the rotated count reverts to the current slot (1234-1237).
///
/// The returned vector is the destination for the mover of index `i`.
#[allow(dead_code)]
pub fn shuffle_placements(
    drawn_values: &[u16],
    positions: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let n = drawn_values.len();
    let Some(&first) = positions.first().filter(|_| n > 0) else {
        return Vec::new();
    };
    let mut destinations = vec![first; n];
    // `aCurrentGrid` is only refreshed after the loop (`updateCurrentGridArray`,
    // 1247), so slot values always come from the drawn snapshot.
    let grid_value = |at: (usize, usize)| -> Option<u16> {
        positions
            .iter()
            .position(|position| *position == at)
            .map(|index| drawn_values[index])
    };
    let mut slots = positions.to_vec();
    for index in 0..n {
        let value = drawn_values[(index + n - 1) % n];
        let mut destination = slots[index];
        let mut look = 0usize;
        let mut destination_value = grid_value(destination).unwrap_or(value);
        while destination_value == value && index + look < n {
            look += 1;
            if index + look >= n {
                break;
            }
            destination = slots[index + look];
            destination_value = grid_value(destination).unwrap_or(value);
        }
        if index + look >= n {
            destination = slots[index];
        } else if look != 0 {
            slots[index + look] = slots[index];
        }
        destinations[index] = destination;
    }
    destinations
}

/// The recovered client and server share one random queue, so the client's
/// action list must name exactly the tiles the server accepts, in order and
/// A future move exists when the board holds a three-tile path `validate_chain` would accept:
/// three distinct, orthogonally connected cells that are each selectable (`400..=499`) or a
/// wildcard (`200`), with every non-wildcard value equal and wildcards bridging. Any accepted
/// chain of three or more tiles contains such a path, so enumerating each cell as the centre with
/// two distinct orthogonal neighbours (six pairs) is exhaustive and needs no flood fill.
///
/// Idle flags are deliberately ignored: this is the post-chain "can the player still move" check
/// that drives the reshuffle, not a statement about tiles currently animating. The previous flood
/// treated every neighbour of a wildcard as a match (including goal collectables and mixed
/// colours), which reported a move on native run 143211 where the client had none.
fn has_move(run: &Type8Run, spec: &Type8BoardSpec) -> bool {
    const NEIGHBOURS: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    const PAIRS: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    for y in 0..spec.height {
        for x in 0..spec.width {
            // Recovered `ServerGrid.HasMove()` 203-207: a clickable powerup is a
            // legal move on its own, so a board holding one is never declared
            // dead. The rule holds only while such a tile is on the board.
            let value = run.board[y * spec.width + x];
            if (TILE_POWERUP_PRESSME..=TILE_POWERUP_SHUFFLE).contains(&value) {
                return true;
            }
            for (first, second) in PAIRS {
                let Some(one) = neighbour(x, y, NEIGHBOURS[first], spec) else {
                    continue;
                };
                let Some(other) = neighbour(x, y, NEIGHBOURS[second], spec) else {
                    continue;
                };
                let values = [
                    run.board[y * spec.width + x],
                    run.board[one.1 * spec.width + one.0],
                    run.board[other.1 * spec.width + other.0],
                ];
                if chain_values_match(values) {
                    return true;
                }
            }
        }
    }
    false
}

/// Step one orthogonal offset from `(x, y)`, or `None` outside the playable bounds.
fn neighbour(
    x: usize,
    y: usize,
    offset: (isize, isize),
    spec: &Type8BoardSpec,
) -> Option<(usize, usize)> {
    let next_x = x as isize + offset.0;
    let next_y = y as isize + offset.1;
    if next_x < 0 || next_y < 0 {
        return None;
    }
    let (next_x, next_y) = (next_x as usize, next_y as usize);
    in_board(next_x, next_y, spec).then_some((next_x, next_y))
}

/// `validate_chain`'s value rule for one three-cell path: every cell is a selectable tile or a
/// wildcard, and all non-wildcard values are equal. A pure-wildcard path is legal.
fn chain_values_match(values: [u16; 3]) -> bool {
    let mut colour = None;
    for value in values.map(unlocked_value) {
        if value == TILE_WILDCARD {
            continue;
        }
        if !(TILE_SELECTABLE_START..TILE_SELECTABLE_START + 100).contains(&value) {
            return false;
        }
        match colour {
            None => colour = Some(value),
            Some(old) if old != value => return false,
            Some(_) => {}
        }
    }
    true
}

/// A cell a tile can stand on: inside the grid and in the board's shape.
fn in_board(x: usize, y: usize, spec: &Type8BoardSpec) -> bool {
    x < spec.width && y < spec.height && holds_tile(spec.shape[y * spec.width + x])
}

fn holds_tile(code: i32) -> bool {
    !matches!(code, 0 | 4)
}

/// A board is on this shape: no dropzone off it, and nothing stands outside it.
fn fits(board: &[u16], shape: &[i32]) -> bool {
    board.len() == shape.len()
        && (board.iter().zip(shape)).all(|(tile, code)| {
            (*tile != TILE_DROPZONE || *code == 4) && (*code != 0 || *tile == TILE_EMPTY)
        })
}

/// The first and last row of column `x` that hold tiles. `validate_spec` keeps them unbroken.
fn column_span(spec: &Type8BoardSpec, x: usize) -> Option<(usize, usize)> {
    let mut rows = (0..spec.height).filter(|&y| in_board(x, y, spec));
    let top = rows.next()?;
    Some((top, rows.last().unwrap_or(top)))
}

fn rng(run: &mut Type8Run) -> u32 {
    let mut x = run.rng;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    run.rng = x;
    x
}

/// One action draw from the recovered `aRandomNumberQueue`
/// (`ServerGrid.GetRandomNumberFromQueue`, 783-793). The level start already
/// seeded the queue; a low queue refills by `nRANDOM_QUEUE_BATCHSIZE` and is
/// re-advertised with `SendRandomNumberQueue`, mapping to
/// `GenerateRandomNumbersForQueue` (795-808).
fn action_draw(run: &mut Type8Run, out: &mut Type8Outcome, game_id: i32) -> io::Result<u32> {
    if run.random_queue.is_empty() {
        return Err(invalid("mining random queue empty"));
    }
    let value = run.random_queue.remove(0);
    while run.random_queue.len() < QUEUE_MIN {
        let mut add = Vec::new();
        for _ in 0..QUEUE_BATCH {
            add.push((rng(run) % (RANDOM_MAX_VALUE + 1)) as u16);
        }
        run.random_queue.extend(&add);
        message(
            out,
            run.instance_id,
            game_id,
            &format!("OnRandomQueueMsg\t{}", csv(&add)),
        )?;
    }
    Ok(value as u32)
}

/// Recovered `InitRandomTileArray` (`ServerGrid` 685-712): every idle eligible
/// tile, in the order the tiles were made. That is board order only until the
/// first tile falls. The client draws the same way, so any other order refuses
/// its next power-up.
fn init_random_tiles(
    run: &Type8Run,
    spec: &Type8BoardSpec,
    eligible: impl Fn(u16) -> bool,
) -> Vec<(usize, usize)> {
    let mut tiles = Vec::new();
    for y in 0..spec.height {
        for x in 0..spec.width {
            let i = board_index(spec, (x, y));
            if run.idle[i] && eligible(run.board[i]) {
                tiles.push((x, y));
            }
        }
    }
    tiles.sort_by_key(|&at| run.order.get(board_index(spec, at)).copied());
    tiles
}

/// Recovered `GetRandomTile` (`ServerGrid` 714-724): one queue draw selects the
/// index into the pool and the pick is removed.
fn get_random_tile(
    run: &mut Type8Run,
    out: &mut Type8Outcome,
    game_id: i32,
    tiles: &mut Vec<(usize, usize)>,
) -> io::Result<Option<(usize, usize)>> {
    if tiles.is_empty() {
        return Ok(None);
    }
    let pick = (action_draw(run, out, game_id)? as usize) % tiles.len();
    Ok(Some(tiles.remove(pick)))
}

/// Shared recovered `x,y` list parser. The movie appends `"x,y,"` per tile
/// (`core/Grid.doMatch3`, `core/Grid.UpdateIdle`) and each recovered server
/// reader splits on `,` and pops exactly that one empty tail
/// (`GameLevel.OnChainMsg` 499-500, `OnIdleMsg` 549-550). One trailing empty
/// field is original data; any other empty field stays invalid. `minimum_values`
/// is the reader's own field floor, which differs per message.
fn coordinate_list(list: &str, minimum_values: usize) -> io::Result<Vec<(usize, usize)>> {
    let list = list.strip_suffix(',').unwrap_or(list);
    let values: Vec<usize> = list
        .split(',')
        .map(|v| {
            let n: usize = v
                .trim()
                .parse()
                .map_err(|_| invalid("invalid mining coordinate"))?;
            if n > 4096 {
                return Err(invalid("mining coordinate too large"));
            }
            Ok(n)
        })
        .collect::<io::Result<_>>()?;
    if values.len() < minimum_values || values.len() % 2 != 0 {
        return Err(invalid("malformed mining coordinate list"));
    }
    Ok(values.chunks_exact(2).map(|c| (c[0], c[1])).collect())
}

/// Chain coordinates: the recovered chain reader needs at least
/// `GameData.nMINIMUM_CHAIN_LENGTH` (3) tiles (`ServerGrid.ValidateAndRemoveChain`
/// 103-133 rejects anything shorter).
fn coordinates(list: &str) -> io::Result<Vec<(usize, usize)>> {
    coordinate_list(list, 6)
}

/// Idle acknowledgements: `Grid.UpdateIdle` (1356-1363) sends the pending
/// `sNowIdle` string as soon as it is non-empty, `GameLevel.OnIdleMsg`
/// (543-552) forwards every pair and `ServerGrid.NowIdle` (78-102) loops
/// `length / 2` entries with no minimum. A single fired tile is legal, so the
/// floor here is one pair and the chain's three-tile minimum does not apply.
fn idle_points(list: &str) -> io::Result<Vec<(usize, usize)>> {
    coordinate_list(list, 2)
}

/// Powerup action lists: the pressed tile is always named, so one pair is the
/// floor, matching [`idle_points`] on the shared trailing-comma contract.
fn powerup_points(list: &str) -> io::Result<Vec<(usize, usize)>> {
    coordinate_list(list, 2)
}

fn number_list(list: &str, width: usize) -> io::Result<Vec<u16>> {
    // Same recovered trailing-comma contract as `coordinates`.
    let list = list.strip_suffix(',').unwrap_or(list);
    let values: Vec<u16> = list
        .split(',')
        .map(|v| {
            v.trim()
                .parse()
                .map_err(|_| invalid("invalid mining number list"))
        })
        .collect::<io::Result<_>>()?;
    if values.is_empty() || values.len() % width != 0 {
        return Err(invalid("malformed mining number list"));
    }
    Ok(values)
}

fn number(s: &str) -> io::Result<i64> {
    let n: i64 = s
        .trim()
        .parse()
        .map_err(|_| invalid("invalid mining number"))?;
    if !(-1_000_000..=1_000_000_000).contains(&n) {
        return Err(invalid("mining number too large"));
    }
    Ok(n)
}

fn boolean(s: &str) -> io::Result<bool> {
    match s {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(invalid("invalid mining boolean")),
    }
}

fn csv(v: &[u16]) -> String {
    v.iter().map(u16::to_string).collect::<Vec<_>>().join(",")
}

fn csv_i32(v: &[i32]) -> String {
    v.iter().map(i32::to_string).collect::<Vec<_>>().join(",")
}

fn message(out: &mut Type8Outcome, id: i32, game_id: i32, s: &str) -> io::Result<()> {
    out.replies.push(payload_packet_for(id, game_id, s)?);
    Ok(())
}

/// `39/14` payload packet with the shared `-1` sentinel and this game id.
pub fn payload_packet(id: i32, s: &str) -> io::Result<Vec<u8>> {
    payload_packet_for(id, MINING_GAME_ID, s)
}

fn payload_packet_for(id: i32, game_id: i32, s: &str) -> io::Result<Vec<u8>> {
    validate_text(s)?;
    let mut b = header(14, id, game_id);
    b.extend(((s.len() + 1) as i32).to_le_bytes());
    b.extend(s.as_bytes());
    b.push(0);
    Ok(b)
}

fn decode_payload(b: &[u8]) -> io::Result<&str> {
    let s = osfr_tools::minigame::movie_text(b)?;
    validate_text(s)?;
    Ok(s)
}

fn validate_text(s: &str) -> io::Result<()> {
    if s.is_empty()
        || s.len() + 1 > MAX_PAYLOAD
        || !s.bytes().all(|b| b == b'\t' || (32..=126).contains(&b))
    {
        return Err(invalid("invalid mining text"));
    }
    Ok(())
}

fn header(sub: u8, id: i32, game_id: i32) -> Vec<u8> {
    let mut b = TYPE8_GAME_FAMILY.to_le_bytes().to_vec();
    b.push(sub);
    for n in [id, -1, game_id] {
        b.extend(n.to_le_bytes());
    }
    b
}

fn game_over(id: i32, game_id: i32, won: bool, elapsed: u32, score: u32) -> Vec<u8> {
    let mut b = header(18, id, game_id);
    b.push(u8::from(won));
    for n in [0_i32, elapsed as i32, score as i32] {
        b.extend(n.to_le_bytes());
    }
    b
}

fn results(run: &Type8Run, won: bool, elapsed: u32, game_id: i32) -> Vec<Vec<u8>> {
    let mut scores = header(47, run.instance_id, game_id);
    scores.extend(1_i32.to_le_bytes());
    let name = b"scoreTotalScore";
    scores.extend((name.len() as i32).to_le_bytes());
    scores.extend(name);
    for n in [-1_i32, 4, -1, -1, run.score as i32] {
        scores.extend(n.to_le_bytes());
    }
    vec![
        game_over(run.instance_id, game_id, won, elapsed, run.score),
        scores,
        header(19, run.instance_id, game_id),
    ]
}

fn launch_packet(movie: &str) -> Vec<u8> {
    let mut b = [26_u16.to_le_bytes(), 12_u16.to_le_bytes()].concat();
    for s in ["MiniGameFlash", movie] {
        b.extend((s.len() as i32).to_le_bytes());
        b.extend(s.as_bytes());
    }
    b.push(0);
    b
}

fn read_i32(b: &[u8], p: usize) -> i32 {
    i32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}

fn invalid(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

/// Launch/preload names travel in recovered packets, so accept only plain
/// asset file names; anything path-like or empty fails the load closed.
fn validate_asset_name(name: &str, what: &str) -> io::Result<()> {
    let plain = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
    if plain {
        Ok(())
    } else {
        Err(invalid(format!("invalid mining {what} name")))
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    const GRID: usize = 13;

    /// Columns 1 to 12: the outer ones high, the middle ones low, as a funnel's are.
    fn funnel() -> Type8BoardSpec {
        let mut spec = mining_spec();
        (spec.width, spec.height, spec.shape) = (GRID, GRID, vec![0; GRID * GRID]);
        for x in 1..=12 {
            let (top, bottom) = if (4..=9).contains(&x) { (2, 8) } else { (1, 6) };
            for y in top..=bottom {
                spec.shape[y * GRID + x] = 1;
            }
            spec.shape[(bottom + 1) * GRID + x] = 4;
        }
        spec
    }

    fn run_on(spec: &Type8BoardSpec) -> Type8Run {
        let fill = |code: &i32| if holds_tile(*code) { 401 } else { TILE_EMPTY };
        let collected = vec![0; spec.goals.len()];
        Type8Run {
            instance_id: 1,
            phase: Type8Phase::Playing,
            board: spec.shape.iter().map(fill).collect(),
            idle: vec![true; spec.shape.len()],
            order: Vec::new(),
            rest: Vec::new(),
            past: Default::default(),
            tile_queue: (0..200).map(|i| 401 + i % 4).collect(),
            random_queue: Vec::new(),
            rng: 1,
            collected,
            score: 0,
            remaining_ms: 1_000,
            wall_ms: 0,
            paused: false,
            chains: 0,
            reshuffles: 0,
            end_sent: false,
            best_chain: 0,
        }
    }

    /// `Grid.checkFalls`: a column's tiles settle towards its own foot, and the first queued tile
    /// ends lowest among the new ones, under that column's own top.
    #[test]
    fn a_shaped_board_falls_and_refills_inside_each_column() {
        let spec = funnel();
        let mut run = run_on(&spec);
        run.board[2 * GRID + 5] = 405;
        run.board[3 * GRID + 5] = 404;
        run.board[8 * GRID + 5] = TILE_EMPTY;
        run.board[GRID + 12] = TILE_EMPTY;
        run.tile_queue[..2].copy_from_slice(&[403, 402]);
        let mut out = Type8Outcome::default();
        let spawns = Spawns { powerups: &[], locked_percent: 0 };
        gravity(&mut run, &spec, &mut out, 18, spawns).unwrap();

        // Column 12 scans first, so it takes the first queued tile.
        assert_eq!(run.board[GRID + 12], 403);
        assert_eq!(run.board[2 * GRID + 5], 402, "the new tile stops at this column's top");
        assert_eq!(run.board[3 * GRID + 5], 405, "the rest moved down one");
        assert_eq!(run.board[4 * GRID + 5], 404);
        assert_eq!(run.board[GRID + 5], TILE_EMPTY, "nothing above the column's top");
        for (i, code) in spec.shape.iter().enumerate() {
            assert_eq!(run.board[i] != TILE_EMPTY, holds_tile(*code), "cell {i}");
        }
    }

    #[test]
    fn a_tile_stands_only_on_the_shape() {
        let spec = funnel();
        assert!(in_board(5, 8, &spec) && !in_board(5, 1, &spec) && !in_board(5, 9, &spec));
        assert_eq!(column_span(&spec, 5), Some((2, 8)));
        assert_eq!(column_span(&spec, 1), Some((1, 6)));
        assert_eq!(column_span(&spec, 0), None);
        assert_eq!(neighbour(5, 2, (0, -1), &spec), None, "a chain cannot leave the shape");
    }

    #[test]
    fn a_shape_the_client_cannot_fall_is_refused() {
        validate_spec(&funnel()).unwrap();
        let broken = |change: fn(&mut Vec<i32>)| {
            let mut spec = funnel();
            change(&mut spec.shape);
            validate_spec(&spec).is_err()
        };
        assert!(broken(|shape| shape[5 * GRID + 5] = 0), "a gap in a column");
        assert!(broken(|shape| shape[9 * GRID + 5] = 0), "a column with no dropzone");
        assert!(broken(|shape| shape[5] = 1), "a tile on row 0, which the fall loops skip");
        assert!(broken(|shape| shape[12 * GRID + 5] = 4), "a dropzone under nothing");
    }

    /// A bin's count and a goal met reach the panel once; a row with no bin only completes.
    #[test]
    fn the_goals_panel_follows_the_run() {
        let directory = std::env::temp_dir().join(format!("type8-goals-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = write_content(&directory, 18).unwrap();
        let file = path.file_name().unwrap().to_str().unwrap().to_owned();
        let engine = Type8Engine::load(&directory, &file, 18, FIRST_MINING_INSTANCE, None);
        fs::remove_dir_all(&directory).unwrap();
        let mut engine = engine.unwrap();
        Arc::make_mut(&mut engine.content).objectives = vec![
            Objective { name_id: 1, category: 1, counts: Counts::Bin(0), target: 2 },
            Objective { name_id: 2, category: 4, counts: Counts::Chain, target: 5 },
            Objective { name_id: 3, category: 5, counts: Counts::Locked, target: 4 },
        ];
        engine.begin(engine.profile_id()).unwrap();
        assert_eq!(engine.panel_goals().iter().map(|goal| goal.total).collect::<Vec<_>>(), [2, 0, 0]);

        let per_reward = engine.content.spec.goals[0].per_reward;
        let before = engine.panel_facts();
        let run = engine.state.active.as_mut().unwrap();
        run.collected[0] = per_reward;
        run.best_chain = 4;
        let mut out = Type8Outcome::default();
        engine.report_goals(&before, &mut out);
        assert_eq!(out.replies, osfr_tools::minigame::goal_progress_packets(1, 1), "one bundle of two");

        let before = engine.panel_facts();
        let run = engine.state.active.as_mut().unwrap();
        run.collected[0] = per_reward * 3;
        run.best_chain = 6;
        let mut out = Type8Outcome::default();
        engine.report_goals(&before, &mut out);
        let mut met = osfr_tools::minigame::goal_progress_packets(1, 2).to_vec();
        met.extend(osfr_tools::minigame::goal_done_packets(1));
        met.extend(osfr_tools::minigame::goal_done_packets(2));
        assert_eq!(out.replies, met, "capped at the target, and both goals met");

        let before = engine.panel_facts();
        let mut out = Type8Outcome::default();
        engine.report_goals(&before, &mut out);
        assert!(out.replies.is_empty(), "nothing moved");

        engine.state.active = None;
        assert!(engine.handle(&[39, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_ok(), "no run, no panic");
    }

    /// A round with an ore about to drop out of column 5, and the row it drops from.
    fn held_board(name: &str) -> (Type8Engine, usize, usize) {
        let directory = std::env::temp_dir().join(format!("type8-{name}-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = write_content(&directory, 18).unwrap();
        let file = path.file_name().unwrap().to_str().unwrap().to_owned();
        let engine = Type8Engine::load(&directory, &file, 18, FIRST_MINING_INSTANCE, None);
        fs::remove_dir_all(&directory).unwrap();
        let mut engine = engine.unwrap();
        engine.begin(engine.profile_id()).unwrap();
        let spec = engine.content.spec.clone();
        let mut run = Type8Run { instance_id: FIRST_MINING_INSTANCE, remaining_ms: 60_000, ..run_on(&spec) };
        run.random_queue = vec![0; QUEUE_TARGET];
        run.tile_queue = vec![401; QUEUE_TARGET];
        let ore = spec.goals.iter().find(|goal| spec.collectable.contains(&goal.value)).unwrap().value;
        let (x, foot) = (5, column_span(&spec, 5).unwrap().1);
        run.board[board_index(&spec, (x, foot))] = ore;
        engine.state.active = Some(run);
        (engine, x, foot)
    }

    fn send(engine: &mut Type8Engine, text: &str, ms: u32) -> io::Result<Type8Outcome> {
        engine.handle_or_resend(&payload_packet(FIRST_MINING_INSTANCE, text).unwrap(), ms)
    }

    fn paint(engine: &mut Type8Engine, value: u16, cells: &[(usize, usize)]) {
        let width = engine.content.spec.width;
        let run = engine.state.active.as_mut().unwrap();
        cells.iter().for_each(|&(x, y)| run.board[y * width + x] = value);
    }

    /// A chain whose tiles fell in the player's hand is taken by the tiles it means. Any other
    /// refused move brings the board back to the movie, and pays nothing.
    #[test]
    fn a_held_chain_may_fall_and_a_refused_move_resends_the_board() {
        let (mut engine, x, foot) = held_board("held");
        paint(&mut engine, 403, &[(x, foot - 1), (x, foot - 2), (x - 1, foot - 2)]);
        let run = |engine: &Type8Engine| engine.state.active.clone().unwrap();

        // The ore drops out under the two held tiles; the movie still names their old cells.
        send(&mut engine, &format!("OnLevelEventMsg\t50\t{x}\t{foot}"), 0).unwrap();
        let mut landed = engine.clone();
        let held = format!("OnChainMsg\t{x},{},{x},{},{},{},", foot - 1, foot - 2, x - 1, foot - 2);
        send(&mut engine, &held, 0).unwrap();
        let taken = run(&engine);
        assert_eq!((taken.chains, taken.reshuffles), (1, 0));
        assert!(!taken.board.contains(&403), "the three tiles it named, wherever they stand");

        // Or they land before the finger lets go, and only their neighbour keeps its name.
        send(&mut landed, &format!("OnIdleMsg\t{x},{foot},{x},{},", foot - 1), 0).unwrap();
        let names = format!("OnChainMsg\t{x},{foot},{x},{},{},{},", foot - 1, x - 1, foot - 2);
        let mut apart = landed.clone();
        send(&mut landed, &names, 0).unwrap();
        assert!(!run(&landed).board.contains(&403), "joined before the fall, let go after it");
        // The same three names for tiles that were neighbours on no board.
        apart.state.active.as_mut().unwrap().past.clear();
        send(&mut apart, &names, 0).unwrap();
        assert_eq!(run(&apart).chains, 0);

        // The same packet twice is no parted board, but the same move again later is one.
        assert!(send(&mut engine, &held, SAME_PACKET_MS - 1).is_err());
        assert_eq!(run(&engine), taken);
        assert!(!send(&mut engine, &held, SAME_PACKET_MS).unwrap().replies.is_empty());
        let taken = run(&engine);

        // A move this board does not have: the same board goes out again, and only time passes.
        let wrong = format!("OnChainMsg\t1,{foot},2,{foot},4,{foot},");
        let out = send(&mut engine, &wrong, 2_000).unwrap();
        let text = String::from_utf8_lossy(&out.replies.concat()).into_owned();
        assert!(text.contains("OnLevelEventMsg\t11\t1") && text.contains(&csv(&taken.board)));
        let mut after = run(&engine);
        assert_eq!((&after.board, &after.tile_queue), (&taken.board, &taken.tile_queue));
        assert_eq!((after.score, &after.collected, after.chains), (taken.score, &taken.collected, 1));
        assert_eq!(after.remaining_ms, taken.remaining_ms - 2_000);
        assert!(after.idle.iter().all(|idle| *idle), "the movie lays it out at rest");

        // Moves made before it arrived are dropped; a later one that is still wrong is answered.
        assert!(send(&mut engine, &wrong, BOARD_LAID_MS - 1).unwrap().replies.is_empty());
        assert!(!send(&mut engine, &wrong, 1).unwrap().replies.is_empty());

        after.rest.pop();
        engine.state.active = Some(after);
        assert!(Type8Engine::validate_state(&engine.state).is_err(), "a list of another board");
    }

    /// A held tile let go in mid-fall keeps the name of the cell it left, where the next one rests.
    #[test]
    fn a_name_two_tiles_share_means_the_one_that_makes_the_chain() {
        let (mut engine, x, foot) = held_board("shared");
        paint(&mut engine, 403, &[(x, foot - 1), (x - 1, foot), (x - 2, foot)]);
        send(&mut engine, &format!("OnLevelEventMsg\t50\t{x}\t{foot}"), 0).unwrap();
        send(&mut engine, &format!("OnIdleMsg\t{x},{},", foot - 1), 0).unwrap();
        let mut thrice = engine.clone();
        send(&mut engine, &format!("OnChainMsg\t{},{foot},{},{foot},{x},{},", x - 2, x - 1, foot - 1), 0).unwrap();
        let run = engine.state.active.unwrap();
        assert_eq!(run.chains, 1);
        assert!(!run.board.contains(&403), "the falling tile, not the resting one");

        // Two tiles have the name, so a chain cannot have it three times.
        let width = thrice.content.spec.width;
        paint(&mut thrice, 401, &[(x, foot)]);
        assert_eq!(thrice.state.active.as_ref().unwrap().board[(foot - 1) * width + x], 401);
        let name = format!("{x},{},", foot - 1);
        send(&mut thrice, &format!("OnChainMsg\t{}", name.repeat(3)), 0).unwrap();
        assert_eq!(thrice.state.active.unwrap().chains, 0);
    }

    /// The drops of the board before a reshuffle arrive after it, and bring no second board.
    #[test]
    fn late_moves_after_a_reshuffle_are_dropped() {
        let (mut engine, x, foot) = held_board("late");
        let spec = engine.content.spec.clone();
        for (i, code) in spec.shape.iter().enumerate() {
            let at = (i % spec.width, i / spec.width);
            if holds_tile(*code) && at != (x, foot) {
                paint(&mut engine, 401 + ((at.0 + 2 * at.1) % 5) as u16, &[at]);
            }
        }
        let drop = format!("OnLevelEventMsg\t50\t{x}\t{foot}");
        let out = send(&mut engine, &drop, 0).unwrap();
        assert!(String::from_utf8_lossy(&out.replies.concat()).contains("OnLevelEventMsg\t11\t1"));
        let laid = engine.state.active.clone().unwrap();
        assert_eq!(laid.reshuffles, 1, "no move was left");
        assert!(send(&mut engine, &drop, BOARD_LAID_MS - 1).unwrap().replies.is_empty());
        let after = engine.state.active.unwrap();
        assert_eq!((after.board, after.collected), (laid.board, laid.collected));
    }

    /// A board size change must not stop a character with a run in progress from loading.
    #[test]
    fn a_board_saved_on_another_grid_is_dropped_at_load() {
        let directory = std::env::temp_dir().join(format!("type8-shape-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = write_content(&directory, 18).unwrap();
        let file = path.file_name().unwrap().to_str().unwrap().to_owned();
        let mut spec = funnel();
        spec.goals.clear();
        let saved = Type8State {
            version: 1,
            next_instance_id: FIRST_MINING_INSTANCE + 1,
            completed: 0,
            active: Some(Type8Run {
                instance_id: FIRST_MINING_INSTANCE,
                ..run_on(&spec)
            }),
        };
        let engine = Type8Engine::load(&directory, &file, 18, FIRST_MINING_INSTANCE, Some(saved));
        fs::remove_dir_all(&directory).unwrap();
        assert!(!engine.unwrap().active());
    }
}

#[cfg(test)]
mod variant_levels {
    use super::*;

    /// The home hunt has further levels; a dig site's game, a variant of the same file, is one board.
    #[test]
    fn a_variant_is_one_board_even_in_a_file_with_levels() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content/artifact_hunt.json");
        let content: Content = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(content.next_level().is_some(), "the home game has levels");
        let dig = content.variant(content.games[0].clone()).unwrap();
        assert!(dig.next_level().is_none(), "a variant ends on its own board");
    }
}
