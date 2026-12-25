//! Direct hits and shared enemy-death settlement for players and allies.

use super::*;

impl EncounterEngine {
    /// One hit on `guid` within `range` for `damage`: the basic attack and the
    /// job abilities share it (summon, shield, defeat and win handling).
    pub(super) fn strike(
        &mut self,
        guid: u64,
        position: [f32; 3],
        range: f32,
        damage: u32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        self.strike_damage(guid, position, range, damage, now_ms, true)
    }

    pub(super) fn strike_damage(
        &mut self,
        guid: u64,
        position: [f32; 3],
        range: f32,
        damage: u32,
        now_ms: u64,
        swing: bool,
    ) -> io::Result<EncounterOutcome> {
        self.strike_landed(guid, position, range, (damage, 0), now_ms, swing).map(|(out, _)| out)
    }

    pub(super) fn protected_damage(&self, guid: u64, damage: u32) -> u32 {
        let Some(run) = self.fight_run() else { return damage };
        let Some(link) = run.protection(guid) else { return damage };
        // Full wards already went through shielded() before bonuses and critical hits.
        if damage == 0 || link.damage_percent == 0 || run.alive(&link.tag) == 0 {
            return damage;
        }
        ((u64::from(damage) * u64::from(link.damage_percent) / 100) as u32).max(1)
    }

    pub(super) fn strike_landed(
        &mut self,
        guid: u64,
        position: [f32; 3],
        range: f32,
        (damage, flat_add): (u32, u32),
        now_ms: u64,
        swing: bool,
    ) -> io::Result<(EncounterOutcome, bool)> {
        self.skills.expire(now_ms);
        if self.state.player_health == 0 {
            return Ok((EncounterOutcome::default(), false));
        }
        // (R) Evading field actors cannot be damaged or re-aggroed by attacks
        // (including an old DoT); return-home healing must finish first.
        if self
            .field_sim
            .enemies
            .iter()
            .any(|f| f.actor.guid == guid && f.motion == FieldMotion::Returning)
        {
            return Ok((EncounterOutcome::default(), false));
        }
        let Some((a, s)) = self.enemy(guid) else {
            return Ok((EncounterOutcome::default(), false));
        };
        if s.health == 0
            || distance(position, s.position) > range
            || swing
                && self
                    .last_attack
                    .is_some_and(|last| now_ms.saturating_sub(last) < self.rules.basic_gate_ms)
        {
            return Ok((EncounterOutcome::default(), false));
        }
        // Only a validated three-way Shock Paddles cast can dismiss Docaloc's
        // volunteers. This also covers basic swings, pets, items and DoT ticks.
        if a.definition_id == skills::VOLUNTEER && self.paddles_lesson()
            && !matches!(self.kit_state.cast.as_ref().map(|c| c.ability),
                Some(skills::SHOCK_PADDLES | skills::KIT_PADDLES))
        {
            return Ok((EncounterOutcome::default(), false));
        }
        let (max_health, health) = (a.max_health, s.health);
        let target_name = a.name.clone();
        let waiting_for_damage = a.boss && !a.shows_boss_bar(health);
        let retained = a.boss_bar_hit_to_results;
        // A summoner is shielded while its minions stand: clear them first.
        let damage = if self.shielded(guid) {
            0.0
        } else {
            // The crest sword adds the same 1186 to both filmed attacks, after Precision.
            self.skills.damage(guid, damage) + flat_add as f32
        };
        let critical = damage >= 1.0 && self.roll_crit();
        let damage = if critical {
            f64::from(damage) * (self.rules.crit_multiplier() + f64::from(self.skills.crit_damage_bonus()))
        } else {
            f64::from(damage)
        } as u32;
        let damage = self.protected_damage(guid, damage);
        let dealt = damage.min(health);
        let hp = health - dealt;
        if let (Some(member), true) = (self.arena.acting, dealt > 0) {
            self.arena.last_hit.insert(guid, member);
        }
        self.add_threat(guid, dealt);
        self.field_sim.realm_struck(guid, self.shared_sender);
        self.skills.wake(guid, dealt);
        if let (Some(sender), true) = (self.shared_sender, dealt > 0) {
            self.field_sim
                .kills
                .hits
                .entry(guid)
                .or_default()
                .insert(sender, now_ms);
        }
        if self.active() {
            if !self.armed {
                self.last_tick = Some(now_ms);
            }
            self.armed = true;
        }
        if swing {
            self.last_attack = Some(now_ms);
        }
        let field_index = if self.state.active.is_none() {
            self.field_sim
                .enemies
                .iter()
                .position(|f| f.present && f.actor.guid == guid)
        } else {
            None
        };
        if let Some(i) = field_index {
            self.field_sim.enemies[i].state.health = hp;
            self.field_sim.enemies[i].motion = FieldMotion::Chasing;
        } else {
            let states = if let Some(active) = &mut self.state.active {
                &mut active.enemies
            } else {
                &mut self.state.world_enemies
            };
            let Some(target) = states.iter_mut().find(|s| s.guid == guid) else {
                return Err(invalid("unknown encounter enemy"));
            };
            target.health = hp;
        }
        self.log_fight(
            now_ms,
            if critical { "crit" } else { "hit" },
            "you",
            &target_name,
            i64::from(dealt),
        );
        let mut out = EncounterOutcome {
            changed: true,
            replies: self.player_hit_packets(wire::PlayerHit {
                attacker: self.me(),
                target: guid,
                // The HUD shows the whole strike. Threat, rewards and saved HP above
                // still account for only the health actually removed.
                dealt: damage,
                overkill: damage - dealt,
                health: hp,
                max_health,
                critical,
                swing,
                ..Default::default()
            }),
            ..Default::default()
        };
        if waiting_for_damage && dealt > 0 {
            out.replies.push(boss_display(guid, true));
            // ScriptsBase.lua:5868 displays Bosses[0]. (R) BJy3sgpdqpw
            // 512–516: the second boss takes focus. Requeue the living peer
            // once, after registering the new boss, so it remains a fallback.
            if retained && self.state.active.is_some()
                && let Some(peer) = self.arena.lead_boss.replace(guid)
                && peer != guid && self.enemy(peer).is_some_and(|(_, s)| s.health > 0)
            {
                out.replies.push(boss_display(peer, false));
                out.replies.push(boss_display(peer, true));
            }
        }
        self.enemy_hit_taken(guid, dealt, hp, max_health, now_ms, &mut out);
        if hp == 0 {
            self.settle_enemy_death(guid, field_index, now_ms, "you", &mut out);
        }
        self.present_results(now_ms, &mut out);
        Ok((out, dealt > 0))
    }

