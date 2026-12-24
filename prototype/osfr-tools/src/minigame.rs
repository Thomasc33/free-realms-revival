//! Shared, persistent lifecycle for one player's active minigame run.
//!
//! This owns launch identity and terminal sequencing. Per-game rules, score
//! authority and material staging stay with the Activity implementation.
//! The run counter and reward snapshot must be saved together before packets
//! are sent by the eventual gateway integration.

use crate::rewards::{ItemGrant, RewardBundleRow, RewardGrant, RewardState, apply_grant};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::Path};

const FAMILY_MINIGAME: u16 = 39;
const FAMILY_COMMAND: u16 = 26;
const FAMILY_ENCOUNTER: u16 = 41;
const FAMILY_OBJECTIVE: u16 = 45;
const FAMILY_UI: u16 = 47;
const HEADER_LEN: usize = 15;
const EMPTY_REWARD_BUNDLES_BYTES: usize = 3 * 69;
/// (R) The most goals one offer carries.
pub const MAX_GOALS: usize = 64;
/// A movie message's text length cap, its NUL included.
const MAX_MOVIE_TEXT: u32 = 4096;
/// `minigame_rewards.json` bounds (R): operational caps, not balance.
const MAX_REWARDS_FILE: u64 = 1024 * 1024;
const MAX_WHEEL_SLICES: usize = 32;
const MAX_REWARD_AMOUNT: u32 = 1_000_000;
const MAX_SLICE_QUANTITY: u32 = 1_000;

/// One prize-wheel slot: an item the wheel shows by its client name and icon.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelSlice {
    pub item_id: i32,
    pub name_id: i32,
    pub icon_id: i32,
    #[serde(default = "one")]
    pub quantity: u32,
    /// The item's GenderUsage: 0 anyone, 1 boys, 2 girls.
    #[serde(default)]
    pub gender: i32,
}

fn one() -> u32 {
    1
}

/// A won game's prize wheel (`LootWheelOfAwesomeness.gfx`). The score screen lists the preview
/// bundle's entries, then a Coins slot when its coins are above 0 (`ScoreScreen:PopulateLootWheel`);
/// it shows the wheel only for a win with at least one entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wheel {
    #[serde(default)]
    pub coins: u32,
    #[serde(default)]
    pub slices: Vec<WheelSlice>,
}

/// Where a won run's wheel lands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prize {
    Item(WheelSlice),
    Coins(u32),
}

impl Prize {
    pub fn coins(&self) -> u32 {
        match self {
            Prize::Coins(coins) => *coins,
            Prize::Item(_) => 0,
        }
    }

    pub fn item(&self) -> Option<(i32, u32)> {
        match self {
            Prize::Item(slice) => Some((slice.item_id, slice.quantity)),
            Prize::Coins(_) => None,
        }
    }
}

impl Wheel {
    /// The wheel one wearer sees: the slots anyone can wear and their own gender's. Gender 0
    /// (unknown) keeps every slot.
    pub fn for_wearer(&self, gender: i32) -> Wheel {
        Wheel {
            coins: self.coins,
            slices: (self.slices.iter())
                .filter(|slice| gender == 0 || slice.gender == 0 || slice.gender == gender)
                .cloned()
                .collect(),
        }
    }

    /// The client draws a wheel only around at least one entry.
    pub fn shows(&self) -> bool {
        !self.slices.is_empty()
    }

    /// The slots whose item `keep` accepts, and the Coins slot.
    pub fn keep(&self, keep: impl Fn(i32) -> bool) -> Wheel {
        Wheel {
            coins: self.coins,
            slices: (self.slices.iter()).filter(|slice| keep(slice.item_id)).cloned().collect(),
        }
    }

    /// The wheel one player sees and lands on: items their inventory defines and their gender
    /// wears (`Inventory::reward_fits_gender`, the rule every reward grant applies), and the Coins
    /// slot. Its preview and its landing both come from it, so the slot paid is always one shown.
    pub fn for_player(&self, inventory: &crate::inventory::Inventory, gender: i32) -> Wheel {
        self.keep(|item| inventory.has_definition(item) && inventory.reward_fits_gender(item, gender))
    }

    fn validate(&self) -> io::Result<()> {
        if self.coins > MAX_REWARD_AMOUNT
            || self.slices.len() > MAX_WHEEL_SLICES
            || self.slices.iter().any(|slice| {
                slice.item_id <= 0
                    || slice.name_id < 0
                    || !(1..=MAX_SLICE_QUANTITY).contains(&slice.quantity)
                    || !(0..=2).contains(&slice.gender)
            })
        {
            return Err(invalid("invalid prize wheel"));
        }
        Ok(())
    }

    /// The three 39/16 reward bundles: reward and member reward empty, then the preview
    /// (state `+0x200`, `BaseClient.MiniGame.RewardPreview`) listing this wheel.
    pub fn offer_bundles(&self) -> Vec<u8> {
        let mut bytes = vec![0; 2 * 69];
        let rows: Vec<RewardBundleRow> = self.slices.iter().map(WheelSlice::row).collect();
        bytes.extend(reward_bundle(self.coins, &rows));
        bytes
    }

    /// The slot a won run lands on, uniform over the item slots and the Coins slot (R), fixed by
    /// the run's instance id so the payout and the 39/45 always agree.
    pub fn prize(&self, instance_id: i32) -> Option<Prize> {
        let slots = self.slices.len() + usize::from(self.coins > 0);
        if slots == 0 {
            return None;
        }
        let mixed = (instance_id as u32).wrapping_mul(0x9e37_79b9).rotate_left(13);
        let pick = mixed as usize % slots;
        Some(match self.slices.get(pick) {
            Some(slice) => Prize::Item(slice.clone()),
            None => Prize::Coins(self.coins),
        })
    }
}

impl WheelSlice {
    /// The slot as a type-1 Item entry; its body is the base reader's (`0103c460`): hidden,
    /// icon, tint, name, quantity, item id, parameter, empty string, text colour, members-only.
    pub fn row(&self) -> RewardBundleRow {
        let mut body = vec![0];
        let quantity = i32::try_from(self.quantity).unwrap_or(1);
        for value in [self.icon_id, 0, self.name_id, quantity, self.item_id, 0, 0, 0] {
            body.extend(value.to_le_bytes());
        }
        body.push(0);
        RewardBundleRow { type_id: 1, body }
    }
}

/// A RewardBundleBase (reader `008e7930`), the one writer every prize wheel uses: flag 0, so an
/// Item entry carries no trailing word (`0103c5c0` reads it only when the flag is set); coins,
/// stars and four words; the float at +0x78, 1.0, the client's own default for it (`0091c110`; no
/// client reader scales the coins by it: they scale by the player's own factor); two words, two
/// guids, icon and name; the entry count, each entry's type and body; a trailing word. Empty, it
/// is the 69 bytes the reader needs before any entry.
pub(crate) fn reward_bundle(coins: u32, rows: &[RewardBundleRow]) -> Vec<u8> {
    let mut bytes = vec![0];
    let coins = i32::try_from(coins.min(MAX_REWARD_AMOUNT)).unwrap_or(0);
    for value in [coins, 0, 0, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1.0f32.to_le_bytes());
    bytes.extend([0; 32]);
    bytes.extend(i32::try_from(rows.len()).unwrap_or(0).to_le_bytes());
    for row in rows {
        bytes.extend(row.type_id.to_le_bytes());
        bytes.extend(&row.body);
    }
    bytes.extend(0_i32.to_le_bytes());
    bytes
}

/// 39/45 `MiniGameLootWheelSetItemToLandOn` (`009b9e20`, one RewardBundleBase): the landing slot,
/// sent before the player spins. `StopMiniGameLootWheelAt` (`009b6da0`) finds the bundle's entry
/// among the preview's entries; a bundle with coins and no entry lands on the Coins slot.
pub fn wheel_land_packet(instance_id: i32, game_id: i32, prize: &Prize) -> Vec<u8> {
    match prize {
        Prize::Item(slice) => wheel_prize_packet(instance_id, game_id, &slice.row()),
        Prize::Coins(coins) => {
            let mut bytes = family39_header(45, instance_id, game_id);
            bytes.extend(reward_bundle(*coins, &[]));
            bytes
        }
    }
}

