//! One battle run's lifecycle: the shared arena, joining and leaving, the win and the knockout.
//! The enemy tick lives in `arena_ai.rs`.
use super::arena_ai::*;
use super::*;

/// Most members one shared run admits (R, a sanity bound; the party's own size limit is the
/// real cap, since only party members are invited). A joiner past it is refused.
pub const MAX_MEMBERS: usize = 4;

/// (R) One group's shared battle run, owned by the World outside any session. The run's enemies,
/// clocks, stuns and target buffs live here once; a member's engine borrows them for one action
/// (`enter_arena`, `leave_arena`, both copies, so a run that ends inside the action - a Close -
/// cannot lose the arena). Player health, energy, cooldowns, results and payouts stay in each
/// member's own engine. Runtime only: never saved, so a reconnect cannot seed one.
#[derive(Clone)]
pub struct SharedArena {
    sim: ArenaSim,
    enemies: Vec<EnemyState>,
    stuns: BTreeMap<u64, u64>,
    holds: BTreeMap<u64, super::skills::Hold>,
    target_buffs: BTreeMap<(u64, i32), SkillBuff>,
    statuses: kits::status::StatusSet,
    /// The director's run, one for the whole group.
    run: director::RunSlot,
    /// The arena's own tick clock: one driver tick per interval, whoever drives it.
    last_tick: Option<u64>,
    won: bool,
    lost: bool,
    encounter_id: u32,
    /// Characters whose actions run against this arena; the World keeps it current.
    pub members: BTreeSet<u64>,
    /// A tick of this arena faulted: its enemies stay frozen until the members leave.
    pub faulted: bool,
}

impl SharedArena {
    /// The goal enemy is down (every member still fighting is paid by `finish_shared_win`).
    pub fn won(&self) -> bool {
        self.won
    }
    pub fn lost(&self) -> bool {
        self.lost
    }
    /// Every member is knocked out or gone (a Retry makes one a member again): the enemies stand
    /// still and nobody new may join.
    pub fn set_lost(&mut self, lost: bool) {
        self.lost = lost;
    }
    /// A run that is over, frozen or full takes nobody new. A fight file may set a smaller
    /// group than `MAX_MEMBERS`.
    pub fn admits(&self) -> bool {
        let room = (self.run.run.as_ref())
            .filter(|run| !run.legacy)
            .map_or(MAX_MEMBERS, |run| run.def.group_max());
        !self.won && !self.lost && !self.faulted && self.members.len() < room
    }
    /// Milliseconds since the last arena tick, or `None` while one is not yet due (100 ms, the
    /// solo tick's step).
    pub fn due(&mut self, now_ms: u64) -> Option<u64> {
        let elapsed = self
            .last_tick
            .map_or(100, |last| now_ms.saturating_sub(last));
        if elapsed < 100 {
            return None;
        }
        self.last_tick = Some(now_ms);
        Some(elapsed)
    }
    pub fn enemies(&self) -> &[EnemyState] {
        &self.enemies
    }
    pub fn attack_clock(&self, guid: u64) -> Option<u64> {
        self.sim.attacks.get(&guid).copied()
    }
}

impl EncounterEngine {
    /// Swap `sim` in as the engine's arena for one action, then back (the
    /// `with_shared_fields` single-swap rule). The arena loan (`enter_arena` /
    /// `leave_arena`) keeps the same one-value contract; this test pins it.
    #[cfg(test)]
    pub(super) fn with_arena<T>(
        &mut self,
        sim: &mut ArenaSim,
        action: impl FnOnce(&mut Self) -> T,
    ) -> T {
        std::mem::swap(&mut self.arena, sim);
        let result = action(self);
        std::mem::swap(&mut self.arena, sim);
        result
    }

    /// Copy this player's live field-battle run into a new shared arena, `member` first in it.
    /// `None` when the run is not a joinable battle (cave, finished, no run).
    pub fn open_arena(&self, member: u64) -> Option<SharedArena> {
        let (encounter_id, _, _) = self.joinable_run()?;
        Some(SharedArena {
            sim: ArenaSim {
                acting: None,
                ..self.arena.clone()
            },
            enemies: self.state.active.as_ref()?.enemies.clone(),
            stuns: self.skills.stuns.clone(),
            holds: self.skills.holds.clone(),
            target_buffs: self.skills.target_buffs.clone(),
            statuses: self.skills.kit.book.enemies.clone(),
            run: self.run.clone(),
            last_tick: None,
            won: false,
            lost: false,
            encounter_id,
            members: BTreeSet::from([member]),
            faulted: false,
        })
    }

    /// Lend the arena to this engine for one action by `member`: its enemies, clocks, stuns and
    /// target buffs replace the engine's own copies. `false` (nothing changed) when this engine
    /// is not in that battle's run.
    pub fn enter_arena(&mut self, arena: &SharedArena, member: u64) -> bool {
        let Some(active) = &mut self.state.active else {
            return false;
        };
        if active.encounter_id != arena.encounter_id || self.fight_state.rehearsal.is_some() {
            return false;
        }
        active.enemies.clone_from(&arena.enemies);
        self.arena = ArenaSim {
            acting: Some(member),
            party: arena.members.len(),
            ..arena.sim.clone()
        };
        self.skills.stuns.clone_from(&arena.stuns);
        self.skills.holds.clone_from(&arena.holds);
        self.skills.target_buffs.clone_from(&arena.target_buffs);
        self.skills.kit.book.enemies.clone_from(&arena.statuses);
        self.run.clone_from(&arena.run);
        true
    }