    /// Allies can land the finishing hit. Use the same brain verdict, credit, drops and
    /// director transition without borrowing a player's cast, threat or attack clock.
    pub(super) fn settle_enemy_death(
        &mut self,
        guid: u64,
        field_index: Option<usize>,
        now_ms: u64,
        attacker: &str,
        out: &mut EncounterOutcome,
    ) {
        let Some((a, s)) = self.enemy(guid) else { return };
        let (definition, level, boss) = (a.definition_id, a.level, a.boss);
        let keep_body = boss && a.boss_bar_hit_to_results;
        let killed_at = s.position;
        let target_name = a.name.clone();
        let drop_table = a.power_up_table.clone();
        let death = self.enemy_died(guid, now_ms, out);
        if death == acts::Death::Survive {
            return;
        }
        self.log_fight(now_ms, "defeat", attacker, &target_name, 0);
        self.skills.forget_target(guid);
        if self.shared_sender.is_none() && death == acts::Death::Die {
            // 35/3 queues fall and rest immediately, then waits before fading
            // (0096b520). Explicit KO instead drops the boss bar at once.
            let delay = if keep_body { 10_000 } else { self.rules.death_delay(field_index.is_some()) };
            self.enemy_death_packets(guid, delay, &mut out.replies);
        }
        // A farewell keeps the empty strip, not a second copy of the body.
        if boss && !keep_body && !self.fight_run().is_some_and(|run| {
            run.slot_of(guid).is_some_and(|i| run.def.objectives.iter().any(|goal| {
                goal.delay_ms > 0 && goal.target.actor.as_ref() == Some(&run.def.roster[i].key)
            }))
        }) {
            out.replies.push(boss_display(guid, false));
        }
        // T256: the shared field also credits the killer's own quests.
        self.record_kill(definition, guid, boss, false, out);
        self.arena.forget(guid);
        // A director run owns its goals and its win; without one the single legacy goal runs.
        let directed = self.run_kill(guid, now_ms, out);
        if let Some(i) = field_index {
            self.field_sim.moving.remove(&guid);
            self.field_sim.attacks.remove(&guid);
            let f = &mut self.field_sim.enemies[i];
            f.respawn_at = Some(now_ms.saturating_add(f.respawn_ms));
        } else if let (Some(active), Some(d)) = (&self.state.active, self.dungeon()) {
            let (count, goal) = goal_progress(d, active);
            if !directed && !d.completion_only {
                out.replies.extend(card::goal_counted(d.objective_id, count));
            }
            if !directed && count >= goal && !self.next_round(now_ms) {
                self.win_run(now_ms, out);
            }
        } else if !self.world_stage_fighting() && !self.field_combat {
            out.replies.extend([
                rules(false),
                combat_flag(132, 0, 0, false),
                combat_flag(133, 0, 0, false),
            ]);
        }
        let hitters = self.field_sim.kills.hits.remove(&guid).unwrap_or_default();
        // A won encounter is over: its zone is about to close, nothing to pick up.
        if self
            .state
            .active
            .as_ref()
            .is_none_or(|a| a.phase == EncounterPhase::Fighting)
        {
            let reward =
                field_index.and_then(|_| self.field_rewards.reward_for(definition, level));
            let engaged = field_index.and_then(|i| self.field_sim.enemies[i].target);
            self.pace_heal_drop(guid, killed_at, now_ms, out);
            self.credit_field_kill(
                drop_table.as_deref(),
                reward,
                definition,
                guid,
                killed_at,
                now_ms,
                hitters,
                engaged,
                out,
            );
        }
    }
}