/// What a win pays on top of the game's own grant: goal coins and stars, and the wheel's slot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WinPayout {
    pub coins: u32,
    pub stars: u32,
    pub items: Vec<(i32, u32)>,
}

impl WinPayout {
    /// Add the wheel's slot.
    pub fn add_prize(&mut self, prize: &Prize) {
        self.coins = self.coins.saturating_add(prize.coins());
        self.items.extend(prize.item());
    }
}

/// Put the wheel's 39/45 ahead of a result set's closing 39/19.
pub fn insert_before_close(replies: &mut Vec<Vec<u8>>, packet: Vec<u8>) {
    let at = replies.len().saturating_sub(1);
    replies.insert(at, packet);
}

/// One goal's payout, paid on a win when the goal was met.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalReward {
    #[serde(default)]
    pub coins: u32,
    #[serde(default)]
    pub stars: u32,
}

/// A game's goal payouts (in its Goals panel order) and prize wheel.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameRewards {
    pub game_id: i32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub goals: Vec<GoalReward>,
    #[serde(default)]
    pub wheel: Wheel,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ForgingMetric {
    LongestChain,
    Score,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForgingGoal {
    metric: ForgingMetric,
    minimum: u32,
    coins: u32,
}

/// A recipe's craft payout: its coins (the stars are the recipe's `experience_points`) and wheel.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeRewards {
    pub recipe: String,
    #[serde(default)]
    forging_goals: Vec<ForgingGoal>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub coins: u32,
    #[serde(default)]
    pub wheel: Wheel,
    #[serde(default)]
    pub source: String,
}

impl RecipeRewards {
    fn check_forging_goals(&self) -> io::Result<()> {
        let goals = &self.forging_goals;
        if goals.is_empty() {
            return Ok(());
        }
        if !self.recipe.starts_with("blacksmith.") || goals.len() > MAX_GOALS {
            return Err(invalid("invalid forging goal list"));
        }
        let mut total = self.coins;
        for (i, goal) in goals.iter().enumerate() {
            let range = match goal.metric {
                ForgingMetric::LongestChain => 3..=100, // up to a 10 by 10 board
                ForgingMetric::Score => 1..=1_000_000_000,
            };
            total = total.saturating_add(goal.coins);
            if !range.contains(&goal.minimum)
                || goal.coins == 0
                || total > MAX_REWARD_AMOUNT
                || goals[..i].iter().any(|g| g.metric == goal.metric && g.minimum == goal.minimum)
            {
                return Err(invalid(format!("invalid forging goal {i} for {}", self.recipe)));
            }
        }
        Ok(())
    }

    /// Only called on the server's LevelComplete -> Won transition, never on movie statistics.
    pub(crate) fn forging_coins(&self, longest_chain: u32, score: u32) -> u32 {
        let mut coins = self.coins;
        for goal in &self.forging_goals {
            let actual = match goal.metric {
                ForgingMetric::LongestChain => longest_chain,
                ForgingMetric::Score => score,
            };
            if actual >= goal.minimum {
                coins += goal.coins;
            }
        }
        coins
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RewardsFile {
    schema_version: u32,
    #[allow(dead_code)]
    #[serde(default)]
    source: String,
    #[serde(default)]
    games: Vec<GameRewards>,
    #[serde(default)]
    recipes: Vec<RecipeRewards>,
}

/// `minigame_rewards.json`: every minigame's goal payouts and prize wheel. Empty without the file.
#[derive(Clone, Debug, Default)]
pub struct MinigameRewards {
    games: BTreeMap<i32, GameRewards>,
    recipes: BTreeMap<String, RecipeRewards>,
}

impl MinigameRewards {
    pub const FILE: &'static str = "minigame_rewards.json";

    pub fn load(directory: &Path) -> io::Result<Self> {
        let path = directory.join(Self::FILE);
        if !path.is_file() {
            return Ok(Self::default());
        }
        if fs::metadata(&path)?.len() > MAX_REWARDS_FILE {
            return Err(invalid("minigame rewards file exceeds bounds"));
        }
        Self::parse(&fs::read(path)?)
    }

    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        let file: RewardsFile = serde_json::from_slice(bytes).map_err(invalid)?;
        if file.schema_version != 1 {
            return Err(invalid("unsupported minigame rewards schema"));
        }
        let amount = |goal: &GoalReward| goal.coins > MAX_REWARD_AMOUNT || goal.stars > MAX_REWARD_AMOUNT;
        let mut games = BTreeMap::new();
        for game in file.games {
            game.wheel.validate()?;
            if game.game_id <= 0 || game.goals.len() > MAX_GOALS || game.goals.iter().any(amount) {
                return Err(invalid("invalid minigame reward row"));
            }
            if games.insert(game.game_id, game).is_some() {
                return Err(invalid("duplicate minigame reward row"));
            }
        }
        let mut recipes = BTreeMap::new();
        for recipe in file.recipes {
            recipe.wheel.validate()?;
            recipe.check_forging_goals()?;
            if recipe.recipe.is_empty() || recipe.coins > MAX_REWARD_AMOUNT {
                return Err(invalid("invalid recipe reward row"));
            }
            if recipes.insert(recipe.recipe.clone(), recipe).is_some() {
                return Err(invalid("duplicate recipe reward row"));
            }
        }
        Ok(Self { games, recipes })
    }

    pub fn game(&self, game_id: i32) -> Option<&GameRewards> {
        self.games.get(&game_id)
    }

    pub fn recipe(&self, key: &str) -> Option<&RecipeRewards> {
        self.recipes.get(key)
    }
}

/// Generic lifecycle phase. Terminal state is retained until the real result
/// close arrives; `39/7` is only the automatic removal acknowledgement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunState {
    Offered,
    Starting,
    Playing,
    Won,
    Lost,
    Closed,
    Cancelled,
}

/// Transport-specific start handling. The encounter's ids and player guid
/// belong to its owning service and are never read from a minigame score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunMode {
    Flash {
        movie: String,
    },
    Encounter {
        encounter_id: i32,
        player_guid: u64,
    },
    /// T765: a type-16 Trading Card Game run. The client hosts the card DLL itself
    /// (`ClientTradingCardGameManager`). T795, in the client's order: the 39/16 offer names a
    /// card asset list, which starts the client's loader (`009beb70`); once the card assets are
    /// loaded the manager asks for the launch ticket with 39/37 (`009bf590`, sent by `00ad4f50`
    /// state 2), still while the run is offered, and the 39/0x28 answer (slot 25 `00ad32e0`)
    /// stores the ticket and enables the Start button; 39/5 is then answered with 39/17 alone,
    /// which runs `Startup` (`00ad47f0`) on the stored ticket.
    CardClient,
    /// L937: a type-1 in-world challenge (`world_challenge.rs`). No movie, no preload: the server
    /// is the game, 39/5 is answered with 39/17 alone, and the owning module adds the HUD packets.
    InWorld,
}

/// One offer goal (Lua `BaseClient.MiniGameGoals`) in the wire order of the client reader
/// `008fd770`: 34 bytes plus its reward bundle. Field map from the copy into the running game
/// (`00c42870`), its status (`00c42280`, `00c42440`) and its prefix (`00c45c30`). An offered goal
/// starts NotStarted (state code 0) with no progress.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub id: u32,
    /// Global.Text ids; the client puts the category prefix in front of the name itself.
    pub name_id: u32,
    pub description_id: u32,
    /// `ObjectiveCategoryPrefix*`: 1 Primary, 2 Secondary, 3 Job, 4 Bonus, 5 Elite.
    pub category: u32,
    /// The client's bonus mark. [`MinigameRuns::offer`] sets it by [`bonus_category`].
    #[serde(default)]
    pub bonus: bool,
    /// The Reward Stars column reads the goal's bundle.
    #[serde(default)]
    pub stars: i32,
    #[serde(default)]
    pub coins: i32,
    /// Progress target; above 1 the status reads "count/total" (`ObjectiveProgressFormat`).
    #[serde(default)]
    pub total: u32,
    /// Something the player must avoid: the status reads `ObjectiveStatusFailureCondition`.
    #[serde(default)]
    pub failure_condition: bool,
    #[serde(default)]
    pub members_only: bool,
}