    /// Take the action's changes back into the arena. Nothing is copied when the action ended
    /// the member's run (`reset_session` detached the sim): the arena stays as it was.
    pub fn leave_arena(&mut self, arena: &mut SharedArena) {
        if self.arena.acting.is_none() {
            return;
        }
        arena.sim = std::mem::take(&mut self.arena);
        arena.sim.acting = None;
        if let Some(active) = &self.state.active {
            arena.enemies.clone_from(&active.enemies);
            arena.won |= active.phase == EncounterPhase::Won;
        }
        arena.stuns.clone_from(&self.skills.stuns);
        arena.holds.clone_from(&self.skills.holds);
        arena.target_buffs.clone_from(&self.skills.target_buffs);
        arena.statuses.clone_from(&self.skills.kit.book.enemies);
        arena.run.clone_from(&self.run);
        // A fight file's run that was won is won for the whole group.
        arena.won |= (arena.run.run.as_ref()).is_some_and(|run| run.outcome() == Some(true));
    }

    /// This player as a target of the shared run: standing, in the fight, scene loaded.
    pub fn arena_participant(&self, guid: u64, position: [f32; 3]) -> Option<FieldParticipant> {
        let fighting = self.armed
            && self.state.player_health > 0
            && self
                .state
                .active
                .as_ref()
                .is_some_and(|a| a.phase == EncounterPhase::Fighting);
        fighting.then(|| {
            let mut me = self.field_participant(guid, position, false);
            // The shared run's enemies hold their swings while this member is guarded.
            me.grace_until = me.grace_until.max(self.fight_state.guarded_until);
            me
        })
    }

    /// The phase of this player's own run.
    pub fn run_phase(&self) -> Option<EncounterPhase> {
        self.state.active.as_ref().map(|a| a.phase.clone())
    }

    /// Drain only this member's hits. Others are consumed during their own shared arena loan.
    pub(crate) fn react_to_arena_hits(&mut self, now_ms: u64, out: &mut EncounterOutcome) -> io::Result<()> {
        let victim = self.arena.acting.unwrap_or_else(|| self.solo_guid());
        let Some(position) = self.arena.seen.get(&victim).copied() else {
            return Ok(());
        };
        let mut hits = std::mem::take(&mut self.arena.incoming);
        if !self.god && self.state.player_health > 0 && now_ms >= self.fight_state.guarded_until {
            for hit in hits.iter().filter(|h| h.victim == victim) {
                for rider in &hit.riders {
                    let push = (rider.knockback > 0.).then_some(Knockback {
                        attacker: hit.attacker, position, metres: rider.knockback,
                    });
                    if self.apply_status_with_push(victim, &rider.status, rider.ms, now_ms, out, push)
                        && rider.tick_ms > 0 && hit.damage > 0
                    {
                        self.skills.kit.book.start_poison(rider, hit.damage, now_ms);
                    }
                }
                if hit.damage > 0 {
                    self.react_to_hit(hit.attacker, hit.damage, position, now_ms, out)?;
                }
            }
        }
        hits.retain(|h| h.victim != victim);
        self.arena.incoming = hits;
        Ok(())
    }

    /// Enemy damage the shared run dealt this member (its own health, knockout and results).
    pub fn receive_arena_damage(&mut self, damage: u32, now_ms: u64) -> EncounterOutcome {
        let mut out = EncounterOutcome::default();
        self.take_enemy_damage(damage, now_ms, &mut out);
        self.present_results(now_ms, &mut out);
        out
    }

    /// The shared run was won by another member: this member's own results, prize wheel and
    /// payout, exactly once (the phase moves to Won; a member already past Fighting gets none).
    pub fn finish_shared_win(&mut self, now_ms: u64) -> EncounterOutcome {
        let mut out = EncounterOutcome::default();
        let Some(active) = self
            .state
            .active
            .as_ref()
            .filter(|a| matches!(a.phase, EncounterPhase::Loading | EncounterPhase::Fighting))
        else {
            return out;
        };
        let Some(d) = self.dungeon() else {
            return out;
        };
        if self.fight_run().is_none() && !d.completion_only {
            let (count, _) = goal_progress(d, active);
            out.replies.extend(card::goal_counted(d.objective_id, count));
        }
        out.changed = true;
        self.win_run(now_ms, &mut out);
        self.present_results(now_ms, &mut out);
        out
    }

