//! Studio runs the edited roster in a private arena. The ordinary entrance, other sessions
//! and subsequent non-rehearsal runs keep their original, validated definitions.
use super::fight::{Action, Side, Trigger};
use super::*;

#[derive(Clone, Debug)]
pub(in crate::encounter) struct Rehearsal {
    pub(in crate::encounter) dungeon: Arc<Dungeon>,
    fights: Arc<BTreeMap<u32, Arc<Fight>>>,
    behaviours: Arc<BTreeMap<u64, Behaviour>>,
    brain: Arc<behaviour::BrainData>,
    held: Option<String>,
    checkpoint_boss: Option<String>,
    health: u32,
    energy: i32,
    cooldowns: BTreeMap<i32, u64>,
}

// No terrain query is available for every private scene. Reject remote coordinates, but
// allow the author to stand off an actor or a marker to watch the encounter unfold.
fn checkpoint(fight: &Fight, at: [f32; 3]) -> bool {
    if fight.place.fall_below.is_some_and(|floor| at[1] < floor) {
        return false;
    }
    if fight.place.rooms.iter().any(|room| room.contains(at)) {
        return true;
    }
    [fight.place.arrive, fight.exit_spot()]
        .into_iter()
        .chain(fight.roster.iter().map(|s| s.spot))
        .chain(fight.points.values().flatten().copied())
        .any(|anchor| distance(at, anchor) <= 64.)
}

// (R) A checkpoint on a sleeping boss starts its authored wave or wake rule, including
// escorts, effects and dialogue. Don't manufacture kills, advance objectives or skip the
// approach triggers when rehearsing the rest of the dungeon.
fn start_boss(fight: &mut Fight, key: &str) {
    let Some(boss) = fight.roster.iter().find(|slot| slot.key == key) else { return };
    if let Some((w, _)) = boss.wave {
        fight.waves[w].when = Trigger::FightStarted { after_ms: 0 };
    } else if let Some(rule) = fight.script.iter_mut().find(|rule| {
        rule.steps.iter().any(|step| {
            matches!(&step.action, Action::Brain(Act::Wake(tag)) if boss.tags.contains(tag))
        })
    }) {
        rule.when = Trigger::FightStarted { after_ms: 0 };
        rule.conditions.clear();
    }
}

// The queue indexes rules, waves and actors by slot. Never reinterpret live state using
// a reordered roster, different combat numbers or a different script. Only the editor's
// visual fields and positions may vary. The director has already resolved every used kind.
fn same_run(old: &Fight, next: &Fight) -> bool {
    let mut allowed = old.clone();
    allowed.source.clone_from(&next.source);
    allowed.points.clone_from(&next.points);
    allowed.kinds.clone_from(&next.kinds);
    for (name, kind) in &mut allowed.resolved {
        let Some(row) = next.resolved.get(name) else { return false };
        kind.model_id = row.model_id;
        kind.wake_effect_id = row.wake_effect_id;
        kind.overhead_effect_id = row.overhead_effect_id;
        kind.death_effect_id = row.death_effect_id;
    }
    for (name, actor) in &mut allowed.actors {
        let Some(row) = next.actors.get(name) else { return false };
        actor.at.clone_from(&row.at);
        actor.heading = row.heading;
        actor.pose.clone_from(&row.pose);
    }
    for (old, new) in allowed.waves.iter_mut().zip(&next.waves) {
        for (a, b) in old.spawn.iter_mut().zip(&new.spawn) {
            a.at.clone_from(&b.at);
        }
    }
    for (a, b) in allowed.roster.iter_mut().zip(&next.roster) {
        a.spot = b.spot;
    }
    allowed == *next
}

impl EncounterEngine {
    pub(crate) fn in_rehearsal(&self) -> bool {
        self.fight_state.rehearsal.is_some()
    }

    pub(crate) fn rehearsal_return(&self) -> Option<&CharacterState> {
        self.fight_state.rehearsal.as_ref()?;
        Some(&self.state.active.as_ref()?.return_location)
    }

    /// The active roster may exist only in the developer's draft. Persist the world
    /// state instead, keeping the monotonic instance counter but no rehearsal actors.
    pub(crate) fn saved_encounter(&self) -> EncounterState {
        let Some(saved) = &self.fight_state.rehearsal else { return self.state.clone() };
        let state = &self.state;
        EncounterState {
            version: state.version,
            content_sha256: state.content_sha256.clone(),
            active: None,
            world_stage: state.world_stage,
            world_enemies: state.world_enemies.clone(),
            player_health: saved.health,
            rewarded: state.rewarded.clone(),
            next_instance_id: state.next_instance_id,
        }
    }

    pub(crate) fn abandon_rehearsal(&mut self) -> Option<CharacterState> {
        if !self.in_rehearsal() {
            return None;
        }
        let home = self.state.active.take()?.return_location;
        self.fight_state.over_since = None;
        self.run_closed();
        self.end_rehearsal();
        Some(home)
    }

    pub(crate) fn rehearsal_generation(&self) -> u64 {
        self.fight_state.rehearsal_generation
    }