/// Whether the results board counts a done goal of this category under "Bonus Goals". The client
/// counts done goals by category (`009b6700`; sums `00c42330`, `00c42340`) but the goals there are
/// by the mark (`009ad620`, `009ad6a0`), so the two must agree or it reads "Bonus Goals 2/1". A
/// marked goal ticks in the Goals panel without the "Goal Complete!" banner, as the bonus goals do.
pub const fn bonus_category(category: u32) -> bool {
    matches!(category, 2..=5)
}

impl Goal {
    pub fn encode(&self, out: &mut Vec<u8>) {
        for value in [self.id, self.name_id, self.description_id] {
            out.extend(value.to_le_bytes());
        }
        out.push(u8::from(self.bonus));
        // The 69-byte `008e7930` bundle, the quest writer's layout with no display rows.
        out.push(1);
        for value in [self.coins, self.stars, 0, 0, 0, 0] {
            out.extend(value.to_le_bytes());
        }
        out.extend(1.0f32.to_le_bytes());
        out.extend([0; 40]); // two i32, two guids, icon, name, row count, trailing i32
        // State code 0 (NotStarted), count 0, total, failure flag.
        for value in [0, 0, self.total, u32::from(self.failure_condition)] {
            out.extend(value.to_le_bytes());
        }
        out.push(u8::from(self.members_only));
        out.extend(self.category.to_le_bytes());
    }
}

/// MiniGameInfo.ProfileType for a job game: the job's TYPE, not its id. The start screen's Switch
/// Jobs list holds the owned jobs of this type (`00c8ff30`; `encounter.rs` sends the combat type),
/// and any non-zero value enables its button. Types are the captured job records'. Mail Sorting's
/// Postman record has type 0, so its offer stays 0.
pub const fn offer_job_type(job: i32) -> i32 {
    match job {
        14 => 9,
        45 => 10,
        16 => 12,
        137 => 21,
        _ => 0,
    }
}

/// Fields needed to emit the shared 39/16 info record. The reward bundles are
/// the three exact serialized client bundles; the goals are the owning activity's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunSpec {
    pub game_id: i32,
    pub name_id: i32,
    pub icon_id: i32,
    pub description_id: i32,
    pub difficulty: i32,
    pub profile_type: i32,
    pub type_id: i32,
    pub members_only: bool,
    pub reward_bundles: Vec<u8>,
    #[serde(default)]
    pub objectives: Vec<Goal>,
    pub flags: [u8; 5],
    pub preload_file: String,
    pub mode: RunMode,
    /// `+621`: the offer draws no window, as a lobby's countdown stands for it. `flags[3]` is not
    /// the way: the client copies it to the state's `+2311`, and without it the game is a micro
    /// game, with no backdrop and no help button (`StartFlashMiniGameUi` `009bd650`).
    #[serde(default)]
    pub hidden_offer: bool,
}

impl RunSpec {
    /// Minimal empty-reward/goal offer. Difficulty and flags are server
    /// defaults (R); adapters should replace them with their content values.
    pub fn empty(game_id: i32, type_id: i32, mode: RunMode) -> Self {
        Self {
            game_id,
            name_id: 0,
            icon_id: 0,
            description_id: 0,
            difficulty: 1,
            profile_type: 0,
            type_id,
            members_only: false,
            reward_bundles: vec![0; EMPTY_REWARD_BUNDLES_BYTES],
            objectives: Vec::new(),
            flags: [1; 5],
            preload_file: String::new(),
            hidden_offer: false,
            mode,
        }
    }

    fn validate(&self) -> io::Result<()> {
        if self.game_id <= 0
            || self.type_id < 0
            || !(1..=5).contains(&self.difficulty)
            || self.profile_type < 0
            || self.reward_bundles.len() > 1024 * 1024
            || self.reward_bundles.len() < EMPTY_REWARD_BUNDLES_BYTES
            || self.objectives.len() > MAX_GOALS
            || self.objectives.iter().any(|goal| !(1..=5).contains(&goal.category))
            || self.flags.iter().any(|flag| *flag > 1)
            // Flag `+616` asks for the end-of-game dialog on 39/19 (`009bf190`). Flash and card
            // runs keep it: without the flag the handler runs Lua `:QuitGameWithNoEndGameScreen`,
            // which re-entered the leave and overflowed the client on a card exit (T856). L960: an
            // encounter with no end screen of its own (fishing) clears it, so that Lua restores
            // the HUD; with the flag set, 39/19 left fishing's HUD half hidden (native 2026-11-04).
            || (self.flags[4] != 1 && !matches!(self.mode, RunMode::Encounter { .. }))
            || self.preload_file.len() > 1024
            || self
                .preload_file
                .bytes()
                .any(|byte| byte == 0 || byte < 0x20)
        {
            return Err(invalid("invalid minigame offer"));
        }
        match &self.mode {
            RunMode::Flash { movie } => validate_asset_name(movie)?,
            RunMode::Encounter {
                encounter_id,
                player_guid,
            } if *encounter_id <= 0 || *player_guid == 0 => {
                return Err(invalid("invalid encounter launch identity"));
            }
            RunMode::Encounter { .. } | RunMode::CardClient | RunMode::InWorld => {}
        }
        Ok(())
    }
}

/// Per-activity terminal facts. Amounts and eligibility remain activity-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityFinish {
    pub won: bool,
    pub stars: u32,
    pub elapsed_seconds: u32,
}

/// Plug point for Cooking, Smelting, Forging and Mining. These modules can
/// report authoritative score and completion without owning wire lifecycle.
pub trait Activity {
    fn score(&self) -> u32;
    fn finish(&self) -> Option<ActivityFinish>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Run {
    instance_id: i32,
    spec: RunSpec,
    state: RunState,
    score: u32,
    wheel_entry: Option<WheelEntry>,
    wheel_stopped: bool,
    /// T795: a card run's ticket request (39/37) was answered. 39/17 starts the card DLL on the
    /// ticket 39/0x28 stored (`00ad47f0`), so a card run starts only after one.
    #[serde(default)]
    ticketed: bool,
    /// A run the client plays itself (the card window) and won; its close reports the win.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_win: Option<ClientWin>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ClientWin {
    stars: u32,
    elapsed_seconds: u32,
    score: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct WheelEntry {
    type_id: u32,
    body: Vec<u8>,
}

/// Small journal sufficient to reject stale packets and preserve the next id.
/// The caller persists its JSON snapshot with economy state before sending.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinigameRuns {
    version: u8,
    next_instance_id: i32,
    current: Option<Run>,
    last: Option<Run>,
}

/// Staged reply. `replies` keep the native lifecycle order; reward messages
/// are separate so the caller can atomically persist both snapshots first.
pub struct RunOutcome {
    pub accepted: bool,
    pub changed: bool,
    pub state: Option<RunState>,
    pub replies: Vec<Vec<u8>>,
    pub reward_packets: Vec<Vec<u8>>,
    pub reward_state: Option<RewardState>,
    /// T765: a card run's client asked for its launch ticket (39/37); the owner mints it and
    /// answers with `card_start_packet`.
    pub card_ticket: Option<CardTicketRequest>,
}

/// T765: the run a card launch ticket is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardTicketRequest {
    pub instance_id: i32,
    pub game_id: i32,
}