    /// The goal enemy is down in this member's view of the run: leaving minions, the prize
    /// wheel pick, the member's own reward and quest credit, results and rules off. The solo
    /// hit path and a shared run's other members both end here.
    pub(super) fn win_run(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        let pay = self.fight_pay(now_ms);
        // Both callers hold an active run of a content dungeon.
        let (Some(active), Some(d)) = (self.state.active.as_ref(), self.dungeon()) else {
            return;
        };
        // The goal is down: summoned minions still standing leave.
        for (a, s) in d.enemies.iter().zip(&active.enemies) {
            if a.summon_below_percent.is_some() && s.health > 0 && !s.dormant {
                out.replies.push(remove(a.guid));
            }
        }
        // One slot of this job's wheel (R: uniform pick), granted and shown as the loot
        // wheel's landing slot.
        let landing = card::spin(&d.prizes, self.player_profile, d.wheel_coins, now_ms);
        let (prize, wheel_coins) = match &landing {
            Some(card::Landing::Item(prize)) => (Some(prize.clone()), 0),
            Some(card::Landing::Coins(coins)) => (None, *coins),
            None => (None, 0),
        };
        let (id, instance, objective_id, mut reward) = (
            d.id,
            active.instance_id,
            d.objective_id,
            EncounterReward {
                victory_wheel_coins: Some(wheel_coins),
                // (R) 50 job XP per battle win (half a rank on the
                // local 100-XP curve); the cave's XP stays with the
                // opening's own rewards.
                job_xp: match &pay {
                    Some((job_xp, bonus)) => job_xp + bonus.job_xp,
                    None if d.guide.is_none() => BATTLE_JOB_XP,
                    None => 0,
                },
                coins: (d.reward_coins.saturating_add(wheel_coins))
                    .saturating_add(pay.as_ref().map_or(0, |(_, bonus)| bonus.coins)),
                items: d
                    .reward_items
                    .iter()
                    .copied()
                    .chain(prize.iter().map(|p| (p.item_id, p.quantity)))
                    .chain(
                        pay.iter()
                            .flat_map(|(_, bonus)| bonus.items.iter().copied()),
                    )
                    .collect(),
                ..Default::default()
            },
        );
        if pay.is_none() && d.completion_only {
            out.replies.extend(card::goal_counted(objective_id, 1));
        }
        let repeatable = d.guide.is_none();
        if let Some(active) = self.state.active.as_mut() {
            active.phase = EncounterPhase::Won;
        }
        if !self.in_rehearsal() {
            // An entrance's run counts as the battle it opens.
            let fight = self.fight_state.doors.fight(id);
            out.win_completed = Some(fight);
            out.facts.push(FightFact::Won { fight });
            // Only the opening cave is recorded in the once-only reward ledger.
            if repeatable || self.state.rewarded.insert(id) {
                reward.bonus_items = self.roll_battle_drops(id);
                out.rewards.push(reward);
            }
        }
        if pay.is_none() {
            // A fight file's goals completed as they were done.
            out.replies.extend(card::goal_met(objective_id, OBJECTIVE_AWARD_SCORE));
        }
        out.replies.push(game_over(true, instance, id));
        if let Some(landing) = &landing {
            let mut wheel = minigame(45, instance, id);
            wheel.extend(card::landing_bundle(landing));
            out.replies.push(wheel);
        }
        out.replies.push(rules(false));
        out.replies.push(combat_flag(133, id, instance, false));
        out.feedback = Some(if repeatable {
            "Battle won. Close the results to return.".into()
        } else {
            "Darkthorne's defense is complete. Close the results to return. This encounter uses reconstructed combat rules.".into()
        });
        self.run_end(true, now_ms, out);
    }

    /// The run is lost for this player: the results follow. A shared fight run that ran out of
    /// knockouts ends this way for every member, each on their own step.
    pub(super) fn lose_run(&mut self, now_ms: u64, out: &mut EncounterOutcome) {
        let live = |a: &&mut ActiveEncounter| {
            matches!(a.phase, EncounterPhase::Loading | EncounterPhase::Fighting)
        };
        let Some(a) = self.state.active.as_mut().filter(live) else {
            return;
        };
        a.phase = EncounterPhase::Lost;
        out.changed = true;
        out.replies
            .push(game_over(false, a.instance_id, a.encounter_id));
        out.replies.push(rules(false));
        out.replies
            .push(combat_flag(133, a.encounter_id, a.instance_id, false));
        out.feedback = Some("Knocked out. Close the results to leave.".into());
        out.facts.push(FightFact::Lost {
            fight: self.fight_state.doors.fight(a.encounter_id),
        });
        self.run_end(false, now_ms, out);
    }

