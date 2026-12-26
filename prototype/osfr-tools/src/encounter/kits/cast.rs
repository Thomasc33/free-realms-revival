//! The engine side of a kit cast: refusals, the strike applied through the engine's own hit
//! path, energy, traits, helpers, and the facts quests read.
use super::status::ME;
use super::*;
use crate::abilities::{build_energy, build_failure};

/// The passive part of the job's traits at its level, folded into the damage, mitigation and
/// crit of `SkillEffects`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::encounter) struct Passives {
    pub dealt: f32,
    pub taken: f32,
    pub crit: u32,
    pub crit_damage: f32,
    pub energy_per_tick: i32,
    pub health: f32,
    pub regen: f32,
    pub speed: f32,
    pub dodge: u32,
}

impl Default for Passives {
    fn default() -> Self {
        Self {
            dealt: 1.0,
            taken: 1.0,
            crit: 0,
            crit_damage: 0.0,
            energy_per_tick: 0,
            health: 1.0,
            regen: 1.0,
            speed: 1.0,
            dodge: 0,
        }
    }
}

/// Summoned allies (Nurse!, Shadow Army): until the brain's summon can place real actors they
/// are strikes on the nearest enemy, each helper once per `every_ms`.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::encounter) struct Helpers {
    pub until: u64,
    pub next: u64,
    pub every_ms: u64,
    pub damage: u32,
    pub count: u8,
    pub ability: i32,
}

/// Helpers reach this far from the player (R).
const HELPER_REACH: f32 = 15.0;
/// Key of the damage over time a status adds to hits, apart from any ability's own.
const ON_HIT_DOT: i32 = -7001;

impl EncounterEngine {
    fn refusal(id: i32) -> EncounterOutcome {
        EncounterOutcome {
            replies: vec![build_failure(id)],
            ..Default::default()
        }
    }

    /// Whether the kits decide `profile`'s casts (the table is loaded and knows the job).
    pub(in crate::encounter) fn kit_applies(&self, profile: i32) -> bool {
        match (&self.skills.kit.table, u32::try_from(profile)) {
            (Some(table), Ok(profile)) => table.supports(profile),
            _ => false,
        }
    }

    /// The kit and damage tier `profile` casts with right now.
    pub fn kit_of(&self, profile: i32) -> Option<(Kit, u8)> {
        let table = self.skills.kit.table.as_ref()?;
        let job = u32::try_from(profile).ok()?;
        let none = WeaponFacts::default();
        let weapon = self.kit_state.weapons.get(&profile).unwrap_or(&none);
        let level = self.job_level.clamp(1, 20) as u8;
        Some((table.kit_for(job, weapon)?.clone(), table.tier(job, level, weapon)))
    }

    pub(crate) fn run_speed_factor(&self) -> f32 {
        self.skills.kit.passive.speed
    }

    pub(in crate::encounter) fn refresh_passives(&mut self) {
        let mut passive = Passives::default();
        let mut threat = 0;
        if let (Some(table), Ok(job)) = (&self.skills.kit.table, u32::try_from(self.player_profile)) {
            let level = self.job_level.clamp(1, 20) as u8;
            for p in table.traits(job, level).filter_map(|t| t.passive.as_ref()) {
                passive.dealt *= p.dealt.unwrap_or(1.0);
                passive.taken *= p.taken.unwrap_or(1.0);
                passive.crit += p.crit;
                passive.crit_damage += p.crit_damage;
                passive.energy_per_tick += p.energy_per_tick;
                passive.health *= p.health.unwrap_or(1.0);
                passive.regen *= p.regen.unwrap_or(1.0);
                passive.speed *= p.speed.unwrap_or(1.0);
                passive.dodge = (passive.dodge + p.dodge).min(100);
            }
            let tier = usize::from(table::tier_of_level(level)) - 1;
            threat = (table.plain_basic[tier] as f32 * table.rider_defaults.taunt_threat_basics) as u32;
        }
        self.skills.kit.passive = passive;
        self.skills.kit.taunt_threat = threat;
    }