impl Default for RunOutcome {
    fn default() -> Self {
        Self {
            accepted: false,
            changed: false,
            state: None,
            replies: Vec::new(),
            reward_packets: Vec::new(),
            reward_state: None,
            card_ticket: None,
        }
    }
}

impl MinigameRuns {
    /// Start with the next unused positive id. The allocation namespace is R.
    pub fn new(next_instance_id: i32) -> io::Result<Self> {
        if next_instance_id <= 0 {
            return Err(invalid("minigame instance counter must be positive"));
        }
        Ok(Self {
            version: 1,
            next_instance_id,
            current: None,
            last: None,
        })
    }

    pub fn next_instance_id(&self) -> i32 {
        self.next_instance_id
    }

    pub fn current_instance_id(&self) -> Option<i32> {
        self.current.as_ref().map(|run| run.instance_id)
    }

    /// The open run's game id.
    pub fn current_game_id(&self) -> Option<i32> {
        self.current.as_ref().map(|run| run.spec.game_id)
    }

    /// Whether `packet` is a lifecycle packet (family 39) naming the current or the last run.
    pub fn names_run(&self, packet: &[u8]) -> bool {
        packet.starts_with(&FAMILY_MINIGAME.to_le_bytes())
            && packet.len() >= 7
            && self.state(read_i32(packet, 3)).is_some()
    }

    pub fn state(&self, instance_id: i32) -> Option<RunState> {
        self.current
            .as_ref()
            .filter(|run| run.instance_id == instance_id)
            .or_else(|| {
                self.last
                    .as_ref()
                    .filter(|run| run.instance_id == instance_id)
            })
            .map(|run| run.state)
    }

