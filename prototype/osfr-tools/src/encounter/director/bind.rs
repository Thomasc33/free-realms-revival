//! The engine side of a fight: loading the files, turning a roster into engine rows, and
//! carrying out what a run asks for (spawns, the exit door, goal rows, the score, knockouts).
//!
//! A shared run (a group's battle) is advanced once, by the arena's driver
//! (`tick_shared_run`); every member's own step only tells that member's client what changed
//! (`tell`), so goal rows, quest facts and results reach each member once.
use super::fight::*;
use super::run::Life;
use super::*;
use crate::encounter::arena_ai::{clear_segment, walk_step};
use crate::encounter::combat_rules::ExitDoor;
use crate::encounter::revive::DOOR_CLICK_M;
use serde_json::json;

/// (R) How near the open exit door a player leaves by walking into it.
const EXIT_REACH: f32 = 3.0;
/// Exit 846 and gathering allies use the session's 7 m X prompt default
/// (0092f997, 00baf6e0), not the AddNpc interaction integer at +133.
const DEFAULT_PROMPT_REACH: f32 = 7.0;
/// (R) A reach goal's radius when its row gives none.
const REACH_RADIUS: f32 = 5.0;
/// (R) How near a player must be for an escorted actor to keep walking.
const FOLLOW_M: f32 = 8.0;
/// (R) "Fall in! Single File!" (Trail of Betrayal): leave about a body length between starts.
const ESCORT_SPACING_M: f32 = 2.0;
/// (R) Ground farther than this from the authored road is a gorge or a roof, not the road.
/// The baked grids of the open-air escorts stay within 2.7 m, the rescue's bridge excepted.
const ROAD_SNAP_M: f32 = 3.0;
/// (R) A freed captive's run for the way out: how far, and how long until it is gone.
const FLEE_M: f32 = 6.0;
const FLEE_MS: u64 = 3_000;
/// (R) A click on a guarded actor is answered at most this often per player.
const GUARDED_ANSWER_MS: u64 = 1_500;
/// The effect tag (35/41) an ally's pose effect hangs on; live put its one tag on 2.
const POSE_TAG: i32 = 2;
/// A one-shot emergence must not replace the enemy's overhead marker (tag 3).
pub(super) const WAKE_TAG: i32 = 4;

/// A repeated cast replaces only its own visual, never a pose, marker or emergence.
const CAST_TAG: i32 = 5;
const PROTECTION_TAG: i32 = 6;

fn near(a: [f32; 3], b: [f32; 3], m: f32) -> bool {
    (a[1] - b[1]).abs() <= MAX_SNAP && horizontal_distance(a, b) <= m
}

/// (health, damage, level) of one roster actor for a party of `group`.
fn numbers(fight: &Fight, kind: &KindRow, row: Option<&ActorRow>, group: u8) -> (u32, u32, u32) {
    let level = if kind.level > 0 {
        kind.level
    } else {
        fight.level()
    };
    let level = level.clamp(1, 20);
    let tier = scale::tier_of_level(level as u8);
    // A stated number takes the owner's multiplier here; a rank's has it already.
    let health = (row.and_then(|r| r.max_health).or(kind.max_health))
        .map_or_else(|| scale::enemy_health(kind.rank, tier, group), scale::live_health);
    let damage = (kind.damage).map_or_else(|| scale::enemy_hit(kind.rank, tier), scale::live_hit);
    (health.max(1), damage, level)
}

impl Run {
    /// Where the open exit door stands: near the player who won, or at the place's own spot.
    pub(in crate::encounter) fn door_spot(&self) -> [f32; 3] {
        self.bind.exit_at.map_or_else(|| self.def.exit_spot(), |(at, _)| at)
    }

    /// Whether a player stands `m` metres or more before the open door, seen from where they won.
    /// Not the plain distance: who runs on past the door gets as far from it, on the other side.
    fn turned_back(&self, at: [f32; 3], m: f32) -> bool {
        let (Some((door, _)), Some(from)) = (self.bind.exit_at, self.bind.won_at) else { return false };
        let back = (at[0] - door[0]) * (from[0] - door[0]) + (at[2] - door[2]) * (from[2] - door[2]);
        back >= m * horizontal_distance(from, door)
    }

    /// The place's own way out still leads home when the door opened somewhere else.
    pub(in crate::encounter) fn at_exit(&self, at: [f32; 3], reach: f32) -> bool {
        near(at, self.door_spot(), reach) || near(at, self.def.exit_spot(), reach)
    }

    fn fleeing(&self, i: usize) -> Option<&Flee> {
        let flee = self.def.actors.get(&self.def.roster[i].key)?.flee.as_ref()?;
        let end = self.def.points[&flee.route].len();
        (self.lives[i] == Life::Alive && self.bind.spots.get(&i).is_none_or(|s| s.1 < end))
            .then_some(flee)
    }

    pub(super) fn ally_max(&self, i: usize) -> u32 {
        let slot = &self.def.roster[i];
        numbers(&self.def, &self.def.resolved[&slot.kind], self.def.actors.get(&slot.key), 1).0
    }

    pub(super) fn wound_ally(&mut self, i: usize, hp: u32, max: u32) {
        let left = hp.min(max);
        self.bind.wounded_allies.insert(i, left);
        self.health[i] = arena_ai::health_pct(left, max).max(1) as u8;
    }

    /// A tapped animal remains exposed on its way to safety. Escorted NPCs and
    /// other friendly props are not part of the flock.
    pub(in crate::encounter) fn nearest_stray(&self, from: [f32; 3]) -> Option<(usize, [f32; 3])> {
        self.def.roster.iter().enumerate().filter_map(|(i, slot)| {
            slot.interact.as_ref()?.gather_at?;
            if self.lives[i] != Life::Alive { return None; }
            let at = match self.bind.followers.get(&i) {
                Some(f) if f.leader.is_none() => return None,
                Some(f) => f.at,
                None => slot.spot,
            };
            Some((i, at))
        }).min_by(|a, b| distance(from, a.1).total_cmp(&distance(from, b.1)))
    }
}

/// Roster slot `i` as an engine row. Built through the row's own reader, so columns the
/// engine adds later take their defaults.
fn actor_of(fight: &Fight, i: usize, group: u8) -> Option<Actor> {
    let slot = fight.roster.get(i)?;
    let kind = fight.resolved.get(&slot.kind)?;
    let row = fight.actors.get(&slot.key);
    let (health, damage, level) = numbers(fight, kind, row, group);
    serde_json::from_value(json!({
        "guid": fight.guid(Some(i)),
        "definition_id": kind.definition_id.max(0),
        "model_id": kind.model_id,
        "name_id": kind.name_id,
        "name": kind.name,
        "texture_alias": kind.texture_alias,
        "tint_alias": row.map_or("", |r| r.tint_alias.as_str()),
        "nameplate": kind.nameplate,
        "overhead_effect_id": kind.overhead_effect_id,
        "position": slot.spot,
        "heading": row.map(|r| r.heading),
        "max_health": health,
        "damage": damage,
        "level": level,
        "boss": slot.boss,
        "boss_bar_on_hit": kind.boss_bar_on_hit,
        "boss_bar_hit_to_results": kind.boss_bar_hit_to_results,
        // Not in the fight until its wave or a wake brings it in.
        "dormant": !slot.start,
        "rank": slot.rank,
        "tags": slot.tags,
        "scale": row.and_then(|r| r.scale).or(kind.scale),
        "behaviour": row.and_then(|r| r.behaviour.clone()).or(kind.behaviour.clone()),
        "power_up_table": (kind.power_up_table.clone())
            .or_else(|| crate::encounter::pickups::rank_table(slot.rank)),
    }))
    .ok()
}

/// Roster slot `i`'s held pose, from its actor row.
fn pose_of(fight: &Fight, i: usize) -> Option<&Pose> {
    fight.actors.get(&fight.roster.get(i)?.key)?.pose.as_ref()
}

/// The enemies of a fight as the engine's roster, in roster order.
fn compile(fight: &Fight) -> Vec<Actor> {
    (0..fight.roster.len())
        .filter(|&i| fight.roster[i].side == Side::Enemy)
        .filter_map(|i| actor_of(fight, i, 1))
        .collect()
}

/// Startup and Studio use the same actor, wheel and chance-drop checks.
pub(super) fn compile_row(
    fight: &Fight,
    rewards: &field_rewards::FieldKillRewards,
) -> io::Result<(Dungeon, Vec<battle_drops::BattleDrop>)> {
    let refuse = |why: &str| invalid(&format!("fights/{}.json: {why}", fight.id));
    let wheel: Vec<Prize> = serde_json::from_value(json!(fight.rewards.wheel))
        .map_err(|e| refuse(&format!("/rewards/wheel: {e}")))?;
    let rows: Vec<battle_drops::BattleDrop> = serde_json::from_value(json!(fight.rewards.drops))
        .map_err(|e| refuse(&format!("/rewards/drops: {e}")))?;
    battle_drops::validate(&rows, rewards.loot_tables())?;
    if !card::wheel_ok(&wheel) {
        return Err(refuse("/rewards/wheel: at most eight well-formed prizes a job"));
    }
    let enemies = compile(fight);
    if enemies.len() != fight.roster.iter().filter(|slot| slot.side == Side::Enemy).count() {
        return Err(refuse("an actor does not make an engine row"));
    }
    if fight.is_enabled() && fight.entry.battle_row && (!wheel.is_empty() || !rows.is_empty()) {
        return Err(refuse(
            "/rewards: the field_battles.json row carries the wheel and the drops",
        ));
    }
    let arena = Dungeon {
        id: fight.id,
        title_id: fight.title_id,
        description_id: fight.description_id,
        objective_id: goal_text(fight),
        completion_only: false,
        icon_id: fight.icon_id.unwrap_or(-1),
        zone: fight.zone(),
        guide: None,
        enemies,
        reward_coins: fight.rewards.coins,
        reward_items: Vec::new(),
        prizes: wheel,
        wheel_coins: fight.rewards.wheel_coins,
    };
    Ok((arena, rows))
}

// p12: Exit at 546306.664, minimap-only 35/10 at 546308.110. The blue dot also
// appears after the kill in both Cemetery runs (PYhpPJQbdXs 327.6, TjpDl22Lwpk 339.8).
const EXIT_MARKER_DELAY_MS: u64 = 1_450;

fn exit_marker(guid: u64) -> Vec<u8> {
    way_marker(guid, EXIT_NAME_ID, false)
}

/// The blue minimap dot, with the icon over the actor unless `hide_overhead`.
fn way_marker(guid: u64, name_id: i32, hide_overhead: bool) -> Vec<u8> {
    let icon = Notification {
        kind: 7,
        state: 102,
        image_id: 186,
        name_id,
        subtext_id: -1,
        hide_overhead,
        enabled: true,
    };
    crate::npc_notifications::encode_add(&[(guid, icon)]).expect("one way notification")
}


fn exit_door(fight: &Fight, position: [f32; 3]) -> Option<Actor> {
    serde_json::from_value(json!({
        "guid": fight.guid(None),
        "definition_id": 0,
        "model_id": EXIT_MODEL_ID,
        "name_id": EXIT_NAME_ID,
        "name": "Exit",
        "scale": 1.2,
        "nameplate": "normal",
        "texture_alias": "",
        "position": position,
        "max_health": 1,
        "damage": 0,
        "boss": false,
    }))
    .ok()
}

/// 39/47: the client (`009bb030`) adds Goals and Bonus Goals from the card and 45/3.
/// Include their points in the total, not a second set of rows.
fn score_packet(instance: i32, id: u32, card: &ScoreCard) -> Vec<u8> {
    let rows = [
        ("scoreEnemiesDefeated", 0, card.enemies as i32, -1, card.enemy_points),
        ("scoreTimeBonus", 2, card.seconds as i32, -1, card.time_bonus),
        (
            "scorePlayerKnockouts",
            1,
            card.knockouts_left as i32,
            card.knockouts_allowed as i32,
            card.knockout_points,
        ),
        ("scoreTotalScore", 4, -1, -1, card.total),
    ];
    let mut b = minigame(47, instance, id);
    b.extend((rows.len() as i32).to_le_bytes());
    for (name, kind, count, max, points) in rows {
        b.extend((name.len() as i32).to_le_bytes());
        b.extend(name.as_bytes());
        for field in [-1, kind, count, max, points.min(i32::MAX as u32) as i32] {
            b.extend(field.to_le_bytes());
        }
    }
    b
}