    /// Only called on the developer command's staging copy. A refusal drops the whole copy,
    /// including any job change and the old run's teardown packets.
    pub(crate) fn rehearse(
        &mut self,
        directory: &Path,
        id: u32,
        at: [f32; 3],
        character: &CharacterState,
        profile: i32,
    ) -> io::Result<EncounterOutcome> {
        if self.arena.acting.is_some() || self.shared_sender.is_some() || !self.supports_location(character) {
            return Err(invalid("rehearsal requires a solo session in the world or its arena"));
        }
        let home = match &self.state.active {
            Some(active) if active.phase == EncounterPhase::Loading
                || active.return_location.guid != character.guid
                || (!self.in_rehearsal() && (active.encounter_id != id
                    || !self.fight_state.fights.contains_key(&id))) => {
                return Err(invalid("finish loading or leave the current encounter first"));
            }
            Some(active) => active.return_location.clone(),
            None => character.clone(),
        };
        let path = directory.join(format!("fights/{id}.json"));
        let mut fight = load_file(&path, &Catalogue::load(directory)?, &self.fight_state.pacing)?;
        if !fight.is_enabled() || !fight.instanced() || fight.place.zone == self.world().zone_id {
            return Err(invalid("choose an enabled instanced fight"));
        }
        // A saved arena is dropped on reconnect. Never shadow a persistent story encounter.
        if !self.fight_state.fights.contains_key(&id) && self.content.dungeons.iter().any(|d| d.id == id) {
            return Err(invalid("fight id belongs to another encounter"));
        }
        if !checkpoint(&fight, at) {
            return Err(invalid("choose an authored room or a spot within 64 m of a fight marker"));
        }
        let (mut dungeon, _) = bind::compile_row(&fight, &self.field_rewards)?;
        dungeon.zone = self.fight_state.doors.complete(dungeon.zone);
        dungeon.zone.position = at;
        validate_zone(&dungeon.zone)?;
        dungeon.prizes.clear();
        dungeon.wheel_coins = 0;
        fight.rewards = Default::default();
        let checkpoint_boss = fight.roster.iter()
            .filter(|s| s.side == Side::Enemy && s.boss && !s.start && distance(s.spot, at) <= 12.0)
            .min_by(|a, b| distance(a.spot, at).total_cmp(&distance(b.spot, at)))
            .map(|s| s.key.clone());
        if let Some(key) = &checkpoint_boss {
            start_boss(&mut fight, key);
        }

        let path = directory.join("behaviours.json");
        let presets = path.try_exists()?.then(|| behaviour::read_presets(&path)).transpose()?;
        let (presets, brain) = match &presets {
            Some((rows, data)) => (rows, data.clone()),
            None => (&*self.behaviour_presets, self.brain_data()),
        };
        let mut behaviours = BTreeMap::new();
        for actor in &dungeon.enemies {
            let b = self.actor_behaviour(actor, presets, &brain, true)?;
            fight.check_actor_routes(actor, &b)?;
            behaviours.insert(actor.guid, b);
        }

        // The old client encounter must close, but issue just one begin-zoning packet,
        // straight to the new scene, not an intermediate trip through the overworld.
        let mut replies = self.exit()?.replies;
        self.fight_state.rehearsal = Some(Rehearsal {
            dungeon: Arc::new(dungeon),
            fights: self.fight_state.fights.clone(),
            behaviours: std::mem::replace(&mut self.behaviour_of, Arc::new(behaviours)),
            brain: std::mem::replace(&mut self.brain_state.data, brain),
            held: self.held_power_up.take(),
            checkpoint_boss,
            health: self.state.player_health,
            energy: self.energy,
            cooldowns: std::mem::take(&mut self.ability_ready),
        });
        Arc::make_mut(&mut self.fight_state.fights).insert(id, Arc::new(fight));
        let mut result = self.begin(id, home, profile)?;
        self.fight_state.guarded_until = 0;
        replies.extend(self.heal_full());
        result.replies = replies;
        result.feedback = Some(format!("Rehearsing {id}. No battle credit or rewards. Use realm exit to return."));
        self.fight_state.rehearsal_generation += 1;
        Ok(result)
    }