    /// Serialize only this ledger. The outer save must commit it atomically
    /// with `RewardState`, activity state and any consumed materials.
    pub fn snapshot(&self) -> io::Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(invalid)
    }

    pub fn restore(bytes: &[u8]) -> io::Result<Self> {
        let restored: Self = serde_json::from_slice(bytes).map_err(invalid)?;
        restored.validate()?;
        Ok(restored)
    }

    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1 || self.next_instance_id <= 0 {
            return Err(invalid("unsupported minigame ledger snapshot"));
        }
        for run in [&self.current, &self.last].into_iter().flatten() {
            run.spec.validate()?;
            if run.instance_id <= 0 || run.instance_id >= self.next_instance_id {
                return Err(invalid("minigame run exceeds persisted instance counter"));
            }
        }
        if self
            .current
            .as_ref()
            .is_some_and(|run| matches!(run.state, RunState::Closed | RunState::Cancelled))
            || self
                .last
                .as_ref()
                .is_some_and(|run| !matches!(run.state, RunState::Closed | RunState::Cancelled))
            || self
                .current
                .as_ref()
                .zip(self.last.as_ref())
                .is_some_and(|(a, b)| a.instance_id == b.instance_id)
        {
            return Err(invalid("invalid minigame ledger state"));
        }
        Ok(())
    }

    /// Create one offer. A live or terminal-unclosed run blocks another run.
    pub fn offer(&mut self, mut spec: RunSpec) -> io::Result<RunOutcome> {
        spec.validate()?;
        // A world challenge has no results board, and its secondary goals are the way through it:
        // they keep the banner.
        if spec.mode != RunMode::InWorld {
            for goal in &mut spec.objectives {
                goal.bonus = bonus_category(goal.category);
            }
        }
        if self.current.is_some() {
            return Ok(RunOutcome::default());
        }
        let id = self.next_instance_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| invalid("minigame instance counter exhausted"))?;
        let mut replies = vec![info_packet(id, &spec)?];
        // An encounter run (fishing 21, soccer 12) has no preload list, so the client's own ready
        // step (manager state 3 in `009bf5e0`, which `009beb70` reaches only for types 1, 2, 17,
        // 22 or through a preload) never runs and the start screen stays on "Loading...". 41/107
        // is the server's ready: dispatcher `00aa36c0` case 0x6b calls `009b0cc0`
        // (`HandlerMiniGameStart:setReady`, the Go button), as kart's `loaded` sends it.
        if let RunMode::Encounter { encounter_id, .. } = spec.mode {
            replies.push(encounter_packet(107, encounter_id, id));
        }
        self.next_instance_id = next;
        self.current = Some(Run {
            instance_id: id,
            spec,
            state: RunState::Offered,
            score: 0,
            wheel_entry: None,
            wheel_stopped: false,
            ticketed: false,
            client_win: None,
        });
        Ok(RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Offered),
            replies,
            ..Default::default()
        })
    }

    /// Consume a client packet for the current instance. Only the shared
    /// start, leave, acknowledgement and close controls are handled here.
    pub fn handle_client(&mut self, packet: &[u8]) -> io::Result<RunOutcome> {
        if packet.len() >= 3 && packet[..2] == FAMILY_MINIGAME.to_le_bytes() {
            let sub = packet[2];
            if !matches!(sub, 5 | 6 | 7 | 37 | 46) {
                return Ok(RunOutcome::default());
            }
            if packet.len() != HEADER_LEN {
                return Err(invalid("malformed minigame lifecycle packet"));
            }
            let id = read_i32(packet, 3);
            let group = read_i32(packet, 7);
            let game = read_i32(packet, 11);
            if group != -1 || game != -1 {
                return Ok(RunOutcome::default());
            }
            if sub == 7 {
                let known = self
                    .current
                    .as_ref()
                    .or(self.last.as_ref())
                    .is_some_and(|run| run.instance_id == id);
                return Ok(if known {
                    RunOutcome {
                        accepted: true,
                        state: self.state(id),
                        ..Default::default()
                    }
                } else {
                    RunOutcome::default()
                });
            }
            if sub == 46 {
                let Some(run) = self.current.as_mut() else {
                    return Ok(RunOutcome::default());
                };
                if run.instance_id != id
                    || !matches!(run.state, RunState::Won | RunState::Lost)
                    || run.wheel_entry.is_none()
                    || run.wheel_stopped
                {
                    return Ok(RunOutcome::default());
                }
                run.wheel_stopped = true;
                return Ok(RunOutcome {
                    accepted: true,
                    changed: true,
                    state: Some(run.state),
                    ..Default::default()
                });
            }
            let Some(run) = self.current.as_ref() else {
                return Ok(RunOutcome::default());
            };
            if run.instance_id != id {
                return Ok(RunOutcome::default());
            }
            return match sub {
                5 => self.start(id),
                // T765/T795: a card run's manager asks for its ticket while the run is still
                // offered (before the Start click) and may ask again; anything else ignores it.
                37 if run.spec.mode == RunMode::CardClient
                    && matches!(
                        run.state,
                        RunState::Offered | RunState::Starting | RunState::Playing
                    ) =>
                {
                    let request = CardTicketRequest {
                        instance_id: id,
                        game_id: run.spec.game_id,
                    };
                    let state = run.state;
                    self.current.as_mut().unwrap().ticketed = true;
                    Ok(RunOutcome {
                        accepted: true,
                        state: Some(state),
                        card_ticket: Some(request),
                        ..Default::default()
                    })
                }
                6 if matches!(
                    run.state,
                    RunState::Offered | RunState::Starting | RunState::Playing
                ) =>
                {
                    // 39/19 alone takes the client's end screen down its lost path.
                    let game_id = run.spec.game_id;
                    let (state, replies) = match run.client_win {
                        Some(win) => {
                            let mut replies = vec![payload_packet(id, game_id, "OnGameWonMsg")?];
                            replies.extend(result_packets(
                                id,
                                game_id,
                                true,
                                win.stars,
                                win.elapsed_seconds,
                                win.score,
                            )?);
                            (RunState::Won, replies)
                        }
                        None => (RunState::Cancelled, vec![state_remove_packet(id, game_id)]),
                    };
                    self.retire(state);
                    Ok(RunOutcome {
                        accepted: true,
                        changed: true,
                        state: Some(state),
                        replies,
                        ..Default::default()
                    })
                }
                _ => Ok(RunOutcome::default()),
            };
        }

        if packet == [26, 0, 42, 0] {
            let Some(state) = self.current.as_ref().map(|run| run.state) else {
                return Ok(RunOutcome::default());
            };
            if matches!(state, RunState::Won | RunState::Lost) {
                self.retire(RunState::Closed);
                return Ok(RunOutcome {
                    accepted: true,
                    changed: true,
                    state: Some(RunState::Closed),
                    ..Default::default()
                });
            }
            if state == RunState::Offered {
                self.retire(RunState::Cancelled);
                return Ok(RunOutcome {
                    accepted: true,
                    changed: true,
                    state: Some(RunState::Cancelled),
                    ..Default::default()
                });
            }
            return Ok(RunOutcome::default());
        }

        if packet.len() == 12
            && u16::from_le_bytes([packet[0], packet[1]]) == FAMILY_ENCOUNTER
            && u16::from_le_bytes([packet[2], packet[3]]) == 109
        {
            let encounter_id = read_i32(packet, 4);
            let instance_id = read_i32(packet, 8);
            let Some(run) = self.current.as_ref() else {
                return Ok(RunOutcome::default());
            };
            let RunMode::Encounter {
                encounter_id: expected_encounter,
                ..
            } = &run.spec.mode
            else {
                return Ok(RunOutcome::default());
            };
            if encounter_id != 0 || instance_id != run.instance_id || *expected_encounter <= 0 {
                return Ok(RunOutcome::default());
            }
            if matches!(run.state, RunState::Won | RunState::Lost) {
                self.retire(RunState::Closed);
                return Ok(RunOutcome {
                    accepted: true,
                    changed: true,
                    state: Some(RunState::Closed),
                    ..Default::default()
                });
            }
            if matches!(
                run.state,
                RunState::Offered | RunState::Starting | RunState::Playing
            ) {
                self.retire(RunState::Cancelled);
                return Ok(RunOutcome {
                    accepted: true,
                    changed: true,
                    state: Some(RunState::Cancelled),
                    ..Default::default()
                });
            }
        }
        Ok(RunOutcome::default())
    }

    /// Cancel only a pre-win run after session loss. (R) No response, grant or
    /// activity material mutation is performed by this shared lifecycle.
    pub fn disconnect(&mut self) -> RunOutcome {
        if self.current.as_ref().is_some_and(|run| {
            matches!(
                run.state,
                RunState::Offered | RunState::Starting | RunState::Playing
            )
        }) {
            self.retire(RunState::Cancelled);
            return RunOutcome {
                accepted: true,
                changed: true,
                state: Some(RunState::Cancelled),
                ..Default::default()
            };
        }
        RunOutcome::default()
    }

    /// Store the owning activity's current authoritative score while playing.
    pub fn score<A: Activity>(&mut self, instance_id: i32, activity: &A) -> RunOutcome {
        let Some(run) = self.current.as_mut() else {
            return RunOutcome::default();
        };
        if run.instance_id != instance_id || run.state != RunState::Playing {
            return RunOutcome::default();
        }
        let score = activity.score();
        if i32::try_from(score).is_err() || run.score == score {
            return RunOutcome::default();
        }
        run.score = score;
        RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Playing),
            ..Default::default()
        }
    }

    /// Send the server-selected prize entry before the client spins. The
    /// later 39/46 packet only reports the animation stop and never pays.
    pub fn choose_wheel_prize(
        &mut self,
        instance_id: i32,
        entry: RewardBundleRow,
    ) -> io::Result<RunOutcome> {
        let Some(run) = self.current.as_ref() else {
            return Ok(RunOutcome::default());
        };
        if run.instance_id != instance_id
            || run.state != RunState::Playing
            || run.wheel_entry.is_some()
        {
            return Ok(RunOutcome::default());
        }
        let packet = wheel_prize_packet(instance_id, run.spec.game_id, &entry);
        let run = self.current.as_mut().unwrap();
        run.wheel_entry = Some(WheelEntry {
            type_id: entry.type_id,
            body: entry.body,
        });
        Ok(RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Playing),
            replies: vec![packet],
            ..Default::default()
        })
    }

    /// A run the client played itself and won: the window's close will report the win.
    pub fn note_client_win(&mut self, instance_id: i32, stars: u32, elapsed_seconds: u32, score: i32) {
        if let Some(run) = self.current.as_mut().filter(|run| run.instance_id == instance_id) {
            run.client_win = Some(ClientWin { stars, elapsed_seconds, score });
        }
    }

    /// L957: a quit in play settled as a loss with no reward. The loss result set ends with 39/19
    /// as a match end does, so the client shows its end screen and the player's Close returns
    /// them. 39/19 alone (the shared cancel) left the client on its end-screen path (flag +616)
    /// with nothing to show, and its HUD never came back (native 2026-11-04, soccer).
    pub fn forfeit(&mut self, instance_id: i32) -> io::Result<RunOutcome> {
        let Some(run) = self.current.as_mut() else {
            return Ok(RunOutcome::default());
        };
        if run.instance_id != instance_id || run.state != RunState::Playing {
            return Ok(RunOutcome::default());
        }
        let mut replies = vec![payload_packet(instance_id, run.spec.game_id, "OnGameLostMsg")?];
        replies.extend(result_packets(instance_id, run.spec.game_id, false, 0, 0, 0)?);
        run.state = RunState::Lost;
        Ok(RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Lost),
            replies,
            ..Default::default()
        })
    }

    /// rc-0137: end a run that has no result of its own (the daily wheel, whose movie closes
    /// itself) through the end-screen path the client takes on 39/19 (flag `+616`): 39/18 won,
    /// 39/47 and 39/19, as a match end sends. 39/19 alone left that screen with nothing to show
    /// and the HUD hidden after the wheel (the L957 soccer quit, again). Nothing waits for the
    /// screen's Close: the run is closed at once and pays nothing here.
    pub fn close_with_end_screen(&mut self) -> io::Result<RunOutcome> {
        let Some(run) = self.current.as_ref() else {
            return Ok(RunOutcome::default());
        };
        let replies = result_packets(run.instance_id, run.spec.game_id, true, 0, 0, 0)?;
        self.retire(RunState::Closed);
        Ok(RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Closed),
            replies,
            ..Default::default()
        })
    }

    /// Settle one activity result. Win grants use a stable run-derived key and
    /// losses cannot carry one. A win must carry its grant: an activity whose
    /// win legitimately pays nothing (a content zero award or a reached daily
    /// cap) calls [`Self::finish_win_without_reward`] instead. Both returned
    /// snapshots require one save.
    pub fn finish<A: Activity>(
        &mut self,
        instance_id: i32,
        activity: &A,
        settlement: Option<(&RewardState, &RewardGrant)>,
    ) -> io::Result<RunOutcome> {
        self.finish_inner(instance_id, activity, settlement, Payout::Strict, None)
    }

    /// [`Self::finish`] for a game with a prize wheel (its offer carried
    /// [`Wheel::offer_bundles`]). A win lands the wheel (39/45 between 39/18 and 39/19) on a slot
    /// the winner can wear and adds it to the win's grant, so it pays with the run, once.
    pub fn finish_with_wheel<A: Activity>(
        &mut self,
        instance_id: i32,
        activity: &A,
        settlement: Option<(&RewardState, &RewardGrant)>,
        wheel: &Wheel,
    ) -> io::Result<RunOutcome> {
        let payout = if settlement.is_some() { Payout::Strict } else { Payout::UnpaidWin };
        self.finish_inner(instance_id, activity, settlement, payout, Some(wheel))
    }

    /// Settle a won run that pays nothing. The named entry point keeps
    /// [`Self::finish`] strict, so a caller cannot lose a win's grant by
    /// forgetting it; `unpaid_win` records the explicit zero-award decision.
    pub fn finish_win_without_reward<A: Activity>(
        &mut self,
        instance_id: i32,
        activity: &A,
    ) -> io::Result<RunOutcome> {
        self.finish_inner(instance_id, activity, None, Payout::UnpaidWin, None)
    }

    /// Settle a lost run that still pays: soccer's "played" share, where a loss can level the job
    /// up. The named entry point keeps [`Self::finish`] refusing a grant on a loss.
    pub fn finish_loss_with_grant<A: Activity>(
        &mut self,
        instance_id: i32,
        activity: &A,
        settlement: (&RewardState, &RewardGrant),
    ) -> io::Result<RunOutcome> {
        self.finish_inner(instance_id, activity, Some(settlement), Payout::PaidLoss, None)
    }

    fn finish_inner<A: Activity>(
        &mut self,
        instance_id: i32,
        activity: &A,
        settlement: Option<(&RewardState, &RewardGrant)>,
        payout: Payout,
        wheel: Option<&Wheel>,
    ) -> io::Result<RunOutcome> {
        let Some(run) = self.current.as_ref() else {
            return Ok(RunOutcome::default());
        };
        if run.instance_id != instance_id || run.state != RunState::Playing {
            return Ok(RunOutcome::default());
        }
        let Some(result) = activity.finish() else {
            return Ok(RunOutcome::default());
        };
        if !result.won && settlement.is_some() && payout != Payout::PaidLoss {
            return Err(invalid("a loss cannot carry a minigame grant"));
        }
        if result.won && settlement.is_none() && payout != Payout::UnpaidWin {
            return Err(invalid("a won minigame must carry its grant"));
        }
        let score = activity.score();
        let score_i32 = i32::try_from(score).map_err(invalid)?;
        // L937: an in-world run has no movie to tell, so its sequence starts at the 39/18.
        let mut replies = Vec::new();
        if run.spec.mode != RunMode::InWorld {
            replies.push(payload_packet(
                instance_id,
                run.spec.game_id,
                if result.won {
                    "OnGameWonMsg"
                } else {
                    "OnGameLostMsg"
                },
            )?);
        }
        replies.extend(result_packets(
            instance_id,
            run.spec.game_id,
            result.won,
            result.stars,
            result.elapsed_seconds,
            score_i32,
        )?);
        // The wheel lands on a slot the winner can wear, ahead of 39/19 so the score screen holds
        // its index before the spin; the slot pays inside the win's own grant.
        let prize = (wheel.filter(|_| result.won))
            .map(|wheel| match settlement {
                Some((state, _)) => wheel.for_player(&state.inventory, state.gender),
                None => wheel.clone(),
            })
            .filter(Wheel::shows)
            .and_then(|wheel| wheel.prize(instance_id));
        if let Some(prize) = &prize {
            let at = replies.len().saturating_sub(1);
            replies.insert(at, wheel_land_packet(instance_id, run.spec.game_id, prize));
        }
        let mut prized = settlement.map(|(_, grant)| grant.clone());
        if let (Some(grant), Some(prize)) = (prized.as_mut(), &prize) {
            grant.coins = grant.coins.saturating_add(prize.coins());
            if let Some((definition_id, count)) = prize.item() {
                grant.items.push(ItemGrant { definition_id, count });
            }
        }

        let (reward_state, reward_packets) = if let (Some((state, _)), Some(grant)) = (settlement, &prized) {
            let key = format!("minigame-run:{instance_id}");
            let (next, packets) = apply_grant(state, grant, &key)?;
            (Some(next), packets)
        } else {
            (None, Vec::new())
        };

        let terminal = if result.won {
            RunState::Won
        } else {
            RunState::Lost
        };
        if let Some(run) = self.current.as_mut() {
            run.state = terminal;
            run.score = score;
            // The wheel's stop report (39/46) is then accepted once (`handle_client`).
            if prize.is_some() {
                run.wheel_entry = Some(WheelEntry { type_id: 1, body: Vec::new() });
            }
        }
        Ok(RunOutcome {
            accepted: true,
            changed: true,
            state: Some(terminal),
            replies,
            reward_packets,
            reward_state,
            card_ticket: None,
        })
    }

    pub fn start(&mut self, instance_id: i32) -> io::Result<RunOutcome> {
        let Some(run) = self.current.as_ref() else {
            return Ok(RunOutcome::default());
        };
        if run.instance_id != instance_id
            || run.state != RunState::Offered
            || (run.spec.mode == RunMode::CardClient && !run.ticketed)
        {
            return Ok(RunOutcome::default());
        }
        let mut replies = match &run.spec.mode {
            RunMode::Flash { movie } => vec![
                start_ack_packet(run.instance_id, run.spec.game_id),
                flash_launch_packet(movie),
            ],
            RunMode::Encounter {
                encounter_id,
                player_guid,
            } => vec![
                encounter_started_packet(*encounter_id, run.instance_id, *player_guid),
                // The 39/16 join never flags its state as an encounter (`009bfdb0` passes 0
                // to `009beb70`), so 41/2's `009b9500` skips it. 39/17 (`009b9550`) is what
                // starts it and shows the game HUD (`009b6aa0`). (R) 41/2 stays as before: on
                // such a state it only sets client byte +0x780 (`008a9200`) and a loader flag
                // (`008a8a30`).
                start_ack_packet(run.instance_id, run.spec.game_id),
            ],
            // 39/17 runs the card manager's `Startup` (`00ad47f0`) on the ticket 39/0x28 stored.
            RunMode::CardClient | RunMode::InWorld => {
                vec![start_ack_packet(run.instance_id, run.spec.game_id)]
            }
        };
        // (R) Ahead of 39/17, the Sanctuary fork's order: the HUD opens on the rows it finds.
        let goals = (run.spec.objectives.iter())
            .flat_map(|goal| [goal_row_packet(goal), goal_activate_packet(goal)]);
        // An in-world run's goals open one at a time, and the win and bonus goals never show.
        if run.spec.mode != RunMode::InWorld {
            replies.splice(0..0, goals);
        }
        self.current.as_mut().unwrap().state = RunState::Starting;
        Ok(RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Starting),
            replies,
            ..Default::default()
        })
    }

    /// Activity readiness completes the start handshake. It never grants.
    pub fn started(&mut self, instance_id: i32) -> RunOutcome {
        let Some(run) = self.current.as_mut() else {
            return RunOutcome::default();
        };
        if run.instance_id != instance_id || run.state != RunState::Starting {
            return RunOutcome::default();
        }
        run.state = RunState::Playing;
        RunOutcome {
            accepted: true,
            changed: true,
            state: Some(RunState::Playing),
            ..Default::default()
        }
    }

    fn retire(&mut self, state: RunState) {
        if let Some(mut run) = self.current.take() {
            run.state = state;
            self.last = Some(run);
        }
    }
}

