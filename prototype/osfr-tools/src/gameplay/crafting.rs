//! Crafting and gathering: the five movie gate, cancel and tick paths, the
//! gather start and the server-side appliers for their staged outcomes.
use super::movie::{Movie, elapsed_if_due};
use super::*;

fn missing_job_alert() -> Vec<u8> {
    crate::activity_portal::join_error(crate::activity_portal::MISSING_JOB_TEXT)
}

/// Encode recipes against the new ingredient stacks. Commit neither bag nor book
/// until every grant fits and every recipe can be sent.
pub(super) fn give_quest_supplies(
    grant: &crate::content::QuestAcceptance,
    inventory: &mut Inventory,
    book: &mut BTreeSet<u32>,
    catalog: &crate::recipes::RecipeCatalog,
    out: &mut Outcome,
) -> io::Result<()> {
    let staged = if grant.items.is_empty() {
        None
    } else {
        let items = grant.items.iter().map(|row| (row.definition_id, row.count));
        let (next, updates) = inventory.staged_bundle(0, items)?;
        if next.state().bag_stacks() > inventory.state().bag_stacks().max(crate::inventory::BAG_STACKS) {
            return Err(invalid("not enough room in your bag"));
        }
        Some((next, updates))
    };
    let mut packets = Vec::new();
    if !grant.recipe_ids.is_empty() {
        let ids = grant.recipe_ids.iter().copied().collect();
        let bag = staged.as_ref().map_or(&*inventory, |(next, _)| next);
        let rows = catalog.wire_rows(&ids, bag)?;
        if rows.len() != grant.recipe_ids.len() {
            return Err(invalid("unknown quest acceptance recipe"));
        }
        for (id, row) in rows {
            if !book.contains(&id) {
                packets.push(crate::recipes::encode_recipe_add(&row)?);
            }
        }
    }
    if let Some((next, updates)) = staged {
        *inventory = next;
        out.replies.extend(updates.replies);
        out.granted_items.extend(updates.granted);
    }
    book.extend(grant.recipe_ids.iter().copied());
    out.replies.extend(packets);
    out.changed = true; // The receipt must save even if every recipe was already known.
    Ok(())
}

impl Gameplay {
    /// Persist one client recipe id and return its native 0x3f/op1 packet once.
    pub fn learn_recipe(&mut self, recipe_id: u32) -> io::Result<Option<Vec<u8>>> {
        let Some(recipe) = self
            .recipe_catalog
            .records
            .iter()
            .find(|recipe| recipe.recipe_id == Some(recipe_id))
        else {
            return Err(invalid("unknown client recipe id"));
        };
        if recipe.recipe_item_definition_id.is_none() {
            return Err(invalid("learned recipe has no client pattern item"));
        }
        self.teach_recipe(recipe_id)
    }

    /// Persist one recipe the catalog knows and return its 0x3f/op1 packet once.
    fn teach_recipe(&mut self, recipe_id: u32) -> io::Result<Option<Vec<u8>>> {
        if self.learned_recipes.contains(&recipe_id) {
            return Ok(None);
        }
        let learned = HashSet::from([recipe_id]);
        let row = self
            .recipe_catalog
            .wire_rows(&learned, &self.inventory)
            .map_err(invalid)?
            .into_iter()
            .next()
            .ok_or_else(|| invalid("learned recipe has no encodable wire row"))?;
        let packet = crate::recipes::encode_recipe_add(&row.1).map_err(invalid)?;
        self.learned_recipes.insert(recipe_id);
        Ok(Some(packet))
    }

    /// (R) A recipe no pattern item teaches comes with the quest that asks for it: the client has
    /// no pattern for these, so the live server must have taught them itself. Run on accept and
    /// on world entry, for quests accepted before this existed. L1241: also the recipes a
    /// finished quest's reward teaches (a turn-in, or a save from before).
    pub(super) fn teach_quest_recipes(&mut self, out: &mut Outcome) -> io::Result<()> {
        let mut recipes = Vec::new();
        if let Some(engine) = self.npc_quests.as_ref() {
            recipes = engine.active_craft_recipes();
            recipes.extend(engine.finished_reward_recipes());
        }
        self.teach_recipes(recipes, out);
        Ok(())
    }

    /// (R) L1241: a recipe that no pattern item, quest step or quest reward teaches is taught when
    /// the player has its job at its rank. 27 recipes (25 Blacksmith, 2 Chef) had no way in: the
    /// client carries no pattern item for them, and the wiki's quest table names only Motorsmith
    /// Gloves as a reward. Scope a new lesson to that profile; reconcile all ranks at bind/XP.
    fn due_rank_recipes(&self, job: Option<i32>) -> Vec<u32> {
        let Some(profiles) = self.profiles.as_ref() else {
            return Vec::new();
        };
        let mut due: Vec<u32> = self.recipe_catalog.records.iter()
            .filter(|r| job.is_none_or(|id| id == r.job_profile_id))
            .filter(|r| r.recipe_item_definition_id.is_none()
                && profiles.state().unlocked.contains(&r.job_profile_id))
            .filter(|r| profiles.rank(r.job_profile_id) >= u32::from(r.required_job_rank.unwrap_or(1)))
            .filter_map(|r| r.recipe_id)
            .filter(|id| !self.learned_recipes.contains(id))
            .collect();
        if !due.is_empty() && let Some(engine) = &self.npc_quests {
            let taught = engine.quest_taught_recipes();
            due.retain(|id| !taught.contains(id));
        }
        due
    }