    /// Enemy damage to the player: the fight log, god mode, health, and the knockout (results
    /// screen in a run; a shared run's stuns and target buffs are the arena's, so a knockout
    /// clears only the member's own effects).
    pub(super) fn take_enemy_damage(
        &mut self,
        mut total_damage: u32,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        if self.arena.acting.is_none() && let Some(run) = self.fight_run() {
            let share = u64::from(run.def.rules.alone_damage_percent);
            total_damage = (u64::from(total_damage) * share).div_ceil(100) as u32;
        }
        // Owner 2026-11-13: a few seconds of invincibility after standing up from a knockout.
        if total_damage > 0 && now_ms < self.fight_state.guarded_until {
            total_damage = 0;
            out.replies
                .push(player_hp(self.state.player_health, self.max_health));
        }
        if total_damage > 0 {
            self.log_fight(now_ms, "taken", "enemies", "you", i64::from(total_damage));
        }
        if self.god && total_damage > 0 {
            total_damage = 0;
            out.replies
                .push(player_hp(self.state.player_health, self.max_health));
        }
        if total_damage > 0 {
            let dealt = total_damage.min(self.state.player_health);
            self.state.player_health -= dealt;
            out.changed = true;
            out.replies
                .push(player_hp(self.state.player_health, self.max_health));
            if self.state.player_health == 0 {
                let victim = self.arena.acting.unwrap_or_else(|| self.solo_guid());
                self.arena.forget_targets(|guid| guid == victim, out);
                self.release_player_statuses(&mut out.replies);
                if self.arena.acting.is_some() {
                    self.skills.dots.clear();
                    self.skills.caster_buffs.clear();
                } else {
                    self.skills.clear();
                }
                if self.state.active.is_some() {
                    // A fight file's run lets the group be knocked out a number of times.
                    if !self.player_down(now_ms, out) {
                        self.lose_run(now_ms, out);
                    }
                } else if self.world_stage_fighting() {
                    self.state.player_health = self.max_health;
                    out.replies
                        .push(player_hp(self.max_health, self.max_health));
                    let mut z = self.content.world.clone();
                    z.position = self.content.world.position;
                    out.zoning = Some(z);
                    out.feedback =
                        Some("Knocked out; returning to the local opening checkpoint.".into());
                } else {
                    // (R) Overworld knockout: stay down and show the recovered
                    // respawn window; 41/122 (`resume`) revives the player.
                    out.replies.extend(self.respawn_window());
                    out.feedback = Some("Knocked out.".into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::shared::tests::{TEST_ENEMY, engine};
    use super::*;

    fn fighting() -> (std::path::PathBuf, EncounterEngine) {
        let (dir, mut engine) = engine();
        let home = CharacterState {
            guid: 1,
            zone_id: 0,
            position: [0.; 3],
            rotation: [0., 0., 1.],
        };
        engine.begin(411, home, 0).unwrap();
        engine.on_zone_ready(0, 1_000).unwrap();
        assert!(engine.armed, "a battle with no guide arms on load");
        (dir, engine)
    }

    /// One value swaps in and out: all three maps, nothing else touched.
    #[test]
    fn with_arena_swaps_the_whole_sim_for_one_action() {
        let (dir, mut engine) = engine();
        engine.arena.attacks.insert(7, 70);
        let mut other = ArenaSim::default();
        other.attacks.insert(1, 10);
        other.moving.insert(2);
        other.kiting.insert(3, Kite::Rest(30));
        engine.with_arena(&mut other, |e| {
            assert_eq!(e.arena.attacks.keys().collect::<Vec<_>>(), [&1]);
            assert!(e.arena.moving.contains(&2) && e.arena.kiting.contains_key(&3));
            e.arena.moving.insert(4);
        });
        assert_eq!(engine.arena.attacks.get(&7), Some(&70), "own sim is back");
        assert!(engine.arena.moving.is_empty() && engine.arena.kiting.is_empty());
        assert!(
            other.moving.contains(&4),
            "the action's change stays in the swapped sim"
        );
        assert!(engine.field_sim.attacks.is_empty() && engine.field_sim.moving.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    /// The arena's clocks and walks live in `ArenaSim`; the field's stay in `FieldSim`.
    #[test]
    fn arena_enemy_clocks_live_in_the_arena_sim() {
        let (dir, mut engine) = fighting();
        // Ten metres off: the dungeon enemy (guid 300) walks toward the player.
        engine.tick([10., 0., 0.], 0, 1_100).unwrap();
        assert!(engine.arena.moving.contains(&300), "walk set");
        // Standing on it: the enemy swings and starts its attack clock.
        engine.tick([0.; 3], 0, 20_000).unwrap();
        assert_eq!(
            engine.arena.attacks.get(&300),
            Some(&20_000),
            "attack clock"
        );
        assert!(engine.field_sim.attacks.is_empty() && engine.field_sim.moving.is_empty());
        // Leaving the arena forgets every clock, the field's too.
        engine.field_sim.attacks.insert(TEST_ENEMY, 5);
        engine.reset_session();
        assert!(engine.arena.attacks.is_empty() && engine.arena.moving.is_empty());
        assert!(engine.field_sim.attacks.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    /// Arena clocks are keyed by GUID, so the field's GUIDs must never be an arena's.
    #[test]
    fn arena_and_field_guids_are_disjoint() {
        let (dir, mut engine) = engine();
        let arena: BTreeSet<u64> = engine
            .content
            .world_enemies
            .iter()
            .map(|a| a.guid)
            .chain(engine.content.dungeons.iter().flat_map(|d| {
                d.enemies
                    .iter()
                    .map(|a| a.guid)
                    .chain(d.guide.iter().map(|g| g.guid))
            }))
            .collect();
        assert!(arena.contains(&300) && !arena.contains(&TEST_ENEMY));
        assert!(
            engine
                .field_sim
                .enemies
                .iter()
                .all(|f| !arena.contains(&f.actor.guid)),
            "loaded field GUIDs overlap an arena's"
        );
        // A field enemy that reuses an arena GUID is refused, and nothing changes.
        let mut clash: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("field_enemies.json")).unwrap()).unwrap();
        clash["enemies"][0]["guid"] = serde_json::json!(300);
        fs::write(dir.join("clash.json"), clash.to_string()).unwrap();
        let error = engine
            .load_field_enemies(&dir.join("clash.json"))
            .unwrap_err();
        assert!(
            error.to_string().contains("duplicate field enemy GUID"),
            "{error}"
        );
        assert_eq!(engine.field_sim.enemies[0].actor.guid, TEST_ENEMY);
        let _ = fs::remove_dir_all(dir);
    }

    const BATTLE: u32 = 96;
    const SUMMONER: u64 = 100_000_096_001;
    /// The two minions of the first (70%) tier.
    const TIER_75: [u64; 2] = [100_000_096_002, 100_000_096_003];
    /// Where a player stands to hit the summoner (3 m reach, summoner at 136, 175).
    const NEAR: [f32; 3] = [136., -0.6, 173.];

    /// The real battle 96 row on the minimal engine, and two members' engines in its run.
    fn run_of_two() -> (
        std::path::PathBuf,
        EncounterEngine,
        EncounterEngine,
        SharedArena,
    ) {
        let (dir, mut a) = engine();
        a.load_field_battles(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("data/content/field_battles.json"),
        )
        .unwrap();
        let home = CharacterState {
            guid: 1,
            zone_id: 0,
            position: [0.; 3],
            rotation: [0., 0., 1.],
        };
        let mut b = a.clone();
        for member in [&mut a, &mut b] {
            member.begin(BATTLE, home.clone(), 0).unwrap();
            member.on_zone_ready(0, 1_000).unwrap();
        }
        let arena = a.open_arena(1).expect("a live battle run opens an arena");
        (dir, a, b, arena)
    }

    fn health(arena: &SharedArena, guid: u64) -> u32 {
        arena
            .enemies()
            .iter()
            .find(|e| e.guid == guid)
            .unwrap()
            .health
    }

    /// One action by `member` inside the arena loan, as the gateway stages it.
    fn act<T>(
        engine: &mut EncounterEngine,
        arena: &mut SharedArena,
        member: u64,
        action: impl FnOnce(&mut EncounterEngine) -> T,
    ) -> T {
        assert!(engine.enter_arena(arena, member));
        let result = action(engine);
        engine.leave_arena(arena);
        result
    }

    fn shot_at(target: u64, due: u64) -> Landing {
        Landing {
            due, guid: SUMMONER, target, point: NEAR, base: 10,
            attack: brain::Attack {
                kind: brain::AttackKind::Lob, radius: 2., range: 14., travel_ms: 600,
                ..Default::default()
            },
        }
    }

    #[test]
    fn a_departing_target_cancels_a_channeled_swing_for_the_remaining_party() {
        let (dir, mut driver, other, mut arena) = run_of_two();
        let mut attack = brain::Attack::melee(3., 2300);
        attack.windup_ms = 2000;
        attack.windup_effect = Some(15946);
        arena.sim.landings.push(Landing {
            due: 4000, guid: SUMMONER, target: 2, point: NEAR, attack, base: 10,
        });
        arena.sim.landings.push(shot_at(2, 4000));
        let players = [driver.field_participant(1, NEAR, false), other.field_participant(2, NEAR, false)];
        let tick = |driver: &mut EncounterEngine, arena: &mut SharedArena, n, now| {
            act(driver, arena, 1, |e| e.tick_arena_enemies(&players[..n], now, 100))
        };
        let stopped = |p: &Vec<u8>| p.starts_with(&[35, 0, 42, 0]) && p[4..12] == SUMMONER.to_le_bytes();
        let left = tick(&mut driver, &mut arena, 1, 2500);
        assert!(left.iter().any(|(_, _, packets)| packets.iter().any(stopped)));
        let back = tick(&mut driver, &mut arena, 2, 4000);
        assert!(!back.iter().any(|(target, amount, _)| *target == 2 && *amount > 0));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_knockout_retires_only_that_members_pending_projectile_and_aggro() {
        let (dir, mut driver, mut other, mut arena) = run_of_two();
        arena.stuns.insert(SUMMONER, u64::MAX);
        arena.sim.last_hit.insert(SUMMONER, 2);
        let players = [
            driver.field_participant(1, NEAR, false),
            other.field_participant(2, NEAR, false),
        ];
        arena.sim.landings.extend([shot_at(1, 3000), shot_at(2, 3000)]);
        act(&mut other, &mut arena, 2, |e| e.receive_arena_damage(u32::MAX, 2500));
        assert!(!arena.sim.last_hit.contains_key(&SUMMONER));
        // Even if the same GUID is standing again before another driver tick,
        // only the shot committed to the other member can land.
        let hits = act(&mut driver, &mut arena, 1, |e| e.tick_arena_enemies(&players, 3000, 100));
        let damage = |guid| hits.iter().find(|h| h.0 == guid).map_or(0, |h| h.1);
        assert_eq!((damage(1), damage(2)), (10, 0));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn shared_pursuit_passes_over_an_out_of_range_or_guarded_attacker() {
        let (dir, mut driver) = fighting();
        let near = driver.field_participant(1, [0.; 3], false);
        let mut attacker = driver.field_participant(2, [100., 0., 0.], false);
        driver.arena.last_hit.insert(300, 2);
        for (now, expected) in [(2000, 1), (5000, 1), (8000, 2)] {
            let hits = driver.tick_arena_enemies(&[near.clone(), attacker.clone()], now, 100);
            assert!(hits.iter().any(|(member, _, packets)| *member == expected
                && packets.iter().any(|p| p.starts_with(&[32, 0, 7, 0]))), "{now}: {hits:?}");
            attacker.position = [1., 0., 0.];
            attacker.grace_until = 8000;
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_boomer_notices_a_nearer_member_and_lands_after_the_flight() {
        let (dir, mut driver) = fighting();
        let (mut presets, _) = super::super::behaviour::read_presets(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content/behaviours.json"),
        ).unwrap();
        let boomer = presets.remove("robgoblin_boomer").unwrap();
        let flight = boomer.program().attack("boomer_bomb").unwrap().travel_ms;
        std::sync::Arc::make_mut(&mut driver.behaviour_of).insert(300, boomer);
        driver.arena.last_hit.insert(300, 2);
        driver.arena.brains.entry(300).or_default().alert = true;
        let players = [
            driver.field_participant(1, [10., 0., 0.], false),
            driver.field_participant(2, [30., 0., 0.], false),
        ];
        // The last attacker is inside pursuit but outside throwing range.
        // The nearby member trips the Boomer's own `player_within` rule.
        let mut impacts = |now| {
            driver.tick_arena_enemies(&players, now, 100).into_iter()
                .filter(|(_, _, packets)| packets.iter().any(|p| p.starts_with(&[32, 0, 7, 0])))
                .map(|(victim, _, _)| victim)
                .collect::<Vec<_>>()
        };
        assert!(impacts(2000).is_empty());
        assert!(impacts(2100).is_empty());
        assert!(impacts(2100 + flight - 1).is_empty());
        assert_eq!(impacts(2100 + flight), [1]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wound_up_slam_stays_with_its_victim_after_aggro_changes() {
        let (dir, mut driver, mut other, mut arena) = run_of_two();
        other.set_player_guid(2);
        other.skills.kit.statuses = std::sync::Arc::new(kits::StatusTable::builtin().clone());
        let mut slam = brain::Attack::melee(3., 2300);
        slam.kind = brain::AttackKind::Burst;
        slam.radius = 6.;
        slam.riders.push(brain::Rider {
            status: "knock_down".into(),
            ms: 2000,
            tick_hit: 0.,
            tick_ms: 0,
            knockback: 0.,
        });
        arena.sim.landings.push(Landing {
            due: 2000,
            guid: SUMMONER,
            target: 2,
            point: NEAR,
            attack: slam,
            base: 10,
        });
        arena.sim.last_hit.insert(SUMMONER, 1);
        let players = [
            driver.field_participant(1, NEAR, false),
            other.field_participant(2, NEAR, false),
        ];
        let hits = act(&mut driver, &mut arena, 1, |e| e.tick_arena_enemies(&players, 2000, 100));
        let damage = hits.iter().find(|h| h.0 == 2).unwrap().1;
        assert!(damage > 0);
        assert!(!driver.has_status(1, "knock_down", 2000));
        let out = act(&mut other, &mut arena, 2, |e| {
            let mut out = e.receive_arena_damage(damage, 2000);
            e.react_to_arena_hits(2000, &mut out).unwrap();
            out
        });
        assert!(out.replies.contains(&animation(2, 1402, false)));
        assert!(other.has_status(2, "knock_down", 3999));
        assert!(!other.has_status(2, "knock_down", 4000));
        assert!(arena.sim.incoming.iter().all(|h| h.victim != 2));
        let _ = fs::remove_dir_all(dir);
    }

    /// Two members hit one summoner: one canonical health drops by both hits, the first (70%)
    /// threshold is crossed once, and the one minion set is the same for both.
    #[test]
    fn two_members_share_one_summoner_and_one_minion_set() {
        let (dir, mut a, mut b, mut arena) = run_of_two();
        let full = health(&arena, SUMMONER);
        let hit = |e: &mut EncounterEngine, now| e.attack(SUMMONER, NEAR, 43, 0, now).unwrap();
        let first = act(&mut a, &mut arena, 1, |e| hit(e, 2_000));
        let dealt = full - health(&arena, SUMMONER);
        assert!(dealt > 0 && first.replies.iter().any(|r| r.starts_with(&[35, 0, 5, 0])));
        act(&mut b, &mut arena, 2, |e| hit(e, 2_000));
        assert_eq!(
            health(&arena, SUMMONER),
            full - 2 * dealt,
            "both hits count once each"
        );
        // The next hit crosses 70% (rc-0136 ladder): exactly one set of minions appears.
        arena.enemies[0].health = full * 70 / 100 + dealt / 2;
        let summoned = |out: &EncounterOutcome| {
            out.replies
                .iter()
                .filter(|r| r.starts_with(&[35, 0, 2, 0]))
                .map(|r| u64::from_le_bytes(r[4..12].try_into().unwrap()))
                .collect::<Vec<_>>()
        };
        let crossing = act(&mut a, &mut arena, 1, |e| hit(e, 3_000));
        assert_eq!(
            summoned(&crossing),
            TIER_75,
            "one minion set, summoned by the crossing hit"
        );
        let after = act(&mut b, &mut arena, 2, |e| hit(e, 3_000));
        assert!(summoned(&after).is_empty(), "B's hit summons nothing more");
        let standing: Vec<u64> = arena
            .enemies()
            .iter()
            .filter(|e| e.guid != SUMMONER && !e.dormant)
            .map(|e| e.guid)
            .collect();
        assert_eq!(standing, TIER_75);
        // Each engine's own copy was only borrowed: a lone engine entering later sees the same set.
        let mut c = a.clone();
        assert!(c.enter_arena(&arena, 3));
        assert_eq!(c.state().active.as_ref().unwrap().enemies, arena.enemies());
        let _ = fs::remove_dir_all(dir);
    }

    /// The arena ticks once per tick for the whole run: a member's own tick skips the enemies, the
    /// driver swings each enemy once, and the hit lands only on the member it targets.
    #[test]
    fn the_driver_ticks_once_and_a_hit_lands_only_on_the_target() {
        let (dir, mut a, mut b, mut arena) = run_of_two();
        // Health 100 is below every threshold: one hit calls every minion in.
        arena.enemies[0].health = 100 + 254;
        act(&mut a, &mut arena, 1, |e| {
            e.attack(SUMMONER, NEAR, 43, 0, 2_000).unwrap()
        });
        let minion = arena
            .enemies()
            .iter()
            .find(|e| e.guid == TIER_75[0])
            .unwrap()
            .clone();
        assert!(!minion.dormant);
        let at = |engine: &EncounterEngine, position: [f32; 3], guid| {
            let mut p = engine.field_participant(guid, position, false);
            p.health = 500;
            p.max_health = 500;
            p
        };
        // A hit B landed last makes the minion B's, even with A standing closer.
        arena.sim.last_hit.insert(TIER_75[0], 2);
        let spot = minion.position;
        let players = [at(&a, spot, 1), at(&b, [spot[0], spot[1], spot[2] + 1.], 2)];
        // A member's own tick, inside the loan, never swings the shared enemies.
        let before = (arena.attack_clock(TIER_75[0]), a.state().player_health);
        let tick = act(&mut b, &mut arena, 2, |e| e.tick(spot, 0, 10_000).unwrap());
        assert!(tick.replies.iter().all(|r| !r.starts_with(&[32, 0, 7, 0])));
        assert_eq!(
            (arena.attack_clock(TIER_75[0]), a.state().player_health),
            before
        );
        // The driver: each enemy swings once, at its own target.
        assert_eq!(arena.due(20_000), Some(100));
        assert_eq!(
            arena.due(20_050),
            None,
            "a second tick inside the interval is not due"
        );
        let hits = act(&mut a, &mut arena, 1, |e| {
            e.tick_arena_enemies(&players, 20_000, 100)
        });
        let damage = |guid| hits.iter().find(|h| h.0 == guid).map_or(0, |h| h.1);
        assert!(damage(2) > 0, "the minion B last hit swings at B: {hits:?}");
        for (member, _, replies) in &hits {
            for hit in replies.iter().filter(|p| p.starts_with(&[32, 0, 7, 0])) {
                assert_eq!(hit[20..28], member.to_le_bytes(), "target the actual recipient");
            }
        }
        assert_eq!(arena.attack_clock(TIER_75[0]), Some(20_000));
        let swings = |member: u64, guid: u64| {
            hits.iter()
                .filter(|h| h.0 == member)
                .flat_map(|h| h.2.iter())
                .filter(|r| r.starts_with(&[32, 0, 7, 0]) && r[4..12] == guid.to_le_bytes())
                .count()
        };
        assert_eq!(
            (swings(2, TIER_75[0]), swings(1, TIER_75[0])),
            (1, 0),
            "one swing, only at its target"
        );
        let every = |guid: u64| {
            hits.iter()
                .flat_map(|h| h.2.iter())
                .filter(|r| r.starts_with(&[32, 0, 7, 0]) && r[4..12] == guid.to_le_bytes())
                .count()
        };
        for guid in [SUMMONER, TIER_75[0], TIER_75[1]] {
            assert!(every(guid) <= 1, "{guid} swung once for the whole run");
        }
        // Another driver call inside the attack interval swings nothing more.
        let again = act(&mut a, &mut arena, 1, |e| {
            e.tick_arena_enemies(&players, 20_100, 100)
        });
        assert!(
            again.iter().all(|h| h.1 == 0),
            "attack clocks advanced once: {again:?}"
        );
        assert_eq!(arena.attack_clock(TIER_75[0]), Some(20_000));
        let _ = fs::remove_dir_all(dir);
    }

    /// An enemy with no attacker of its own picks the nearest member standing in the fight.
    #[test]
    fn an_enemy_with_no_attacker_targets_the_nearest_member() {
        let (dir, a, _b, _arena) = run_of_two();
        let near = a.field_participant(1, [0., 0., 1.], false);
        let far = a.field_participant(2, [0., 0., 9.], false);
        let none = BTreeMap::new();
        assert_eq!(
            target_of(&none, 5, [0.; 3], &[far.clone(), near.clone()]),
            Some(1)
        );
        // Its last attacker is gone (disconnected, knocked out): the nearest takes over.
        let gone = BTreeMap::from([(5, 3)]);
        assert_eq!(
            target_of(&gone, 5, [0.; 3], &[far.clone(), near.clone()]),
            Some(1)
        );
        let held = BTreeMap::from([(5, 2)]);
        assert_eq!(target_of(&held, 5, [0.; 3], &[far, near]), Some(2));
        let _ = fs::remove_dir_all(dir);
    }

    /// The goal falls to A's hit: the arena is won, A is paid by its own hit, B by its next
    /// step without acting, each exactly once; A's Close inside the loan leaves the arena alone.
    #[test]
    fn a_win_pays_each_member_once_and_a_close_leaves_the_arena_alone() {
        let (dir, mut a, mut b, mut arena) = run_of_two();
        for e in &mut arena.enemies {
            e.health = if e.guid == SUMMONER { 100 } else { 0 };
            e.dormant = false;
        }
        let win = act(&mut a, &mut arena, 1, |e| {
            e.attack(SUMMONER, NEAR, 43, 0, 2_000).unwrap()
        });
        assert!(arena.won());
        assert_eq!((win.rewards.len(), win.win_completed), (1, Some(BATTLE)));
        // B never acted: its own results, wheel and payout come from the finishing step.
        let paid = act(&mut b, &mut arena, 2, |e| e.finish_shared_win(2_100));
        assert_eq!((paid.rewards.len(), paid.win_completed), (1, Some(BATTLE)));
        assert!(
            paid.replies.iter().any(|r| r.starts_with(&[39, 0, 18])),
            "game over, won"
        );
        assert_eq!(b.run_phase(), Some(EncounterPhase::Won));
        let again = act(&mut b, &mut arena, 2, |e| e.finish_shared_win(2_200));
        assert!(
            again.rewards.is_empty() && again.win_completed.is_none(),
            "once"
        );
        // A closes the results inside its loan: the run ends for A alone.
        let before = arena.enemies().to_vec();
        assert!(a.enter_arena(&arena, 1));
        let closed = a.exit().unwrap();
        a.leave_arena(&mut arena);
        assert!(closed.zoning.is_some() && !a.active());
        assert_eq!(
            arena.enemies(),
            before,
            "A's Close leaves the shared enemies as they were"
        );
        assert!(arena.won() && b.active());
        let _ = fs::remove_dir_all(dir);
    }

    /// A knockout is personal: the arena's stuns survive and the other member keeps fighting. The
    /// group shares its ten knockouts; the eleventh loses the battle for both.
    #[test]
    fn a_knockout_is_personal_and_keeps_the_arena_effects() {
        let (dir, mut a, mut b, mut arena) = run_of_two();
        arena.stuns.insert(SUMMONER, u64::MAX);
        let mut now = 5_000;
        for taken in 1..=11 {
            let down = if taken % 2 == 1 { &mut a } else { &mut b };
            let out = act(down, &mut arena, 1, |e| e.receive_arena_damage(u32::MAX, now));
            assert_eq!(arena.run.run.as_ref().unwrap().knockouts, taken, "one more for the group");
            assert_eq!(arena.stuns.get(&SUMMONER), Some(&u64::MAX), "a knockout keeps the stun");
            let game_over = out.replies.iter().any(|r| r.starts_with(&[39, 0, 18]));
            assert_eq!(game_over, taken == 11, "knockout {taken}");
            if taken <= 10 {
                assert_eq!([a.down_in_fight(), b.down_in_fight()], [taken % 2 == 1, taken % 2 == 0]);
                assert_eq!(b.run_phase(), Some(EncounterPhase::Fighting));
                // Up again, and past the grace that follows.
                now += 60_000;
                let up = if taken % 2 == 1 { &mut a } else { &mut b };
                act(up, &mut arena, 1, |e| e.tick([0.; 3], 0, now).unwrap());
                assert!(!a.down_in_fight() && !b.down_in_fight());
                now += 60_000;
            }
            assert!(!arena.won());
        }
        assert_eq!(a.run_phase(), Some(EncounterPhase::Lost));
        act(&mut b, &mut arena, 2, |e| e.tick([0.; 3], 0, now).unwrap());
        assert_eq!(b.run_phase(), Some(EncounterPhase::Lost), "the group's last one is used up");
        let _ = fs::remove_dir_all(dir);
    }

    /// A run that is over, frozen or full takes nobody new.
    #[test]
    fn only_a_live_arena_with_room_admits() {
        let (dir, _a, _b, arena) = run_of_two();
        assert!(arena.admits());
        let mut full = arena.clone();
        full.members.extend(10..10 + MAX_MEMBERS as u64);
        assert!(!full.admits(), "full");
        for over in [
            |a: &mut SharedArena| a.won = true,
            |a: &mut SharedArena| a.set_lost(true),
            |a: &mut SharedArena| a.faulted = true,
        ] {
            let mut closed = arena.clone();
            over(&mut closed);
            assert!(!closed.admits());
        }
        let _ = fs::remove_dir_all(dir);
    }

    /// A player with no run in that battle cannot borrow the arena, and leaving changes nothing.
    #[test]
    fn a_member_that_is_not_in_the_run_cannot_borrow_it() {
        let (dir, _a, _b, mut arena) = run_of_two();
        let (_, mut outside) = engine();
        assert!(!outside.enter_arena(&arena, 9), "no run, no loan");
        let before = arena.enemies().to_vec();
        outside.leave_arena(&mut arena);
        assert_eq!(arena.enemies(), before);
        let _ = fs::remove_dir_all(dir);
    }
}