    /// Refresh only changed bodies. No zoning, combat reset, new spawn facts or credit.
    pub(crate) fn refresh_rehearsal(&mut self, directory: &Path, id: u32) -> io::Result<EncounterOutcome> {
        let Some(saved) = self.fight_state.rehearsal.as_ref() else {
            return Err(invalid("start a rehearsal first"));
        };
        let Some(run) = self.fight_run().filter(|run| run.fight == id && run.ended.is_none()) else {
            return Err(invalid("wait for the matching rehearsal to load"));
        };
        if self.arena.acting.is_some() || self.shared_sender.is_some()
            || self.run_phase() != Some(EncounterPhase::Fighting)
        {
            return Err(invalid("live updates need a running solo rehearsal"));
        }
        let old = run.def.clone();
        let path = directory.join(format!("fights/{id}.json"));
        let mut next = load_file(&path, &Catalogue::load(directory)?, &self.fight_state.pacing)?;
        next.rewards = Default::default();
        if let Some(key) = &saved.checkpoint_boss {
            start_boss(&mut next, key);
        }
        if !same_run(&old, &next) {
            return Err(invalid("roster, mechanics or triggers changed; restart at a checkpoint"));
        }
        let (mut dungeon, _) = bind::compile_row(&next, &self.field_rewards)?;
        let points_changed = old.points != next.points;
        if points_changed {
            for actor in &dungeon.enemies {
                next.check_actor_routes(actor, &self.behaviour_of[&actor.guid])?;
            }
        }
        dungeon.zone = saved.dungeon.zone.clone();
        let next = Arc::new(next);
        let ground = self.ground();
        let mut out = EncounterOutcome::default();
        let mut shown = Vec::new();
        let mut allies = Vec::new();
        // compile_row and ActiveEncounter preserve roster order, excluding allies.
        let mut enemy_indices = 0..;
        for (i, slot) in next.roster.iter().enumerate() {
            let index = (slot.side == Side::Enemy).then(|| enemy_indices.next().unwrap());
            let moved = slot.spot != old.roster[i].spot;
            let actor = next.actors.get(&slot.key);
            let previous = old.actors.get(&slot.key);
            let kind = &next.resolved[&slot.kind];
            let prior = &old.resolved[&slot.kind];
            let same_body = !moved && actor == previous && kind.model_id == prior.model_id;
            if same_body && kind == prior {
                continue;
            }
            let guid = next.guid(Some(i));
            if let Some(index) = index {
                if run.lives[i] != Life::Alive {
                    continue;
                }
                if same_body {
                    // Removing and re-adding the same guid in one update can erase the
                    // replacement. Effect previews need only their own attachment tags.
                    for (tag, before, after) in [
                        (3, prior.overhead_effect_id, kind.overhead_effect_id),
                        (bind::WAKE_TAG, prior.wake_effect_id, kind.wake_effect_id),
                    ] {
                        if before == after { continue; }
                        if before.is_some() { out.replies.push(wire::detach(guid, tag)); }
                        if let Some(id) = after { out.replies.push(wire::attach(guid, tag, id, 0)); }
                    }
                } else {
                    shown.push((i, index, moved));
                }
            } else if run.bind.shown.contains(&guid) && matches!(run.lives[i], Life::Alive | Life::Used) {
                allies.push(guid);
            }
        }
        // A shortened or moved loop must be rejoined from the current position.
        if points_changed {
            for memory in self.arena.brains.values_mut() {
                memory.route_leg = None;
            }
        }
        let mut guids = Vec::with_capacity(shown.len());
        for (i, index, moved) in shown {
            let slot = &next.roster[i];
            let kind = &next.resolved[&slot.kind];
            let actor = &dungeon.enemies[index];
            let guid = actor.guid;
            let state = &mut self.state.active.as_mut().unwrap().enemies[index];
            if state.dormant || state.health == 0 {
                continue;
            }
            guids.push(guid);
            if moved {
                state.position = ground.snapped(slot.spot);
            }
            let (position, hp) = (state.position, state.health);
            out.replies.push(wire::remove(guid));
            out.replies.push(self.spawn(actor, position, 0));
            out.replies.extend(wire::enemy_health(guid, hp, actor.max_health));
            if actor.shows_boss_bar(hp) {
                out.replies.push(wire::boss_display(guid, true));
            }
            if let Some(effect) = actor.overhead_effect_id {
                out.replies.push(wire::attach(guid, 3, effect, 0));
            }
            if let Some(effect) = kind.wake_effect_id.filter(|_| kind.wake_effect_id != old.resolved[&slot.kind].wake_effect_id) {
                out.replies.push(wire::attach(guid, bind::WAKE_TAG, effect, 0));
            }
        }
        if !guids.is_empty() {
            out.replies.extend(wire::instance_relevance(&guids, false));
        }
        self.fight_state.rehearsal.as_mut().unwrap().dungeon = Arc::new(dungeon);
        Arc::make_mut(&mut self.fight_state.fights).insert(id, next.clone());
        self.run.run.as_mut().unwrap().def = next;
        for guid in allies {
            out.replies.push(wire::remove(guid));
            self.send_extra(self.fight_run().unwrap(), guid, &mut out);
        }
        self.fight_state.rehearsal_generation += 1;
        out.feedback = Some(format!("Updated rehearsal {id} in place."));
        Ok(out)
    }

    pub(in crate::encounter) fn end_rehearsal(&mut self) {
        if let Some(saved) = self.fight_state.rehearsal.take() {
            self.fight_state.fights = saved.fights;
            self.behaviour_of = saved.behaviours;
            self.brain_state.data = saved.brain;
            self.held_power_up = saved.held;
            self.state.player_health = saved.health.min(self.max_health);
            self.energy = saved.energy.min(self.energy_max());
            self.ability_ready = saved.cooldowns;
        }
    }
}
