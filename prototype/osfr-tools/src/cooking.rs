//! Original Cooking GFx protocol with reconstructed phase tuning.
//!
//! The caller must stage this clonable service together with inventory, apply
//! `transaction` atomically, and persist before committing either state. The
//! Movie reports are validated, not simulated. Game46 selection and phase tuning
//! remain reconstructed; recipe rewards come from the local catalog.
use crate::activity_portal::OfferText;
use crate::recipe_book::{assign_stat, has_ingredients};
use crate::recipes::{CraftingJob, RecipeCatalog, RecipeFile};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

const GAME: i32 = 46;
const PROFILE: i32 = 45;
const MAX_CONTENT: u64 = 32 * 1024;
const MAX_PAYLOAD: usize = 4096;
const FIRST_INSTANCE: i32 = 46_000_001;
const STAGES: [i32; 6] = [1, 2, 3, 6, 17, 7];
const INGREDIENTS: [i32; 6] = [10, 24, 40, 49, 46, 46];

// Indices in the validated cooking.json phase templates, in movie order.
// The soup and goulash use the same five operations but prepare the leaf
// and fruit in opposite orders. Keep the existing six-round reconstruction
// for recipes whose full sequence or stage tuning is not supported here.
struct PhasePlan {
    templates: &'static [usize],
    leaf: i32,
    fruit: i32,
}