    pub(super) fn teach_rank_recipes(&mut self, out: &mut Outcome) {
        self.teach_recipes(self.due_rank_recipes(None), out);
    }

    /// 63/1 raises RecipeLearned for each row. Send the same complete book as
    /// login instead, so a first Blacksmith lesson doesn't stack dozens of cards.
    pub(super) fn teach_job_recipes(&mut self, job: i32, out: &mut Outcome) -> io::Result<()> {
        let due = self.due_rank_recipes(Some(job));
        if !due.is_empty() {
            self.learned_recipes.extend(due);
            out.replies.push(self.recipe_replace_all_packet()?);
            out.changed = true;
        }
        Ok(())
    }

    /// Teach each pattern-less recipe once; a row that cannot be encoded is logged, never fatal.
    fn teach_recipes(&mut self, recipes: Vec<u32>, out: &mut Outcome) {
        for recipe_id in recipes {
            let no_pattern = (self.recipe_catalog.records.iter())
                .any(|r| r.recipe_id == Some(recipe_id) && r.recipe_item_definition_id.is_none());
            if !no_pattern {
                continue;
            }
            // A row that cannot be encoded loses the recipe, never the login.
            match self.teach_recipe(recipe_id) {
                Ok(packet) => {
                    out.changed |= packet.is_some();
                    out.replies.extend(packet);
                }
                Err(error) => npc_event(serde_json::json!({
                    "event": "quest_recipe_untaught", "recipe_id": recipe_id, "error": error.to_string()
                })),
            }
        }
    }

    /// A49: a recipe row names the bag stack each component is checked against
    /// (`recipes::component_key`), so a stack that comes, goes or is replaced must reach the
    /// client as a RecipeComponentUpdate (op 2), or the recipe window keeps counting the old
    /// stack. One op 2 for every learned component whose key differs from `before`'s; a recipe
    /// learned since `before` resends its nonzero keys, in case the bag changed after its op 1.
    pub fn recipe_key_updates(&self, before: &Gameplay) -> Vec<Vec<u8>> {
        let (old, new) = (&before.inventory.state().items, &self.inventory.state().items);
        if old == new && before.learned_recipes == self.learned_recipes {
            return Vec::new();
        }
        let mut packets = Vec::new();
        for recipe in &self.recipe_catalog.records {
            let Some(id) = recipe.recipe_id.filter(|id| self.learned_recipes.contains(id)) else {
                continue;
            };
            let known = before.learned_recipes.contains(&id);
            for (index, ingredient) in (0u32..).zip(&recipe.ingredients) {
                let key = crate::recipes::component_key(new, ingredient.definition_id);
                let was = known.then(|| crate::recipes::component_key(old, ingredient.definition_id));
                if was.map_or(key != 0, |was| was != key) {
                    packets.push(crate::recipes::encode_component_update(id, index, key));
                }
            }
        }
        packets
    }

    /// The running movie, first in the gate's intercept order. At most one can
    /// be active; the order is what the five separate blocks used to encode.
    pub(super) fn running_movie(&self) -> Option<Movie> {
        Movie::ALL
            .into_iter()
            .find(|movie| self.is_occupied(movie.occupation()))
    }

    /// Cancels the running movie: its engine's `cancel`, its applier, then the
    /// clock reset exactly as the five blocks did. Cooking and smelting have no
    /// tick clock.
    pub(super) fn cancel_movie(
        &mut self,
        movie: Movie,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        match movie {
            Movie::Forging => {
                let result = self.forging.as_mut().unwrap().cancel();
                self.apply_craft(CraftingJob::Blacksmith, result, character, out)?;
                self.forging_tick_ms = None;
            }
            Movie::Cooking => {
                let result = self.cooking.as_mut().unwrap().cancel();
                self.apply_craft(CraftingJob::Chef, result, character, out)?;
            }
            Movie::Smelting => {
                let result = self.smelting.as_mut().unwrap().cancel();
                self.apply_craft(CraftingJob::Miner, result, character, out)?;
            }
            Movie::Mining | Movie::Harvesting | Movie::Mail | Movie::Artifact => {
                let gather = movie.gather().unwrap();
                let result = self.type8_mut(gather).unwrap().cancel();
                self.apply_type8(gather, result, out)?;
                self.type8_tick_ms = None;
            }
        }
        // L098: a cancelled Games window craft leaves no "anywhere" behind for the next one.
        self.games_window_craft = false;
        Ok(())
    }