/// 39/16 info record: reader `009bfc50` / body reader `009bdd70`.
fn info_packet(instance_id: i32, spec: &RunSpec) -> io::Result<Vec<u8>> {
    let mut bytes = family39_header(16, instance_id, spec.game_id);
    info_body(&mut bytes, spec)?;
    bytes.extend(0_i32.to_le_bytes());
    Ok(bytes)
}

/// L937 (R): 39/68 `MiniGameUpdateRewardPacket` (sub-opcode from the client's constructor, see
/// `restoration/piece_063.rs`): the info body again, of which the client keeps the three reward
/// bundles. The body layout is the community fork's; no capture shows it.
pub(crate) fn reward_update_packet(instance_id: i32, spec: &RunSpec) -> io::Result<Vec<u8>> {
    let mut bytes = family39_header(68, instance_id, spec.game_id);
    info_body(&mut bytes, spec)?;
    Ok(bytes)
}

/// The info record after its header, up to but excluding the trailing ignored dword.
fn info_body(bytes: &mut Vec<u8>, spec: &RunSpec) -> io::Result<()> {
    for value in [
        spec.name_id,
        spec.icon_id,
        spec.description_id,
        spec.difficulty,
        spec.profile_type,
        spec.type_id,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(u8::from(spec.members_only));
    bytes.extend(&spec.reward_bundles);
    let goal_count = i32::try_from(spec.objectives.len()).map_err(invalid)?;
    bytes.extend(goal_count.to_le_bytes());
    for goal in &spec.objectives {
        goal.encode(bytes);
    }
    bytes.extend(spec.flags);
    bytes.extend(
        i32::try_from(spec.preload_file.len())
            .map_err(invalid)?
            .to_le_bytes(),
    );
    bytes.extend(spec.preload_file.as_bytes());
    // Remaining ids/flags are partly unnamed by the client. Values match the
    // accepted cooking/smelting/forging writers; treating them as defaults is (R).
    bytes.extend(1_i32.to_le_bytes());
    bytes.push(1);
    bytes.extend(spec.game_id.to_le_bytes());
    bytes.extend([0, 0, 0, u8::from(spec.hidden_offer)]);
    bytes.extend(0_i32.to_le_bytes());
    Ok(())
}

/// 47/1 (dispatch `00a91bf0`, reader `00a8d1f0`, row `00cb81e0`): the goal's row in the in-game
/// Goals panel, `BaseClient.ObjectiveHelper`. The panel opens once it holds a row (`ObjectiveWindow`).
pub fn goal_row_packet(goal: &Goal) -> Vec<u8> {
    let mut bytes = FAMILY_UI.to_le_bytes().to_vec();
    bytes.push(1);
    for value in [goal.id, 0, goal.name_id] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([u8::from(goal.bonus), u8::from(goal.members_only)]);
    bytes.extend(goal.category.to_le_bytes());
    bytes.push(0);
    bytes.extend(goal.total.to_le_bytes());
    bytes
}

/// 45/1 ObjectiveActivatePacket (reader `009b56d0`, apply `009ad510`): the goal the offer listed
/// under this id takes its total and turns InProgress.
pub fn goal_activate_packet(goal: &Goal) -> Vec<u8> {
    let mut bytes = FAMILY_OBJECTIVE.to_le_bytes().to_vec();
    bytes.push(1);
    bytes.extend(goal.id.to_le_bytes());
    bytes.extend(goal.total.to_le_bytes());
    bytes
}

/// 47/2 and 45/2 (readers `00a8d330`, `009b5740`): a goal's count moved. The panel row and the
/// offer's record each keep their own copy.
pub fn goal_progress_packets(goal: u32, count: u32) -> [Vec<u8>; 2] {
    [FAMILY_UI, FAMILY_OBJECTIVE].map(|family| {
        let mut bytes = family.to_le_bytes().to_vec();
        bytes.push(2);
        bytes.extend(goal.to_le_bytes());
        bytes.extend(count.to_le_bytes());
        bytes
    })
}

/// 47/3 and 45/3 (`00a8d0a0`, `009b2690`): the goal is met. 45/3's last word adds to the client's
/// per-category total (`009b6700`); ours is 0 until a goal's value is known (R).
pub fn goal_done_packets(goal: u32) -> [Vec<u8>; 2] {
    let mut panel = FAMILY_UI.to_le_bytes().to_vec();
    panel.push(3);
    panel.extend(goal.to_le_bytes());
    let mut record = FAMILY_OBJECTIVE.to_le_bytes().to_vec();
    record.push(3);
    for word in [goal, 0, 0] {
        record.extend(word.to_le_bytes());
    }
    [panel, record]
}

/// The Goals panel emptied for the next run (A73: each later battle listed every earlier one's
/// goals). 47/5 (dispatch `00a91bf0` case 5, no body) is `ObjectiveWindowHide` (`00a89b60`): it
/// empties the rows' data source (`00cb7e20`, Frida 11-30: one row, then none) and hides the panel,
/// but the panel's Flash list keeps what it drew. Only Lua `ObjectiveWindow:Clear` resets that,
/// and a battle's card (`MinigameStartScreen:Show`) never calls it, unlike the older
/// `MiniGameHandler:OpenStartScreen`; so 47/7 ExecuteScript calls it.
pub fn goal_panel_clear_packets() -> Vec<Vec<u8>> {
    let mut hide = FAMILY_UI.to_le_bytes().to_vec();
    hide.push(5);
    std::iter::once(hide)
        .chain(crate::base_ui::execute_script("ObjectiveWindow.Clear", &[]).ok())
        .collect()
}

/// 47/4 and 45/4 (`00a8d0e0`, `009b4600`): the goal is broken.
pub fn goal_failed_packets(goal: u32) -> [Vec<u8>; 2] {
    [FAMILY_UI, FAMILY_OBJECTIVE].map(|family| {
        let mut bytes = family.to_le_bytes().to_vec();
        bytes.push(4);
        bytes.extend(goal.to_le_bytes());
        bytes
    })
}

/// Which unusual settlement a caller chose by name (see [`MinigameRuns::finish`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Payout {
    Strict,
    UnpaidWin,
    PaidLoss,
}