/// Packet 62 with a fight's own values, in the captured order (C16): eleven switches, the
/// game time override, the objective multiplier, then the quick-completion time, value and
/// loss, the points per enemy, the knockout reward and the knockout penalty.
fn settings_packet(fight: &Fight) -> Vec<u8> {
    let (rules, s) = (&fight.rules, &fight.rules.score);
    let mut b = 62_u16.to_le_bytes().to_vec();
    let mut flags = [1_u8; 11];
    flags[2] = u8::from(rules.can_use_abilities);
    flags[3] = u8::from(rules.can_use_consumables);
    b.extend(flags);
    b.extend((-1_i32).to_le_bytes());
    b.extend(s.objective_multiplier.to_le_bytes());
    for v in [
        s.quick_time_s,
        s.quick_value,
        s.quick_loss_per_s,
        s.per_enemy,
        s.per_knockout_left,
        s.knockout_penalty,
    ] {
        b.extend((v.min(i32::MAX as u32) as i32).to_le_bytes());
    }
    b
}

/// 35/18 UpdateLivesRemaining: guid and two ints (client reader 0x008d7120). (R) that they are
/// the knockouts taken and allowed, which is what `Ui.GetPlayerKnockoutInfo` hands the badge.
fn lives_packet(guid: u64, used: u32, allowed: u32) -> Vec<u8> {
    let mut b = header(35, 18);
    b.extend(guid.to_le_bytes());
    b.extend((used as i32).to_le_bytes());
    b.extend((allowed as i32).to_le_bytes());
    b
}

impl EncounterEngine {
    /// Engine load: read `fights/*.json` (a directory without the folder has no fights). A
    /// fight that is not a `field_battles.json` row gets its own arena row here; one that is
    /// takes that row over when a run begins (`prepare_fights`), because the battle file
    /// loads after the engine.
    pub(in crate::encounter) fn load_fights(&mut self, directory: &Path) -> io::Result<()> {
        self.fight_state.pacing = Arc::new(super::super::pacing::PacingTable::load(directory)?);
        let fights = load_dir(directory)?;
        if fights.is_empty() {
            return Ok(());
        }
        let content = Arc::make_mut(&mut self.content);
        let (mut loaded, mut drops) = (BTreeMap::new(), BTreeMap::new());
        for fight in fights {
            let refuse = |why: &str| invalid(&format!("fights/{}.json: {why}", fight.id));
            if content.dungeons.iter().any(|d| d.id == fight.id) {
                return Err(refuse("its id is an encounter's"));
            }
            for &(slot, _) in &fight.consumables {
                let key = &fight.roster[slot].key;
                let status = fight.actors[key].consume.as_ref()
                    .and_then(|food| self.skills.kit.statuses.row(&food.status));
                if !status.is_some_and(|s| s.helpful) {
                    return Err(refuse(&format!("/actors/{key}/consume/status: expected a helpful status")));
                }
            }
            let (arena, rows) = compile_row(&fight, &self.field_rewards)?;
            if !fight.is_enabled() {
                continue;
            }
            if !fight.entry.battle_row && fight.instanced() {
                content.dungeons.push(arena);
                drops.insert(fight.id, rows);
            }
            loaded.insert(fight.id, Arc::new(fight));
        }
        self.fight_state.fights = Arc::new(loaded);
        self.fight_state.drops = Arc::new(drops);
        Ok(())
    }

    /// The fights this engine plays, by id.
    pub fn fight_ids(&self) -> Vec<u32> {
        self.fight_state.fights.keys().copied().collect()
    }

    /// The run in progress, if it is a fight file's.
    pub fn fight_run(&self) -> Option<&Run> {
        self.run.run.as_ref().filter(|run| !run.legacy)
    }

    /// Only an actor in the current fight can supply a footprint for a player attack.
    pub(in crate::encounter) fn target_radius(&self, guid: u64) -> f32 {
        self.fight_run()
            .and_then(|run| run.slot_of(guid).map(|i| run.def.roster[i].target_radius))
            .unwrap_or_default()
    }

    /// Give every fight that is a `field_battles.json` row its roster, arena and goal on that
    /// row. Nothing changes for a row already taken over, or while a run is active. Every
    /// start in `gameplay/field_battle.rs` asks this first.
    pub fn prepare_fights(&mut self) -> io::Result<()> {
        if self.active() || self.fight_state.fights.is_empty() {
            return Ok(());
        }
        let (fights, doors) = (self.fight_state.fights.clone(), self.fight_state.doors.clone());
        let mut changed = false;
        for fight in fights.values().filter(|f| f.entry.battle_row) {
            let Some(at) = self.content.dungeons.iter().position(|d| d.id == fight.id) else {
                continue;
            };
            let enemies = compile(fight);
            let row = &self.content.dungeons[at];
            if row.enemies.len() == enemies.len()
                && row
                    .enemies
                    .iter()
                    .zip(&enemies)
                    .all(|(a, b)| a.guid == b.guid)
            {
                continue;
            }
            for actor in &enemies {
                let b = behaviour::resolve_behaviour(actor, &self.behaviour_presets, &self.brain_state.data)
                    .map_err(|e| invalid(&e))?;
                fight.check_actor_routes(actor, &b)?;
            }
            let row = &mut Arc::make_mut(&mut self.content).dungeons[at];
            row.enemies = enemies;
            row.zone = doors.complete(fight.zone());
            if goal_text(fight) > 0 {
                row.objective_id = goal_text(fight);
            }
            if fight.rewards.coins > 0 {
                row.reward_coins = fight.rewards.coins;
            }
            changed = true;
        }
        if changed {
            self.rebuild_behaviours()?;
        }
        Ok(())
    }

    /// Whether the arena row of `fight` holds its roster.
    fn compiled(&self, fight: &Fight) -> bool {
        let first = (0..fight.roster.len())
            .find(|&i| fight.roster[i].side == Side::Enemy)
            .map(|i| fight.guid(Some(i)));
        self.dungeon_for(fight.id)
            .is_some_and(|d| d.enemies.first().map(|a| a.guid) == first)
    }

    /// The arena finished loading for a new run (not a reconnect into a running one).
    pub(in crate::encounter) fn run_begin(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        let Some(id) = self.state.active.as_ref().map(|a| a.encounter_id) else {
            return;
        };
        out.facts.push(FightFact::Entered {
            fight: self.fight_state.doors.fight(id),
        });
        self.fight_state.seen = Seen::default();
        self.fight_state.down_since = None;
        self.fight_state.saved = None;
        // A member who joins a group's run finds it in the arena loan.
        let joined =
            self.arena.acting.is_some() && self.run.run.as_ref().is_some_and(|run| run.fight == id);
        if !joined {
            let fight = self.fight_state.fights.get(&id).cloned();
            self.run.run = Some(match fight.filter(|f| self.compiled(f)) {
                Some(fight) => begin(&fight, &self.party()),
                None => Run::legacy(id, now_ms),
            });
        }
        let Some(run) = self.fight_run() else {
            return;
        };
        let def = run.def.clone();
        // Existing runs already sent their beams in run_goals, before this step.
        if !joined {
            Self::guardian_links(run, None, out);
        }
        // What the others already see: the door and the allies.
        for &guid in &run.bind.shown {
            self.send_extra(run, guid, out);
        }
        if self.held_power_up.is_none() {
            self.held_power_up.clone_from(&def.rules.power_up);
        }
        self.run_step(&[], now_ms, out);
    }

    /// Every engine tick, first thing: also while the player is down, so waves and clocks go on.
    pub(in crate::encounter) fn run_tick(
        &mut self,
        position: [f32; 3],
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let Some(active) = &self.state.active else {
            // The battle file loads after the engine; a refusal here keeps the old row.
            let _ = self.prepare_fights();
            return;
        };
        if active.phase == EncounterPhase::Fighting && self.armed {
            self.run_step(&[position], now_ms, out);
            if self.arena.acting.is_none() {
                self.ally_attacks(now_ms, out);
            }
        }
    }

    /// Zone-ready is about to send the goal rows. `true`: a fight file covers this encounter,
    /// so its own rows go out instead of the engine's single goal: here for a run already in
    /// memory (a scene reload), with the door and the allies it shows; from `run_begin` or
    /// `run_resume` otherwise.
    pub(in crate::encounter) fn run_goals(&self, out: &mut EncounterOutcome) -> bool {
        let Some(id) = self.state.active.as_ref().map(|a| a.encounter_id) else {
            return false;
        };
        let Some(run) = self.run.run.as_ref().filter(|run| run.fight == id) else {
            return (self.fight_state.fights.get(&id)).is_some_and(|fight| self.compiled(fight));
        };
        if run.legacy {
            return false;
        }
        for (row, goal) in run.def.objectives.iter().zip(&run.goals) {
            if row.text_id > 0 && goal.state != GoalState::Waiting {
                let opened = card::goal_row(row.text_id, row.bonus, goal.of as i32);
                out.replies.extend(card::goal_opened(&opened));
                out.replies
                    .extend(card::goal_counted(row.text_id, goal.done as i32));
                if goal.state == GoalState::Done {
                    out.replies.extend(card::goal_met(row.text_id, run.def.rules.score.award(row.bonus)));
                }
            }
        }
        for guid in &run.bind.shown {
            self.send_extra(run, *guid, out);
        }
        Self::guardian_links(run, None, out);
        true
    }

    fn guardian_links(run: &Run, appeared: Option<&[u64]>, out: &mut EncounterOutcome) {
        for &(i, j, fx) in &run.def.links {
            let owner = run.def.guid(Some(i));
            let source = run.def.guid(Some(j));
            if run.lives[i] == Life::Alive && run.lives[j] == Life::Alive
                && appeared.is_none_or(|ids| ids.contains(&owner) || ids.contains(&source))
            {
                out.replies.push(wire::attach(owner, PROTECTION_TAG, fx, source));
            }
        }
    }

    /// A relog into a running fight: rebuild the run from the save, or begin it afresh when
    /// the save does not fit the fight any more.
    pub(in crate::encounter) fn run_resume(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        let Some(active) = self.state.active.as_mut() else {
            return;
        };
        let id = active.encounter_id;
        let save = active.run_save.take();
        let fight = self.fight_state.fights.get(&id).cloned();
        let mut paid = PaidCoins::default();
        let run = match fight.filter(|f| self.compiled(f)) {
            Some(fight) => save.and_then(|save| {
                let saved = serde_json::from_value(save.run).ok()?;
                let run = Run::restore(&fight, &saved, now_ms)?;
                paid = save.paid;
                Some(run)
            }).unwrap_or_else(|| begin(&fight, &self.party())),
            None => Run::legacy(id, now_ms),
        };
        Self::guardian_links(&run, None, out);
        self.run.run = Some(run);
        self.fight_state.seen = Seen { paid, ..Seen::default() };
        self.fight_state.saved = None;
        self.fight_state.down_since = (self.state.player_health == 0).then_some(now_ms);
        self.run_step(&[], now_ms, out);
    }

    fn party(&self) -> Party {
        Party {
            members: vec![Member {
                guid: self.arena.acting.unwrap_or_else(|| self.solo_guid()),
                profile: u32::try_from(self.player_profile).unwrap_or(0),
                level: self.job_level.min(255) as u8,
            }],
        }
    }

    /// Wallet settlement follows the simulation step. Keep the private receipt in
    /// sync even when no subsequent change to the shared fight needs saving.
    pub(crate) fn record_paid_coins(&mut self, piles: u32, member: u32) {
        let Some(active) = self.state.active.as_mut() else { return };
        let paid = &mut self.fight_state.seen.paid;
        paid.piles = paid.piles.saturating_add(piles);
        paid.member = paid.member.saturating_add(member);
        if let Some(save) = active.run_save.as_mut() {
            save.paid = *paid;
        }
    }