impl CookingState {
    fn plan(&self) -> PhasePlan {
        // Version 1 runs were always offered all six rows, even for these recipes.
        match (self.version, self.active_recipe_key.as_deref()) {
            (2, Some("chef.savory_spiralmint_soup")) => PhasePlan {
                templates: &[1, 2, 3, 4, 5],
                leaf: 26,  // Spiralmint
                fruit: 39, // Bumbleberry
            },
            (2, Some("chef.glerga_s_gourmet_goulash")) => PhasePlan {
                templates: &[2, 1, 3, 4, 5],
                leaf: 24,  // Rainleaf
                fruit: 41, // Stainberry
            },
            _ => PhasePlan {
                templates: &[0, 1, 2, 3, 4, 5],
                leaf: INGREDIENTS[1],
                fruit: INGREDIENTS[2],
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Content {
    schema_version: u32,
    game_id: i32,
    profile_id: i32,
    name_id: i32,
    description_id: i32,
    icon_id: i32,
    reconstructed_phase_values: bool,
    phase_notice: String,
    phases: Vec<Phase>,
    recipe: RecipeSelector,
}

/// The 19 caret-separated columns read by CookingGameServer.OnLevelData.
#[derive(Clone, Debug, Deserialize)]
struct Phase {
    id: i32,
    sequence: i32,
    duration: i32,
    objective_id: i32,
    start_id: i32,
    end_id: i32,
    stage_type: i32,
    data: [i32; 11],
}
impl Phase {
    fn row(&self, game_id: i32, sequence: i32, plan: &PhasePlan) -> String {
        let mut values = vec![
            self.id,
            game_id,
            sequence,
            self.duration,
            self.objective_id,
            self.start_id,
            self.end_id,
            self.stage_type,
        ];
        values.push(match self.stage_type {
            2 => plan.leaf,
            3 => plan.fruit,
            _ => self.data[0],
        });
        values.extend_from_slice(&self.data[1..]);
        values
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join("^")
            + "^"
    }
}

#[derive(Clone, Debug, Deserialize)]
struct RecipeSelector {
    #[serde(default = "default_recipe_key")]
    key: String,
}

#[derive(Clone, Debug)]
struct Recipe {
    job_rank: Option<u8>,
    game_id: Option<i32>,
    consumes: Vec<(i32, u32)>,
    product_definition_id: i32,
    product_quantity: u32,
    experience_points: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CookingState {
    pub version: u32,
    pub next_instance_id: i32,
    pub completed: u32,
    #[serde(default)]
    pub active_recipe_key: Option<String>,
    pub active: Option<CookingRun>,
}
impl Default for CookingState {
    fn default() -> Self {
        Self {
            version: 1,
            next_instance_id: FIRST_INSTANCE,
            completed: 0,
            active_recipe_key: None,
            active: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum CookingPhase {
    Offered,
    Playing,
    Won,
    Lost,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CookingRun {
    pub instance_id: i32,
    pub phase: CookingPhase,
    pub data_sent: bool,
    pub round_stats: [[Option<f64>; 4]; 6],
    pub game_stats: [Option<f64>; 4],
    pub score: u32,
}

/// Per-job alias of the shared completion transaction (`recipe_book::CraftTransaction`).
pub type CookingTransaction = crate::recipe_book::CraftTransaction;

/// Per-job alias of the shared completion record (`recipe_book::CraftOutcome`).
pub type CookingOutcome = crate::recipe_book::CraftOutcome;

#[derive(Clone, Debug)]
pub struct Cooking {
    content: Arc<Content>,
    offers: Arc<BTreeMap<i32, OfferText>>,
    recipes: Arc<HashMap<String, Recipe>>,
    state: CookingState,
    // Native results are connection-local; persisted recipe progress is unchanged.
    results_presented: bool,
    /// `minigame_rewards.json` from the content directory; empty without it (C4, C9).
    rewards: Arc<crate::minigame::MinigameRewards>,
    /// The player's gender for the wheel's wearable slots, set before a start (0 shows all).
    wearer: i32,
}

impl Cooking {
    pub fn load(directory: &Path, state: Option<CookingState>) -> io::Result<Self> {
        crate::content_cache::cloned(directory, "cooking", || Self::load_content(directory))?
            .restore(state.unwrap_or_default())
    }

    fn load_content(directory: &Path) -> io::Result<Self> {
        let path = directory.join("cooking.json");
        if fs::metadata(&path)?.len() > MAX_CONTENT {
            return Err(invalid("cooking content too large"));
        }
        let mut bytes = Vec::new();
        fs::File::open(&path)?
            .take(MAX_CONTENT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_CONTENT {
            return Err(invalid("cooking content too large"));
        }
        let content: Content = serde_json::from_slice(&bytes).map_err(invalid)?;
        let recipes = load_recipes(directory)?;
        validate_content(&content, &recipes)?;
        Ok(Self {
            content: Arc::new(content),
            offers: Arc::new(crate::activity_portal::offer_texts(directory)?),
            recipes: Arc::new(recipes),
            state: CookingState::default(),
            results_presented: false,
            rewards: Arc::new(crate::minigame::MinigameRewards::load(directory)?),
            wearer: 0,
        })
    }

    /// This content with one character's save, checked against it.
    fn restore(mut self, mut state: CookingState) -> io::Result<Self> {
        // The recipe of a mod that is off, also when it was finished long ago. A run of it takes
        // its materials only at the end, so nothing is lost with it.
        if (state.active_recipe_key.as_ref()).is_some_and(|key| !self.recipes.contains_key(key)) {
            (state.active_recipe_key, state.active) = (None, None);
        }
        Self::validate_state(&state)?;
        self.state = state;
        Ok(self)
    }
    pub fn state(&self) -> &CookingState {
        &self.state
    }
    pub fn active(&self) -> bool {
        self.state.active.is_some()
    }
    /// The file's own recipe, the opening's. `recipe_key` and `requirements` follow the last run.
    pub fn opening_recipe_key(&self) -> &str {
        &self.content.recipe.key
    }
    pub fn opening_requirements(&self) -> &[(i32, u32)] {
        &self.recipes[&self.content.recipe.key].consumes
    }
    pub fn requirements(&self) -> &[(i32, u32)] {
        &self.selected_recipe().consumes
    }
    pub fn recipe_key(&self) -> &str {
        self.state
            .active_recipe_key
            .as_deref()
            .unwrap_or(&self.content.recipe.key)
    }

    pub fn validate_state(state: &CookingState) -> io::Result<()> {
        if !matches!(state.version, 1 | 2)
            || state.next_instance_id < FIRST_INSTANCE
            || state.completed > (state.next_instance_id - FIRST_INSTANCE) as u32
            || state
                .active_recipe_key
                .as_ref()
                .is_some_and(String::is_empty)
        {
            return Err(invalid("invalid cooking state"));
        }
        if let Some(a) = &state.active {
            if a.instance_id < FIRST_INSTANCE
                || a.instance_id >= state.next_instance_id
                || a.score > 1_000_000_000
                || a.round_stats
                    .iter()
                    .flatten()
                    .chain(a.game_stats.iter())
                    .flatten()
                    .any(|n| !n.is_finite() || *n < 0.0 || *n > 1_000_000_000.0)
                || (!a.data_sent && a.round_stats.iter().flatten().any(Option::is_some))
                || (a.phase == CookingPhase::Offered && a.data_sent)
            {
                return Err(invalid("invalid saved cooking run"));
            }
            let rounds = state.plan().templates.len();
            if a.round_stats[rounds..].iter().flatten().any(Option::is_some) {
                return Err(invalid("saved cooking round outside recipe"));
            }
            let mut unfinished = false;
            for round in &a.round_stats[..rounds] {
                for (kind, value) in round.iter().enumerate() {
                    if let Some(value) = value {
                        if (kind == 3 && *value > 3600.0) || (kind != 3 && value.fract() != 0.0) {
                            return Err(invalid("invalid saved cooking round statistic"));
                        }
                    }
                }
                if unfinished && round.iter().any(Option::is_some) {
                    return Err(invalid("unordered saved cooking rounds"));
                }
                unfinished |= round.iter().any(Option::is_none);
            }
            for (kind, value) in a.game_stats.iter().enumerate() {
                if let Some(value) = value {
                    if unfinished
                        || (kind != 0 && value.fract() != 0.0)
                        || (kind == 0 && *value > 21_600.0)
                    {
                        return Err(invalid("invalid saved final cooking statistic"));
                    }
                }
            }
            if a.phase == CookingPhase::Won
                && (!a.data_sent
                    || unfinished
                    || state.completed == 0
                    || a.game_stats.iter().any(Option::is_none))
            {
                return Err(invalid("invalid saved cooking victory"));
            }
            if a.phase == CookingPhase::Won {
                validate_totals(a, rounds)?;
            }
        }
        Ok(())
    }

    /// (R) Compatibility entry for the default recipe; the gateway must use
    /// `begin_recipe` with learned state, rank, and actual inventory.
    pub fn begin(&mut self, profile: i32) -> io::Result<CookingOutcome> {
        let key = self.content.recipe.key.clone();
        let available = self
            .recipes
            .get(&key)
            .ok_or_else(|| invalid("unknown cooking recipe"))?
            .consumes
            .clone();
        self.begin_recipe(profile, &key, u8::MAX, true, &available)
    }

    /// Starts a catalog recipe only when it is learned, rank-unlocked, and
    /// all exact ingredient counts are available. The gateway supplies those
    /// player-specific facts; every rejection occurs before state mutation.
    pub fn begin_recipe(
        &mut self,
        profile: i32,
        recipe_key: &str,
        job_rank: u8,
        learned: bool,
        available: &[(i32, u32)],
    ) -> io::Result<CookingOutcome> {
        if profile != PROFILE || self.active() {
            return Err(invalid("cooking requires an idle Chef"));
        }
        let recipe = self
            .recipes
            .get(recipe_key)
            .ok_or_else(|| invalid("unknown cooking recipe"))?;
        if !learned
            || recipe.job_rank.is_some_and(|required| job_rank < required)
            || !has_ingredients(recipe.consumes.iter().copied(), available)
        {
            return Err(invalid(
                "cooking recipe is locked or ingredients are missing",
            ));
        }
        let id = self.state.next_instance_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| invalid("cooking instance IDs exhausted"))?;
        self.state.version = 2;
        self.state.next_instance_id = next;
        self.state.active_recipe_key = Some(recipe_key.to_owned());
        self.state.active = Some(CookingRun {
            instance_id: id,
            phase: CookingPhase::Offered,
            data_sent: false,
            round_stats: [[None; 4]; 6],
            game_stats: [None; 4],
            score: 0,
        });
        self.results_presented = false;
        Ok(CookingOutcome {
            replies: vec![self.info_packet(id)],
            changed: true,
            ..Default::default()
        })
    }

    fn selected_recipe(&self) -> &Recipe {
        let key = self
            .state
            .active_recipe_key
            .as_deref()
            .unwrap_or(&self.content.recipe.key);
        &self.recipes[key]
    }

    pub(crate) fn perfect_fruit_smash(&self) -> bool {
        // GameData.STAT_ROUND_PERFECT_ACTIONS is 2. Other rounds and the
        // whole-game total include perfect hits that were not fruit smashes.
        const PERFECT: usize = 2;
        self.state.active.as_ref().is_some_and(|run| {
            run.phase == CookingPhase::Won
                && self.state.plan().templates.iter().zip(&run.round_stats).any(|(&i, stats)| {
                    STAGES[i] == 3 && stats[PERFECT].is_some_and(|n| n >= 1.0)
                })
        })
    }

    fn selected_game_id(&self) -> i32 {
        // (R) Unbound Chef recipes currently reuse the reconstructed sample movie.
        self.selected_recipe()
            .game_id
            .unwrap_or(self.content.game_id)
    }

    pub fn cancel(&mut self) -> CookingOutcome {
        let Some(a) = self.state.active.take() else {
            return CookingOutcome::default();
        };
        let replies = if self.results_presented {
            vec![]
        } else {
            vec![header_with_game(19, a.instance_id, self.selected_game_id())]
        };
        self.results_presented = false;
        CookingOutcome {
            replies,
            changed: true,
            ..Default::default()
        }
    }

    pub fn handle(&mut self, inner: &[u8]) -> io::Result<CookingOutcome> {
        if inner.len() < 2 || inner[..2] != 39_u16.to_le_bytes() {
            return Ok(CookingOutcome::default());
        }
        if inner.len() < 15 {
            return Err(invalid("truncated minigame header"));
        }
        let sub = inner[2];
        if !matches!(sub, 5 | 6 | 7 | 14) {
            return Ok(CookingOutcome::default());
        }
        let id = read_i32(inner, 3);
        let group = read_i32(inner, 7);
        let game = read_i32(inner, 11);
        // Parse first even when inactive; malformed recognized packets are rejected.
        let message = if sub == 14 {
            Some(decode_payload(inner)?)
        } else {
            if inner.len() != 15 {
                return Err(invalid("malformed minigame start request"));
            }
            None
        };
        let Some(a) = &self.state.active else {
            return Ok(CookingOutcome::default());
        };
        if sub == 7 {
            // Native removal ACK precedes the player's results Close26/42.
            // Retain terminal state/economy until that existing close handler.
            return Ok(CookingOutcome::default());
        }
        if sub == 6 {
            // Original Ui.QuitMiniGame00c17470 ->00939100 ->009be8e0 ->
            //009bdc60(6,-1,-1) serializes the current instance with both
            // sentinels. Ordinary Quit cancels only a pre-win run; terminal
            // Won/Lost state and economy stay until the actual results
            // Close26/42, and no transaction is created.
            if !matches!(a.phase, CookingPhase::Offered | CookingPhase::Playing)
                || id != a.instance_id
                || group != -1
                || game != -1
            {
                return Ok(CookingOutcome::default());
            }
            return Ok(self.cancel());
        }
        let game_id = self.selected_game_id();
        // Native RequestStartGame 009be7d0 -> 009bdc60 sends GameId=-1,
        // binding the request through its current instance. Accept that sentinel
        // only at the offered start boundary. Native SendPayload009be6b0 ->
        // constructor009b09d0 also uses -1 after launch; bind those messages by
        // active instance/group and keep their full phase/schema validation.
        let native_offer_start = sub == 5 && a.phase == CookingPhase::Offered && game == -1;
        let native_payload = sub == 14 && a.phase != CookingPhase::Offered && game == -1;
        if id != a.instance_id
            || group != -1
            || (game != game_id && !native_offer_start && !native_payload)
        {
            return Ok(CookingOutcome::default());
        }
        if sub == 5 {
            let launch = a.phase == CookingPhase::Offered;
            let mut replies = vec![header_with_game(17, id, game_id)];
            if launch {
                // Native start acknowledgement only changes the state/HUD.
                // Command26/12 is what invokes MiniGameFlash:Show with the GFx.
                replies.push(launch_packet());
                if let Some(run) = self.state.active.as_mut() {
                    run.phase = CookingPhase::Playing;
                }
            }
            return Ok(CookingOutcome {
                replies,
                changed: launch,
                ..Default::default()
            });
        }
        // Clone and commit only after the complete message has been validated.
        let mut next = self.state.clone();
        let (Some(a), Some(message)) = (next.active.as_mut(), message) else {
            return Ok(CookingOutcome::default());
        };
        let mut out = CookingOutcome::default();
        let plan = self.state.plan();
        let rounds = plan.templates.len();
        let fields: Vec<_> = message.split('\t').collect();
        match fields.as_slice() {
            ["OnConnectMsg"] | ["FRServer_Connect"] => {}
            ["FRServer_ReadyForGameData"] => {
                if a.phase != CookingPhase::Playing {
                    return Ok(out);
                }
                // Reliable replies already retransmit. Re-appending phase
                // data to a running movie would reset its local game instance.
                if a.data_sent {
                    return Ok(out);
                }
                let mut messages = vec![format!("OnGameDataMsg\t{game_id}")];
                messages.extend(plan.templates.iter().enumerate().map(|(index, &template)| {
                    let row = self.content.phases[template].row(game_id, index as i32 + 1, &plan);
                    format!("OnPhaseDataMsg\t{row}")
                }));
                messages.push("OnDataComplete".into());
                out.replies = messages
                    .iter()
                    .map(|s| payload_packet_with_game(id, s, game_id))
                    .collect::<io::Result<_>>()?;
                a.data_sent = true;
                a.phase = CookingPhase::Playing;
            }
            ["FRServer_StatUpdate", stage, kind, value] => {
                if a.phase != CookingPhase::Playing || !a.data_sent {
                    return Err(invalid("cooking statistics before data"));
                }
                let stage: i32 = stage.parse().map_err(invalid)?;
                let kind: usize = kind.parse().map_err(invalid)?;
                // Original UpdateStats omits the FScommand closing quote.
                // Native162238 preserves one ')' on this final numeric field.
                let value = value.strip_suffix(')').unwrap_or(value);
                let value: f64 = value.parse().map_err(invalid)?;
                if !value.is_finite() || !(0.0..=1_000_000_000.0).contains(&value) {
                    return Err(invalid("invalid cooking statistic"));
                }
                if let Some(round) = plan.templates.iter()
                    .position(|&i| STAGES[i] == stage)
                    .filter(|_| kind < 4)
                {
                    if a.round_stats[..round]
                        .iter()
                        .any(|r| r.iter().any(Option::is_none))
                        || (kind != 3 && value.fract() != 0.0)
                        // The supplied CookingTimer uses a stopwatch. This is a
                        // local defensive bound, not the nominal row duration.
                        || (kind == 3 && value > 3600.0)
                    {
                        return Err(invalid("unordered or invalid cooking round"));
                    }
                    assign_stat(&mut a.round_stats[round][kind], value)?;
                } else if stage == -1 && (4..=7).contains(&kind) {
                    if a.round_stats[..rounds].iter().flatten().any(Option::is_none)
                        || (kind != 4 && value.fract() != 0.0)
                        || (kind == 4 && value > 21_600.0)
                    {
                        return Err(invalid("invalid final cooking statistics"));
                    }
                    assign_stat(&mut a.game_stats[kind - 4], value)?;
                } else {
                    return Err(invalid("unknown cooking statistic"));
                }
            }
            ["FRServer_ScoreSet", score] => {
                if a.phase != CookingPhase::Playing || !a.data_sent {
                    return Err(invalid("cooking score before data"));
                }
                a.score = parse_score(score)?;
            }
            ["FRServer_GameWon", score, quantity] => {
                let score = parse_score(score)?;
                let quantity: u32 = quantity.parse().map_err(invalid)?;
                if quantity != 0 {
                    return Err(invalid("invalid reported cooking quantity"));
                }
                if a.phase == CookingPhase::Won {
                    return Ok(out);
                }
                if a.phase != CookingPhase::Playing
                    || a.round_stats[..rounds].iter().flatten().any(Option::is_none)
                    || a.game_stats.iter().any(Option::is_none)
                {
                    return Err(invalid("cooking victory before recipe completion"));
                }
                validate_totals(a, rounds)?;
                a.phase = CookingPhase::Won;
                a.score = score;
                next.completed = next
                    .completed
                    .checked_add(1)
                    .ok_or_else(|| invalid("cooking count overflow"))?;
                let recipe = self.selected_recipe();
                out.transaction = Some(CookingTransaction {
                    consumes: recipe.consumes.clone(),
                    grants: vec![(recipe.product_definition_id, recipe.product_quantity)],
                    experience_points: recipe.experience_points,
                });
                out.completed = true;
                out.replies = vec![payload_packet_with_game(id, "OnGameWonMsg", game_id)?];
                out.replies.extend(results(a, true, game_id));
                // The wheel's slot goes out with the results, ahead of 39/19, and pays with the
                // craft (C4).
                if let Some(wheel) = self.wheel_packet(a.instance_id, game_id) {
                    crate::minigame::insert_before_close(&mut out.replies, wheel);
                }
                out.payout = self.win_payout(a.instance_id);
                self.results_presented = true;
            }
            ["FRServer_GameLost", score] | ["FRServer_GameQuit", score] => {
                // SoeInterface.GameLost() drops score before forwarding in
                // this movie, resulting in AS2's literal "undefined".
                if *score != "undefined" {
                    parse_score(score)?;
                }
                if matches!(a.phase, CookingPhase::Won | CookingPhase::Lost) {
                    return Ok(out);
                }
                a.phase = CookingPhase::Lost;
                out.replies = vec![payload_packet_with_game(id, "OnGameLostMsg", game_id)?];
                out.replies.extend(results(a, false, game_id));
                self.results_presented = true;
            }
            ["FRServer_GameClose"] => {
                return Ok(self.cancel());
            }
            ["FRServer_GameOver"] | ["OnStartGameMsg"] | ["FRServer_CompleteLevel"] => {}
            ["FRServer_Pause", value] | ["FRServer_RoundTransitionPause", value] => {
                if !matches!(*value, "true" | "false") {
                    return Err(invalid("invalid cooking pause"));
                }
            }
            ["FRServer_StopLevel", level, won] => {
                // The original StopLevel has the same final-field quote bug.
                let won = won.strip_suffix(')').unwrap_or(won);
                if !(1..=rounds).contains(&level.parse::<usize>().map_err(invalid)?)
                    || !matches!(won, "0" | "1")
                {
                    return Err(invalid("invalid cooking stop"));
                }
            }
            _ => {
                return Err(invalid("unsupported cooking payload"));
            }
        }
        out.changed = self.state != next;
        self.state = next;
        Ok(out)
    }

    /// The player's gender (1 boy, 2 girl), so the next craft's wheel shows and lands on what
    /// they can wear. 0 shows every slot.
    pub fn set_wearer(&mut self, gender: i32) {
        self.wearer = gender;
    }

    /// The selected recipe's wheel as this wearer sees it.
    fn wheel(&self) -> Option<crate::minigame::Wheel> {
        let recipe = self.rewards.recipe(self.recipe_key())?;
        Some(recipe.wheel.for_wearer(self.wearer)).filter(crate::minigame::Wheel::shows)
    }

    /// A won craft's coins and wheel slot; `None` for a recipe the table does not list.
    fn win_payout(&self, instance_id: i32) -> Option<crate::minigame::WinPayout> {
        let recipe = self.rewards.recipe(self.recipe_key())?;
        let mut payout = crate::minigame::WinPayout { coins: recipe.coins, ..Default::default() };
        if let Some(prize) = self.wheel().and_then(|wheel| wheel.prize(instance_id)) {
            payout.add_prize(&prize);
        }
        Some(payout)
    }

    /// 39/45 for a won craft whose recipe has a wheel.
    fn wheel_packet(&self, instance_id: i32, game_id: i32) -> Option<Vec<u8>> {
        let prize = self.wheel()?.prize(instance_id)?;
        Some(crate::minigame::wheel_land_packet(instance_id, game_id, &prize))
    }

    fn info_packet(&self, id: i32) -> Vec<u8> {
        // Shared MiniGameInfo format: native FUN_009bdd70, corroborated PR76.
        let c = &self.content;
        let game_id = self.selected_game_id();
        let mut b = header_with_game(16, id, game_id);
        let job_type = crate::minigame::offer_job_type(PROFILE);
        // A recipe's own row titles the card; the sample game has none.
        let text = self.offers.get(&game_id).copied().unwrap_or(OfferText {
            name_id: c.name_id,
            description_id: c.description_id,
            difficulty: 1,
        });
        let (name, description) = (text.name_id, text.description_id);
        for n in [name, c.icon_id, description, text.difficulty, job_type, 9] {
            b.extend(n.to_le_bytes());
        }
        b.push(0); // MembersOnly.
        // The reward and member bundles stay empty; the preview lists the recipe's wheel (C4).
        match self.wheel() {
            Some(wheel) => b.extend(wheel.offer_bundles()),
            None => b.extend([0; 207]),
        }
        b.extend(0_i32.to_le_bytes()); // No inline objective rows.
        b.extend([1; 5]);
        // Native FUN_009beb70 passes this field to the asset-list preloader.
        let preload = b"CookingAssets.txt";
        b.extend((preload.len() as i32).to_le_bytes());
        b.extend(preload);
        b.extend(1_i32.to_le_bytes());
        b.push(1);
        b.extend(game_id.to_le_bytes()); // PreselectedGameId.
        b.extend([0; 4]);
        b.extend(0_i32.to_le_bytes()); // ActivityId not recovered; no invented ID.
        b.extend(0_i32.to_le_bytes()); // MiniGameInfoPacket trailing field.
        b
    }
}

fn validate_content(c: &Content, recipes: &HashMap<String, Recipe>) -> io::Result<()> {
    if c.schema_version != 1
        || c.game_id != GAME
        || c.profile_id != PROFILE
        || c.name_id <= 0
        || c.description_id <= 0
        || c.icon_id <= 0
        || !c.reconstructed_phase_values
        || c.phase_notice.is_empty()
        || c.phase_notice.len() > 1024
        || c.phases.len() != 6
        || !recipes.contains_key(&c.recipe.key)
    {
        return Err(invalid("invalid or unlabelled cooking content"));
    }
    for (i, p) in c.phases.iter().enumerate() {
        if p.id <= 0
            || p.sequence != i as i32 + 1
            || p.stage_type != STAGES[i]
            || p.data[0] != INGREDIENTS[i]
            || !(10..=600).contains(&p.duration)
            || p.objective_id < 0
            || p.start_id < 0
            || p.end_id < 0
            || p.data.iter().any(|v| !(0..=50_000).contains(v))
        {
            return Err(invalid("invalid cooking phase row"));
        }
    }
    let d = c.phases[0].data;
    if !(1..=30).contains(&d[1])
        || d[2] > d[4]
        || !(1..=100).contains(&d[3])
        || !(25..=100).contains(&d[4])
        || !(1..=10).contains(&d[5])
    {
        return Err(invalid("unsafe tenderizing phase"));
    }
    let d = c.phases[1].data;
    if !(1..=20).contains(&d[1])
        || !(1..=10).contains(&d[2])
        || !(1..=10).contains(&d[3])
        || !(100..=10_000).contains(&d[4])
    {
        return Err(invalid("unsafe chopping phase"));
    }
    let d = c.phases[2].data;
    if !(1..=15).contains(&d[1])
        || !(1..=6).contains(&d[2])
        || d[3] > 300
        || !(10..=100).contains(&d[4])
        || !(10..=100).contains(&d[5])
        || !(2..=10).contains(&d[6])
        || !(3..=20).contains(&d[7])
        || !(100..=10_000).contains(&d[8])
        || d[9] < 2 * d[8]
        || d[9] > 10_000
        || d[10] < 2 * d[9]
        || d[10] > 10_000
    {
        return Err(invalid("unsafe fruit-smashing phase"));
    }
    let d = c.phases[3].data;
    if !(5..=50).contains(&d[1])
        || !(1..=d[1]).contains(&d[2])
        || !(100..=50_000).contains(&d[3])
        || !(500..=50_000).contains(&d[4])
    {
        return Err(invalid("unsafe measuring phase"));
    }
    let d = c.phases[4].data;
    if d[1] > 1 || !(500..=10_000).contains(&d[2]) {
        return Err(invalid("unsafe ingredient phase"));
    }
    let d = c.phases[5].data;
    if !(1..=50).contains(&d[1]) || d[2] > 100 || !(100..=10_000).contains(&d[3]) || d[4] > 10_000 {
        return Err(invalid("unsafe stirring phase"));
    }
    Ok(())
}

fn validate_totals(a: &CookingRun, rounds: usize) -> io::Result<()> {
    // CookingGameClient.onWin reports the sum of each action category after
    // the recipe's last round. The final timer is a cumulative stopwatch.
    let missing = || invalid("missing cooking statistics");
    for kind in 0..3 {
        let expected = a.round_stats[..rounds]
            .iter()
            .map(|r| r[kind])
            .sum::<Option<f64>>()
            .ok_or_else(missing)?;
        if a.game_stats[kind + 1] != Some(expected) {
            return Err(invalid("inconsistent cooking action totals"));
        }
    }
    let rounds: f64 = a.round_stats[..rounds]
        .iter()
        .map(|r| r[3])
        .sum::<Option<f64>>()
        .ok_or_else(missing)?;
    let total = a.game_stats[0].ok_or_else(missing)?;
    // The stopwatch runs on past the rounds' own seconds: a failed round and the time between
    // rounds count (native run 20261009T013155Z lost a real win to an upper bound here). A stat
    // is already bounded at 21,600 s where it arrives.
    if total < rounds {
        return Err(invalid("inconsistent cooking timer total"));
    }
    Ok(())
}

/// Native SendMessage passes string length + 1 (x86 00c08519), including NUL.
pub fn payload_packet(instance_id: i32, message: &str) -> io::Result<Vec<u8>> {
    payload_packet_with_game(instance_id, message, GAME)
}

fn payload_packet_with_game(instance_id: i32, message: &str, game_id: i32) -> io::Result<Vec<u8>> {
    validate_text(message)?;
    let mut b = header_with_game(14, instance_id, game_id);
    b.extend(((message.len() + 1) as i32).to_le_bytes());
    b.extend(message.as_bytes());
    b.push(0);
    Ok(b)
}
fn decode_payload(inner: &[u8]) -> io::Result<&str> {
    let text = osfr_tools::minigame::movie_text(inner)?;
    validate_text(text)?;
    Ok(text)
}
fn validate_text(s: &str) -> io::Result<()> {
    if s.is_empty()
        || s.len() + 1 > MAX_PAYLOAD
        || !s.bytes().all(|b| b == b'\t' || (32..=126).contains(&b))
    {
        return Err(invalid("invalid cooking message text"));
    }
    Ok(())
}
#[cfg(test)]
fn header(sub: u8, id: i32) -> Vec<u8> {
    header_with_game(sub, id, GAME)
}
fn game_over(id: i32, won: bool, elapsed: u32, score: u32, game_id: i32) -> Vec<u8> {
    let mut b = header_with_game(18, id, game_id);
    b.push(u8::from(won));
    for n in [0_i32, elapsed as i32, score as i32] {
        b.extend(n.to_le_bytes());
    }
    b
}
fn results(a: &CookingRun, won: bool, game_id: i32) -> Vec<Vec<u8>> {
    let elapsed = a.game_stats[0]
        .unwrap_or_else(|| a.round_stats.iter().filter_map(|r| r[3]).sum())
        .floor() as u32;
    let mut scores = header_with_game(47, a.instance_id, game_id);
    scores.extend(1_i32.to_le_bytes());
    let name = b"scoreTotalScore";
    scores.extend((name.len() as i32).to_le_bytes());
    scores.extend(name);
    for n in [-1_i32, 4, -1, -1, a.score as i32] {
        scores.extend(n.to_le_bytes());
    }
    vec![
        game_over(a.instance_id, won, elapsed, a.score, game_id),
        scores,
        header_with_game(19, a.instance_id, game_id),
    ]
}
fn launch_packet() -> Vec<u8> {
    // Native FUN_00a9d180: two LP strings and a bool after BaseCommand.
    // FUN_009bd650 invokes <handler>:Show(movie, title, icon), using MiniGameInfo.
    let mut b = [26_u16.to_le_bytes(), 12_u16.to_le_bytes()].concat();
    for s in ["MiniGameFlash", "game_cooking.gfx"] {
        b.extend((s.len() as i32).to_le_bytes());
        b.extend(s.as_bytes());
    }
    b.push(0);
    b
}
fn read_i32(b: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([b[offset], b[offset + 1], b[offset + 2], b[offset + 3]])
}
fn parse_score(s: &str) -> io::Result<u32> {
    let score = s.parse().map_err(invalid)?;
    if score > 1_000_000_000 {
        return Err(invalid("cooking score too large"));
    }
    Ok(score)
}

fn default_recipe_key() -> String {
    "chef.strong_arm_stew.sample".into()
}

fn load_recipes(directory: &Path) -> io::Result<HashMap<String, Recipe>> {
    let package_path = directory.join("recipes.json");
    let path = if package_path.is_file() {
        package_path
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content/recipes.json")
    };
    let file: RecipeFile = serde_json::from_slice(&fs::read(&path)?).map_err(invalid)?;
    let item_definitions: HashSet<_> = file
        .records
        .iter()
        .flat_map(|recipe| {
            recipe
                .ingredients
                .iter()
                .map(|item| item.definition_id)
                .chain([recipe.output.definition_id])
                .chain(recipe.recipe_item_definition_id)
        })
        .collect();
    let catalog = RecipeCatalog::load(path, &item_definitions)?;
    let mut recipes = HashMap::new();
    for row in catalog.by_job(CraftingJob::Chef) {
        if row.minigame_type_id != 9 {
            continue;
        }
        let game_id = row
            .minigame_id
            .map(|id| i32::try_from(id).map_err(invalid))
            .transpose()?;
        recipes.insert(
            row.key.clone(),
            Recipe {
                job_rank: row.required_job_rank,
                game_id,
                consumes: row
                    .ingredients
                    .iter()
                    .map(|item| (item.definition_id, item.count))
                    .collect(),
                product_definition_id: row.output.definition_id,
                product_quantity: row.output.count,
                experience_points: row.experience_points,
            },
        );
    }
    if recipes.is_empty() {
        return Err(invalid("recipe table has no Chef recipes"));
    }
    Ok(recipes)
}

fn header_with_game(sub: u8, id: i32, game_id: i32) -> Vec<u8> {
    let mut b = 39_u16.to_le_bytes().to_vec();
    b.push(sub);
    for n in [id, -1, game_id] {
        b.extend(n.to_le_bytes());
    }
    b
}
fn invalid(e: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

#[cfg(test)]
mod ordinary_quit {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        path: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "osfr-cooking-quit-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            let data = [
                [10, 8, 15, 2, 50, 1, 0, 0, 0, 0, 0],
                [24, 15, 1, 1, 100, 0, 0, 0, 0, 0, 0],
                [40, 2, 2, 0, 20, 20, 2, 3, 100, 200, 400],
                [49, 8, 3, 100, 500, 0, 0, 0, 0, 0, 0],
                [46, 0, 500, 0, 0, 0, 0, 0, 0, 0, 0],
                [46, 10, 0, 100, 0, 0, 0, 0, 0, 0, 0],
            ];
            let content = serde_json::json!({"schema_version":1,"game_id":46,"profile_id":45,
                "name_id":501,"description_id":502,"icon_id":503,
                "reconstructed_phase_values":true,"phase_notice":"Synthetic explicitly reconstructed configuration",
                "phases":data.iter().enumerate().map(|(i,d)| serde_json::json!({"id":i+1,"sequence":i+1,"duration":90,
                    "objective_id":0,"start_id":0,"end_id":0,"stage_type":STAGES[i],"data":d})).collect::<Vec<_>>(),
                "recipe":{"key":"chef.strong_arm_stew.sample"}});
            fs::write(
                path.join("cooking.json"),
                serde_json::to_vec(&content).unwrap(),
            )
            .unwrap();
            fs::write(
                path.join("recipes.json"),
                include_str!("../data/content/recipes.json"),
            )
            .unwrap();
            Self { path }
        }
        fn load(&self, state: Option<CookingState>) -> Cooking {
            Cooking::load(&self.path, state).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.path.join("cooking.json"));
            let _ = fs::remove_file(self.path.join("recipes.json"));
            let _ = fs::remove_dir(&self.path);
        }
    }

    fn request(sub: u8, instance: i32) -> Vec<u8> {
        let mut b = vec![39, 0, sub];
        for n in [instance, -1, -1] {
            b.extend(n.to_le_bytes());
        }
        b
    }
    fn quit(instance: i32) -> Vec<u8> {
        request(6, instance)
    }
    fn start(instance: i32) -> Vec<u8> {
        request(5, instance)
    }
    fn hex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .chunks_exact(2)
            .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
            .collect()
    }
    fn won_state() -> CookingState {
        CookingState {
            version: 1,
            next_instance_id: FIRST_INSTANCE + 1,
            completed: 1,
            active_recipe_key: Some(default_recipe_key()),
            active: Some(CookingRun {
                instance_id: FIRST_INSTANCE,
                phase: CookingPhase::Won,
                data_sent: true,
                round_stats: [[Some(0.0), Some(0.0), Some(0.0), Some(1.0)]; 6],
                game_stats: [Some(6.0), Some(0.0), Some(0.0), Some(0.0)],
                score: 5199,
            }),
        }
    }
    fn lost_state() -> CookingState {
        CookingState {
            version: 1,
            next_instance_id: FIRST_INSTANCE + 1,
            completed: 0,
            active_recipe_key: Some(default_recipe_key()),
            active: Some(CookingRun {
                instance_id: FIRST_INSTANCE,
                phase: CookingPhase::Lost,
                data_sent: true,
                round_stats: [
                    [Some(0.0), None, None, Some(2.0)],
                    [None; 4],
                    [None; 4],
                    [None; 4],
                    [None; 4],
                    [None; 4],
                ],
                game_stats: [None; 4],
                score: 0,
            }),
        }
    }
    fn active_instance(game: &Cooking) -> i32 {
        game.state().active.as_ref().unwrap().instance_id
    }

    #[test]
    fn native_ordinary_quit_cancels_pre_win_runs_with_the_compiled_vector() {
        let fixture = Fixture::new();
        let mut game = fixture.load(None);
        game.begin(PROFILE).unwrap();
        let instance = active_instance(&game);
        assert_eq!(instance, 46_000_001);
        let packet = quit(instance);
        // Pinned unchanged community BaseMiniGamePacket writer for the native
        // Ui.QuitMiniGame constructor: header, sub6, current instance, -1, -1.
        assert_eq!(packet, hex("27000681e7bd02ffffffffffffffff"));
        let offered = game.handle(&packet).unwrap();
        assert_eq!(offered.replies, vec![header(19, instance)]);
        assert!(offered.changed);
        assert!(offered.transaction.is_none());
        assert!(!offered.completed);
        assert!(game.state().active.is_none());
        assert_eq!(game.state().completed, 0);

        game.begin(PROFILE).unwrap();
        let playing_instance = active_instance(&game);
        assert_eq!(playing_instance, 46_000_002);
        assert_eq!(
            game.handle(&start(playing_instance)).unwrap().replies.len(),
            2
        );
        assert_eq!(
            game.state().active.as_ref().unwrap().phase,
            CookingPhase::Playing
        );
        let played = game.handle(&quit(playing_instance)).unwrap();
        assert_eq!(played.replies, vec![header(19, playing_instance)]);
        assert!(played.transaction.is_none());
        assert!(game.state().active.is_none());
    }

    #[test]
    fn native_ordinary_quit_rejects_malformed_stale_and_foreign_packets() {
        let fixture = Fixture::new();
        let mut game = fixture.load(None);
        let inactive = game.state().clone();
        let valid = quit(FIRST_INSTANCE);
        // Malformed recognized lengths reject even with no active run.
        for malformed in [valid[..14].to_vec(), [valid.clone(), vec![0]].concat()] {
            assert!(game.handle(&malformed).is_err());
            assert_eq!(game.state(), &inactive);
        }
        // A well-formed packet without a live instance is a stale no-op.
        assert!(game.handle(&valid).unwrap().replies.is_empty());
        assert_eq!(game.state(), &inactive);

        game.begin(PROFILE).unwrap();
        let offered = game.state().clone();
        assert!(game.handle(&valid[..14]).is_err());
        assert!(game.handle(&[valid.clone(), vec![0]].concat()).is_err());
        assert_eq!(game.state(), &offered);
        for (offset, value) in [
            (3, FIRST_INSTANCE + 1),
            (7, 0),
            (7, 46),
            (11, 0),
            (11, GAME),
            (11, -2),
        ] {
            let mut foreign = valid.clone();
            foreign[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            let out = game.handle(&foreign).unwrap();
            assert!(out.replies.is_empty(), "offset {offset} value {value}");
            assert_eq!(game.state(), &offered);
        }
        let cancelled = game.handle(&valid).unwrap();
        assert_eq!(cancelled.replies, vec![header(19, FIRST_INSTANCE)]);
        assert!(game.state().active.is_none());
    }

    #[test]
    fn native_ordinary_quit_is_idempotent_and_distinct_from_ack_and_results_close() {
        let fixture = Fixture::new();
        let mut game = fixture.load(None);
        game.begin(PROFILE).unwrap();
        let packet = quit(FIRST_INSTANCE);
        assert_eq!(
            game.handle(&packet).unwrap().replies,
            vec![header(19, FIRST_INSTANCE)]
        );
        let cancelled = game.state().clone();
        let replay = game.handle(&packet).unwrap();
        assert!(replay.replies.is_empty());
        assert!(!replay.changed);
        assert_eq!(game.state(), &cancelled);
        // The native 39/7 removal acknowledgement is not the player's results
        // Close26/42, so the real close cannot double-remove after a Quit.
        let ack_out = game.handle(&request(7, FIRST_INSTANCE)).unwrap();
        assert!(ack_out.replies.is_empty());
        assert_eq!(game.state(), &cancelled);
        assert!(
            game.handle(&payload_packet(FIRST_INSTANCE, "FRServer_GameClose").unwrap())
                .unwrap()
                .replies
                .is_empty()
        );
        // An ACK during a live run never cancels it.
        let mut live = fixture.load(None);
        live.begin(PROFILE).unwrap();
        let playing = live.state().clone();
        assert!(
            live.handle(&request(7, FIRST_INSTANCE))
                .unwrap()
                .replies
                .is_empty()
        );
        assert_eq!(live.state(), &playing);

        // Terminal runs stay until the actual gameplay Close26/42.
        for state in [won_state(), lost_state()] {
            let mut terminal = fixture.load(Some(state));
            let before = terminal.state().clone();
            let refused = terminal.handle(&packet).unwrap();
            assert!(refused.replies.is_empty());
            assert!(!refused.changed);
            assert_eq!(terminal.state(), &before);
            let closed = terminal
                .handle(&payload_packet(FIRST_INSTANCE, "FRServer_GameClose").unwrap())
                .unwrap();
            assert_eq!(closed.replies, vec![header(19, FIRST_INSTANCE)]);
            assert!(terminal.state().active.is_none());
        }
    }

    #[test]
    fn a_recipe_of_a_mod_that_is_off_never_keeps_the_player_out() {
        let fixture = Fixture::new();
        let mut game = fixture.load(None);
        game.begin(PROFILE).unwrap();
        let mut state = game.state().clone();
        state.active_recipe_key = Some("chef.of_a_mod".into());
        for run in [state.active.clone(), None] {
            state.active = run;
            let back = fixture.load(Some(state.clone()));
            assert!(!back.active() && back.state().next_instance_id == state.next_instance_id);
            assert_eq!(back.recipe_key(), back.opening_recipe_key());
        }
    }

    #[test]
    fn native_ordinary_quit_preserves_cancellation_economics_and_once_only_state() {
        let fixture = Fixture::new();
        let prior = CookingState {
            version: 1,
            next_instance_id: FIRST_INSTANCE + 1,
            completed: 1,
            active_recipe_key: None,
            active: None,
        };
        let mut game = fixture.load(Some(prior));
        let requirements = game.requirements().to_vec();
        game.begin(PROFILE).unwrap();
        let instance = active_instance(&game);
        assert_eq!(instance, FIRST_INSTANCE + 1);
        let out = game.handle(&quit(instance)).unwrap();
        assert!(out.transaction.is_none());
        assert!(!out.completed);
        assert!(out.changed);
        assert_eq!(game.state().completed, 1);
        assert_eq!(game.requirements(), requirements.as_slice());
        assert!(game.state().active.is_none());
        // A later attempt gets a fresh instance and the same reconstructed recipe.
        game.begin(PROFILE).unwrap();
        assert_eq!(active_instance(&game), instance + 1);
    }
}