/// Server acknowledgement 39/17; client reader `009b9550`.
fn start_ack_packet(instance_id: i32, game_id: i32) -> Vec<u8> {
    family39_header(17, instance_id, game_id)
}

/// T765: 39/0x28 `TradingCardStartGamePacket` (reader `009b7f30`): the run's header, then the
/// 64-bit launch ticket as two i32 halves, low then high. `DispatchMiniGamePacket`
/// (`009bf890`) finds the run by instance id and, for type 16, hands both halves to the card
/// manager (slot 25 `00ad32e0`: +0x2ba98, +0x2ba9c), which passes them to the DLL as
/// `--ticket=%llu`.
pub fn card_start_packet(request: CardTicketRequest, ticket: u64) -> Vec<u8> {
    let mut bytes = family39_header(0x28, request.instance_id, request.game_id);
    bytes.extend((ticket as u32).to_le_bytes());
    bytes.extend(((ticket >> 32) as u32).to_le_bytes());
    bytes
}

/// Client Flash launch 26/12; handler `00aa0a10` and `StartFlashMiniGameUi` `009bd650`.
fn flash_launch_packet(movie: &str) -> Vec<u8> {
    let mut bytes = [FAMILY_COMMAND.to_le_bytes(), 12_u16.to_le_bytes()].concat();
    for value in ["MiniGameFlash", movie] {
        bytes.extend((value.len() as i32).to_le_bytes());
        bytes.extend(value.as_bytes());
    }
    bytes.push(0);
    bytes
}

/// Encounter started packet 41/2; client dispatcher `00aa36c0`, body reader `00a9f760`.
fn encounter_started_packet(encounter_id: i32, instance_id: i32, player_guid: u64) -> Vec<u8> {
    let mut bytes = encounter_packet(2, encounter_id, instance_id);
    bytes.extend(player_guid.to_le_bytes());
    bytes.push(0);
    bytes
}

/// Encounter header `u16 41 | u16 sub | i32 encounter | i32 instance` (reader `008d6690`); alone
/// it is the whole 41/107 body (`00a9f990`).
pub(crate) fn encounter_packet(sub: u16, encounter_id: i32, instance_id: i32) -> Vec<u8> {
    let mut bytes = [FAMILY_ENCOUNTER.to_le_bytes(), sub.to_le_bytes()].concat();
    bytes.extend(encounter_id.to_le_bytes());
    bytes.extend(instance_id.to_le_bytes());
    bytes
}

/// Movie command 39/14: NUL-inclusive length, read by `009b89e0`.
pub(crate) fn payload_packet(
    instance_id: i32,
    game_id: i32,
    message: &str,
) -> io::Result<Vec<u8>> {
    let mut bytes = family39_header(14, instance_id, game_id);
    let length = i32::try_from(message.len() + 1).map_err(invalid)?;
    bytes.extend(length.to_le_bytes());
    bytes.extend(message.as_bytes());
    bytes.push(0);
    Ok(bytes)
}