    /// Keep the save in step with a run this engine drives (a shared run is the arena's and
    /// is not saved).
    fn save_run(&mut self, run: &Run, out: &mut EncounterOutcome) {
        if self.arena.acting.is_some() || self.in_rehearsal() {
            return;
        }
        let saved = run.save();
        if self.fight_state.saved.as_ref() == Some(&saved) {
            return;
        }
        if let (Some(active), Ok(value)) =
            (self.state.active.as_mut(), serde_json::to_value(&saved))
        {
            active.run_save = Some(Box::new(RunSave {
                run: value,
                paid: self.fight_state.seen.paid,
            }));
            out.changed = true;
        }
        self.fight_state.saved = Some(saved);
    }

    /// One step of the run for this player: advance it when this engine is the one that
    /// drives it (a solo run), then tell this player's client what changed.
    pub(in crate::encounter) fn run_step(
        &mut self,
        players: &[[f32; 3]],
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let Some(mut run) = self.run.run.take() else {
            return;
        };
        if run.legacy {
            // Another member may have used up the group's last knockout.
            let lost = self.row_knockouts(run.fight).is_some_and(|n| run.knockouts > n);
            let recover = u64::from(run.def.rules.recover_s) * 1000;
            self.run.run = Some(run);
            if lost {
                self.lose_run(now_ms, out);
                self.present_results(now_ms, out);
            } else {
                self.stand_up_late(recover, now_ms, out);
            }
            return;
        }
        if self.arena.acting.is_none() {
            if let Some(&at) = players.first() {
                self.followers(&mut run, |_| Some(at), now_ms, out);
            }
            self.drive(&mut run, players, now_ms, out);
        }
        let recover = u64::from(run.def.rules.recover_s) * 1000;
        let ended = self.tell(&run, out);
        self.save_run(&run, out);
        self.run.run = Some(run);
        match ended {
            Some(true) => self.win_run(now_ms, out),
            Some(false) => self.lose_run(now_ms, out),
            None => self.stand_up_late(recover, now_ms, out),
        }
    }

    /// The client's own timer asks to stand up; this is the fallback.
    fn stand_up_late(&mut self, recover_ms: u64, now_ms: u64, out: &mut EncounterOutcome) {
        let down = self.fight_state.down_since;
        if down.is_some_and(|at| now_ms >= at + recover_ms + 2000) {
            self.stand_up(now_ms, out);
        }
    }

    /// (R) The knockouts a `field_battles.json` row allows its whole group: the wiki combat
    /// guide's ten, as for a fight file. `None` for the cave, lost at its first knockout.
    fn row_knockouts(&self, id: u32) -> Option<u32> {
        (self.battles.iter().any(|b| b.id == id)).then_some(super::fight::BATTLE_KNOCKOUTS)
    }

    /// The arena driver's step of a shared run: the same advance a solo engine makes on its
    /// own tick. Returns what every member's client must see.
    pub fn tick_shared_run(&mut self, players: &[FieldParticipant], now_ms: u64) -> Vec<Vec<u8>> {
        let mut out = EncounterOutcome::default();
        if let Some(mut run) = self.run.run.take() {
            if !run.legacy && self.arena.acting.is_some() {
                self.followers(&mut run, |leader| {
                    players.iter().find(|p| p.guid == leader && p.health > 0).map(|p| p.position)
                }, now_ms, &mut out);
                let spots: Vec<[f32; 3]> = players.iter().map(|p| p.position).collect();
                self.arena.pace.meet(players);
                out.replies.append(&mut run.bind.held_lines);
                run.bind.shared_tick = true;
                self.drive(&mut run, &spots, now_ms, &mut out);
                run.bind.shared_tick = false;
            }
            self.run.run = Some(run);
            if self.arena.acting.is_some() {
                self.ally_attacks(now_ms, &mut out);
            }
        }
        out.replies
    }

    /// Once per arena, not once per member or on every incoming player hit.
    fn ally_attacks(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        let Some(run) = self.fight_run().filter(|r| !r.def.assists.is_empty()) else { return };
        let def = run.def.clone();
        for &(i, named) in &def.assists {
            let Some(run) = self.run.run.as_ref().filter(|r| r.outcome().is_none()) else { return };
            if run.lives[i] != Life::Alive
                || run.bind.assist_due.get(&i).is_some_and(|&due| now_ms < due)
            {
                continue;
            }
            let ally = &def.roster[i];
            let row = &def.actors[&ally.key];
            let Some(hit) = &row.assist else { continue };
            let from = run.bind.spots.get(&i).map_or(ally.spot, |s| s.0);
            let guid = def.guid(Some(i));
            let target = if let Some(j) = named {
                if run.lives[j] != Life::Alive { continue; }
                def.guid(Some(j))
            } else {
                // One opponent per swing. Generic support softens the pack; the party
                // must still finish it. An explicitly scripted duel can be lethal.
                let Some(active) = self.state.active.as_ref() else { continue };
                let nearest = active.enemies.iter().filter_map(|s| {
                    if s.dormant || s.health <= 1 { return None; }
                    let j = run.slot_of(s.guid)?;
                    if run.lives[j] != Life::Alive || !def.roster[j].tags.contains(&hit.target) {
                        return None;
                    }
                    let gap = distance(from, s.position);
                    (gap <= hit.reach && !self.shielded(s.guid)).then_some((s.guid, gap))
                }).min_by(|a, b| a.1.total_cmp(&b.1));
                let Some((target, _)) = nearest else { continue };
                target
            };
            let Some((actor, state)) = self.enemy(target) else { continue };
            if named.is_some()
                && (state.health == 0 || distance(from, state.position) > hit.reach || self.shielded(target))
            {
                continue;
            }
            let kind = &def.resolved[&ally.kind];
            let (_, damage, _) = numbers(&def, kind, Some(row), run.group);
            let mut damage = self.protected_damage(target, damage);
            if named.is_none() {
                damage = damage.min(state.health.saturating_sub(1));
            }
            let left = state.health.saturating_sub(damage);
            let max = actor.max_health;
            if let Some(dir) = arena_ai::facing(from, state.position) {
                out.replies.push(movement(guid, from, dir));
            }
            out.replies.push(animation(guid, hit.animation, false));
            out.replies.extend(wire::player_hit(&wire::PlayerHit {
                attacker: guid, target, dealt: damage, overkill: damage.saturating_sub(state.health),
                health: left, max_health: max, ..Default::default()
            }));
            if let Some(run) = self.run.run.as_mut() {
                run.bind.assist_due.insert(i, now_ms.saturating_add(hit.interval_ms));
            }
            if let Some(state) = self.state.active.as_mut().and_then(|a| a.enemies.iter_mut().find(|s| s.guid == target)) {
                state.health = left;
            }
            out.changed = true;
            self.enemy_hit_taken(target, damage, left, max, now_ms, out);
            if left == 0 {
                self.settle_enemy_death(target, None, now_ms, &kind.name, out);
            }
        }
    }

    /// Feed one fact to the run in this player's own action and carry out the answer.
    pub(in crate::encounter) fn run_fact(
        &mut self,
        fact: &Signal,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let Some(mut run) = self.run.run.take() else {
            return;
        };
        if !run.legacy {
            self.feed(&mut run, fact, now_ms, out);
            let ended = self.tell(&run, out);
            self.save_run(&run, out);
            self.run.run = Some(run);
            match ended {
                Some(true) => self.win_run(now_ms, out),
                Some(false) => self.lose_run(now_ms, out),
                None => {}
            }
        } else {
            self.run.run = Some(run);
        }
    }

    /// Apply bites once on the shared run, never through the player's damage,
    /// retaliation, knockout or reward paths.
    pub(in crate::encounter) fn hit_flock(
        &mut self, bites: Vec<(u64, usize, u32)>, now_ms: u64, out: &mut EncounterOutcome,
    ) {
        if bites.is_empty() { return; }
        let Some(mut run) = self.run.run.take() else { return };
        for (attacker, i, hit) in bites {
            if run.lives[i] != Life::Alive { continue; }
            let def = &run.def;
            let slot = &def.roster[i];
            let max = run.ally_max(i);
            let before = run.bind.wounded_allies.get(&i).copied().unwrap_or(max);
            let damage = hit.min(before);
            let left = before - damage;
            let guid = def.guid(Some(i));
            out.replies.push(wire::enemy_hit(&wire::EnemyHit {
                attacker, target: guid, damage, target_max: max, target_current: left,
                effect: self.wire_state.data.hit_effects.impact(0, false, damage, before),
                special: false, knockout: left == 0,
            }));
            if left == 0 {
                let died = Signal::Died { guid, kind: slot.definition_id, tags: slot.tags.clone() };
                self.feed(&mut run, &died, now_ms, out);
            } else {
                run.wound_ally(i, left, max);
            }
        }
        self.save_run(&run, out);
        self.run.run = Some(run);
    }

    fn sample_player(&self, run: &mut Run) {
        if !run.def.checks_player { return; }
        let (hp, max) = self.player_health();
        run.player = (hp > 0).then(|| {
            let (energy, cap) = self.player_energy();
            (arena_ai::health_pct(hp, max), cap > 0 && energy >= cap)
        });
    }

    fn feed(&mut self, run: &mut Run, fact: &Signal, now_ms: u64, out: &mut EncounterOutcome) {
        self.sample_player(run);
        let mut plain = Vec::new();
        on_fact_at(run, fact, now_ms, &mut plain);
        let mut acts: Vec<DirectorAct> = plain
            .into_iter()
            .map(|act| DirectorAct::Actor { guid: 0, act })
            .collect();
        tick(run, now_ms, &mut acts);
        self.apply_director(run, acts, now_ms, out);
    }