    /// One roll in 0..1 on the engine's own generator (the one crits use).
    pub(super) fn kit_roll(&mut self) -> f32 {
        self.crit_seed = self
            .crit_seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.crit_seed >> 40) & 0xFF_FFFF) as f32 / (1u32 << 24) as f32
    }

    fn enemy_bodies(&self) -> Vec<Body> {
        self.living_enemies()
            .into_iter()
            .filter_map(|(guid, position)| {
                let (actor, state) = self.enemy(guid)?;
                Some(Body {
                    guid,
                    kind: u32::try_from(actor.definition_id).unwrap_or(0),
                    position,
                    health: state.health,
                    max_health: actor.max_health,
                })
            })
            .collect()
    }

    /// One hit of a kit ability, trait or helper through the engine's hit path (shield,
    /// defeat, rewards, win), with the target's own crit vulnerability counted.
    pub(super) fn kit_hit(
        &mut self,
        guid: u64,
        damage: (u32, u32),
        crit_bonus: u32,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> io::Result<bool> {
        let Some(at) = self.enemy(guid).filter(|(_, s)| s.health > 0).map(|(_, s)| s.position) else {
            return Ok(false);
        };
        self.skills.kit.crit_against = self.skills.kit.book.crit_against(guid).saturating_add(crit_bonus);
        let hit = self.strike_landed(guid, at, f32::MAX, damage, now_ms, false);
        self.skills.kit.crit_against = 0;
        let (result, landed) = hit?;
        skills::merge_skill_outcome(out, result);
        Ok(landed)
    }

    pub(super) fn kit_heal_self(&mut self, amount: u32, now_ms: u64, out: &mut EncounterOutcome) {
        if self.state.player_health == 0 || amount == 0 {
            return;
        }
        let before = self.state.player_health;
        self.state.player_health = before.saturating_add(amount).min(self.max_health);
        let healed = self.state.player_health - before;
        self.log_fight(now_ms, "heal", "you", "you", i64::from(healed));
        let me = self.me();
        out.replies.push(wire::hitpoints(
            me,
            me,
            true,
            self.max_health as i32,
            self.state.player_health as i32,
            healed as i32,
            false,
        ));
        out.replies.push(player_hp(self.state.player_health, self.max_health));
        out.changed = true;
    }

    fn kit_energy(&mut self, delta: i32, out: &mut EncounterOutcome) {
        let max = self.energy_max();
        let energy = (self.energy + delta).clamp(0, max);
        if energy != self.energy {
            self.energy = energy;
            out.replies.push(build_energy(energy, max));
        }
    }

    /// A captured launch already contains the animation and composites. Never replay
    /// another tier's packet or repeat the primary in a multi-target capture.
    fn kit_launch(&self, id: i32, name: &str, targets: &[&Body]) -> Option<Vec<u8>> {
        let launches = &self.wire_state.data.launches;
        let matches = |t: &wire::templates::Template| {
            t.ability == id && t.targets as usize == targets.len() && t.target_at.len() == targets.len()
        };
        let template = if name.is_empty() {
            launches.values().find(|t| matches(t))?
        } else {
            launches.get(name).filter(|t| matches(t))?
        };
        let me = self.me();
        let mut launch = template.patched(me, targets.first().map_or(me, |b| b.guid));
        for (&offset, body) in template.target_at.iter().zip(targets).skip(1) {
            launch.get_mut(offset..offset + 8)?.copy_from_slice(&body.guid.to_le_bytes());
        }
        Some(launch)
    }

    /// A press of bar 1 slot `slot` through the weapon kits, for callers that hold no bar
    /// row (tools, the simulator, tests). Refused with 286 when the kits are not live for the job.
    pub fn cast_slot(
        &mut self,
        slot: u8,
        target: u64,
        position: [f32; 3],
        profile: i32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        if !self.kit_applies(profile) {
            return Ok(Self::refusal(286));
        }
        self.kit_cast(slot, target, position, profile, now_ms)
    }

    /// A press of bar 1 slot `slot` on `target` (zero or the player's own guid lets the
    /// server pick). Slot 0 fails silently, as the live server did; the
    /// others answer with the client's failure strings.
    pub(in crate::encounter) fn kit_cast(
        &mut self,
        slot: u8,
        target: u64,
        position: [f32; 3],
        profile: i32,
        now_ms: u64,
    ) -> io::Result<EncounterOutcome> {
        if !valid_position(position) {
            return Err(invalid("invalid kit cast position"));
        }
        let refuse = |id: i32| -> io::Result<EncounterOutcome> {
            Ok(if slot == 0 { EncounterOutcome::default() } else { Self::refusal(id) })
        };
        // Outfits survive job changes. A stale request must not use another
        // outfit with the active job's level, energy and traits.
        if self.player_profile != 0 && profile != self.player_profile {
            return refuse(286);
        }
        let Some((kit, tier)) = self.kit_of(profile) else {
            return refuse(286);
        };
        let Some(ability) = kit.slot(slot).cloned() else {
            return refuse(286);
        };
        let level = self.job_level.clamp(1, 20) as u8;
        let locked = ability.kind == Kind::Third
            && self.skills.kit.table.as_ref().is_some_and(|t| level < t.slots.third_min_level);
        if locked
            || self.state.player_health == 0
            || self.state.active.as_ref().is_some_and(|a| a.phase != EncounterPhase::Fighting)
        {
            return refuse(286);
        }
        self.skills.expire(now_ms);
        let book = &self.skills.kit.book;
        if book.blocked(ME, "act", now_ms) || book.blocked(ME, "cast", now_ms) {
            return refuse(286);
        }
        if ability.kind == Kind::Basic {
            // One basic per recast: the live server let one through and dropped the rest.
            if self
                .last_attack
                .is_some_and(|last| now_ms.saturating_sub(last) < u64::from(ability.recast_ms))
            {
                return Ok(EncounterOutcome::default());
            }
        } else if self
            .ability_ready
            .get(&ability.ability_id)
            .is_some_and(|ready| now_ms < *ready)
        {
            return refuse(287);
        }
        let me = self.me();
        let enemies = self.enemy_bodies();
        let selected = if target == me {
            // A click can select beyond the interaction menu's shorter range.
            // Never let an old focus steal a new swing after the player moves away.
            self.skills.kit.focus.filter(|&guid| enemies.iter().any(|b| {
                b.guid == guid && b.health > 0
                    && super::flat(position, b.position) <= ability.range + self.target_radius(guid)
            }))
        } else {
            enemies.iter().any(|b| b.guid == target).then_some(target)
        };
        // A named target that is not a live enemy here is a forged or stale GUID: nothing
        // happens, as in `shared_job_ability`. Only the client's own "no target" (0) lets the
        // kit pick one (lead 2026-11-10, playtest_first_hour).
        // PB2: a group heal aimed at another player is the Medic's ally targeting: it casts as
        // if untargeted, and the group heal reaches the members (the host's `heal_group`).
        let ally_heal = ability.heal.is_some_and(|(whole, _)| whole);
        if target != 0 && target != me && selected.is_none() && !ally_heal {
            return Ok(EncounterOutcome::default());
        }
        let allies = [Body {
            guid: me,
            kind: 0,
            position,
            health: self.state.player_health,
            max_health: self.max_health,
        }];
        let caster = Caster {
            guid: me,
            position,
            heading: [0.0; 3],
            profile: u32::try_from(profile).unwrap_or(0),
            level,
            tier,
            energy: self.energy,
            now_ms,
        };
        // A shielded summoner is the last choice: put the unshielded in reach first.
        let open: Vec<Body> = enemies.iter().filter(|b| !self.shielded(b.guid)).cloned().collect();
        let cast = |enemies| {
            let targets = Targets { selected, enemies, allies: &allies };
            resolve_with_radius(&kit, slot, &caster, &targets, |guid| self.target_radius(guid))
        };
        let strike = match cast(&open) {
            Err(288) if open.len() < enemies.len() => cast(&enemies),
            other => other,
        };
        let (strike, targets) = match strike {
            Ok(resolved) => resolved,
            // The chosen enemy stands, only too far away: 288 would say "You need to choose a
            // target!", so answer with the line the Attack menu uses.
            Err(288) if slot != 0 && selected.is_some() => {
                return Ok(EncounterOutcome {
                    feedback: Some("Move closer to attack.".into()),
                    ..Default::default()
                });
            }
            Err(id) => return refuse(id),
        };
        let lesson = !targets.is_empty() && self.paddles_lesson();
        if lesson && (strike.ability_id != skills::KIT_PADDLES
            || !self.hits_all_volunteers(profile, targets.iter().map(|body| body.guid)))
        {
            return refuse(288);
        }
        self.skills.kit.position = Some(position);
        let mut out = EncounterOutcome::default();
        // The primary target's kind for a `use_ability` step, read before any hit lands: a
        // lethal blow on the last enemy ends the run and the actor no longer resolves.
        let on_kind = targets.first()
            .filter(|body| body.kind != 0 && !self.shielded(body.guid))
            .map(|body| body.kind);
        // A taunt counts even without direct damage. Casting only the self buffs
        // (no enemy in the circle) has no target and is not a training use.
        // The learned 62003 is an alias of this kit only for the three-way
        // demonstration. A normal Shock Paddles cast still reports just 62559.
        for id in strike.credit_ids.iter().copied().chain(lesson.then_some(skills::SHOCK_PADDLES)) {
            if id == strike.ability_id || on_kind.is_some() {
                out.abilities_used.push((id, on_kind));
                out.facts.push(FightFact::Used { ability: id, on_kind });
            }
        }
        if !strike.hits.is_empty() || !strike.dots.is_empty() {
            if self.active() && !self.armed {
                self.armed = true;
                self.last_tick = Some(now_ms);
            }
        }
        if ability.kind == Kind::Basic {
            self.last_attack = Some(now_ms);
        }
        // 36/3 names the same definition as the equipped bar. The caster occupies
        // both GUIDs on a player cast; the actual victims belong to 36/4 and 32/7.
        let wire_id = ability.wire_id(tier);
        out.replies.push(wire::cast(me, me, wire_id));
        // What each 32/7 shows on its victim: `None` picks the captured flash. An impact that
        // the launch or the ability already shows on every victim is not doubled (0 shows none).
        let mut impact = None;
        let launch = if ability.projectile_effect > 0 {
            self.wire_state.data.projectile(
                &strike.wire, me, targets.iter().map(|b| b.guid), strike.animation,
                ability.projectile_effect, ability.impact_effect,
            ).map(|(_, packet)| packet)
        } else {
            self.kit_launch(wire_id, &strike.wire, &targets)
        };
        if let Some(launch) = launch {
            if wire::templates::launch_impact(&launch) > 0 {
                impact = Some(0);
            }
            out.replies.push(launch);
        } else {
            let swing = if strike.animation > 0 { strike.animation } else { 1099 };
            out.replies.push(animation(me, swing, false));
            if ability.caster_effect > 0 {
                out.replies.push(composite_effect(me, ability.caster_effect, position));
            }
            if ability.impact_effect > 0 {
                impact = Some(0);
                for body in &targets {
                    out.replies.push(composite_effect(body.guid, ability.impact_effect, body.position));
                }
            }
            if strike.effect > 0 {
                // (R) Anchor a volume once at its origin. Direct and chained
                // impacts follow each victim, including on the 35/35-only hit path.
                match ability.shape {
                    Shape::Own | Shape::Circle { .. } | Shape::Front { .. } => {
                        out.replies.push(composite_effect(me, strike.effect, position));
                    }
                    Shape::AtTarget { .. } => {
                        if let Some(first) = targets.first() {
                            out.replies.push(composite_effect(first.guid, strike.effect, first.position));
                        }
                    }
                    // The hit packet has no lifetime for its effect: an endless one goes on its
                    // own, attached to the victim (zero position).
                    Shape::Single | Shape::Chain { .. } if is_endless(strike.effect) => {
                        for body in targets {
                            out.replies.push(composite_effect(body.guid, strike.effect, [0.0; 3]));
                        }
                    }
                    Shape::Single | Shape::Chain { .. } if !self.rules.player_hit_wire && !strike.hits.is_empty() => {
                        impact = Some(strike.effect);
                    }
                    Shape::Single | Shape::Chain { .. } => {
                        for body in targets {
                            out.replies.push(composite_effect(body.guid, strike.effect, body.position));
                        }
                    }
                }
            }
        }
        let crits = self.skills.kit.crits;
        self.kit_state.cast = Some(Cast { ability: strike.ability_id, effect: impact });
        let flat_add = {
            let add = self.skills.kit.book.dealt_add_power5(ME, now_ms);
            let ladder = self.skills.kit.table.as_ref().map_or([0; 5], |t| t.plain_basic);
            let tier = usize::from(tier.clamp(1, 5)) - 1;
            (f64::from(add) * f64::from(ladder[tier]) / f64::from(ladder[4].max(1))).round() as u32
        };
        let mut landed = Vec::new();
        let applied = (|| -> io::Result<()> {
            for &(guid, damage) in &strike.hits {
                if self.kit_hit(guid, (damage, flat_add), ability.crit_bonus, now_ms, &mut out)?
                    && !landed.contains(&guid)
                {
                    landed.push(guid);
                }
            }
            for (guid, status, damage) in &strike.conditional {
                if self.skills.kit.book.has(*guid, status, now_ms)
                    && self.kit_hit(*guid, (*damage, 0), ability.crit_bonus, now_ms, &mut out)?
                    && !landed.contains(guid)
                {
                    landed.push(*guid);
                }
            }
            Ok(())
        })();
        self.kit_state.cast = None;
        applied?;
        if ability.heal_pct > 0 && !landed.is_empty() {
            self.kit_heal_self(self.max_health.saturating_mul(ability.heal_pct) / 100, now_ms, &mut out);
        }
        for (guid, status, ms) in &strike.statuses {
            self.apply_status(*guid, status, *ms, now_ms, &mut out);
        }
        for dot in &strike.dots {
            self.apply_dot(
                &[dot.target],
                strike.ability_id,
                dot.damage,
                u64::from(dot.ms),
                u64::from(dot.every_ms),
                now_ms,
            );
            if !dot.status.is_empty() {
                self.apply_status(dot.target, &dot.status, dot.ms, now_ms, &mut out);
            }
        }
        // A status on the caster that adds damage over time to its hits (Poisoned Blades).
        for extra in self.skills.kit.book.on_hit_dots(ME) {
            let ladder = self.skills.kit.table.as_ref().map_or([0; 5], |t| t.plain_basic);
            let index = usize::from(tier.clamp(1, 5)) - 1;
            let damage =
                (f64::from(extra.power5) * f64::from(ladder[index]) / f64::from(ladder[4].max(1))).round() as u32;
            self.apply_dot(&landed, ON_HIT_DOT, damage, u64::from(extra.ms), u64::from(extra.every_ms), now_ms);
            for &guid in &landed {
                if !extra.status.is_empty() {
                    self.apply_status(guid, &extra.status, extra.ms, now_ms, &mut out);
                }
            }
        }
        if let Some(&(_, amount)) = strike.heals.iter().find(|(guid, _)| *guid == me) {
            if let Some(ms) = ability.survival_ms {
                self.skills.kit.survival_heal = now_ms.checked_add(u64::from(ms)).map(|at| (at, amount));
            } else {
                self.kit_heal_self(amount, now_ms, &mut out);
            }
        }
        if strike.group_heal > 0 || ability.buffs.iter().any(|(_, group, _)| *group) {
            out.group_heal = Some(GroupHeal {
                percent: 0,
                kill: (me, now_ms),
                skill: Some(GroupSkill {
                    origin: position,
                    radius: ability.group_radius,
                    cast: Some((ability.clone(), strike.group_heal)),
                }),
            });
        }
        if let Some((count, ms, damage, every_ms)) = strike.summon {
            let every_ms = u64::from(every_ms);
            self.skills.kit.helpers = now_ms.checked_add(every_ms).map(|next| Helpers {
                until: now_ms.saturating_add(u64::from(ms)),
                next,
                every_ms,
                damage,
                count,
                ability: strike.ability_id,
            });
        }
        self.kit_energy(strike.energy_gain - strike.energy_cost, &mut out);
        if strike.energy_cost > 0 {
            // The bar starts to refill one full step later (p12 38/13: 0, then 4 a second on).
            let step = self.skills.kit.table.as_ref().map_or(1000, |t| t.energy.tick_ms);
            self.energy_regen_at = now_ms.saturating_add(step);
        }
        if ability.kind != Kind::Basic {
            self.ability_ready
                .insert(strike.ability_id, now_ms.saturating_add(u64::from(strike.recast_ms)));
        }
        // Pay the ability cost first, then grant each earned proc, including multi-KOs.
        for guid in landed {
            self.item_hit(guid, now_ms, &mut out)?;
            self.fire_traits("hit", Some(guid), now_ms, &mut out)?;
        }
        self.reward_traits(crits, 0, now_ms, &mut out)?;
        out.changed = true;
        Ok(out)
    }

    fn reward_traits(
        &mut self,
        crits: u32,
        kills: usize,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> io::Result<()> {
        for _ in 0..self.skills.kit.crits.wrapping_sub(crits) {
            self.fire_traits("crit", None, now_ms, out)?;
        }
        for index in kills..out.kills.len() {
            self.fire_traits("kill", Some(out.kills[index].guid), now_ms, out)?;
        }
        Ok(())
    }

    /// A helper or delayed damage can also score a critical or knock out an enemy.
    pub(in crate::encounter) fn periodic_hit(
        &mut self,
        guid: u64,
        damage: u32,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> io::Result<()> {
        let (crits, kills) = (self.skills.kit.crits, out.kills.len());
        if self.kit_hit(guid, (damage, 0), 0, now_ms, out)? {
            self.reward_traits(crits, kills, now_ms, out)?;
        }
        Ok(())
    }

    /// Run the job's traits that trigger on `on`. `focus` is the enemy the event is about.
    fn fire_traits(
        &mut self,
        on: &str,
        focus: Option<u64>,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> io::Result<()> {
        let (Some(table), Ok(job)) = (self.skills.kit.table.clone(), u32::try_from(self.player_profile))
        else {
            return Ok(());
        };
        let level = self.job_level.clamp(1, 20) as u8;
        for t in table.traits(job, level).filter(|t| t.on == on) {
            if t.chance < 1.0 && self.kit_roll() >= t.chance {
                continue;
            }
            if t.energy > 0 {
                let targets = t.energy_radius.map_or(1, |radius| {
                    self.skills.kit.position.map_or(0, |at| {
                        self.living_enemies().into_iter()
                            .filter(|(_, pos)| distance(at, *pos) <= radius)
                            .count() as i32
                    })
                });
                self.kit_energy(t.energy.saturating_mul(targets), out);
            }
            if t.heal_pct > 0 {
                let amount = (u64::from(self.max_health) * u64::from(t.heal_pct) / 100) as u32;
                self.kit_heal_self(amount, now_ms, out);
                if t.group && let Some(origin) = self.skills.kit.position {
                    let group = out.group_heal.get_or_insert_with(|| GroupHeal {
                        percent: 0,
                        kill: (self.me(), now_ms),
                        skill: Some(GroupSkill {
                            origin,
                            radius: table.rider_defaults.group_radius,
                            cast: None,
                        }),
                    });
                    group.percent = group.percent.saturating_add(t.heal_pct).min(100);
                }
            }
            let near = |engine: &Self, radius: f32, cap: usize| -> Vec<u64> {
                let Some(at) = engine.skills.kit.position else {
                    return focus.into_iter().collect();
                };
                engine.area_targets(at, radius, cap, focus)
            };
            if let Some(status) = &t.status {
                let targets = match status.to.as_str() {
                    "near" => near(self, 8.0, 8),
                    _ => focus.into_iter().collect(),
                };
                for guid in targets {
                    // A removed victim is not the caster (apply_status's non-enemy fallback).
                    if self.enemy(guid).is_some() {
                        self.apply_status(guid, &status.id, status.ms, now_ms, out);
                    }
                }
            }
            if let Some(strike) = &t.strike {
                let tier = usize::from(table::tier_of_level(level)) - 1;
                let mut damage = table.class(&strike.class).map_or(0, |l| l[tier]) as f32 * strike.factor.unwrap_or(1.0);
                if strike.targets == 1 {
                    if let Some(guid) = focus {
                        self.kit_hit(guid, (damage.round() as u32, 0), 0, now_ms, out)?;
                    }
                } else if let Some(mut origin) = self.skills.kit.position {
                    // Dragon's Boon: random first, then hop to the nearest unstruck opponent.
                    let mut targets = self.living_enemies();
                    for bounce in 0..strike.targets {
                        let first_roll = (bounce == 0).then(|| self.kit_roll());
                        let mut reachable = targets.iter().enumerate()
                            .filter(|(_, (guid, at))| distance(origin, *at) <= strike.radius && !self.shielded(*guid));
                        let next = if let Some(roll) = first_roll {
                            let count = reachable.clone().count();
                            reachable.nth((roll * count as f32) as usize)
                        } else {
                            reachable.min_by(|(_, (_, a)), (_, (_, b))| distance(origin, *a).total_cmp(&distance(origin, *b)))
                        };
                        let Some((index, _)) = next else { break };
                        let (guid, at) = targets.swap_remove(index);
                        self.kit_hit(guid, (damage.round() as u32, 0), 0, now_ms, out)?;
                        origin = at;
                        damage *= strike.falloff.unwrap_or(1.0);
                    }
                }
            }
        }
        Ok(())
    }

    /// A positive, nonlethal enemy hit. The simulation supplies the attacker, not a guessed
    /// nearest actor or a net health change that may include a level change or regeneration.
    pub(in crate::encounter) fn react_to_hit(
        &mut self,
        attacker: u64,
        damage: u32,
        position: [f32; 3],
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> io::Result<()> {
        if damage == 0 || self.state.player_health == 0 || self.god || !self.kits_live() {
            return Ok(());
        }
        let back = self.skills.kit.book.heal_on_damage(ME);
        if back > 0.0 {
            self.kit_heal_self((damage as f32 * back).round() as u32, now_ms, out);
        }
        self.skills.kit.position = Some(position);
        self.item_struck(attacker, now_ms, out);
        self.fire_traits("struck", Some(attacker), now_ms, out)
    }

    /// Each world tick: statuses that ran out and summoned helpers.
    pub(in crate::encounter) fn tick_kits(
        &mut self,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) -> io::Result<()> {
        self.expire_statuses(now_ms, out);
        if !self.kits_live() {
            return Ok(());
        }
        if let Some((at, amount)) = self.skills.kit.survival_heal && now_ms >= at {
            self.skills.kit.survival_heal = None;
            self.kit_heal_self(amount, now_ms, out);
        }
        let Some(mut helpers) = self.skills.kit.helpers.take() else { return Ok(()) };
        let count = usize::from(helpers.count);
        while helpers.next <= now_ms && helpers.next <= helpers.until {
            if let Some(at) = self.skills.kit.position {
                let targets = self.area_targets(at, HELPER_REACH, count, None);
                // Spread over enemies in reach, doubling up when there are few.
                for &guid in targets.iter().cycle().take(count) {
                    self.kit_state.cast = Some(Cast { ability: helpers.ability, effect: None });
                    let result = self.periodic_hit(guid, helpers.damage, now_ms, out);
                    self.kit_state.cast = None;
                    result?;
                }
            }
            // As with DoTs, a saturated deadline must not repeat the last hit forever.
            let Some(next) = helpers.next.checked_add(helpers.every_ms) else { return Ok(()) };
            helpers.next = next;
        }
        if helpers.next <= helpers.until && self.state.player_health > 0 {
            self.skills.kit.helpers = Some(helpers);
        }
        Ok(())
    }
}