/// Ordered terminal sequence: 39/18 (`009ad480`), 39/47 (`009bb030` /
/// row reader `009b2b30`), then 39/19 (`009bf190`).
fn result_packets(
    instance_id: i32,
    game_id: i32,
    won: bool,
    stars: u32,
    elapsed_seconds: u32,
    score: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let stars = i32::try_from(stars).map_err(invalid)?;
    let elapsed = i32::try_from(elapsed_seconds).map_err(invalid)?;
    let mut game_over = family39_header(18, instance_id, game_id);
    game_over.push(u8::from(won));
    for value in [stars, elapsed, score] {
        game_over.extend(value.to_le_bytes());
    }

    let mut scores = family39_header(47, instance_id, game_id);
    scores.extend(1_i32.to_le_bytes());
    let name = b"scoreTotalScore";
    scores.extend((name.len() as i32).to_le_bytes());
    scores.extend(name);
    for value in [-1_i32, 4, -1, -1, score] {
        scores.extend(value.to_le_bytes());
    }
    Ok(vec![
        game_over,
        scores,
        state_remove_packet(instance_id, game_id),
    ])
}

/// The client's `39/19` result-screen reader is `009bf190`; its automatic
/// `39/7` acknowledgement is not the player's result Close. Every minigame
/// terminal path (results, cancel, lobby timeout) reuses this one header writer.
pub(crate) fn state_remove_packet(instance_id: i32, game_id: i32) -> Vec<u8> {
    family39_header(19, instance_id, game_id)
}

/// Prize-wheel landing 39/45: the header, then one whole RewardBundleBase holding `entry`
/// (`009b9700` reads it through `008e7930`, which needs the bundle's 69 bytes before any entry;
/// a bare entry ran the reader out, so `StopMiniGameLootWheelAt` `009b6da0` never ran and the
/// wheel never turned). The client matches the entry against the preview's entries. The caller
/// supplies the entry's type and the body its client reader takes (34 bytes for an Item).
fn wheel_prize_packet(instance_id: i32, game_id: i32, entry: &RewardBundleRow) -> Vec<u8> {
    let mut bytes = family39_header(45, instance_id, game_id);
    bytes.extend(reward_bundle(0, std::slice::from_ref(entry)));
    bytes
}

pub(crate) fn family39_header(sub: u8, instance_id: i32, game_id: i32) -> Vec<u8> {
    let mut bytes = FAMILY_MINIGAME.to_le_bytes().to_vec();
    bytes.push(sub);
    for value in [instance_id, -1, game_id] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn validate_asset_name(name: &str) -> io::Result<()> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        return Err(invalid("invalid minigame movie name"));
    }
    Ok(())
}

/// The text of a client 39/14 movie message: the 15-byte minigame header, the text length
/// with its NUL at 15, then the NUL-terminated UTF-8 text (1..=4,095 bytes). L108: the one
/// decoder the movie engines share instead of a copy each.
pub fn movie_text(packet: &[u8]) -> io::Result<&str> {
    let malformed = || invalid("malformed minigame movie message");
    if packet.get(..3) != Some(&[39, 0, 14][..]) {
        return Err(malformed());
    }
    let size = packet
        .get(15..19)
        .map(|size| u32::from_le_bytes([size[0], size[1], size[2], size[3]]))
        .ok_or_else(malformed)?;
    let body = packet.get(19..).ok_or_else(malformed)?;
    if !(2..=MAX_MOVIE_TEXT).contains(&size) || u32::try_from(body.len()) != Ok(size) {
        return Err(malformed());
    }
    let text = body.strip_suffix(&[0]).ok_or_else(malformed)?;
    std::str::from_utf8(text).map_err(invalid)
}

fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    let field = &bytes[offset..offset + 4];
    i32::from_le_bytes([field[0], field[1], field[2], field[3]])
}

fn invalid(error: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

#[cfg(test)]
mod goal_count_tests {
    use super::*;
    use crate::{artifact_hunt, checkers, harvesting, mail_sorting, mining::Type8Engine};
    use serde_json::Value;
    use std::path::Path;

    const GOAL_BYTES: usize = 12 + 1 + 69 + 16 + 1 + 4;

    /// Mark, failure flag and category of each goal in a 39/16.
    fn offered(info: &[u8]) -> Vec<(bool, bool, u32)> {
        let word = |at: usize| u32::from_le_bytes(info[at..at + 4].try_into().unwrap());
        assert_eq!(info[..3], [39, 0, 16]);
        let mut at = 3 + 12 + 24 + 1;
        for _ in 0..3 {
            at += 69 + word(at + 61) as usize * (4 + 34);
        }
        let goals = info[at + 4..].chunks(GOAL_BYTES).take(word(at) as usize);
        goals
            .map(|goal| {
                let word = |at: usize| u32::from_le_bytes(goal[at..at + 4].try_into().unwrap());
                (goal[12] != 0, word(94) != 0, word(99))
            })
            .collect()
    }

    /// With every goal done, the client's "done" and "there are" agree on both rows of the board.
    fn check(game: &str, info: &[u8]) -> usize {
        let goals = offered(info);
        let count = |keep: &dyn Fn(&(bool, bool, u32)) -> bool| goals.iter().filter(|goal| keep(goal)).count();
        // `009b6700` leaves out only an unmarked goal to avoid, as `009ad620` does.
        let counted = |goal: &(bool, bool, u32)| goal.0 || !goal.1;
        let done = [
            count(&|goal| counted(goal) && goal.2 <= 1),
            count(&|goal| counted(goal) && (2..=5).contains(&goal.2)),
        ];
        let there = [count(&|goal| !goal.0 && !goal.1), count(&|goal| goal.0)];
        assert_eq!(done, there, "{game}: goals, bonus goals");
        goals.len()
    }

    fn offer(mode: RunMode, objectives: Vec<Goal>) -> Vec<u8> {
        let mut spec = RunSpec::empty(1, 14, mode);
        spec.objectives = objectives;
        MinigameRuns::new(1).unwrap().offer(spec).unwrap().replies.remove(0)
    }

    /// Every "goals" list of [`Goal`]s in a content file.
    fn lists(value: &Value, found: &mut Vec<Vec<Goal>>) {
        match value {
            Value::Object(map) => {
                let goals = map.get("goals").cloned().map(serde_json::from_value);
                found.extend(goals.and_then(Result::ok).filter(|goals: &Vec<Goal>| !goals.is_empty()));
                map.values().for_each(|value| lists(value, found));
            }
            Value::Array(values) => values.iter().for_each(|value| lists(value, found)),
            _ => {}
        }
    }

    #[test]
    fn every_games_result_board_counts_its_goals_right() {
        let flash = || RunMode::Flash { movie: "game.gfx".into() };
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let mut goals = check("checkers", &offer(flash(), checkers::goals()));
        for file in ["tower_defense.json", "chess.json"] {
            let content = serde_json::from_slice(&std::fs::read(directory.join(file)).unwrap()).unwrap();
            let mut found = Vec::new();
            lists(&content, &mut found);
            assert!(!found.is_empty(), "{file} has goals");
            goals += found.into_iter().map(|list| check(file, &offer(flash(), list))).sum::<usize>();
        }
        let boards = [
            Type8Engine::load(&directory, "mining.json", 18, 1, None).unwrap(),
            Type8Engine::load(&directory, harvesting::CONTENT_FILE, 111, 1, None).unwrap(),
            mail_sorting::load(&directory, None).unwrap(),
            artifact_hunt::load(&directory, None).unwrap(),
        ];
        for engine in boards {
            let games: Vec<i32> = engine.games().map(|(id, _)| id).collect();
            for id in games {
                let mut engine = engine.clone();
                let begun = engine.begin_game(Some(id), engine.profile_id()).unwrap();
                goals += check(&format!("match-three game {id}"), &begun.replies[0]);
            }
        }
        assert!(goals > 250, "only {goals} goals seen");
    }

    #[test]
    fn a_world_challenges_steps_keep_their_banner() {
        let step = Goal { category: 2, bonus: false, ..checkers::goals().remove(0) };
        assert!(!offered(&offer(RunMode::InWorld, vec![step]))[0].0);
    }
}