    /// A roll is evaluated against elapsed run time, not integrated once per
    /// viewer. Recreate at the top instead of interpolating back uphill.
    fn roll_hazards(&mut self, run: &mut Run, now_ms: u64, out: &mut EncounterOutcome) {
        let def = &run.def;
        let Some(start) = run.started else { return };
        for &(i, length) in &def.rollers {
            let slot = &def.roster[i];
            let guid = def.guid(Some(i));
            if run.lives[i] != Life::Alive || run.exit_is_open() || run.ended.is_some() {
                if run.bind.rolling.remove(&i).is_some() {
                    self.arena.remove_floor_source(guid);
                    run.bind.walking.remove(&i);
                    out.replies.push(animation(guid, 1, true));
                }
                continue;
            }
            let Some(roll) = &def.actors[&slot.key].rolling else { continue };
            let elapsed = now_ms.saturating_sub(start).saturating_add(roll.offset_ms);
            let along = elapsed as f64 * f64::from(roll.speed) / 1000.;
            let pass = (along / f64::from(length)) as u64;
            let mut remaining = (along % f64::from(length)) as f32;
            for segment in def.points[&roll.path].windows(2) {
                let (a, b) = (segment[0], segment[1]);
                let span = distance(a, b);
                if remaining >= span {
                    remaining -= span;
                    continue;
                }
                let at = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * (remaining / span));
                let previous = run.bind.rolling.insert(i, (at, pass));
                if previous.is_some_and(|(_, old)| old != pass) {
                    self.arena.remove_floor_source(guid);
                    out.replies.push(remove(guid));
                    self.send_extra(run, guid, out);
                }
                if run.bind.walking.insert(i) {
                    out.replies.push(animation(guid, 3, true));
                }
                let heading = arena_ai::facing(a, b).unwrap_or_default();
                out.replies.push(movement(guid, at, heading));
                if let Some(attack) = self.brain_data().attacks.get(&roll.attack) {
                    self.arena.rolling_hits.entry(guid).or_default();
                    self.arena.warn_floor(guid, at, 1, attack, now_ms, out);
                }
                break;
            }
        }
    }

    fn flee_allies(&self, run: &mut Run, elapsed: u64, out: &mut EncounterOutcome) {
        let ground = self.ground();
        let def = &run.def;
        for &(i, length) in &def.flights {
            let Some(flee) = run.fleeing(i) else { continue };
            let path = &def.points[&flee.route];
            let (mut at, mut leg) = run.bind.spots.get(&i).copied().unwrap_or((def.roster[i].spot, 0));
            let mut step = flee.speed * elapsed as f32 / 1000.;
            let from = at;
            // Spend the rest of this tick across bends, including repeated closing points.
            // Measure in XZ so a terrain snap cannot strand the runner above a waypoint.
            for n in 0..=path.len() {
                let to = path[leg];
                let gap = horizontal_distance(at, to);
                if gap > step {
                    let t = step / gap;
                    at = std::array::from_fn(|j| at[j] + (to[j] - at[j]) * t);
                    break;
                }
                at = to;
                leg = (leg + 1) % path.len();
                step -= gap;
                if n == 0 && step >= length { step %= length; }
            }
            ground.snap(&mut at);
            run.bind.spots.insert(i, (at, leg));
            let heading = arena_ai::facing(from, at).unwrap_or_default();
            out.replies.push(movement(def.guid(Some(i)), at, heading));
        }
    }

    /// Bring the run up to date with the engine (deaths, health, where players stand, wards
    /// and escorts), advance it to `now_ms` and carry out what it asks.
    fn drive(
        &mut self,
        run: &mut Run,
        players: &[[f32; 3]],
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let def = run.def.clone();
        if let Some(&center) = players.first() {
            self.arena.pace.stand(center);
        }
        let mut died = Vec::new();
        if let (Some(d), Some(active)) = (self.dungeon(), self.state.active.as_ref()) {
            for (a, s) in d.enemies.iter().zip(&active.enemies) {
                let Some(i) = run.slot_of(a.guid) else {
                    continue;
                };
                run.set_health(
                    a.guid,
                    (u64::from(s.health) * 100 / u64::from(a.max_health.max(1))) as u32,
                );
                // A summon can take a lethal hit before the next director tick.
                // Reconcile its arrival before checking for death in this same pass.
                if run.lives[i] == Life::Waiting && !s.dormant {
                    run.lives[i] = Life::Alive;
                }
                if run.lives[i] == Life::Alive && s.health == 0 {
                    if s.dormant {
                        // `become` retires the old body without a kill or a death trigger.
                        run.lives[i] = Life::Gone;
                    } else {
                        run.bind.fallen_at = Some(s.position);
                        died.push(i);
                    }
                }
            }
        }
        for i in died {
            for &(owner, source, _) in &def.links {
                if i == owner || i == source && run.lives[owner] == Life::Alive {
                    out.replies.push(wire::detach(def.guid(Some(owner)), PROTECTION_TAG));
                }
            }
            let slot = &def.roster[i];
            let fact = Signal::Died {
                guid: def.guid(Some(i)),
                kind: slot.definition_id,
                tags: slot.tags.clone(),
            };
            self.feed(run, &fact, now_ms, out);
        }
        if !players.is_empty() {
            self.places(run, players, now_ms, out);
            // (R) The exit's dot also leads to a chest that ends the battle, once it can be claimed:
            // a new player looked for the one of 14091 for minutes. On a tick, never with one
            // member's hit: only the tick's packets reach the whole group.
            for i in 0..def.roster.len() {
                let guid = def.guid(Some(i));
                if run.is_final_prize(i) && run.bind.shown.contains(&guid) && run.bind.dotted.insert(i) {
                    let name = def.resolved[&def.roster[i].kind].name_id;
                    out.replies.push(way_marker(guid, name, true));
                }
            }
        }
        let elapsed = now_ms.saturating_sub(*run.bind.clocks.get("drive").unwrap_or(&now_ms));
        run.bind.clocks.insert("drive".into(), now_ms);
        // Finish the scripted entrance before dispatching a howl due on the same tick.
        if elapsed > 0 {
            self.leader_entrances(run, elapsed, out);
            if !def.flights.is_empty() {
                self.flee_allies(run, elapsed.min(250), out);
            }
            if !def.rollers.is_empty() {
                self.roll_hazards(run, now_ms, out);
            }
        }
        self.wards(run, players, elapsed.min(250), now_ms, out);
        self.sample_player(run);
        let mut acts = Vec::new();
        tick(run, now_ms, &mut acts);
        self.apply_director(run, acts, now_ms, out);
    }

    /// A guarded leader runs to its post independently of aggro, once per group.
    fn leader_entrances(&mut self, run: &Run, elapsed: u64, out: &mut EncounterOutcome) {
        for (i, slot) in run.def.roster.iter().enumerate() {
            if slot.enter_from.is_none() || run.lives[i] != Life::Alive {
                continue;
            }
            let guid = run.def.guid(Some(i));
            let ground = self.ground();
            let Some(state) = self.state.active.as_mut()
                .and_then(|a| a.enemies.iter_mut().find(|s| s.guid == guid && !s.dormant))
            else { continue };
            let from = state.position;
            let Some(heading) = arena_ai::facing(from, slot.spot) else { continue };
            if !run.held_back(guid) {
                continue;
            }
            let speed = self.behaviour_of.get(&guid)
                .map_or_else(|| Behaviour::default().move_speed, |b| b.move_speed);
            let step = speed * elapsed as f32 / 1000.;
            let gap = horizontal_distance(from, slot.spot);
            let arrived = step + 0.001 >= gap;
            let next = if arrived { slot.spot } else {
                let fraction = step / gap;
                std::array::from_fn(|j| from[j] + (slot.spot[j] - from[j]) * fraction)
            };
            state.position = ground.snapped(next);
            out.replies.push(movement(guid, state.position, heading));
            if arrived {
                out.replies.push(animation(guid, 1, true));
            }
            out.changed = true;
        }
    }

    /// Tell the run which named points and rooms hold a player, and the open exit door.
    fn places(
        &mut self,
        run: &mut Run,
        players: &[[f32; 3]],
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let def = run.def.clone();
        let mut places: Vec<(String, bool)> = Vec::new();
        let mut within = |list: &str, m: f32| {
            let inside = def.points.get(list).is_some_and(|points| {
                points
                    .iter()
                    .any(|point| players.iter().any(|p| near(*p, *point, m)))
            });
            places.push((list.to_owned(), inside));
        };
        let triggers =
            (def.waves.iter().map(|w| &w.when)).chain(def.script.iter().map(|r| &r.when));
        for when in triggers {
            if let Trigger::PlayerWithin { point, m } = when {
                within(point, *m);
            }
        }
        for goal in def.objectives.iter().filter(|o| o.kind == GoalKind::Reach) {
            let radius = if goal.radius > 0.0 {
                goal.radius
            } else {
                REACH_RADIUS
            };
            within(goal.target.point.as_deref().unwrap_or_default(), radius);
        }
        for room in &def.place.rooms {
            let inside = players.iter().any(|p| room.contains(*p));
            places.push((room.id.clone(), inside));
        }
        for (place, inside) in places {
            if inside != run.is_inside(&place) {
                let place = if inside {
                    place
                } else {
                    format!("left:{place}")
                };
                self.feed(run, &Signal::Reached { place }, now_ms, out);
            }
        }
        if run.exit_is_open() && !def.place.exit_requires_use {
            // (R) The first moments after the win are for the message and the loot: whoever runs
            // through the new door then stays, and leaves once the time is over.
            let early = run.bind.exit_at.is_some_and(|(_, opened)| {
                now_ms < opened.saturating_add(self.rules.exit.walk_in_ms)
            });
            // Only the place's own spot can open around a player, who must step out of it first.
            // The door near the winner opens steps away: it asks for no such step, or the short
            // way there from the own spot would never count as one.
            let in_new = |p: &[f32; 3]| run.bind.exit_at.is_some_and(|(at, _)| near(*p, at, EXIT_REACH));
            let in_own = |p: &[f32; 3]| near(*p, def.exit_spot(), EXIT_REACH);
            let clear = run.bind.clear_of_exit || !players.iter().any(in_own);
            // Alone, running on past it counts too, unless they turned back for the loot. In a group
            // nobody ends the battle for the others that way.
            run.bind.went_through = match players {
                [me] if self.arena.party <= 1 => in_new(me)
                    || run.bind.went_through && !run.turned_back(*me, self.rules.exit.turn_back_m),
                _ => false,
            };
            let leaves = run.bind.went_through && !early
                || players.iter().any(|p| if in_new(p) { !early } else { clear && in_own(p) });
            run.bind.clear_of_exit = clear;
            if leaves {
                let place = "exit".to_owned();
                self.feed(run, &Signal::Reached { place }, now_ms, out);
            }
        }
    }

    /// A clicked ally trails its own rescuer, not the nearest party member. Only the
    /// ally reaching home counts, so running ahead cannot cash in a stranded follower.
    fn followers(
        &self,
        run: &mut Run,
        player: impl Fn(u64) -> Option<[f32; 3]>,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        if run.bind.followers.is_empty() {
            return;
        }
        let dt = now_ms.saturating_sub(*run.bind.clocks.get("drive").unwrap_or(&now_ms)).min(250);
        let ground = self.ground();
        let def = &run.def;
        for (&i, follower) in &mut run.bind.followers {
            let Some(leader) = follower.leader else { continue };
            let Some(slot) = def.roster.get(i) else { continue };
            let Some(interact) = &slot.interact else { continue };
            let guid = def.guid(Some(i));
            let mut moved = false;
            // Sheep run to a fixed spot even when the player runs away. An escorted
            // cub instead trails its rescuer until both reach its mother's clearing.
            let escort = interact.goal.as_ref().and_then(|id| def.objectives.iter().find(|o| o.id == *id));
            let destination = if let Some(point) = interact.gather_at {
                Some((point, 0.1, 4.0, true))
            } else if let (Some(goal), Some(rescuer)) = (escort, player(leader)) {
                let Some(home) = def.roster.iter().find(|s| Some(&s.key) == goal.to.as_ref()) else { continue };
                if distance(rescuer, home.spot) <= goal.radius {
                    let [x, y, z] = home.spot;
                    let [dx, dz] = [[0.0, 1.0], [-0.866, -0.5], [0.866, -0.5]][i % 3];
                    let ring = (goal.radius * 0.5).min(2.0);
                    Some(([x + ring * dx, y, z + ring * dz], 0.1, goal.speed, true))
                } else {
                    Some((rescuer, 1.5 + (i % 3) as f32 * 1.1, goal.speed, false))
                }
            } else {
                None
            };
            if let Some((to, trail, speed, returning)) = destination {
                let gap = horizontal_distance(follower.at, to);
                if gap > trail && dt > 0 {
                    let step = (speed * dt as f32 / 1000.0).min(gap - trail);
                    let mut next = follower.at;
                    for a in 0..3 {
                        next[a] += (to[a] - next[a]) * step / gap;
                    }
                    ground.snap(&mut next);
                    if arena_ai::clear_segment(&ground, follower.at, next) {
                        let heading = arena_ai::facing(follower.at, to).unwrap_or_default();
                        out.replies.push(movement(guid, next, heading));
                        follower.at = next;
                        moved = true;
                    }
                }
                if returning && distance(follower.at, to) <= 0.2 {
                    follower.leader = None;
                    moved = false;
                    out.replies.push(wire::clear_hover(guid));
                    if let Some(text) = escort.and_then(|o| o.delivered_text_id) {
                        out.replies.push(crate::chat::string_say(guid, text));
                    }
                }
            }
            if follower.moving != moved {
                out.replies.push(animation(guid, if moved { 3 } else { 1 }, true));
                follower.moving = moved;
            }
        }
    }

    /// Only enemies in reach now wear the ward down. Pulling them away interrupts the meal.
    fn pressure(
        &mut self,
        run: &mut Run,
        i: usize,
        pressure: &Pressure,
        by: Option<u64>,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let last = run.bind.pressure.entry(i).or_insert(now_ms);
        if now_ms.saturating_sub(*last) < pressure.every_ms {
            return;
        }
        *last = now_ms;
        let def = run.def.clone();
        let slot = &def.roster[i];
        let Some(active) = &self.state.active else { return };
        let spot = run.bind.spots.get(&i).map_or(slot.spot, |s| s.0);
        let nearby = active.enemies.iter().filter(|s| {
            s.health > 0 && !s.dormant && by.is_none_or(|guid| guid == s.guid)
                && near(s.position, spot, pressure.within)
        });
        let around = nearby.clone().count() as u32;
        if around == 0 {
            return;
        }
        let max = run.ally_max(i);
        let lost = (u64::from(around.saturating_mul(pressure.damage)) * 100).div_ceil(u64::from(max));
        let left = u64::from(run.health[i]).saturating_sub(lost) as u32;
        let guid = def.guid(Some(i));
        run.set_health(guid, left);
        out.replies.extend(enemy_health(guid, (u64::from(max) * u64::from(left) / 100) as u32, max));
        if left > 0 {
            return;
        }
        if let Some(food) = def.actors.get(&slot.key).and_then(|row| row.consume.as_ref()) {
            let eaters: Vec<_> = nearby.map(|s| s.guid).collect();
            for eater in eaters {
                if self.apply_status(eater, &food.status, 0, now_ms, out) && food.scale.is_some() {
                    let change = Act::Set(super::super::brain::Flags {
                        scale: food.scale,
                        ..Default::default()
                    });
                    self.apply_act(eater, &change, now_ms, out);
                }
            }
        }
        self.feed(run, &Signal::Died {
            guid,
            kind: slot.definition_id,
            tags: slot.tags.clone(),
        }, now_ms, out);
    }

    /// Wards lose health to the enemies around them; escorted actors walk their route while a
    /// player keeps close.
    fn wards(
        &mut self,
        run: &mut Run,
        players: &[[f32; 3]],
        elapsed: u64,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let def = run.def.clone();
        for &(i, by) in &def.consumables {
            if run.lives[i] == Life::Alive
                && let Some(food) = &def.actors[&def.roster[i].key].consume
            {
                self.pressure(run, i, &food.pressure, by.map(|s| def.guid(Some(s))), now_ms, out);
            }
        }
        for (g, goal) in def.objectives.iter().enumerate() {
            if run.goals[g].state != GoalState::Active
                || !matches!(goal.kind, GoalKind::Escort | GoalKind::Defend)
            {
                continue;
            }
            let group = goal.escort_tag();
            // An arrival can activate the next road in this loop. Never spend a tick twice.
            if group.is_some() && run.goals[g].since == now_ms { continue; }
            let members = || def.roster.iter().enumerate()
                .filter_map(|(i, slot)| goal.wards(slot).then_some(i));
            let mut pulse = None;
            let mut arrived = false;
            for (rank, i) in members().enumerate() {
                if run.lives[i] != Life::Alive { continue; }
                if goal.kind == GoalKind::Defend {
                    if let Some(pressure) = &goal.pressure {
                        self.pressure(run, i, pressure, None, now_ms, out);
                    }
                    continue;
                }
                let guid = def.guid(Some(i));
                // Start the ward clock on first appearance, once for the whole group.
                if let Some(pressure) = &goal.pressure && *pulse.get_or_insert_with(|| {
                    let clock = group.map_or_else(|| format!("pressure:{g}"), |tag| format!("pressure:group:{tag}"));
                    let last = run.bind.clocks.entry(clock).or_insert(now_ms);
                    if now_ms.saturating_sub(*last) < pressure.every_ms { return false; }
                    *last = now_ms;
                    true
                }) {
                    let spot = run.bind.spots.get(&i).map_or(def.roster[i].spot, |s| s.0);
                    let around = self.state.active.as_ref().map_or(0, |active| {
                        active.enemies.iter().filter(|s| {
                            s.health > 0 && !s.dormant && near(s.position, spot, pressure.within)
                        }).count() as u32
                    });
                    if around > 0 {
                        let max = run.ally_max(i);
                        let damage = around.saturating_mul(pressure.damage);
                        let hp = run.bind.wounded_allies.get(&i).copied().unwrap_or(max);
                        let left = hp.saturating_sub(damage);
                        out.replies.extend(enemy_health(guid, left, max));
                        if left == 0 {
                            let died = Signal::Died {
                                guid, kind: def.roster[i].definition_id, tags: def.roster[i].tags.clone(),
                            };
                            self.feed(run, &died, now_ms, out);
                            continue;
                        }
                        run.wound_ally(i, left, max);
                    }
                }
                if goal.route.is_none() { continue; }
                if rank > 0 && !run.bind.spots.contains_key(&i)
                    && now_ms.saturating_sub(run.goals[g].since) as f32 * goal.speed
                        < rank as f32 * ESCORT_SPACING_M * 1000.
                {
                    continue;
                }
                let (mut at, mut leg) = *run.bind.spots.entry(i).or_insert((def.roster[i].spot, 0));
                let mut road = def.escort_roads(g).flatten().skip(leg).peekable();
                if road.peek().is_none() { continue; }
                let follow = if goal.follow_m > 0.0 { goal.follow_m } else { FOLLOW_M };
                let paused = goal.stops.get(&leg).is_some_and(|s| run.stop_pending(&s.signal));
                let guarded = |leg: usize, run: &Run| goal.stops.get(&(leg + 1))
                    .and_then(|s| s.blocked_by.as_deref()).is_some_and(|tag| run.guarded(tag));
                if paused || guarded(leg, run) || !players.iter().any(|p| distance(*p, at) <= follow) {
                    if run.bind.walking.remove(&i) {
                        out.replies.push(animation(guid, 1, true));
                    }
                    continue;
                }
                if elapsed == 0 { continue; }
                if run.bind.walking.insert(i) {
                    out.replies.push(animation(guid, 3, true));
                }
                // Preserve speed across short slopes and bends, even on a coarse party tick.
                let previous_leg = leg;
                let from = at;
                let mut step = goal.speed * elapsed as f32 / 1000.;
                while let Some(&&to) = road.peek() {
                    let gap = distance(at, to);
                    if gap > step {
                        for a in 0..3 {
                            at[a] += (to[a] - at[a]) / gap * step;
                        }
                        break;
                    }
                    step -= gap;
                    at = to;
                    road.next();
                    leg += 1;
                    if goal.stops.contains_key(&leg) || guarded(leg, run) { break; }
                }
                let heading = arena_ai::facing(from, at).unwrap_or_default();
                // The road's own height leads. Snapping the last step again and again would
                // walk the party down the hillside under a bridge the ground data lacks.
                let before = leg.checked_sub(1).and_then(|n| def.escort_roads(g).flatten().nth(n))
                    .copied().unwrap_or(def.roster[i].spot);
                let road_y = road.peek().map_or(before[1], |to| {
                    let part = horizontal_distance(before, at) / horizontal_distance(before, **to).max(0.01);
                    before[1] + (to[1] - before[1]) * part.min(1.0)
                });
                let floor = self.ground().snapped([at[0], road_y, at[2]])[1];
                at[1] = if (floor - road_y).abs() <= ROAD_SNAP_M { floor } else { road_y };
                run.bind.spots.insert(i, (at, leg));
                out.replies.push(movement(guid, at, heading));
                if leg != previous_leg && let Some(stop) = goal.stops.get(&leg) {
                    run.bind.walking.remove(&i);
                    out.replies.push(animation(guid, 1, true));
                    self.feed(run, &Signal::Named(stop.signal.clone()), now_ms, out);
                } else if road.peek().is_none() {
                    arrived = true;
                }
            }
            if !arrived { continue; }
            // Settle the whole pressure pulse before granting one checkpoint and heal.
            for i in members() {
                if run.lives[i] != Life::Alive { continue; }
                let guid = def.guid(Some(i));
                if run.bind.walking.remove(&i) {
                    out.replies.push(animation(guid, 1, true));
                }
                if goal.heal_percent > 0 && let Some(&hp) = run.bind.wounded_allies.get(&i) {
                    let max = run.ally_max(i);
                    let gain = (u64::from(max) * u64::from(goal.heal_percent) / 100) as u32;
                    let healed = hp.saturating_add(gain).min(max);
                    if healed > hp {
                        run.wound_ally(i, healed, max);
                        out.replies.extend(enemy_health(guid, healed, max));
                    }
                }
            }
            let key = goal.target.actor.as_ref().unwrap_or(&goal.id);
            self.feed(run, &Signal::Named(format!("arrived:{key}")), now_ms, out);
        }
    }

    fn cast_at_destination(&self, run: &Run, i: usize, attack: &brain::Attack, out: &mut EncounterOutcome) {
        let def = &run.def;
        let Some(&(at, _)) = run.bind.spots.get(&i) else { return };
        let Some((_, goal)) = def.objectives.iter().enumerate().find(|(g, goal)| {
            goal.kind == GoalKind::Escort && goal.target.actor.as_ref() == Some(&def.roster[i].key)
                && run.goals[*g].state == GoalState::Done
        }) else { return };
        let Some(j) = def.roster.iter().position(|s| Some(&s.key) == goal.to.as_ref()) else { return };
        let to = def.roster[j].spot;
        if run.lives[j] != Life::Alive || distance(at, to) > attack.range { return; }
        let (guid, target) = (def.guid(Some(i)), def.guid(Some(j)));
        if let Some(dir) = arena_ai::facing(at, to) {
            out.replies.push(movement(guid, at, dir));
        }
        if let Some((ability, launch)) = attack.wire.as_deref().and_then(|template| {
            self.wire_state.data.projectile(template, guid, std::iter::once(target),
                attack.animation, attack.projectile_effect, attack.effect)
        }) {
            out.replies.push(wire::cast(guid, target, ability));
            out.replies.push(launch);
        } else {
            out.replies.push(animation(guid, attack.animation, false));
        }
    }

    fn apply_director(
        &mut self,
        run: &mut Run,
        acts: Vec<DirectorAct>,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let def = run.def.clone();
        for &(i, _) in &def.flights {
            if run.fleeing(i).is_some() {
                run.bind.walking.insert(i);
            } else if run.bind.walking.remove(&i) && run.lives[i] == Life::Alive {
                out.replies.push(animation(def.guid(Some(i)), 1, true));
            }
        }
        for act in acts {
            match act {
                // `show` spawns the door and starts its marker clock for new and restored runs.
                DirectorAct::OpenExit => self.arena.stop_floor(),
                DirectorAct::Animation { slot, id } => {
                    out.replies.push(wire::animation(def.guid(Some(slot)), id, false));
                }
                DirectorAct::Effect { slot, id, attach } => {
                    let guid = def.guid(Some(slot));
                    if attach {
                        out.replies.push(wire::detach(guid, CAST_TAG));
                        out.replies.push(wire::attach(guid, CAST_TAG, id, 0));
                        continue;
                    }
                    let at = self.enemy(guid).map(|(_, state)| state.position)
                        .or_else(|| run.bind.spots.get(&slot).map(|s| s.0))
                        .or_else(|| run.bind.followers.get(&slot).map(|f| f.at))
                        .unwrap_or(def.roster[slot].spot);
                    out.replies.push(composite_effect(guid, id, at));
                }
                DirectorAct::DropPowerUps { table, at } => {
                    let kill = (def.guid(None), now_ms);
                    for &point in &def.points[&at] {
                        self.drop_power_ups(&table, kill, point, now_ms, 1, true, out);
                    }
                }
                // A speaker that is leaving speaks at once, and so does a run that has just ended.
                // The answer to a click stays with the member who clicked.
                DirectorAct::Actor { guid, act: Act::Say(line) }
                    if self.arena.acting.is_some() && !run.bind.shared_tick && run.outcome().is_none()
                        && (guid == 0 || run.life(guid) == Some(Life::Alive))
                        && !run.answers_click(&line) =>
                {
                    run.bind.held_lines.push(self.said(guid, &line.pick(guid, now_ms)));
                }
                DirectorAct::Actor { guid: 0, act } => match act {
                    Act::Say(line) => out.replies.push(wire::say(0, &line)),
                    Act::Signal(name) => self.run.signals.push(name),
                    Act::Drop(table) => {
                        let at = def.place.arrive;
                        let kill = (def.guid(None), now_ms);
                        self.drop_power_ups(&table, kill, at, now_ms, 1, true, out);
                    }
                    // A wake by tag shows below; the rest need an actor.
                    _ => {}
                },
                DirectorAct::Actor { guid, act: Act::Leave(0) }
                    if matches!(run.life(guid), Some(Life::Gone | Life::Waiting)) => {
                    // The hostile and friendly versions must never be live at the same time.
                    if let Some(s) = self.state.active.as_mut()
                        .and_then(|a| a.enemies.iter_mut().find(|s| s.guid == guid && !s.dormant)) {
                        s.dormant = true;
                        self.arena.moving.remove(&guid);
                        self.arena.forget(guid);
                        out.replies.push(remove(guid));
                    }
                    // A scripted departure is not a freed captive running for the entrance.
                    if run.bind.shown.remove(&guid) {
                        if run.slot_of(guid).and_then(|i| pose_of(&def, i)).is_some_and(|p| p.effect > 0) {
                            out.replies.push(wire::detach(guid, POSE_TAG));
                        }
                        out.replies.push(remove(guid));
                    }
                    out.changed = true;
                }
                // Allies have no combat brain. A routed escort can throw at its destination;
                // only static floor hazards carry player damage.
                DirectorAct::Actor { guid, act } => {
                    if let Act::Attack(id) = &act
                        && let Some(i) = run.slot_of(guid)
                        && def.roster[i].side == Side::Ally
                    {
                        if !run.exit_is_open() && run.ended.is_none()
                            && let Some(attack) = self.brain_data().attacks.get(id)
                        {
                            let slot = &def.roster[i];
                            if attack.kind == brain::AttackKind::Lob {
                                self.cast_at_destination(run, i, attack, out);
                                continue;
                            }
                            let kind = &def.resolved[&slot.kind];
                            let (_, damage, _) = numbers(&def, kind, None, run.group);
                            self.arena.warn_floor(guid, slot.spot, damage, attack, now_ms, out);
                        }
                    } else {
                        self.apply_act(guid, &act, now_ms, out);
                    }
                }
                DirectorAct::Signal(name) => self.run.signals.push(name),
                DirectorAct::Fact(FightFact::Freed { kind, guid }) => {
                    out.facts.push(FightFact::Freed { kind, guid });
                }
                // Waves show below; goals and the end reach every member through `tell`.
                DirectorAct::Wave(_)
                | DirectorAct::Fact(_)
                | DirectorAct::Win
                | DirectorAct::Lose => {}
            }
        }
        self.show(run, now_ms, out);
    }

    /// (R) A door across the arena was not found by a new player for minutes, so it opens a few
    /// steps from the player, on the side where the last enemy fell. Baked ground is walked to; elsewhere
    /// only spots a body is known to stand on count. `None` keeps the place's own spot.
    fn nearby_exit(&self, run: &Run) -> Option<[f32; 3]> {
        let ExitDoor { near_m, far_m, .. } = self.rules.exit;
        let pace = &self.arena.pace;
        let member = pace.party.iter().find(|p| Some(p.0) == self.arena.acting).map(|p| p.1);
        let from = member.or(pace.center).filter(|_| far_m > 0.0)?;
        // Close by it stays, unless a player stands in it: the winner would have to step out first,
        // a teammate would end the battle for everyone before the loot is picked up.
        let own = run.def.exit_spot();
        let taken = |at: [f32; 3]| pace.party.iter().any(|p| near(p.1, at, EXIT_REACH));
        if near(from, own, far_m) && !near(from, own, EXIT_REACH) && !taken(own) {
            return Some(own);
        }
        let ground = self.ground();
        let toward = run.bind.fallen_at.filter(|at| horizontal_distance(from, *at) > 0.5)
            .unwrap_or_else(|| run.def.exit_spot());
        let bearing = |at: [f32; 3]| (at[2] - from[2]).atan2(at[0] - from[0]);
        let ahead = bearing(toward);
        // What the last enemy drops, and what still lies or stands there to open, stays in reach.
        let chests = run.def.roster.iter().enumerate()
            .filter(|(i, slot)| run.lives[*i] == Life::Alive
                && slot.interact.as_ref().is_some_and(|a| a.chest.is_some()))
            .map(|(_, slot)| slot.spot);
        let loot: Vec<[f32; 3]> = self.pickup_spots().chain(chests).chain(run.bind.fallen_at).collect();
        let free = |at: [f32; 3]| !taken(at) && !loot.iter().any(|spot| near(at, *spot, EXIT_REACH + 1.0));
        let middle = (near_m + far_m) * 0.5;
        if ground.has_floor_data() {
            let walked = |angle: f32, length: f32| {
                let (sin, cos) = angle.sin_cos();
                let steps = length.ceil();
                (1..=steps as u32).try_fold(from, |at, i| {
                    let r = length * i as f32 / steps;
                    walk_step(&ground, at, [from[0] + r * cos, at[1], from[2] + r * sin])
                })
            };
            for turn in 0..=12 {
                let side = if turn % 2 == 0 { 1.0 } else { -1.0 };
                let angle = ahead + side * ((turn + 1) / 2) as f32 * std::f32::consts::FRAC_PI_6;
                for length in [middle, near_m, far_m] {
                    if let Some(at) = walked(angle, length).filter(|at| free(*at)) {
                        return Some(at);
                    }
                }
            }
        }
        let known: Vec<[f32; 3]> = pace.trail.iter().copied()
            .chain([run.def.place.arrive])
            .chain(run.def.roster.iter().map(|slot| slot.spot))
            .collect();
        let off = |at: [f32; 3]| 1.0 - (bearing(at) - ahead).cos();
        // Without ground data, a step of the straight way to such a spot will do as well: the
        // enemies of these arenas come along it.
        let mut on_the_way = Vec::new();
        for at in known.iter().filter(|_| !ground.has_floor_data()) {
            let gap = horizontal_distance(from, *at);
            if gap > far_m {
                on_the_way.push(std::array::from_fn(|i| from[i] + (at[i] - from[i]) * middle / gap));
            }
        }
        let pick = |spots: Vec<[f32; 3]>| spots.into_iter()
            .filter(|at| (at[1] - from[1]).abs() <= 1.5 && free(*at) && clear_segment(&ground, from, *at))
            .min_by(|a, b| off(*a).total_cmp(&off(*b)));
        let close = known.iter().copied()
            .filter(|at| (near_m..=far_m).contains(&horizontal_distance(from, *at)))
            .collect();
        pick(close).or_else(|| pick(on_the_way))
    }

    /// Send the exit door or one ally to this player's client.
    pub(super) fn send_extra(&self, run: &Run, guid: u64, out: &mut EncounterOutcome) {
        let def = &run.def;
        let ground = self.ground();
        if guid == def.guid(None) {
            if let Some(door) = exit_door(def, run.door_spot()) {
                // p12 546306.664: hostile without a health bar, +133 = 125, then friendly.
                out.replies.push(wire::spawn_actor(
                    &self.content.template, &door, ground.snapped(door.position), 0, Some(0.0), 125, wire::STANDING,
                ));
                out.replies.push(wire::disposition(guid, 1));
                // Captured Exit 846: cursor_interaction_default_use (X or click).
                out.replies.push(wire::hover(guid, 17));
                // A reloaded scene or late joiner needs the marker already shown to the party.
                if run.bind.exit_marker_due.is_none() {
                    out.replies.push(exit_marker(guid));
                }
            }
        } else if let Some(i) = (0..def.roster.len()).find(|&i| def.guid(Some(i)) == guid) {
            if let Some(ally) = actor_of(def, i, 1) {
                // A separate 35/8 can be lost during zone entry. Put the held pose in
                // AddNpc itself so a newly visible captive starts on the ground.
                let pose = pose_of(def, i);
                let mut animation = pose.map_or(0, |p| p.animation);
                if run.lives[i] == Life::Used
                    && let Some(chest) = def.roster[i].interact.as_ref().and_then(|a| a.chest.as_ref())
                {
                    animation = chest.opened_pose;
                }
                let mut motion = wire::SpawnMotion {
                    stand: if run.bind.walking.contains(&i) { 3 } else { animation.max(1) },
                    ..wire::STANDING
                };
                if let Some(flee) = def.actors.get(&def.roster[i].key).and_then(|row| row.flee.as_ref()) {
                    animation = if run.fleeing(i).is_some() { flee.animation } else { 1 };
                    motion = wire::SpawnMotion { stand: animation, speed: flee.speed };
                }
                let follower = run.bind.followers.get(&i);
                let at = run.bind.spots.get(&i).map(|s| s.0)
                    .or_else(|| run.bind.rolling.get(&i).map(|s| s.0))
                    .or_else(|| follower.map(|f| f.at)).unwrap_or(ally.position);
                let interaction = def.interact(i);
                // A prominent ally keeps its bar through a change of allegiance.
                // Ordinary interaction targets show health on focus only.
                let show_health = ally.nameplate == Some(EnemyPlate::Prominent)
                    || (interaction.is_some() && ally.nameplate == Some(EnemyPlate::Normal))
                    || def.objectives.iter().any(|o| o.escort_tag().is_some() && o.wards(&def.roster[i]));
                // The height grid contains the terrain under props, not the tent roof.
                let at = if def.roster[i].tags.iter().any(|tag| tag == "on_prop") {
                    at
                } else {
                    ground.snapped(at)
                };
                out.replies.push(wire::spawn_actor(
                    &self.content.template, &ally, at, 1,
                    show_health.then_some(0.), wire::OBJECT_REACH, motion,
                ));
                if show_health {
                    let hp = run.bind.wounded_allies.get(&i).copied().unwrap_or_else(|| {
                        (u64::from(ally.max_health) * u64::from(run.health[i]) / 100) as u32
                    });
                    out.replies.extend(enemy_health(guid, hp, ally.max_health));
                }
                if let Some(interact) = interaction.filter(|action| {
                    (run.lives[i] == Life::Alive
                        || (run.lives[i] == Life::Used && !run.bind.spent.contains(&i)))
                        && follower.is_none_or(|f| self.arena.acting.is_some() && f.leader.is_some()
                            && action.gather_at.is_none())
                }) {
                    out.replies.push(wire::hover(guid, interact.cursor));
                }
                if animation > 0 {
                    out.replies.push(wire::animation(guid, animation, true));
                }
                if run.bind.dotted.contains(&i) && run.lives[i] == Life::Alive {
                    out.replies.push(way_marker(guid, ally.name_id, true));
                }
                if let Some(pose) = pose.filter(|p| p.effect > 0) {
                    let source = if let Some(key) = &pose.effect_from {
                        let Some(slot) = def.roster[..i].iter().position(|s| &s.key == key) else { return };
                        if run.lives[slot] != Life::Alive { return; }
                        def.guid(Some(slot))
                    } else {
                        0
                    };
                    out.replies.push(wire::attach(guid, POSE_TAG, pose.effect, source));
                }
            }
        }
    }

    /// Put on screen every actor the run holds alive that the client has not been sent, and
    /// take away the allies that are gone.
    fn show(&mut self, run: &mut Run, now_ms: u64, out: &mut EncounterOutcome) {
        let def = run.def.clone();
        let ground = self.ground();
        // The click locks the prop immediately. Retire its prompt just before the response
        // appears, once for the whole party, including runs restored partway through it.
        for (i, life) in run.lives.iter().enumerate() {
            if *life == Life::Used && !run.bind.spent.contains(&i) && !run.pending_response(i) {
                run.bind.spent.insert(i);
                let guid = def.guid(Some(i));
                if run.bind.shown.contains(&guid) {
                    out.replies.push(wire::clear_hover(guid));
                }
            }
        }
        let wake: Vec<u64> = self.state.active.as_ref().map_or_else(Vec::new, |active| {
            active
                .enemies
                .iter()
                .filter(|s| s.dormant && s.health > 0 && run.life(s.guid) == Some(Life::Alive))
                .map(|s| s.guid)
                .collect()
        });
        if !wake.is_empty() {
            let actors: Vec<Actor> = self.dungeon().map_or_else(Vec::new, |d| {
                d.enemies
                    .iter()
                    .filter(|a| wake.contains(&a.guid))
                    .cloned()
                    .collect()
            });
            let incoming = |a: &Actor| {
                def.kind == Kind::Battle && !a.boss
                    && run.slot_of(a.guid).is_some_and(|i| def.roster[i].wave.is_some())
            };
            let mut mobile = actors.iter().filter(|a| incoming(a));
            let mut pack = mobile.next().and_then(|first| {
                self.pack(
                    self.arena.pace.center.unwrap_or(def.place.arrive),
                    first.position,
                    1 + mobile.count(),
                )
            });
            for a in &actors {
                let entry = run.slot_of(a.guid).and_then(|i| def.roster[i].enter_from);
                let at = match (entry, &mut pack) {
                    (Some(from), _) => ground.snapped(from),
                    (_, Some(pack)) if incoming(a) => pack.next(a.position),
                    _ => ground.snapped(a.position),
                };
                let Some(s) = self.state.active.as_mut()
                    .and_then(|active| active.enemies.iter_mut().find(|s| s.guid == a.guid))
                else { continue };
                s.dormant = false;
                s.position = at;
                let health = s.health;
                out.replies.push(self.spawn(a, at, 0));
                if entry.is_some() {
                    out.replies.push(animation(a.guid, 3, true));
                }
                if let Some(effect) = run.slot_of(a.guid)
                    .and_then(|i| def.resolved[&def.roster[i].kind].wake_effect_id)
                {
                    // Bind to the moving actor, not the point on the ground where it appeared.
                    out.replies.push(wire::attach(a.guid, WAKE_TAG, effect, 0));
                }
                out.replies.extend(enemy_health(a.guid, health, a.max_health));
                if a.shows_boss_bar(health) {
                    out.replies.push(boss_display(a.guid, true));
                }
            }
            out.replies.extend(instance_relevance(&wake, false));
            Self::guardian_links(run, Some(&wake), out);
            out.changed = true;
            self.enemies_spawned(&wake, now_ms, out);
            for guid in &wake {
                if let Some(memory) = self.arena.brains.get_mut(guid) {
                    memory.alert = true;
                }
            }
        }
        if run.exit_is_open() {
            let door = def.guid(None);
            if run.bind.shown.insert(door) {
                if run.bind.exit_at.is_none() {
                    run.bind.exit_at = self.nearby_exit(run).map(|at| (at, now_ms));
                    run.bind.won_at = self.arena.pace.center;
                    out.replies.push(crate::chat::broadcast(&self.rules.exit.won_text));
                }
                run.bind.exit_marker_due = Some(now_ms.saturating_add(EXIT_MARKER_DELAY_MS));
                self.send_extra(run, door, out);
            } else if run.bind.exit_marker_due.is_some_and(|due| now_ms >= due) {
                run.bind.exit_marker_due = None;
                out.replies.push(exit_marker(door));
            }
        }
        for i in (0..def.roster.len()).filter(|&i| def.roster[i].side == Side::Ally) {
            let guid = def.guid(Some(i));
            if matches!(run.lives[i], Life::Alive | Life::Used) {
                if run.bind.shown.insert(guid) {
                    self.send_extra(run, guid, out);
                }
            } else if run.bind.shown.contains(&guid) {
                // (R) A freed captive runs a few steps for the way in and is gone FLEE_MS later
                // (the guide: "tell them it is safe to leave"); any other ally goes at once.
                let (since, first) = match run.bind.clocks.entry(format!("fled:{i}")) {
                    std::collections::btree_map::Entry::Vacant(slot) => (*slot.insert(now_ms), true),
                    std::collections::btree_map::Entry::Occupied(slot) => (*slot.get(), false),
                };
                let gone = run.lives[i] == Life::Gone;
                if gone && first {
                    // Helped up: it stands and its pose effect goes before it runs.
                    if let Some(pose) = pose_of(&def, i) {
                        if pose.effect > 0 {
                            out.replies.push(wire::detach(guid, POSE_TAG));
                        }
                        if pose.animation > 0 {
                            out.replies.push(wire::animation(guid, 1, true));
                        }
                        if pose.rise_animation > 0 {
                            out.replies.push(wire::animation(guid, pose.rise_animation, false));
                            continue;
                        }
                    }
                    let (from, to) = (def.roster[i].spot, def.place.arrive);
                    let gap = horizontal_distance(from, to).max(0.01);
                    let way = [(to[0] - from[0]) / gap, 0.0, (to[2] - from[2]) / gap];
                    let step = FLEE_M.min(gap);
                    let at = [from[0] + way[0] * step, from[1], from[2] + way[2] * step];
                    out.replies.push(movement(guid, at, way));
                }
                if !gone || now_ms >= since + FLEE_MS {
                    run.bind.shown.remove(&guid);
                    let slot = &def.roster[i];
                    if run.lives[i] == Life::Dead {
                        self.arena.remove_floor_source(guid);
                    }
                    if run.lives[i] == Life::Dead && let Some(effect) = def.resolved[&slot.kind].death_effect_id {
                        out.replies.push(composite_effect(guid, crate::endless_effects::parting(effect), slot.spot));
                    }
                    out.replies.push(remove(guid));
                }
            }
        }
    }

    /// Tell this player's client what changed in the run since it was last told: goal rows,
    /// the facts quests read, the knockout badge. Returns how the run ended, when this
    /// player is still fighting in it.
    fn tell(&mut self, run: &Run, out: &mut EncounterOutcome) -> Option<bool> {
        let def = &run.def;
        let me = self.arena.acting.unwrap_or_else(|| self.solo_guid());
        let pay_bonus = def.rewards.bonus_item_on_completion && !self.in_rehearsal();
        let seen = &mut self.fight_state.seen;
        if !seen.settings {
            seen.settings = true;
            if def.rules.wire.settings {
                out.replies.push(settings_packet(def));
            }
            if def.rules.wire.lives {
                out.replies
                    .push(lives_packet(me, run.knockouts, def.knockouts()));
            }
        }
        seen.goals
            .resize(run.goals.len(), (GoalState::Waiting, 0, 0));
        let mut primary_completed = false;
        for (i, (row, goal)) in def.objectives.iter().zip(&run.goals).enumerate() {
            let (now, was) = ((goal.state, goal.done, goal.of), seen.goals[i]);
            if now == was {
                continue;
            }
            seen.goals[i] = now;
            primary_completed |= !row.bonus && was.0 == GoalState::Active && goal.state == GoalState::Done;
            // Mugwort's strip stays at zero through his farewell. Unregister it
            // once per player, including non-killers, when that goal checks off.
            if row.delay_ms > 0 && was.0 == GoalState::Active && goal.state == GoalState::Done
                && let Some(key) = &row.target.actor
                && let Some(slot) = def.roster.iter().position(|a| a.boss && &a.key == key)
            {
                out.replies.push(boss_display(def.guid(Some(slot)), false));
            }
            // Each member sees the transition once. Joining or restoring an already
            // completed goal populates the HUD from Waiting, never a second grant.
            if pay_bonus && row.bonus && was.0 == GoalState::Active && goal.state == GoalState::Done
                && let Some(item) = def.rewards.job_item(self.player_profile, run.now)
            {
                out.rewards.push(EncounterReward { items: vec![item], ..Default::default() });
            }
            if goal.state == GoalState::Waiting {
                continue;
            }
            out.changed = true;
            out.facts.push(FightFact::Goal {
                fight: run.fight,
                goal: row.id.clone(),
                done: goal.done,
                of: goal.of,
            });
            if row.text_id > 0 {
                if was.0 == GoalState::Waiting {
                    let opened = card::goal_row(row.text_id, row.bonus, goal.of as i32);
                    out.replies.extend(card::goal_opened(&opened));
                }
                out.replies
                    .extend(card::goal_counted(row.text_id, goal.done as i32));
                if goal.state == GoalState::Done {
                    out.replies.extend(card::goal_met(row.text_id, run.def.rules.score.award(row.bonus)));
                }
            }
        }
        // The trophy appears with Goal Complete, not the results card. Replaying
        // a finished HUD row on join or restore must not award a clear.
        if primary_completed && run.exit_is_open() {
            out.facts.push(FightFact::Cleared { fight: run.fight });
            if self.arena.acting.is_some() && self.arena.party >= run.def.group_max().max(2) {
                out.facts.push(FightFact::GroupCleared { fight: run.fight });
            }
        }
        if seen.knockouts != run.knockouts {
            seen.knockouts = run.knockouts;
            if def.rules.wire.lives {
                out.replies
                    .push(lives_packet(me, run.knockouts, def.knockouts()));
            }
        }
        let fighting = self
            .state
            .active
            .as_ref()
            .is_some_and(|a| a.phase == EncounterPhase::Fighting);
        run.outcome().filter(|_| fighting)
    }

    /// The client's leave (41/109). With the exit door open the fight is won and only the walk
    /// to the door is left, so leaving is going out through it (R): the win is paid and
    /// counted, and its results card and wheel show, never lost to the menu.
    pub(in crate::encounter) fn leave(&mut self, now_ms: u64) -> io::Result<EncounterOutcome> {
        // QuitMiniGame marks the live state (00939100); a results Close already
        // unlinks it (009bd240). Reaching the open door below can itself send results.
        let native_quit = !self.results_presented;
        let mut out = EncounterOutcome::default();
        if !self.in_rehearsal() && self.fight_run().is_some_and(Run::exit_is_open) {
            let exit = Signal::Reached {
                place: "exit".to_owned(),
            };
            self.run_fact(&exit, now_ms, &mut out);
            // After its own QuitMiniGame the client drops the battle at 39/19 without the score
            // screen (009ad420 sets +0x2b8, 009bf190 skips 009b7170). So the battle stays on the
            // client and its script opens the screen (won, page type 4: combat); Close comes back
            // here as from any card.
            if native_quit && self.results_presented && self.run_phase() == Some(EncounterPhase::Won)
            {
                out.replies.retain(|p| !p.starts_with(&[39, 0, 19]));
                out.replies.push(crate::base_ui::execute_script("ScoreScreen.Show", &[1, 4])?);
                self.fight_state.leave_card = true;
                return Ok(out);
            }
        }
        let left = self.exit_to_world(native_quit)?;
        out.replies.extend(left.replies);
        out.changed |= left.changed;
        out.zoning = left.zoning;
        out.completed = left.completed;
        Ok(out)
    }

    /// A player talked to (clicked) an actor of the fight: the open exit door ends the run,
    /// a captive whose guards are down goes free, and a `talked` rule may answer.
    pub(in crate::encounter) fn actor_talked(
        &mut self,
        guid: u64,
        position: [f32; 3],
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        let Some(run) = self.fight_run() else {
            return;
        };
        let def = run.def.clone();
        let at = if guid == def.guid(None) {
            let reach = if def.place.exit_requires_use { DEFAULT_PROMPT_REACH } else { DOOR_CLICK_M };
            if run.bind.shown.contains(&guid) && !run.at_exit(position, reach) {
                out.feedback = Some(self.rules.exit.far_text.clone());
                return;
            }
            Some(position)
        } else {
            run.slot_of(guid).map(|i| run.bind.followers.get(&i).map_or(def.roster[i].spot, |f| f.at))
        };
        // An actor whose `interact` is switched off answers no click.
        let off = |i: usize| def.roster[i].interact.as_ref().is_some_and(|x| !x.enabled);
        if run.slot_of(guid).is_some_and(off) {
            return;
        }
        // The door and the captives stand still: the click must come from beside them.
        let was_live = run.life(guid) == Some(Life::Alive);
        let present = run.bind.shown.contains(&guid) || was_live;
        if !present || !at.is_some_and(|at| near(position, at, 12.0)) {
            return;
        }
        if let Some(i) = run.slot_of(guid)
            && let Some(chest) = def.roster[i].interact.as_ref().and_then(|a| a.chest.as_ref())
        {
            let slot = &def.roster[i];
            if !was_live || distance(position, slot.spot) > wire::OBJECT_REACH as f32 {
                return;
            }
            let member = self.arena.acting.unwrap_or_else(|| self.solo_guid());
            let under_attack = chest.blocked_while_targeted && self.arena.brains.iter().any(|(&enemy, brain)| {
                brain.attacking.is_some_and(|(target, until)| target == member && now_ms < until)
                    && run.life(enemy) == Some(Life::Alive)
            });
            if under_attack || slot.guarded_by.as_ref().is_some_and(|tag| run.guarded(tag)) {
                out.replies.push(crate::chat::actor_say(
                    guid, chest.blocked_text_id, chest.announce_blocked.then_some(3),
                ));
                return;
            }
            self.run_fact(&Signal::Talked { guid }, now_ms, out);
            if self.fight_run().and_then(|r| r.life(guid)) == Some(Life::Used) {
                out.replies.push(wire::animation(guid, chest.open_animation, false));
                out.replies.push(composite_effect(guid, chest.effect, slot.spot));
                if !self.in_rehearsal() {
                    out.rewards.push(EncounterReward { coins: chest.coins, ..Default::default() });
                }
            }
            return;
        }
        if was_live && run.held_back(guid)
            && let Some(text) = run.slot_of(guid)
                .and_then(|i| def.actors.get(&def.roster[i].key)?.guarded_text_id)
        {
            let clock = format!("guarded:{}", self.arena.acting.unwrap_or_else(|| self.solo_guid()));
            if let Some(run) = self.run.run.as_mut()
                && run.bind.clocks.get(&clock).is_none_or(|&at| now_ms >= at + GUARDED_ANSWER_MS)
            {
                run.bind.clocks.insert(clock, now_ms);
                out.replies.push(crate::chat::notice(text, 3));
            }
            return;
        }
        let interaction = run.slot_of(guid).and_then(|i| def.roster[i].interact.as_ref());
        if interaction.is_some_and(|a| a.cure_poison) {
            if was_live && self.armed && self.state.player_health > 0
                && self.run_phase() == Some(EncounterPhase::Fighting)
                && at.is_some_and(|at| distance(position, self.ground().snapped(at)) <= wire::OBJECT_REACH as f32)
            {
                self.cure_poison(out);
            }
            return;
        }
        let gather = interaction.is_some_and(|a| a.gather_at.is_some());
        let escort = interaction.and_then(|a| a.goal.as_ref()).and_then(|id| {
            def.objectives.iter().position(|o| o.kind == GoalKind::Escort && o.route.is_none() && o.id == *id)
        });
        if let Some(i) = run.slot_of(guid) && (gather || escort.is_some()) {
            let leader = self.arena.acting.unwrap_or_else(|| self.solo_guid());
            let reach = if gather { DEFAULT_PROMPT_REACH } else { 5.0 };
            let Some(at) = at.filter(|at| distance(position, *at) <= reach) else { return };
            if escort.is_some_and(|g| run.goals[g].state != GoalState::Active) || run.lives[i] != Life::Alive
                || run.bind.followers.get(&i).is_some_and(|f| gather || f.leader.is_none() || f.leader == Some(leader))
            {
                return;
            }
            if let Some(run) = self.run.run.as_mut() {
                run.bind.followers.insert(i, super::run::Follower {
                    leader: Some(leader), at, moving: false,
                });
            }
            // Only a shared run needs to allow another player to take over.
            if gather || self.arena.acting.is_none() {
                out.replies.push(wire::clear_hover(guid));
            }
            if let Some(text) = escort.and_then(|g| def.objectives[g].follow_text_id) {
                out.replies.push(crate::chat::string_say(guid, text));
            }
        }
        self.run_fact(&Signal::Talked { guid }, now_ms, out);
        if was_live && let Some(text) = interaction.and_then(|a| a.dialogue_text_id)
            && self.fight_run().and_then(|run| run.life(guid)) == Some(Life::Used)
        {
            out.dialogue = Some((guid, text));
        }
    }

    /// An enemy of the run reached zero health in this player's action. `true`: the run owns
    /// goal progress and the win, so the engine's single-goal lines stay silent.
    pub(in crate::encounter) fn run_kill(
        &mut self,
        _guid: u64,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> bool {
        let Some(mut run) = self.run.run.take() else {
            return false;
        };
        if run.legacy {
            self.run.run = Some(run);
            return false;
        }
        // The same reading of the engine the tick makes, at once, so the kill's own answer
        // (the goal row, the next wave, the door) rides with the hit.
        let was_open = run.exit_is_open();
        self.drive(&mut run, &[], now_ms, out);
        // A solo player can walk straight into the new door on the very next tick.
        // Use the last arena sample, not the slain enemy's position. Shared runs
        // test the whole party together in places().
        if !was_open && run.exit_is_open() && !run.def.place.exit_requires_use && self.arena.acting.is_none() {
            run.bind.clear_of_exit = self.arena.pace.center
                .is_some_and(|at| !near(at, run.def.exit_spot(), EXIT_REACH));
        }
        let ended = self.tell(&run, out);
        self.save_run(&run, out);
        self.run.run = Some(run);
        match ended {
            Some(true) => self.win_run(now_ms, out),
            Some(false) => self.lose_run(now_ms, out),
            None => {}
        }
        true
    }

    /// This player was knocked out inside the run. `true`: the group still has knockouts
    /// left, so the player waits and stands up again; `false`: the fight is lost (in the cave
    /// by its first knockout).
    pub(in crate::encounter) fn player_down(
        &mut self,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> bool {
        let Some(mut run) = self.run.run.take() else {
            return false;
        };
        let recover = run.def.rules.recover_s;
        let (lost, left) = if run.legacy {
            run.knockouts += 1;
            let allowed = self.row_knockouts(run.fight).unwrap_or(0);
            (run.knockouts > allowed, allowed.saturating_sub(run.knockouts))
        } else {
            let guid = self.arena.acting.unwrap_or_else(|| self.solo_guid());
            self.feed(&mut run, &Signal::PlayerDown { guid }, now_ms, out);
            let ended = (run.outcome() == Some(false), run.knockouts_left());
            let _ = self.tell(&run, out);
            self.save_run(&run, out);
            ended
        };
        self.run.run = Some(run);
        if lost {
            return false;
        }
        self.fight_state.down_since = Some(now_ms);
        out.replies.push(self.knockout_state(true));
        out.replies
            .push(wire::respawn_window(self.battle_ids(), (recover * 1000) as i32, 0));
        // The window lays an invisible click blocker over the whole screen (`RespawnWindow:Show`),
        // so the red X and its Leave were dead while the player lay down.
        out.replies.extend(crate::base_ui::execute_script("ClickBlockerHighZ.Hide", &[]));
        out.feedback = Some(format!("Knocked out. Knockouts remaining: {left}."));
        true
    }

    /// Whether this player is down inside a run that goes on.
    pub(in crate::encounter) fn down_in_fight(&self) -> bool {
        self.fight_state.down_since.is_some()
            && self.state.player_health == 0
            && self
                .state
                .active
                .as_ref()
                .is_some_and(|a| a.phase == EncounterPhase::Fighting)
    }

    /// Back on their feet where they fell, at full health (wiki combat guide), and out of the
    /// enemies' reach for the fight grace (owner 2026-11-13).
    pub(in crate::encounter) fn stand_up(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        if !self.down_in_fight() {
            return;
        }
        self.fight_state.down_since = None;
        self.fight_state.guarded_until = now_ms.saturating_add(self.rules.revive.fight_grace_ms);
        self.state.player_health = self.max_health;
        out.changed = true;
        out.replies
            .push(player_hp(self.max_health, self.max_health));
        out.replies.push(respawn_hide(self.battle_ids()));
        out.replies.push(self.knockout_state(false));
    }

    /// The results card of a fight run, in place of the engine's two fixed rows.
    pub(in crate::encounter) fn fight_results(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        let (Some(run), Some(active)) = (self.fight_run(), self.state.active.as_ref()) else {
            return;
        };
        if self.results_presented {
            return;
        }
        self.close_fight_bars(active, &mut out.replies);
        out.replies.push(score_packet(
            active.instance_id,
            active.encounter_id,
            &run.score(now_ms),
        ));
        out.replies
            .push(minigame(19, active.instance_id, active.encounter_id));
        self.results_presented = true;
    }

    /// The results card of a row with no fight file (a `field_battles.json` battle, the cave):
    /// the rows and arithmetic of a fight file's card, with the captured battle record's values
    /// (packet 62, C16). The cave is lost at its first knockout, so a won one has its one left.
    pub(in crate::encounter) fn results_card(&self, active: &ActiveEncounter, now_ms: u64) -> Vec<u8> {
        let won = active.phase == EncounterPhase::Won;
        let run = (self.run.run.as_ref()).filter(|run| run.legacy);
        let started = run.and_then(|run| run.started);
        let taken = run.map_or(0, |run| run.knockouts);
        let (left, allowed) = match self.row_knockouts(active.encounter_id) {
            Some(allowed) => (allowed.saturating_sub(taken), allowed),
            None => (u32::from(won), 1),
        };
        let card = ScoreCard {
            enemies: active.enemies.iter().filter(|e| e.health == 0).count() as u32,
            seconds: started.map_or(0, |at| (now_ms.saturating_sub(at) / 1000) as u32),
            knockouts_left: left,
            knockouts_allowed: allowed,
            goals: u32::from(won),
            ..ScoreCard::default()
        }
        .scored(&Score::from(&self.wire_data().settings.battle), won);
        score_packet(active.instance_id, active.encounter_id, &card)
    }

    /// The run was just won or lost (the results follow).
    pub(in crate::encounter) fn run_end(
        &mut self,
        _won: bool,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        self.fight_state.down_since = None;
        self.fight_results(now_ms, out);
    }

    /// The player left the run (exit) or it starts over (retry).
    pub(in crate::encounter) fn run_closed(&mut self) {
        self.run = RunSlot::default();
        self.fight_state.seen = Seen::default();
        self.fight_state.down_since = None;
        self.fight_state.saved = None;
        if let Some(active) = &mut self.state.active {
            active.run_save = None;
        }
    }

    /// Kill-fact fields this piece knows: the actor's tags and rank in its fight.
    pub(in crate::encounter) fn stamp_kill_run(&self, fact: &mut KillFact) {
        if let Some((run, i)) = self
            .fight_run()
            .and_then(|run| Some((run, run.slot_of(fact.guid)?)))
        {
            let slot = &run.def.roster[i];
            fact.tags.clone_from(&slot.tags);
            fact.rank = slot.rank;
        }
    }

    /// What a won fight pays on top of its arena row: (job XP, bonus purse when every bonus
    /// goal is done). `None` for a row with no fight file.
    pub(in crate::encounter) fn fight_pay(&self, now_ms: u64) -> Option<(u32, Purse)> {
        let run = self.fight_run()?;
        let all_bonus = run
            .def
            .objectives
            .iter()
            .zip(&run.goals)
            .all(|(o, g)| !o.bonus || g.state == GoalState::Done);
        let bonus = if all_bonus {
            let mut purse = run.def.rewards.bonus.clone();
            if !run.def.rewards.bonus_item_on_completion
                && let Some(item) = run.def.rewards.job_item(self.player_profile, now_ms)
            {
                purse.items.push(item);
            }
            purse
        } else {
            Purse::default()
        };
        // The table is the least a fight pays; a file's own number counts above it, and 0 pays none.
        let pay = &self.rules.pay;
        let xp = if run.def.kind == Kind::Dungeon { &pay.dungeon_xp } else { &pay.battle_xp };
        // A fight of one or two enemies is over in seconds: it pays its own number.
        let enemies = run.def.roster.iter().filter(|slot| slot.side == Side::Enemy).count();
        let least = if enemies >= pay.least_enemies { combat_rules::by_difficulty(xp, run.def.difficulty) } else { 0 };
        let own = run.def.rewards.job_xp.unwrap_or(pay.battle_xp[0]);
        Some((if own == 0 { 0 } else { own.max(least) }, bonus))
    }

    /// Living actors per tag in the run, for an enemy's rules (`brain::View::tags_alive`).
    #[allow(dead_code)] // for the brain's view
    pub(in crate::encounter) fn fight_tags_alive(&self) -> BTreeMap<String, u32> {
        self.fight_run().map(Run::tags_alive).unwrap_or_default()
    }

    /// Only the active journal can request these scene-local encounters.
    /// The director's one-shot rules deduplicate party arrivals and reloads.
    pub(crate) fn enter_quest_fight(&mut self, id: u32, now_ms: u64, out: &mut EncounterOutcome) {
        let signal = match (self.fight_run().map(|r| r.fight), id) {
            (Some(14050), 3958551) => "grexan_trainer",
            (Some(14003), 3958563) => "oakheart_elements",
            (Some(13076), 3958644) => "rescue_bogse",
            _ => return,
        };
        self.fight_signal(signal, now_ms, out);
    }

    /// A rule of an enemy raised a signal: the fight's script hears it.
    #[allow(dead_code)] // for the brain's `signal` act
    pub(in crate::encounter) fn fight_signal(
        &mut self,
        name: &str,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        self.run_fact(&Signal::Named(name.to_owned()), now_ms, out);
    }
}

impl Rewards {
    fn job_item(&self, profile: i32, now_ms: u64) -> Option<(i32, u32)> {
        let pool = self.bonus_by_job.get(&profile)?;
        Some((pool[(now_ms % pool.len() as u64) as usize], 1))
    }
}

/// The goal text of the start screen and the engine's row: the first primary goal's.
fn goal_text(fight: &Fight) -> i32 {
    fight
        .objectives
        .iter()
        .find(|o| !o.bonus)
        .map_or(0, |o| o.text_id)
}