    /// Routes a 39/x minigame frame to the running movie's engine and applies
    /// the outcome.
    pub(super) fn route_movie(
        &mut self,
        movie: Movie,
        inner: &[u8],
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<()> {
        match movie {
            Movie::Forging => {
                let result = self.forging.as_mut().unwrap().handle_or_resend(inner)?;
                self.apply_craft(CraftingJob::Blacksmith, result, character, out)
            }
            Movie::Cooking => {
                let result = self.cooking.as_mut().unwrap().handle(inner)?;
                self.apply_craft(CraftingJob::Chef, result, character, out)
            }
            Movie::Smelting => {
                let result = self.smelting.as_mut().unwrap().handle(inner)?;
                self.apply_craft(CraftingJob::Miner, result, character, out)
            }
            Movie::Mining | Movie::Harvesting | Movie::Mail | Movie::Artifact => {
                let gather = movie.gather().unwrap();
                let elapsed = now_ms.saturating_sub(self.type8_tick_ms.unwrap_or(now_ms));
                let engine = self.type8_mut(gather).unwrap();
                let before = engine.state().active.as_ref().map(|run| run.phase);
                let result = engine.handle_or_resend(inner, elapsed.min(u64::from(u32::MAX)) as u32)?;
                if result.changed {
                    let progress = matches!(gather, Gather::Artifact)
                        .then(|| crate::artifact_hunt::progress(engine, before))
                        .flatten();
                    self.type8_tick_ms = Some(now_ms);
                    if let Some(event) = progress {
                        self.npc_quest_event(event, out)?;
                    }
                }
                self.apply_type8(gather, result, out)
            }
        }
    }

    /// One due Type8 tick; the clock is stamped only after the tick and its
    /// applier succeed.
    fn tick_gather(&mut self, gather: Gather, now_ms: u64, out: &mut Outcome) -> io::Result<()> {
        if let Some(elapsed) = elapsed_if_due(self.type8_tick_ms, now_ms) {
            let result = self.type8_mut(gather).unwrap().tick(elapsed)?;
            self.apply_type8(gather, result, out)?;
            self.type8_tick_ms = Some(now_ms);
        }
        Ok(())
    }

    /// Developer-only `realm mine` / `realm harvest`: starts the reconstructed
    /// Mining18 or Harvesting111 game for the accepted job. The caller has
    /// already checked dev tools and role, and the movie gate owns any live
    /// movie. An active encounter is the one busy state this path refuses.
    /// Reward authority stays server-side in `apply_type8`.
    pub(super) fn developer_gather(
        &mut self,
        gather: Gather,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if self.type8(gather).is_none() {
            out.replies.push(chat::system(&format!(
                "{} content is not loaded in this campaign.",
                gather.name()
            )));
            return Ok(());
        }
        if self.encounter.as_ref().is_some_and(EncounterEngine::active) {
            out.replies.push(chat::system(&format!(
                "Finish or exit the active activity before starting the {} test.",
                gather.noun()
            )));
            return Ok(());
        }
        let (active, unlocked) = {
            let profiles = self.profiles.as_ref().unwrap();
            (
                profiles.active(),
                profiles.state().unlocked.contains(&gather.job()),
            )
        };
        if !unlocked {
            out.replies.push(chat::system(&format!(
                "The {} job is not unlocked in this save.",
                gather.word()
            )));
            return Ok(());
        }
        if active != gather.job() {
            out.replies.push(chat::system(&format!(
                "Switch to the {} job before starting the {} test.",
                gather.word(),
                gather.noun()
            )));
            return Ok(());
        }
        self.begin_gather(gather, None, now_ms, out)?;
        out.replies.push(chat::system(&format!(
            "{} test started; type realm exit to cancel.",
            gather.name()
        )));
        Ok(())
    }

    /// Begins one gather game on the caller's staged clone: `game` is the node's Harvesting
    /// game, `None` the engine's own. The engine starts first; only then is the shared clock
    /// stamped and the outcome applied. A failed begin therefore leaves no clock or engine
    /// state behind.
    /// (R) A dig site's board, picked from its own menu: an Artifact Hunt run under the site's
    /// MiniGameData id, in whatever job the player is in. Refused while busy with something else.
    pub(super) fn begin_dig_site(
        &mut self,
        game: u32,
        guid: u64,
        now_ms: u64,
    ) -> io::Result<Outcome> {
        let mut out = Outcome::default();
        if self.warp_blocker().is_some() {
            out.replies.push(chat::system(&crate::activity_portal::Refusal::Busy.message()));
            return Ok(out);
        }
        let game = i32::try_from(game).map_err(|_| invalid("dig site game id out of range"))?;
        self.begin_gather_in_job(Gather::Artifact, Some(game), guid, now_ms, &mut out)?;
        Ok(out)
    }

    /// A gather run in its job. The offer goes out before the job change: a start screen that
    /// arrives during a job change waits 2 s (`009beb70`, `TickMiniGameManager`), and once an
    /// offer has been declined in the session that late screen never draws, stranding the player
    /// behind a blurred scene (runs 144529Z, 145233Z).
    pub(super) fn begin_gather_in_job(
        &mut self,
        gather: Gather,
        game: Option<i32>,
        guid: u64,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let mut switch = Outcome::default();
        if gather.switches_job() {
            self.enter_activity_job(gather.job(), guid, &mut switch)?;
            // A job without a wearable kit can unlock without becoming active.
            // Don't offer a board whose completion would fail the payout job check.
            if self.profiles.as_ref().map(Profiles::active) != Some(gather.job()) {
                out.replies.push(chat::system(&format!(
                    "Equip your {} outfit before starting this game.", gather.word()
                )));
                return Ok(());
            }
        }
        self.begin_gather(gather, game, now_ms, out)?;
        out.absorb(switch);
        Ok(())
    }

    pub(super) fn begin_gather(
        &mut self,
        gather: Gather,
        game: Option<i32>,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let gender = self.gender;
        let Some(engine) = self.type8_mut(gather) else {
            return Err(invalid("gathering content is not loaded"));
        };
        // The wheel shows and lands on what this player can wear (C4).
        engine.set_wearer(gender);
        let result = engine.begin_game(game, gather.job())?;
        self.type8_tick_ms = Some(now_ms);
        self.apply_type8(gather, result, out)
    }

    /// Ticks the running movie once its 250 ms step is due. Cooking and
    /// smelting run on client input alone, so they only end the world tick.
    pub(super) fn movie_tick(
        &mut self,
        movie: Movie,
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<()> {
        match movie {
            Movie::Forging => {
                if let Some(elapsed) = elapsed_if_due(self.forging_tick_ms, now_ms) {
                    let result = self.forging.as_mut().unwrap().tick(elapsed)?;
                    self.apply_craft(CraftingJob::Blacksmith, result, character, out)?;
                    self.forging_tick_ms = Some(now_ms);
                }
            }
            Movie::Mining => self.tick_gather(Gather::Mining, now_ms, out)?,
            Movie::Harvesting => self.tick_gather(Gather::Harvesting, now_ms, out)?,
            Movie::Mail => self.tick_gather(Gather::Mail, now_ms, out)?,
            Movie::Artifact => self.tick_gather(Gather::Artifact, now_ms, out)?,
            Movie::Cooking | Movie::Smelting => {}
        }
        Ok(())
    }

    /// One opening craft start: job, pending objective, exact inputs, begin,
    /// forging clock, applier and note. A refusal answers one chat line.
    pub(super) fn start_tutorial_craft(
        &mut self,
        job: CraftingJob,
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<()> {
        struct Spec {
            switch: &'static str,
            pending: &'static str,
            shortage: &'static str,
        }
        let spec = match job {
            CraftingJob::Chef => Spec {
                switch: "Switch to Chef before cooking.",
                pending: "Accept the cooking objective and finish its earlier steps first.",
                shortage: "StrongArm Stew requires 4 Bat Meat, 4 Gummyfruit, 4 Rainleaf and 4 Spice.",
            },
            CraftingJob::Blacksmith => Spec {
                switch: "Switch to Blacksmith before forging.",
                pending: "Accept the forging objective and finish its earlier steps first.",
                shortage: "Forging requires 10 Copper Bars, 5 Turquoise, 2 Wooden Planks and 4 Thorny Fasteners.",
            },
            CraftingJob::Miner => Spec {
                switch: "Switch to Miner before smelting.",
                pending: "Accept the smelting objective and finish its earlier steps first.",
                shortage: "Smelting requires 5 Copper Ore and 3 Singing Coal. Mine the accepted nearby ore objective first.",
            },
        };
        let profile = job.profile_id();
        if self.profiles.as_ref().unwrap().active() != profile {
            out.replies.push(chat::system(spec.switch));
            return Ok(());
        }
        if !self.opening_craft_pending(job.opening_recipe_id()) {
            out.replies.push(chat::system(spec.pending));
            return Ok(());
        }
        let missing = match job {
            CraftingJob::Chef => self.cooking.as_ref().unwrap().opening_requirements(),
            CraftingJob::Blacksmith => self.forging.as_ref().unwrap().opening_requirements(),
            CraftingJob::Miner => self.smelting.as_ref().unwrap().opening_requirements(),
        }
        .iter()
        .any(|(id, n)| self.material_count(*id) < u64::from(*n));
        if missing {
            out.replies.push(chat::system(spec.shortage));
            return Ok(());
        }
        let key = match job {
            CraftingJob::Chef => self.cooking.as_ref().unwrap().opening_recipe_key(),
            CraftingJob::Blacksmith => self.forging.as_ref().unwrap().opening_recipe_key(),
            CraftingJob::Miner => self.smelting.as_ref().unwrap().opening_recipe_key(),
        }
        .to_owned();
        let rank = self.recipe_rank(profile);
        let learned = self.learned_recipe_for_key(&key);
        let available = self.available_ingredients();
        let result = match job {
            CraftingJob::Chef => self
                .cooking
                .as_mut()
                .unwrap()
                .begin_recipe(profile, &key, rank, learned, &available)?,
            CraftingJob::Blacksmith => self
                .forging
                .as_mut()
                .unwrap()
                .begin_recipe(profile, &key, rank, learned, &available)?,
            CraftingJob::Miner => self
                .smelting
                .as_mut()
                .unwrap()
                .begin_recipe(profile, &key, rank, learned, &available)?,
        };
        if job == CraftingJob::Blacksmith {
            self.forging_tick_ms = Some(now_ms);
        }
        self.apply_craft(job, result, character, out)?;
        Ok(())
    }

    fn opening_craft_pending(&self, recipe: u32) -> bool {
        self.opening.as_ref().is_some_and(|opening| {
            opening.active_stage().is_some_and(|stage| {
                let progress = &opening.state().stages[&stage.id];
                progress.accepted
                    && stage
                        .objectives
                        .iter()
                        .zip(&progress.counts)
                        .find(|(goal, count)| **count < goal.required)
                        .is_some_and(|(goal, _)| {
                            matches!(goal.trigger,
                        crate::opening::OpeningTrigger::Craft { recipe_id } if recipe_id == recipe)
                        })
            })
        })
    }

    /// The recipe-book start: client 26/24 at a station, and (L098) Play on the recipe's Games
    /// window row with `anywhere`. `recipe_book::start` checks learned recipe, active job, idle
    /// services, a server-known station in range unless `anywhere`, rank and exact inputs before
    /// the service's own `begin_recipe`; it owns the busy refusal, so there is no second check
    /// here that a canary could bypass or duplicate. A pack with no class content (supported by
    /// `load`) has no recipe-book player at all, so refuse before building one. True when the
    /// craft started.
    fn begin_recipe(
        &mut self,
        recipe_id: i32,
        anywhere: bool,
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        let Some(profile) = self.profiles.as_ref().map(Profiles::active) else {
            out.replies
                .push(crate::recipe_book::Refusal::Unavailable.feedback());
            return Ok(false);
        };
        let available = self.available_ingredients();
        let player = crate::recipe_book::Player {
            zone_id: character.zone_id,
            position: character.position,
            active_profile: profile,
            job_rank: self.recipe_rank(profile),
            learned: &self.learned_recipes,
            available: &available,
            in_activity: self.activity_busy(),
            anywhere,
        };
        let crafting_stations = self.crafting_stations();
        // The wheel shows and lands on what this player can wear (C4).
        let gender = self.gender;
        if let Some(service) = self.cooking.as_mut() {
            service.set_wearer(gender);
        }
        if let Some(service) = self.smelting.as_mut() {
            service.set_wearer(gender);
        }
        if let Some(service) = self.forging.as_mut() {
            service.set_wearer(gender);
        }
        let started = crate::recipe_book::start(
            recipe_id,
            &self.recipe_catalog,
            &player,
            &crafting_stations,
            crate::recipe_book::Services {
                cooking: self.cooking.as_mut(),
                smelting: self.smelting.as_mut(),
                forging: self.forging.as_mut(),
            },
        );
        // Only a started craft owns the flag; a refused start (Busy) leaves the running one's.
        if started.is_ok() {
            self.games_window_craft = anywhere;
        }
        match started {
            Ok(crate::recipe_book::Started::Cooking(result)) => {
                self.apply_craft(CraftingJob::Chef, result, character, out)?
            }
            Ok(crate::recipe_book::Started::Smelting(result)) => {
                self.apply_craft(CraftingJob::Miner, result, character, out)?
            }
            Ok(crate::recipe_book::Started::Forging(result)) => {
                self.forging_tick_ms = Some(now_ms);
                self.apply_craft(CraftingJob::Blacksmith, result, character, out)?
            }
            Err(refusal) => {
                let missing = (refusal == crate::recipe_book::Refusal::MissingIngredients)
                    .then(|| self.missing_ingredients(recipe_id, &available))
                    .flatten();
                out.replies.push(match missing {
                    Some(line) => chat::system(&line),
                    None => refusal.feedback(),
                });
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// "You need 2 Copper Ore and 1 Oak Branch for this.": the ingredients of `recipe_id` the
    /// player has too few of, with what the recipe takes. `None` when an item has no name here.
    fn missing_ingredients(&self, recipe_id: i32, available: &[(i32, u32)]) -> Option<String> {
        let id = u32::try_from(recipe_id).ok()?;
        let recipe = (self.recipe_catalog.records.iter()).find(|r| r.recipe_id == Some(id))?;
        let short = (recipe.ingredients.iter())
            .map(|part| (part.definition_id, part.count))
            .filter(|&part| !crate::recipe_book::has_ingredients([part].into_iter(), available))
            .map(|(item, count)| {
                let look = self.inventory.presentation(item).ok()?;
                let name = crate::world_text::locale_text(look.name_id)?;
                Some(format!("{count} {}", crate::world_text::counted_name(&name, count)))
            })
            .collect::<Option<Vec<_>>>()?;
        let (last, rest) = short.split_last()?;
        let list = if rest.is_empty() {
            last.clone()
        } else {
            format!("{} and {last}", rest.join(", "))
        };
        Some(format!("You need {list} for this."))
    }

    /// `job`'s last recipe, and the opening's own.
    fn craft_recipe_keys(&self, job: CraftingJob) -> Option<(&str, &str)> {
        Some(match job {
            CraftingJob::Chef => {
                let engine = self.cooking.as_ref()?;
                (engine.recipe_key(), engine.opening_recipe_key())
            }
            CraftingJob::Blacksmith => {
                let engine = self.forging.as_ref()?;
                (engine.recipe_key(), engine.opening_recipe_key())
            }
            CraftingJob::Miner => {
                let engine = self.smelting.as_ref()?;
                (engine.recipe_key(), engine.opening_recipe_key())
            }
        })
    }

    /// One job rule for both doors, the station and the Games window: a recipe of another job
    /// switches into it, and a job the player lacks gets the client's own alert. True when the
    /// craft started.
    pub(super) fn start_recipe(
        &mut self,
        recipe_id: i32,
        anywhere: bool,
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        let job = crate::recipe_book::job_of(&self.recipe_catalog, recipe_id);
        match (job.map(|job| job.profile_id()), self.profiles.as_ref()) {
            (Some(job), Some(profiles)) if profiles.active() != job => {
                if profiles.state().unlocked.contains(&job) {
                    return self.start_recipe_in_job(job, recipe_id, anywhere, character, now_ms, out);
                }
                out.replies.push(missing_job_alert());
                Ok(false)
            }
            _ => self.begin_recipe(recipe_id, anywhere, character, now_ms, out),
        }
    }

    /// L936: the switch is staged with the start, so a refused start changes nothing. A job whose
    /// outfit is short stays unswitched and `begin_recipe` refuses it. Apart from `start_recipe`
    /// so the copy is on the stack only when a job changes.
    fn start_recipe_in_job(
        &mut self,
        job: i32,
        recipe_id: i32,
        anywhere: bool,
        character: &CharacterState,
        now_ms: u64,
        out: &mut Outcome,
    ) -> io::Result<bool> {
        let mut staged = self.clone();
        let mut switched = Outcome::default();
        staged.enter_activity_job(job, character.guid, &mut switched)?;
        let mut start = Outcome::default();
        let started = staged.begin_recipe(recipe_id, anywhere, character, now_ms, &mut start)?;
        out.absorb(start);
        // After the offer, as `begin_gather_in_job`.
        if started {
            *self = staged;
            out.absorb(switched);
        }
        Ok(started)
    }

    /// (R) Station teaching follows BubbaJoeX/Sanctuary's CraftingManager.OpenStation:
    /// keep the card and announce the learn. Only this station's job is considered here;
    /// no login learn or inventory Use (the client offers Use for type 28, not type 5).
    pub(super) fn station_interaction_26_8(
        &mut self,
        inner: &[u8],
        character: &CharacterState,
    ) -> io::Result<Option<Outcome>> {
        if !inner.starts_with(&[26, 0, 8, 0]) {
            return Ok(None);
        }
        let target = npc_interaction::decode_npc_interact_26_8(inner)
            .map_err(|_| invalid("invalid NPC interaction request"))?
            .target;
        let (Some(station), Some(profiles)) = (self.clicked_station(target), self.profiles.as_ref()) else {
            return Ok(None);
        };
        if self.activity_busy() {
            return Ok(None);
        }
        // A job the player lacks has nothing to list. Any other opens; the start switches into it.
        let job = station.job;
        let reply = if profiles.state().unlocked.contains(&job.profile_id()) {
            crate::recipe_book::open_window(
                job,
                character.zone_id,
                character.position,
                std::slice::from_ref(&station),
            )
        } else {
            missing_job_alert()
        };
        let mut out = Outcome::default();
        // Only the successful ShowRecipeWindow reply, never a range or job refusal.
        // Send each Add first: 00c8d170 inserts the row and raises RecipeLearned.
        if reply.starts_with(&[26, 0, 25, 0]) {
            let due: Vec<u32> = self.recipe_catalog.by_job(job).filter_map(|recipe| {
                let id = recipe.recipe_id?;
                let card = recipe.recipe_item_definition_id?;
                (!self.learned_recipes.contains(&id)
                    && self.inventory.held_recipe_id(card) == Some(id))
                    .then_some(id)
            }).collect();
            for id in due {
                out.replies.extend(self.learn_recipe(id)?);
            }
            out.changed = !out.replies.is_empty();
            self.npc_quest_event(
                crate::quest_engine::QuestEvent::InteractNpc { npc_id: target },
                &mut out,
            )?;
        }
        out.replies.push(reply);
        Ok(Some(out))
    }

    /// (R) The station clicked: a world model `crafting_stations.json`
    /// binds, or an opening craft actor once its tutorial craft is not pending
    /// (until then its menu starts the tutorial).
    pub(super) fn clicked_station(&self, guid: u64) -> Option<crate::recipe_book::Station> {
        let opening = self.opening.as_ref();
        if let Some(actor) = opening.and_then(|o| o.actors().iter().find(|a| a.guid == guid)) {
            let Some(OpeningTrigger::Craft { recipe_id }) = actor.action else {
                return None;
            };
            let job = crate::recipe_book::opening_job(recipe_id)?;
            return (!self.opening_craft_pending(recipe_id)).then_some(crate::recipe_book::Station {
                job,
                zone_id: actor.zone_id,
                position: actor.position,
                radius: actor.interaction_radius,
            });
        }
        let (model, zone_id, position) = self.npc_visibility.as_ref()?.model_location(guid)?;
        let rule = self.world_station_rules.iter().find(|rule| rule.model_id == model)?;
        Some(crate::recipe_book::Station {
            job: rule.job,
            zone_id,
            position,
            radius: rule.interact_range,
        })
    }

    pub(super) fn near_craft_station(&self, character: &CharacterState, job: CraftingJob) -> bool {
        crate::recipe_book::near_any(
            &self.crafting_stations(),
            job,
            character.zone_id,
            character.position,
        )
    }

    /// Resolve the opening stations and every currently placed station model.
    /// Deriving this view at use keeps placement reloads and removals authoritative.
    pub(super) fn crafting_stations(&self) -> Vec<crate::recipe_book::Station> {
        let mut stations = self
            .opening
            .as_ref()
            .map(|engine| crate::recipe_book::stations(engine.actors()))
            .unwrap_or_default();
        if let Some(visibility) = &self.npc_visibility {
            crate::recipe_book::merge_stations(
                &mut stations,
                crate::recipe_book::world_stations(
                    &self.world_station_rules,
                    visibility.model_actors(),
                ),
            );
        }
        stations
    }

    pub(super) fn gather_count(&self, resource: u32) -> u32 {
        let opening = self.opening.as_ref().unwrap();
        opening.active_stage().map(|stage| {
            stage.objectives.iter().zip(&opening.state().stages[&stage.id].counts)
                .filter(|(goal, _)| matches!(goal.trigger,
                    crate::opening::OpeningTrigger::Gather { resource_id } if resource_id == resource))
                .map(|(_, count)| *count).sum()
        }).unwrap_or(0)
    }

    pub(super) fn material_count(&self, definition: i32) -> u64 {
        self.inventory
            .state()
            .items
            .iter()
            .filter(|item| item.definition_id == definition && item.rental.is_none())
            .map(|item| u64::from(item.spendable()))
            .sum()
    }

    /// One completion for the three crafting movies. Only settled products count,
    /// never the movie's reported quantity or items from the reward wheel.
    pub(super) fn apply_craft(
        &mut self,
        job: CraftingJob,
        result: CraftOutcome,
        character: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if let Some(transaction) = result.transaction {
            // (R) A recipe-book run has no tutorial objective; the profile and
            // station checks still bind the completion (L098: a Games window craft
            // completes where it was started).
            let anywhere = std::mem::take(&mut self.games_window_craft);
            if self.profiles.as_ref().unwrap().active() != job.profile_id()
                || (!anywhere && !self.near_craft_station(character, job))
            {
                return Err(invalid(format!(
                    "{} completion is outside a {} station",
                    job.noun(),
                    job.name()
                )));
            }
            if transaction
                .consumes
                .iter()
                .any(|(id, n)| self.material_count(*id) < u64::from(*n))
            {
                return Err(invalid(format!(
                    "{} ingredients changed before completion",
                    job.noun()
                )));
            }
            self.consume_materials(transaction.consumes, out)?;
            // C4/C9: the recipe's coins and the wheel's slot pay with the craft.
            let payout = result.payout.clone().unwrap_or_default();
            let mut grants = transaction.grants.clone();
            // A wheel item the inventory cannot hold is dropped rather than failing the craft.
            grants.extend((payout.items.iter().copied()).filter(|(id, _)| self.inventory.has_definition(*id)));
            self.grant_earned(payout.coins, &grants, out)?;
            let products = transaction.grants.iter().map(|(_, n)| *n).sum();
            let opening_recipe = job.opening_recipe_id();
            // Only the opening's own recipe counts for its objective.
            let own = self.craft_recipe_keys(job).is_some_and(|(last, own)| last == own);
            if own && self.opening_craft_pending(opening_recipe) {
                let quantity = if job == CraftingJob::Miner {
                    transaction.grants.iter().filter(|(id, _)| *id == 21785).map(|(_, n)| *n).sum()
                } else {
                    1
                };
                let progress = self
                    .opening
                    .as_mut()
                    .unwrap()
                    .on_event(OpeningEvent::Craft {
                        recipe_id: opening_recipe,
                        quantity,
                    })?;
                self.apply_opening(progress, out)?;
            }
            // (R) The opening binding is the fallback for the unnumbered sample.
            let recipe_id = self
                .recipe_catalog
                .by_key(match job {
                    CraftingJob::Chef => self.cooking.as_ref().unwrap().recipe_key(),
                    CraftingJob::Miner => self.smelting.as_ref().unwrap().recipe_key(),
                    CraftingJob::Blacksmith => self.forging.as_ref().unwrap().recipe_key(),
                })
                .and_then(|r| r.recipe_id)
                .unwrap_or(opening_recipe);
            self.npc_quest_event(
                crate::quest_engine::QuestEvent::CraftRecipe {
                    recipe_id,
                    quantity: products,
                },
                out,
            )?;
            if job == CraftingJob::Chef && recipe_id == 45
                && self.cooking.as_ref().unwrap().perfect_fruit_smash()
            {
                self.npc_quest_event(crate::quest_engine::QuestEvent::PerfectFruitSmash, out)?;
            }
            // Only forging measures score and time server-side. A settled cooking
            // score can gate a dish, but cannot satisfy a server result requirement.
            if job == CraftingJob::Blacksmith {
                self.npc_minigame_win(&result.replies, out)?;
            } else {
                self.npc_movie_win(&result.replies, out)?;
            }
            // A listed payout can intentionally award zero stars. Only unlisted crafts
            // fall back to the job rate; mining already paid for the ore.
            let xp = match transaction.experience_points {
                0 if result.payout.is_none() && job != CraftingJob::Miner => self.activity_xp(job.profile_id(), 0),
                stars => stars,
            };
            if xp > 0 {
                self.award_job_xp(xp, out)?;
            }
        } else {
            // T787: forging defers its winning 39/18 record to the client's
            // `FRServer_GameOver`; the win outcome already credited the id-only event,
            // so only the run's facts are new (the same split as the Type8 gather path).
            self.npc_minigame_result(&result.replies, out)?;
        }
        out.changed |= result.changed;
        out.replies.extend(result.replies);
        Ok(())
    }

    /// The Type8 engine for one gather game. Mining and Harvesting keep
    /// separate runs; `Gather` is the only key their shared paths need.
    pub(super) fn type8(&self, gather: Gather) -> Option<&Type8Engine> {
        match gather {
            Gather::Mining => self.mining.as_ref(),
            Gather::Harvesting => self.harvesting.as_ref(),
            Gather::Mail => self.mail_sorting.as_ref(),
            Gather::Artifact => self.artifact_hunt.as_ref(),
        }
    }

    pub(super) fn type8_mut(&mut self, gather: Gather) -> Option<&mut Type8Engine> {
        match gather {
            Gather::Mining => self.mining.as_mut(),
            Gather::Harvesting => self.harvesting.as_mut(),
            Gather::Mail => self.mail_sorting.as_mut(),
            Gather::Artifact => self.artifact_hunt.as_mut(),
        }
    }

    /// Stage a TYPE8 outcome (Mining18, Harvesting111 or, L103, Mail Sorting). The only reward
    /// path is the engine's server-side transaction derived from the configured `outputs` and
    /// the collected quota, or for Mail Sorting (no outputs) the engine's own one-time win;
    /// client score or win reports never reach it. Grants commit inside the staged gameplay
    /// clone, which the gateway saves before sending.
    pub(super) fn apply_type8(
        &mut self,
        gather: Gather,
        result: Type8Outcome,
        out: &mut Outcome,
    ) -> io::Result<()> {
        if result.changed && matches!(gather, Gather::Artifact)
            && let Some(event) = self.artifact_hunt.as_mut().and_then(crate::artifact_hunt::settle_bowls)
        {
            self.npc_quest_event(event, out)?;
        }
        // C4/C9: a listed game pays each met goal's coins and stars and the wheel's slot. A wheel
        // item the inventory cannot hold is dropped rather than failing the win.
        let mut payout = result.payout.clone();
        if let Some(paid) = payout.as_mut() {
            paid.items.retain(|(id, _)| self.inventory.has_definition(*id));
        }
        let stars = |rate: u32| payout.as_ref().map_or(rate, |paid| paid.stars);
        if let Some(transaction) = result.transaction {
            // L927: the job's activity XP from `job_xp_curve.json`; the constants are the fallback.
            let grant = match gather {
                Gather::Mining => crate::mining::lifecycle::reward_grant(
                    Some(&transaction),
                    0,
                    stars(self.activity_xp(
                        gather.job(),
                        crate::mining::lifecycle::RECONSTRUCTED_MINER_XP_PER_WIN,
                    )),
                )?,
                // T553: the run's own region, not always the file's.
                Gather::Harvesting => crate::harvesting::lifecycle::reward_grant(
                    Some(&transaction),
                    self.type8(gather)
                        .map_or(HARVESTING_GAME_ID, Type8Engine::game_id),
                    0,
                    stars(self.activity_xp(
                        gather.job(),
                        crate::harvesting::lifecycle::RECONSTRUCTED_CHEF_XP_PER_WIN,
                    )),
                )?,
                Gather::Mail | Gather::Artifact => return Err(invalid("this game pays no items")),
            };
            if self.profiles.as_ref().map(Profiles::active) != Some(gather.job()) {
                return Err(invalid(match gather {
                    Gather::Mining => "mining completion is outside the accepted Miner job",
                    Gather::Harvesting => "harvesting completion is outside the accepted Chef job",
                    Gather::Mail => "mail sorting completion is outside the accepted Postman job",
                    Gather::Artifact => "a hunt's completion is outside the Adventurer job",
                }));
            }
            self.consume_materials(transaction.consumes, out)?;
            let grants: Vec<_> = grant
                .items
                .iter()
                .map(|item| (item.definition_id, item.count))
                .collect();
            self.grant_reward(0, &grants, out)?;
            if let Some(paid) = &payout {
                self.grant_earned(paid.coins, &paid.items, out)?;
            }
            // Crazy Craving requires Queensfields first. Open its shopping list
            // before crediting the produce from this very win.
            self.npc_minigame_win(&result.replies, out)?;
            // Use the engine's paid variant, never a client-reported game id.
            let game_id = self.type8(gather).map(Type8Engine::game_id);
            for item in &grant.items {
                self.npc_quest_event(
                    crate::quest_engine::QuestEvent::GatherResource {
                        resource_id: item.definition_id as u32,
                        quantity: item.count,
                        game_id,
                    },
                    out,
                )?;
            }
            for amount in grant.job_xp.values() {
                self.award_job_xp(*amount, out)?;
            }
            if let Some(nodes) = self.gathering_nodes.as_mut() {
                nodes.paid();
            }
        } else if result.completed {
            // An item-less win, once, on the engine's own win. L103 (R): a sorted run pays Postman
            // XP. L934: Mining Practice has no outputs and pays nothing (the client calls it a
            // practice game with no rewards), but it is still a finished minigame.
            let job = self.profiles.as_ref().map(Profiles::active);
            if gather.switches_job() && job != Some(gather.job()) {
                return Err(invalid(format!(
                    "{} completion is outside the accepted {} job",
                    gather.noun(),
                    gather.word()
                )));
            }
            self.npc_minigame_win(&result.replies, out)?;
            let xp = match gather {
                Gather::Mail => stars(self.activity_xp(
                    gather.job(),
                    crate::mail_sorting::RECONSTRUCTED_POSTMAN_XP_PER_WIN,
                )),
                // Flat: it pays whichever job the player is in, not a job's own rate.
                Gather::Artifact => stars(crate::artifact_hunt::RECONSTRUCTED_XP_PER_WIN),
                // L934: Mining Practice pays nothing; a listed board without outputs pays its goals.
                Gather::Mining | Gather::Harvesting => stars(0),
            };
            if let Some(paid) = &payout {
                self.grant_earned(paid.coins, &paid.items, out)?;
            }
            if xp > 0 {
                self.award_job_xp(xp, out)?;
            }
        } else {
            // T787: the client's `FRServer_GameOver` presents the 39/18 record after
            // the win already credited the id-only event; only its facts are new.
            self.npc_minigame_result(&result.replies, out)?;
        }
        out.changed |= result.changed;
        out.replies.extend(result.replies);
        Ok(())
    }

    fn consume_materials(
        &mut self,
        consumes: Vec<(i32, u32)>,
        out: &mut Outcome,
    ) -> io::Result<()> {
        for (definition, quantity) in consumes {
            let consumed = self.inventory.consume_definition(definition, quantity)?;
            out.changed |= consumed.changed;
            out.replies.extend(consumed.replies);
        }
        Ok(())
    }
}
