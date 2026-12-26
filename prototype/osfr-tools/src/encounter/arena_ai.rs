//! One battle run's enemy simulation: each enemy's brain memory, attack clocks, walk set and
//! attacks in flight, and the solo and the shared enemy tick. Split from `arena.rs` by the
//! combat seam so the brain (P3) and the run lifecycle (P5, `arena.rs`) never share a file.
//!
//! Every 250 ms decision goes through `brain::step`. The tick moves and swings by the stance
//! the brain holds; everything else the brain decides is applied by `acts.rs`.
use super::brain::{Act, Attack, AttackKind, Memory, Move, Rider, TargetRule, View};
use super::*;
use crate::abilities::effect_packets::encode_delayed_composite_effect;

// Separate from the actor's persistent overhead marker and director casts.
const WINDUP_TAG: i32 = 6;

/// (R) The one arena-simulation value. The engine owns exactly one `ArenaSim`;
/// a group's shared run (`SharedArena`) copies its own into the acting member's
/// engine for one action and copies it back (`enter_arena`, `leave_arena`).
/// Never add a second engine field that would have to be copied separately.
///
/// Runtime clocks only: none of it is saved (`ActiveEncounter` still holds the
/// enemies and phase), so every load, begin and `reset_session` starts it
/// empty. Keys are arena enemy GUIDs, and the opening stage's `world_enemies`
/// share the same tick loop and so the same maps. Field enemy GUIDs never
/// appear here: the encounter, field-enemy and field-battle loaders refuse an
/// actor GUID that another set already uses (`arena_and_field_guids_are_disjoint`).
#[derive(Clone, Default)]
pub(super) struct ArenaSim {
    /// Most recently revealed retained boss, shared with late arrivals.
    pub(super) lead_boss: Option<u64>,
    /// Enemy GUID to its last attack time.
    pub(super) attacks: BTreeMap<u64, u64>,
    /// Hits awaiting each victim's own engine, not the party's simulation driver.
    pub(super) incoming: Vec<IncomingHit>,
    /// Positions of rescued pets in this arena, with at most one pending damage total per owner.
    pub(super) rescued: Vec<director::grexan::Exposure>,
    /// Per victim, when each occupied attack slot is available again.
    pub(super) swing_slots: BTreeMap<u64, Vec<u64>>,
    /// Enemy GUIDs whose walk animation is active.
    pub(super) moving: BTreeSet<u64>,
    pub(super) jumps: BTreeMap<u64, RailJump>,
    /// Fleeing actors: running or resting, until a time.
    pub(super) kiting: BTreeMap<u64, Kite>,
    /// Shared runs only: enemy GUID to the member who last damaged it (its target).
    pub(super) last_hit: BTreeMap<u64, u64>,
    /// The member whose action holds a shared run's sim; `None` for a solo run (and so for
    /// `ArenaSim::default()` after every `reset_session`, which also detaches a member).
    pub(super) acting: Option<u64>,
    /// Members in the shared run during this action, a knocked-out one included.
    pub(super) party: usize,
    /// What each enemy's brain remembers.
    pub(super) brains: BTreeMap<u64, Memory>,
    /// Acts the tick's decisions left for the engine (`apply_act`), in order.
    pub(super) decided: Vec<(u64, Act)>,
    /// Signals every brain hears at this tick, and those raised for the next one.
    pub(super) signals: Vec<String>,
    pub(super) raised: Vec<String>,
    /// Attacks with a wind-up or a flight, not landed yet.
    pub(super) landings: Vec<Landing>,
    /// Floor traps have no aggro target. Resolve their occupants at impact, not at warning.
    pub(super) floor: Vec<FloorBurst>,
    /// For moving hazards, remember each victim only until the next descent.
    pub(super) rolling_hits: BTreeMap<u64, BTreeSet<u64>>,
    /// Recovery starts after three uninterrupted seconds outside combat.
    pub(super) recovery_due: BTreeMap<u64, u64>,
    /// Tags a `summon` gave to the helpers it raised.
    pub(super) tagged: BTreeMap<u64, Vec<String>>,
    /// What the `died` rules running right now decided for their enemy (`acts::Death`).
    pub(super) verdict: Option<acts::Death>,
    /// `leave`: (due, enemy).
    pub(super) leaving: Vec<(u64, u64)>,
    /// Where each player was at its last tick (solo: player 1).
    pub(super) seen: BTreeMap<u64, [f32; 3]>,
    /// When each enemy fell, so a `summon` can raise a fallen helper again.
    pub(super) fallen: BTreeMap<u64, u64>,
    /// (R) Generator for special hits and relocation spots.
    pub(super) rolls: u64,
    /// What a paced run spent of its hearts, and its rounds (`pacing.rs`).
    pub(super) pace: super::pacing::PaceRun,
}

/// A committed jump keeps its landing even if the target turns around. Only the
/// client pose rises: hit tests, loot and the saved position stay on the floor.
#[derive(Clone)]
pub(super) struct RailJump {
    from: [f32; 3],
    to: [f32; 3],
    heading: [f32; 3],
    start: u64,
    duration: u64,
    height: f32,
}

fn rail_entry(run: &director::Run, guid: u64) -> Option<[f32; 3]> {
    let def = run.definition();
    let (wave, _) = def.roster[run.slot_of(guid)?].wave?;
    def.waves[wave].rail_entry
}

fn patrol_route<'a>(run: Option<&'a director::Run>, b: &Behaviour) -> Option<&'a [[f32; 3]]> {
    let Move::Route(name) = &b.brain.program.stance.movement else { return None };
    let path = run?.definition().points.get(name)?;
    (path.len() >= 2).then_some(path)
}

// An authored patrol can start halfway down a tunnel. Start on the nearest leg, not
// at the first point across the bend. The same rule resumes from a saved position.
fn patrol_step(memory: &mut Memory, path: &[[f32; 3]], at: &mut [f32; 3], mut step: f32) -> ([f32; 3], f32) {
    let last = path.len() - 1;
    let mut i = memory.patrol_leg.filter(|&i| i <= last).unwrap_or_else(|| {
        (0..=last).min_by(|&a, &b| distance(*at, path[a]).total_cmp(&distance(*at, path[b]))).unwrap()
    });
    // Carry unspent distance through a bend, emitting only the final movement packet.
    // Bound the work even on a loop made entirely of repeated points.
    for _ in 0..2 * last {
        let gap = distance(*at, path[i]);
        if gap >= step { break; }
        step -= gap;
        *at = path[i];
        // An explicitly closed circuit keeps its direction; a trail retraces its steps.
        if i == last && path[0] == path[last] {
            i = 1;
        } else {
            if i == 0 || i == last { memory.returning_home = i == last; }
            if memory.returning_home { i -= 1; } else { i += 1; }
        }
    }
    memory.patrol_leg = Some(i);
    (path[i], step)
}

// Chase only on authored floors. Never extend the limit from a moving enemy's height.
fn on_chase_floor(run: Option<&director::Run>, actor: &Actor, route: Option<&[[f32; 3]]>, y: f32) -> bool {
    (actor.position[1] - y).abs() <= MAX_SNAP
        || run.and_then(|r| rail_entry(r, actor.guid)).is_some_and(|p| (p[1] - y).abs() <= MAX_SNAP)
        || route.is_some_and(|path| path.iter().any(|p| (p[1] - y).abs() <= MAX_SNAP))
}

impl director::fight::JumpRail {
    fn side(&self, p: [f32; 3]) -> f32 {
        (p[2] - self.from[2]) * (self.to[0] - self.from[0])
            - (p[0] - self.from[0]) * (self.to[2] - self.from[2])
    }

    // A melee slot across the rail sends a wolf straight back over after landing.
    // Keep space for its muzzle as well as the post when the target hugs the fence.
    fn allows_slot(&self, target: [f32; 3], slot: [f32; 3]) -> bool {
        let (rx, rz) = (self.to[0] - self.from[0], self.to[2] - self.from[2]);
        let (x, z) = (slot[0] - self.from[0], slot[2] - self.from[2]);
        let length_sq = rx * rx + rz * rz;
        let along = (target[0] - self.from[0]) * rx + (target[2] - self.from[2]) * rz;
        if !(0.0..=length_sq).contains(&along) && !(0.0..=length_sq).contains(&(x * rx + z * rz)) {
            return true;
        }
        let side = z * rx - x * rz;
        let player = self.side(target);
        side * player >= 0. && side * side >= length_sq * (self.span * 0.25).powi(2)
    }
}

impl RailJump {
    fn crossing(
        rail: &director::fight::JumpRail,
        from: [f32; 3],
        goal: [f32; 3],
        step: f32,
        speed: f32,
        now: u64,
    ) -> Option<Self> {
        let [dx, _, dz] = facing(from, goal)?;
        let (rx, rz) = (rail.to[0] - rail.from[0], rail.to[2] - rail.from[2]);
        let (x, z) = (rail.from[0] - from[0], rail.from[2] - from[2]);
        let det = dx * rz - dz * rx;
        if det.abs() < 0.001 || speed < 0.1 {
            return None;
        }
        // Intersect the chase ray and the finite rail. Do not jump beside an
        // endpoint or when chasing someone on the same side of the fence.
        let along = (x * dz - z * dx) / det;
        let ahead = (x * rz - z * rx) / det;
        let half = rail.span * 0.5;
        if !(0.0..=1.0).contains(&along) || ahead <= 0.0 || horizontal_distance(from, goal) <= ahead {
            return None;
        }
        // A glancing chase can cross the rail with the wolf's paws still on it.
        // Turn into the jump (at most 30° off the normal), not along the rail.
        let length = rx.hypot(rz);
        let normal = det.abs() / length;
        const COS_30: f32 = 0.866_025_4;
        let (dx, dz, ahead) = if normal < COS_30 {
            let n = COS_30 * det.signum();
            let tangent = 0.5 * (dx * rx + dz * rz).signum();
            ((n * rz + tangent * rx) / length, (tangent * rz - n * rx) / length,
                ahead * normal / n.abs())
        } else {
            (dx, dz, ahead)
        };
        if ahead > half + step { return None; }
        // Clip the last approach step to the launch line. Waiting for the next
        // tick can eat 1.675 m of run-up at 6.7 m/s before the wolf even lifts.
        let approach = (ahead - half).max(0.);
        let travel = ahead + half;
        let floor = rail.from[1] + along * (rail.to[1] - rail.from[1]);
        if (from[1] - floor).abs() > 2. {
            return None;
        }
        Some(Self {
            from: [from[0] + dx * approach, from[1], from[2] + dz * approach],
            to: [from[0] + dx * travel, floor, from[2] + dz * travel],
            heading: [dx, 0., dz],
            start: now,
            duration: (1000. * (travel - approach) / speed).clamp(250., 1500.) as u64,
            height: rail.height,
        })
    }

    fn pose(&self, ground: [f32; 3], t: f32) -> [f32; 3] {
        [ground[0], ground[1] + 4. * self.height * t * (1. - t), ground[2]]
    }

    // The rail is solid at walking height. Sweep the run-up on foot, then the
    // actual jump arc. Eight chords underestimate lift by at most height / 64.
    fn clear(&self, ground: &Ground, approach: [f32; 3]) -> bool {
        let Some((terrain, zone)) = &ground.0 else { return true };
        if !clear_segment(ground, approach, self.from) { return false; }
        let mut prev = self.from;
        for i in 1..=8 {
            let t = i as f32 / 8.;
            let next = self.pose(self.baseline(t), t);
            if terrain.obstacles().segment_blocked(*zone, prev, next, 0.05, 1.8 + self.height / 64.) {
                return false;
            }
            prev = next;
        }
        true
    }

    fn baseline(&self, t: f32) -> [f32; 3] {
        std::array::from_fn(|j| self.from[j] + t * (self.to[j] - self.from[j]))
    }

    fn launch(&self, state: &mut EnemyState, zone: u32, out: &mut EncounterOutcome) {
        // Native 0096d370 applies each positive queue entry as a new lift.
        // Supply the initial derivative once; subsequent poses must not relaunch it.
        let rise = self.to[1] - self.from[1] + 4. * self.height;
        state.position = self.from;
        out.replies.push(animation(state.guid, 103, false)); // loc_jump
        out.replies.push(crate::jump_relay::relay(
            state.guid,
            &crate::movement::MovementState::new(zone, self.from, self.heading),
            crate::jump_relay::JumpImpulse {
                state: 4,
                unknown: 0,
                vertical_velocity: rise * 1000. / self.duration as f32,
            },
        ));
        out.changed = true;
    }

    fn advance(&self, state: &mut EnemyState, now: u64, out: &mut EncounterOutcome) -> bool {
        let t = (now.saturating_sub(self.start) as f32 / self.duration as f32).min(1.);
        state.position = self.baseline(t);
        let at = self.pose(state.position, t);
        // 0090de90 treats bit 0 as zero speed. Keep the launch moving until
        // touchdown; 0092e860 sets bit 1 when vertical velocity turns negative.
        let vertical = self.to[1] - self.from[1] + 4. * self.height * (1. - 2. * t);
        let motion = if t >= 1. { 1 } else if vertical < 0. { 2 } else { 0 };
        out.replies.push(wire::movement_state(state.guid, at, self.heading, motion));
        out.changed = true;
        t >= 1.
    }
}

#[derive(Clone)]
pub(super) struct IncomingHit {
    pub(super) victim: u64,
    pub(super) attacker: u64,
    pub(super) damage: u32,
    pub(super) riders: Vec<Rider>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Kite {
    Run(u64),
    Rest(u64),
}

#[derive(Clone)]
pub(super) struct FloorBurst {
    due: u64,
    expires: Option<u64>,
    guid: u64,
    point: [f32; 3],
    attack: Attack,
    base: u32,
}

/// An attack on its way: it lands at `due` on `target` if that player is then in its area.
#[derive(Clone, Debug)]
pub(super) struct Landing {
    pub(super) due: u64,
    pub(super) guid: u64,
    pub(super) target: u64,
    pub(super) point: [f32; 3],
    pub(super) attack: Attack,
    /// The attacker's normal hit.
    pub(super) base: u32,
}

/// What one arena tick reads from the engine; the sim itself is `&mut`.
pub(super) struct ArenaTick<'a> {
    run: Option<&'a director::Run>,
    pub(super) position: [f32; 3],
    /// The character these enemies fight, including in a solo instance.
    pub(super) target: u64,
    /// Standing members for proximity rules; empty in a solo instance.
    party: &'a [FieldParticipant],
    pub(super) ground: &'a Ground,
    pub(super) behaviours: &'a BTreeMap<u64, Behaviour>,
    pub(super) skills: &'a SkillEffects,
    pub(super) wire: &'a wire::WireData,
    pub(super) mitigation: f32,
    pub(super) absorb: u32,
    pub(super) dodge: u32,
    pub(super) player_health: u32,
    pub(super) max_health: u32,
    pub(super) now_ms: u64,
    pub(super) elapsed: u64,
    /// Living, woken actors per tag, over the whole roster.
    pub(super) tags_alive: &'a BTreeMap<String, u32>,
    /// A paced fight's cap on enemies swinging at this player at once (`pacing.rs`).
    pub(super) max_attackers: Option<u32>,
    /// A paced fight's floor on the time between one enemy's swings (0: none).
    pub(super) attack_ms: u64,
    /// A paced fight (one entered from the overworld) has no notice radius: as captured in the
    /// Frostfang Growlers battle (p12), every enemy goes for the player from wherever it spawned
    /// (owner, rc-0137: the hooligans "don't all come at the player").
    pub(super) battle: bool,
    /// The run is a dungeon (`Kind::Dungeon`): its standing guards wait for `Behaviour::notice`.
    /// The open-world stages (the opening's wolves) keep the chase limit.
    pub(super) dungeon: bool,
    /// The player stood up from a knockout moments ago: nothing swings at them or lands on
    /// them yet (`combat_rules.json` `revive.fight_grace_ms`, owner 2026-11-13).
    pub(super) guarded: bool,
}

/// Health as the whole percent the rules compare (the old summon ladder's arithmetic).
pub(super) fn health_pct(health: u32, max_health: u32) -> u32 {
    (u64::from(health) * 100 / u64::from(max_health.max(1))) as u32
}

/// The tags of enemy `guid`: its behaviour's and those a summon gave it.
pub(super) fn tags_of<'a>(
    guid: u64,
    behaviours: &'a BTreeMap<u64, Behaviour>,
    tagged: &'a BTreeMap<u64, Vec<String>>,
) -> impl Iterator<Item = &'a String> {
    let own = behaviours.get(&guid).map(|b| b.brain.tags.as_slice());
    let given = tagged.get(&guid).map(Vec::as_slice);
    own.unwrap_or_default()
        .iter()
        .chain(given.unwrap_or_default())
}

/// Living, woken actors per tag: `states` is the whole roster.
pub(super) fn tags_alive(
    states: &[EnemyState],
    behaviours: &BTreeMap<u64, Behaviour>,
    tagged: &BTreeMap<u64, Vec<String>>,
) -> BTreeMap<String, u32> {
    let mut alive = BTreeMap::new();
    for s in states.iter().filter(|s| s.health > 0 && !s.dormant) {
        let tags: BTreeSet<&String> = tags_of(s.guid, behaviours, tagged).collect();
        for tag in tags {
            *alive.entry(tag.clone()).or_default() += 1;
        }
    }
    alive
}

impl ArenaSim {
    pub(super) fn warn_floor(
        &mut self,
        guid: u64,
        point: [f32; 3],
        base: u32,
        attack: &Attack,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        if attack.kind != AttackKind::Burst || attack.at_target() || self.floor.len() >= 256 {
            return;
        }
        // Kills and clicks also advance the director, without sampling current occupants.
        // Never apply missed instant pulses to someone who just walked into the area.
        if attack.windup_ms == 0 && attack.travel_ms == 0
            && self.floor.iter().any(|b| b.guid == guid && b.attack == *attack)
        {
            return;
        }
        if attack.projectile_effect != 0 {
            let start = |effect: i32, at: [f32; 3], delay: u32| match delay {
                0 => composite_effect(guid, effect, at),
                _ => encode_delayed_composite_effect(guid, effect, at, delay),
            };
            let edge = super::field::field_realm::edge_spots(attack, point);
            let wait = u32::try_from(attack.windup_ms + attack.travel_ms).unwrap_or(0).max(1);
            let every = if attack.warning_every_ms == 0 { wait } else { attack.warning_every_ms };
            for delay in (0..wait).step_by(every as usize) {
                out.replies.push(start(attack.projectile_effect, point, delay));
                out.replies.extend(edge.iter().map(|at| start(attack.edge_effect, *at, delay)));
            }
        }
        self.floor.push(FloorBurst {
            expires: None,
            due: now_ms.saturating_add(attack.windup_ms + attack.travel_ms),
            guid, point, base, attack: attack.clone(),
        });
    }

    pub(super) fn remove_floor_source(&mut self, guid: u64) {
        self.floor.retain(|b| b.guid != guid);
        self.rolling_hits.remove(&guid);
    }

    pub(super) fn stop_floor(&mut self) {
        self.floor.clear();
        self.rolling_hits.clear();
    }

    fn fire_floor(
        &mut self,
        players: impl Iterator<Item = (u64, [f32; 3])> + Clone,
        now_ms: u64,
        out: &mut EncounterOutcome,
    ) {
        self.floor.retain_mut(|burst| {
            if now_ms < burst.due {
                return true;
            }
            if burst.expires.is_some_and(|end| now_ms >= end) {
                return false;
            }
            let FloorBurst { guid, attack, point, base, .. } = burst;
            // One effect for the room. Use normal hit, guard, mitigation and rider
            // handling for each member still standing in the burst.
            let mut rolling = self.rolling_hits.get_mut(guid);
            let shown = if rolling.is_none() { std::mem::take(&mut attack.land_effect) } else { 0 };
            if shown != 0 {
                out.replies.push(composite_effect(*guid, shown, *point));
            }
            for (target, at) in players.clone() {
                if distance(at, *point) <= attack.radius
                    && rolling.as_deref_mut().is_none_or(|hits| hits.insert(target))
                {
                    self.landings.push(Landing {
                        due: now_ms, guid: *guid, target, point: *point,
                        attack: attack.clone(), base: *base,
                    });
                }
            }
            // Ground that goes on hurting shows its burst again with the next pulse.
            if shown != 0 && !crate::endless_effects::is_endless(shown) {
                attack.land_effect = shown;
            }
            // No catch-up damage for time before the current occupants arrived.
            burst.due = now_ms.saturating_add(1000);
            burst.expires.is_some_and(|end| burst.due < end)
        });
    }

    fn cancel_landings(&mut self, cancel: impl Fn(&Landing) -> bool, out: &mut EncounterOutcome) {
        self.landings.retain(|l| {
            if !cancel(l) {
                return true;
            }
            if l.attack.windup_effect.is_some() {
                out.replies.push(wire::detach(l.guid, WINDUP_TAG));
            }
            false
        });
    }

    pub(super) fn interrupt_windups(&mut self, cancel: impl Fn(&Landing) -> bool, out: &mut EncounterOutcome) {
        self.cancel_landings(|l| l.attack.windup_effect.is_some() && cancel(l), out);
    }

    /// A knockout or departure ends this member's retaliation and pending hits.
    /// Leave room hazards, enemy cooldowns and other members' attacks intact.
    pub(super) fn forget_targets(&mut self, gone: impl Fn(u64) -> bool, out: &mut EncounterOutcome) {
        self.last_hit.retain(|_, member| !gone(*member));
        self.seen.retain(|member, _| !gone(*member));
        self.incoming.retain(|hit| !gone(hit.victim));
        self.cancel_landings(|l| gone(l.target), out);
    }

    /// A defeated enemy leaves the walk-away, target and brain books.
    pub(super) fn forget(&mut self, guid: u64) {
        if self.lead_boss == Some(guid) {
            self.lead_boss = None;
        }
        self.kiting.remove(&guid);
        self.last_hit.remove(&guid);
        self.brains.remove(&guid);
        self.jumps.remove(&guid);
        // A fallen actor cannot finish a swing or slam. Already thrown projectiles fly on.
        self.landings.retain(|l| l.guid != guid || l.attack.kind == AttackKind::Lob);
    }

    /// 0 to 1, the same generator as the combat crit rolls.
    pub(super) fn roll(&mut self) -> f32 {
        self.rolls = self
            .rolls
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.rolls >> 40) as f32 / 16_777_216.0
    }

    /// Signals raised since the last tick become the ones every brain hears now.
    pub(super) fn turn_signals(&mut self) {
        self.signals = std::mem::take(&mut self.raised);
    }

    /// Move, chase and swing every standing enemy for one tick; returns the
    /// damage the player takes (the caller applies it).
    pub(super) fn tick_enemies(
        &mut self,
        actors: Vec<Actor>,
        states: &mut [EnemyState],
        t: &ArenaTick,
        bites: &mut Vec<(u64, usize, u32)>,
        out: &mut EncounterOutcome,
    ) -> u32 {
        let (position, now_ms, elapsed) = (t.position, t.now_ms, t.elapsed);
        let mut total_damage = 0_u32;
        self.seen.insert(t.target, position);
        // Attacks that were on their way to this player.
        let (landed, flying): (Vec<_>, Vec<_>) = std::mem::take(&mut self.landings)
            .into_iter()
            .partition(|l| l.due <= now_ms && l.target == t.target);
        self.landings = flying;
        let mut impacts = 0;
        for l in landed {
            if l.attack.windup_effect.is_some() {
                out.replies.push(wire::detach(l.guid, WINDUP_TAG));
            }
            let from = states.iter().find(|s| s.guid == l.guid).map(|s| s.position);
            let within = match l.attack.kind {
                // (R) One metre of grace: the swing was already on its way.
                AttackKind::Melee => {
                    from.is_some_and(|from| distance(position, from) <= l.attack.reach + 1.0
                        && clear_segment(t.ground, from, position))
                }
                _ => distance(position, l.point) <= l.attack.radius,
            };
            if l.attack.land_effect != 0 {
                out.replies
                    .push(composite_effect(l.guid, l.attack.land_effect, l.point));
            }
            if within && !t.guarded && total_damage < t.player_health {
                impacts += 1;
                let centre = if l.attack.kind == AttackKind::Melee { from.unwrap_or(l.point) } else { l.point };
                let dealt = self.land(l.guid, centre, l.attack, l.base, t, total_damage, out);
                total_damage = total_damage.saturating_add(dealt);
            }
        }
        let mut pack = Vec::new();
        let mut hunters = BTreeMap::<usize, Vec<_>>::new();
        let mut turns = Vec::with_capacity(actors.len());
        let rail = t.run.and_then(|r| {
            let place = &r.definition().place;
            Some((place.jump_rail.as_ref()?, place.zone))
        });
        let plain = Behaviour::default();
        for actor in actors {
            let guid = actor.guid;
            let Some(i) = states.iter().position(|s| s.guid == guid) else {
                continue;
            };
            if states[i].health == 0 || states[i].dormant || t.run.is_some_and(|r| r.held_back(guid)) {
                continue;
            }
            // Finish a launch even if the target turns or a stun arrives mid-flight.
            if let Some(jump) = self.jumps.get(&guid) {
                if self.moving.contains(&guid) {
                    if jump.advance(&mut states[i], now_ms, out) {
                        out.replies.push(animation(guid, 105, false)); // loc_land
                        self.jumps.remove(&guid);
                    }
                    continue;
                }
                // A forced move replaced the chase; never pull it back to the old rail.
                self.jumps.remove(&guid);
            }
            // Global.Text 426386–7: Kluggenkrush recovers 1% every three
            // seconds out of combat. Never multiply it by party size or heal a KO.
            if actor.definition_id == 950105 && states[i].health < actor.max_health {
                if distance(position, states[i].position) <= t.behaviours.get(&guid).unwrap_or(&plain).chase_limit {
                    self.recovery_due.remove(&guid);
                } else {
                    let due = self.recovery_due.entry(guid).or_insert(now_ms.saturating_add(3000));
                    if now_ms >= *due {
                        *due = now_ms.saturating_add(3000);
                        let hp = &mut states[i].health;
                        *hp = hp.saturating_add(actor.max_health.div_ceil(100)).min(actor.max_health);
                        out.replies.extend(enemy_health(guid, *hp, actor.max_health));
                    }
                }
            }
            let b = t.behaviours.get(&guid).unwrap_or(&plain);
            let route = patrol_route(t.run, b);
            if t.dungeon && !on_chase_floor(t.run, &actor, route, position[1]) {
                self.stop(guid, out);
                continue;
            }
            if t.skills.stunned(guid, now_ms) {
                continue;
            }
            // Don't turn or chase the player out of a committed swing.
            if self.landings.iter().any(|l| l.guid == guid && l.attack.windup_effect.is_some()) {
                continue;
            }
            // Recover before any movement (including fear) can replace the prone pose.
            let memory = self.brains.entry(guid).or_insert_with(|| Memory::seeded(guid));
            if memory.yielded || now_ms < memory.down_until {
                continue;
            }
            if std::mem::take(&mut memory.prone) {
                out.replies.push(animation(guid, 1, true));
                out.replies.push(animation(guid, 1403, false)); // com_get_up
                continue;
            }
            let rooted = t.skills.rooted(guid, now_ms);
            // Fear still prevents attacks while a separate root prevents fleeing.
            if let Some(from) = t.skills.fleeing_from(guid, now_ms) {
                if rooted {
                    continue;
                }
                let s = &mut states[i];
                let step = b.move_speed * t.skills.kit.book.speed(guid) * elapsed.min(250) as f32 / 1000.0;
                let unit = super::battle_items::away_from(s.position, from, 1.0);
                let away = [unit[0] - s.position[0], 0.0, unit[2] - s.position[2]];
                let raw = super::battle_items::away_from(s.position, from, step);
                let Some(next) = walk_step(t.ground, s.position, raw) else {
                    self.stop(guid, out);
                    continue;
                };
                s.position = next;
                out.replies.push(movement(guid, next, away));
                if self.moving.insert(guid) {
                    out.replies.push(animation(guid, 3, true));
                }
                out.changed = true;
                continue;
            }
            // The decision.
            let program = b.brain.program.clone();
            let delta = distance(position, states[i].position);
            memory.spawned(now_ms);
            // An enemy engages only once its target is inside its chase limit, as the engine
            // before the brain did: a far party leaves it idle, and its `every` rules do not
            // start (lead 2026-11-10: they cast at players standing at the entry and flooded
            // every member of a shared run with packets). A dungeon's guards standing there
            // from the start wait for the closer `notice` (A26: they charged the arrival).
            let chase_limit = if t.battle { f32::INFINITY } else { b.chase_limit };
            let watching = t.dungeon && !t.battle && !memory.alert;
            let notice = if watching { b.notice.min(chase_limit) } else { chase_limit };
            // A trail can pass within notice distance of a guard on the other side of
            // a cave wall. Check sight only on first contact, not after a hit or summon.
            // Unlike the walking sweep, the sight band looks over low corral rails.
            if !memory.is_engaged() && (delta > notice || watching && b.mode == Mode::Melee
                && t.ground.0.as_ref().is_some_and(|(terrain, zone)| terrain.obstacles()
                    .segment_blocked(*zone, states[i].position, position, 1.4, 1.65)))
            {
                let line = b.patrol_to.map(|end| [actor.position, end]);
                if let Some(path) = route.or_else(|| line.as_ref().map(|p| p.as_slice()))
                    && watching && !rooted
                {
                    let pace = b.move_speed * elapsed.min(250) as f32 / 1000.;
                    let (goal, step) = patrol_step(memory, path, &mut states[i].position, pace);
                    self.walk_to(guid, &mut states[i], goal, step, t, out);
                } else {
                    self.stop(guid, out);
                }
                continue;
            }
            memory.engaged(now_ms);
            // `player_within` watches the party, not just the member holding aggro.
            let nearest = if program.rules.is_empty() {
                delta
            } else {
                t.party.iter()
                    .filter(|p| p.guid != t.target && p.health > 0 && now_ms >= p.grace_until)
                    .filter(|p| !t.dungeon || on_chase_floor(t.run, &actor, route, p.position[1]))
                    .map(|p| distance(p.position, states[i].position))
                    .fold(delta, f32::min)
            };
            let view = View {
                now_ms,
                health_pct: health_pct(states[i].health, actor.max_health),
                position: states[i].position,
                home: actor.position,
                target: Some(t.target),
                target_distance: Some(delta),
                nearest_player: Some(nearest),
                tags_alive: t.tags_alive,
                signals: &self.signals,
                phase: memory.phase(),
                night: false,
            };
            let mut acts = Vec::new();
            brain::step(&program, memory, &view, &mut acts);
            for act in acts {
                match act {
                    Act::Stance(_) | Act::Phase(_) => {}
                    Act::Attack(id) => memory.ordered = Some(id),
                    other => self.decided.push((guid, other)),
                }
            }
            // A dungeon's idle patrol breaks on contact. A scripted route holds until replaced.
            let stance = memory.stance(&program);
            let stance = if t.dungeon && route.is_some() && !memory.has_stance_override() {
                brain::Stance { movement: Move::Chase, attack: stance.attack.clone(), leash: stance.leash }
            } else {
                stance.clone()
            };
            let ordered = memory.ordered.take();
            let speed = memory.flags.speed.unwrap_or(b.move_speed) * t.skills.kit.book.speed(guid);
            let attack = ordered
                .as_deref()
                .or(stance.attack.as_deref())
                .and_then(|id| program.attack(id))
                .cloned();
            let reach = attack.as_ref().map_or(b.reach, Attack::reach);
            // Fleeing: run, rest, run again, striking nobody.
            if let Move::Flee { ms, speed } = stance.movement {
                memory.combat_pose = None;
                if !rooted {
                    self.kite_turn(&actor, &mut states[i], t, b, u64::from(ms), speed, out);
                }
                continue;
            }
            self.kiting.remove(&guid);
            if delta > chase_limit {
                if self.moving.remove(&guid) {
                    out.replies.push(animation(guid, 1, true));
                }
                continue;
            }
            let pace = speed * elapsed.min(250) as f32 / 1000.0;
            let melee = attack.as_ref().is_some_and(|a| a.kind == AttackKind::Melee);
            // Stay on the authored approach to the rail. Inside, a player can
            // intercept the hunter by closing to melee, hitting it or taunting.
            let prey = b.flock_hit.and_then(|hit| {
                if !melee || stance.movement != Move::Chase || ordered.is_some()
                    || delta <= reach || states[i].health < actor.max_health
                    || t.skills.kit.book.taunter(guid, now_ms).is_some()
                {
                    return None;
                }
                let from = states[i].position;
                let (slot, at) = t.run?.nearest_stray(from)?;
                if rail.is_some_and(|(r, _)| r.side(from) * r.side(at) < 0.) {
                    return None;
                }
                Some((slot, at, hit))
            });
            let delta = prey.map_or(delta, |(_, at, _)| distance(states[i].position, at));
            if melee && !rooted && stance.movement == Move::Chase && b.spacing > 0.
                && delta <= reach + b.spacing
            {
                let group = match prey {
                    Some((slot, ..)) => hunters.entry(slot).or_default(),
                    None => &mut pack,
                };
                group.push((guid, states[i].position));
            }
            if delta > reach {
                memory.combat_pose = None;
            }
            turns.push((actor, i, b, stance, ordered, attack, reach, delta, speed, pace, rooted, melee, prey));
        }
        for group in std::iter::once(&mut pack).chain(hunters.values_mut()) {
            group.sort_unstable_by_key(|&(guid, _)| guid);
        }
        let mut ready = Vec::new();
        for (actor, i, b, stance, ordered, attack, reach, delta, speed, pace, rooted, melee, prey) in turns {
            let (position, pack) = match prey {
                Some((slot, at, _)) => (at, hunters.get(&slot).map_or(&[][..], Vec::as_slice)),
                None => (position, pack.as_slice()),
            };
            let guid = actor.guid;
            let mut stands = true;
            match &stance.movement {
                Move::Chase if !rooted => {
                    let from = states[i].position;
                    // The file runs to its own section of fence even if the player
                    // moves to the other end. Once across, use ordinary pursuit.
                    let entry = rail.and_then(|(r, _)| {
                        let p = rail_entry(t.run?, guid)?;
                        let side = r.side(from);
                        (side * r.side(position) < 0. && side * r.side(p) < 0.).then_some(p)
                    });
                    let ring = entry.or_else(|| {
                        if !melee { return None; }
                        ring_place(guid, pack, position, reach, t.ground,
                            |slot| rail.is_none_or(|(r, _)| r.allows_slot(position, slot)),
                        )
                    });
                    let (goal, step) = match ring {
                        Some(goal) => (goal, pace.min(distance(from, goal))),
                        None if delta > reach => (position, pace.min(delta - (reach - 0.1))),
                        None => (from, 0.),
                    };
                    if step > 0. && (ring.is_none() || distance(from, goal) > 0.02) {
                        if let Some((rail, zone)) = rail
                            && let Some(mut jump) = RailJump::crossing(rail, from, goal, step, speed, now_ms)
                        {
                            // The file overlaps in flight, but never launches as a clump
                            // (1195.0–1195.8). Hold followers outside the rail for their turn.
                            t.ground.snap(&mut jump.from);
                            t.ground.snap(&mut jump.to);
                            if self.jumps.values().any(|j| now_ms.saturating_sub(j.start) < 200)
                                || !jump.clear(t.ground, from)
                            {
                                self.stop(guid, out);
                                continue;
                            }
                            if self.moving.insert(guid) {
                                out.replies.push(animation(guid, 3, true));
                            }
                            jump.launch(&mut states[i], zone, out);
                            self.jumps.insert(guid, jump);
                            continue;
                        }
                        let left = distance(from, goal);
                        let mut raw = std::array::from_fn(|j| from[j] + (goal[j] - from[j]) * (step / left));
                        if let Some((r, _)) = rail && entry.is_some() {
                            // Without a baked grid, reach pen height at the fence, not
                            // at the aim point beyond it. Otherwise high starts can
                            // still be above the launch band when they need to lift.
                            let side = r.side(from);
                            let to_rail = left * side / (side - r.side(goal));
                            raw[1] = from[1] + (goal[1] - from[1]) * (step / to_rail.max(step));
                        }
                        if let Some(next) = walk_step(t.ground, from, raw) {
                            let face = (melee && distance(next, position) <= reach)
                                .then(|| facing(next, position)).flatten();
                            if let Some(memory) = self.brains.get_mut(&guid) {
                                memory.combat_pose = face.map(|dir| (next, dir));
                            }
                            states[i].position = next;
                            out.replies.push(movement(guid, next, face.or_else(|| facing(from, goal)).unwrap_or_default()));
                            if self.moving.insert(guid) {
                                out.replies.push(animation(guid, 3, true));
                            }
                            stands = ring.is_none_or(|p| distance(next, p) <= 0.02);
                            out.changed = true;
                        } else {
                            self.stop(guid, out);
                        }
                    }
                }
                Move::KeepAway { min, max } if !rooted => {
                    stands = false;
                    if delta < *min {
                        self.run_from(&actor, &mut states[i], t, b.leash, pace, out);
                    } else if delta > *max {
                        let step = pace.min(delta - (max - 0.1));
                        self.walk_to(guid, &mut states[i], position, step, t, out);
                    } else {
                        self.stop(guid, out);
                    }
                }
                Move::Behind { tag, m } if !rooted => {
                    stands = false;
                    // Behind the tagged allies: `m` past their middle, on the far side
                    // from the player.
                    let allies: Vec<[f32; 3]> = states
                        .iter()
                        .filter(|s| s.guid != guid && s.health > 0 && !s.dormant)
                        .filter(|s| tags_of(s.guid, t.behaviours, &self.tagged).any(|x| x == tag))
                        .map(|s| s.position)
                        .collect();
                    let goal = (!allies.is_empty()).then(|| {
                        let n = allies.len() as f32;
                        let mid = [
                            allies.iter().map(|p| p[0]).sum::<f32>() / n,
                            states[i].position[1],
                            allies.iter().map(|p| p[2]).sum::<f32>() / n,
                        ];
                        super::battle_items::away_from(mid, position, *m)
                    });
                    match goal {
                        Some(goal) if distance(states[i].position, goal) > 0.5 => {
                            self.walk_to(guid, &mut states[i], goal, pace, t, out);
                        }
                        _ => self.stop(guid, out),
                    }
                }
                Move::Route(id) => {
                    stands = false;
                    if !rooted && let Some(points) = t.run.and_then(|r| r.def.points.get(id))
                        && let Some(memory) = self.brains.get_mut(&guid)
                    {
                        let from = states[i].position;
                        let leg = memory.route_leg.get_or_insert_with(|| {
                            // Join locally so actors starting around a loop stay spread out.
                            let gap = |p: &&[f32; 3]| horizontal_distance(from, **p);
                            points.iter().enumerate()
                                .min_by(|(_, a), (_, b)| gap(a).total_cmp(&gap(b)))
                                .map_or(0, |(i, _)| i)
                        });
                        // Ground snapping can leave a height gap at the exact authored X/Z.
                        if horizontal_distance(from, points[*leg]) < 0.1 {
                            *leg = (*leg + 1) % points.len();
                        }
                        let goal = points[*leg];
                        self.walk_to(guid, &mut states[i], goal, pace, t, out);
                    } else {
                        self.stop(guid, out);
                    }
                }
                Move::Home if !rooted => {
                    stands = false;
                    if distance(states[i].position, actor.position) > 0.5 {
                        self.walk_to(guid, &mut states[i], actor.position, pace, t, out);
                    } else {
                        self.stop(guid, out);
                    }
                }
                _ => {}
            }
            let Some(attack) = attack else {
                if stance.movement == Move::Hold {
                    self.stop(guid, out);
                }
                continue;
            };
            // An ordered burst around the enemy goes off wherever the player stands.
            let anywhere =
                ordered.is_some() && attack.kind == AttackKind::Burst && !attack.at_target();
            if distance(position, states[i].position) > reach && !anywhere {
                if let (Some(id), Some(memory)) = (ordered, self.brains.get_mut(&guid)) {
                    // Keep the order until the target is in reach.
                    memory.ordered = Some(id);
                }
                continue;
            }
            if (melee || attack.kind == AttackKind::Lob)
                && let Some(memory) = self.brains.get_mut(&guid)
            {
                face_target(memory, guid, states[i].position, position, out);
            }
            if stands {
                self.stop(guid, out);
            }
            if (t.guarded && prey.is_none()) || melee && !clear_segment(t.ground, states[i].position, position) {
                continue;
            }
            if ordered.is_none()
                && self
                    .attacks
                    .get(&guid)
                    .is_some_and(|last| {
                        now_ms.saturating_sub(*last) < attack.interval_ms.max(t.attack_ms)
                    })
            {
                continue;
            }
            if let Some((slot, _, hit)) = prey {
                self.attacks.insert(guid, now_ms);
                out.replies.push(animation(guid, attack.animation, false));
                bites.push((guid, slot, hit));
                continue;
            }
            ready.push((guid, i, actor.damage, attack));
        }
        if let Some(cap) = t.max_attackers {
            let slots = self.swing_slots.entry(t.target).or_default();
            slots.retain(|&due| due > now_ms);
            let available = (cap as usize).saturating_sub(slots.len().max(impacts));
            if available == 0 {
                return total_damage;
            }
            // Only ready attacks compete. Rotate by oldest swing; an absent or cooling actor
            // cannot exclude another fighter. A handoff spends the same slot and interval.
            ready.sort_unstable_by(|a, b| self.attacks.get(&a.0).cmp(&self.attacks.get(&b.0))
                .then_with(|| distance(position, states[a.1].position).total_cmp(&distance(position, states[b.1].position)))
                .then(a.0.cmp(&b.0)));
            ready.truncate(available);
            slots.extend(ready.iter().map(|(_, _, _, attack)| now_ms.saturating_add(
                attack.interval_ms.max(t.attack_ms).max(attack.windup_ms.saturating_add(attack.travel_ms))
            )));
        }
        for (guid, i, damage, attack) in ready {
            // A pack can land several attacks on this tick. A knocked-out target
            // cannot take another hit, status rider or fresh swing.
            if total_damage >= t.player_health {
                break;
            }
            self.attacks.insert(guid, now_ms);
            if let Some(memory) = self.brains.get_mut(&guid) {
                let duration = attack.interval_ms.max(t.attack_ms)
                    .max(attack.windup_ms.saturating_add(attack.travel_ms));
                memory.attacking = Some((t.target, now_ms.saturating_add(duration)));
            }
            // LaunchAndLand drives the animation and moving trail itself. A second
            // SetAnimation restarts the draw; a loose 35/16 has no projectile to follow.
            if let Some((ability, launch)) = attack.wire.as_deref()
                .and_then(|key| t.wire.projectile(
                    // 32/7 plays the impact on a confirmed hit. A 36/4 impact also
                    // fires on a sidestep and repeats the blast mid-knockback.
                    key, guid, std::iter::once(t.target), attack.animation, attack.projectile_effect, 0,
                ))
            {
                out.replies.push(wire::cast(guid, t.target, ability));
                out.replies.push(launch);
            } else {
                out.replies.push(animation(guid, attack.animation, false));
            }
            let wait = attack.windup_ms.saturating_add(attack.travel_ms);
            let point = match attack.kind {
                AttackKind::Burst if !attack.at_target() => states[i].position,
                _ => position,
            };
            if wait == 0 {
                let centre = if attack.kind == AttackKind::Melee { states[i].position } else { point };
                let dealt = self.land(guid, centre, attack, damage, t, total_damage, out);
                total_damage = total_damage.saturating_add(dealt);
                continue;
            }
            if attack.wire.is_none() && attack.projectile_effect != 0 {
                out.replies
                    .push(composite_effect(guid, attack.projectile_effect, point));
            }
            if attack.ground_ms > 0 {
                let due = now_ms.saturating_add(wait);
                if self.floor.len() < 256 {
                    self.floor.push(FloorBurst {
                        due, expires: Some(due.saturating_add(attack.ground_ms)),
                        guid, point, base: damage, attack,
                    });
                }
                continue;
            }
            if self.landings.len() < 256 {
                if let Some(effect) = attack.windup_effect {
                    out.replies.push(wire::attach(guid, WINDUP_TAG, effect, 0));
                }
                self.landings.push(Landing {
                    due: now_ms.saturating_add(wait),
                    guid,
                    target: t.target,
                    point,
                    attack,
                    base: damage,
                });
            }
        }
        total_damage
    }

    /// Send hit feedback now; the victim resolves riders after applying the tick's damage.
    fn land(
        &mut self,
        guid: u64,
        centre: [f32; 3],
        attack: Attack,
        base: u32,
        t: &ArenaTick,
        taken: u32,
        out: &mut EncounterOutcome,
    ) -> u32 {
        let special = match &attack.special {
            Some(special) if self.roll() < special.chance => Some(special),
            _ => None,
        };
        let hit = special.map_or(attack.hit, |s| s.hit);
        if t.dodge > 0 && self.roll() * 100.0 < t.dodge as f32 {
            return 0;
        }
        let raw = (base as f32 * hit * t.mitigation * t.skills.kit.book.dealt(guid)).round() as u32;
        let attack_damage = raw.saturating_sub(t.absorb);
        let left = t.player_health.saturating_sub(taken);
        let damage = attack_damage.min(left);
        if damage > 0 && !self.rescued.is_empty()
            && t.run.is_some_and(|r| r.definition().id == director::grexan::CAMP)
            && let Some(pet) = self.rescued.iter_mut().find(|p| p.owner == t.target)
        {
            pet.hit(centre, &attack, damage, t.ground);
        }
        // A scripted control spell can have no damage component. A damaging blow
        // fully absorbed by a shield must still leave no riders.
        if damage < left && ((damage > 0 && t.skills.kit.table.is_some())
            || (!attack.riders.is_empty() && (hit == 0.0 || damage > 0)))
        {
            self.incoming.push(IncomingHit {
                victim: t.target,
                attacker: guid,
                damage,
                riders: attack.riders,
            });
        }
        out.replies.push(wire::enemy_hit(&wire::EnemyHit {
            attacker: guid,
            target: t.target,
            damage,
            target_max: t.max_health,
            target_current: left.saturating_sub(damage),
            effect: t.wire.hit_effects.impact(special.map_or(attack.effect, |s| s.effect), special.is_some(), damage, left),
            special: special.is_some(),
            knockout: damage > 0 && damage == left,
        }));
        attack_damage
    }

    /// Stand still: end the walk animation if one is playing.
    fn stop(&mut self, guid: u64, out: &mut EncounterOutcome) {
        if self.moving.remove(&guid) {
            out.replies.push(animation(guid, 1, true));
        }
    }

    /// One step of `step` metres toward `goal`.
    fn walk_to(
        &mut self,
        guid: u64,
        s: &mut EnemyState,
        goal: [f32; 3],
        step: f32,
        t: &ArenaTick,
        out: &mut EncounterOutcome,
    ) {
        let left = distance(s.position, goal);
        let Some(heading) = facing(s.position, goal) else {
            self.stop(guid, out);
            return;
        };
        let fraction = step.min(left) / left;
        let raw = std::array::from_fn(|i| s.position[i] + (goal[i] - s.position[i]) * fraction);
        let Some(next) = walk_step(t.ground, s.position, raw) else {
            self.stop(guid, out);
            return;
        };
        s.position = next;
        out.replies.push(movement(guid, s.position, heading));
        if self.moving.insert(guid) {
            out.replies.push(animation(guid, 3, true));
        }
        out.changed = true;
    }

    /// Back away on the actor's floor. Try either tangent at a wall, ledge or leash.
    fn run_from(
        &mut self,
        actor: &Actor,
        s: &mut EnemyState,
        t: &ArenaTick,
        leash: f32,
        step: f32,
        out: &mut EncounterOutcome,
    ) {
        let away = facing(t.position, s.position).unwrap_or([1., 0., 0.]);
        let directions = [away, [away[2], 0.0, -away[0]], [-away[2], 0.0, away[0]]];
        let next = directions.into_iter().find_map(|d| {
            let [x, y, z] = s.position;
            let raw = [x + d[0] * step, y, z + d[2] * step];
            if horizontal_distance(raw, actor.position) > leash {
                return None;
            }
            walk_step(t.ground, s.position, raw).map(|p| (p, d))
        });
        let Some((next, heading)) = next else {
            self.stop(actor.guid, out);
            return;
        };
        s.position = next;
        out.replies.push(movement(actor.guid, s.position, heading));
        if self.moving.insert(actor.guid) {
            out.replies.push(animation(actor.guid, 3, true));
        }
        out.changed = true;
    }

    /// One tick of a fleeing actor: run from the player for `run_ms` at `run_speed`, then
    /// rest (no attacks), then run again. The rest, the leash and the distance it starts to
    /// run at are the behaviour's own numbers.
    #[allow(clippy::too_many_arguments)]
    fn kite_turn(
        &mut self,
        actor: &Actor,
        s: &mut EnemyState,
        t: &ArenaTick,
        b: &Behaviour,
        run_ms: u64,
        run_speed: f32,
        out: &mut EncounterOutcome,
    ) {
        let (player, now_ms, elapsed) = (t.position, t.now_ms, t.elapsed);
        let delta = distance(player, s.position).max(0.01);
        let away = [
            (s.position[0] - player[0]) / delta,
            0.0,
            (s.position[2] - player[2]) / delta,
        ];
        let phase = *self
            .kiting
            .entry(actor.guid)
            .or_insert(Kite::Run(now_ms.saturating_add(run_ms)));
        match phase {
            Kite::Rest(until) if now_ms < until => {}
            Kite::Rest(_) => {
                self.kiting
                    .insert(actor.guid, Kite::Run(now_ms.saturating_add(run_ms)));
            }
            Kite::Run(until) if now_ms >= until => {
                self.kiting
                    .insert(actor.guid, Kite::Rest(now_ms.saturating_add(b.rest_ms)));
                self.moving.remove(&actor.guid);
                // Turn to face the player and catch its breath.
                out.replies
                    .push(movement(actor.guid, s.position, [-away[0], 0.0, -away[2]]));
                out.replies.push(animation(actor.guid, 1, true));
                out.replies
                    .push(animation(actor.guid, b.rest_animation, false));
                out.changed = true;
            }
            Kite::Run(until) if delta > b.run_from => {
                self.kiting
                    .insert(actor.guid, Kite::Run(until.saturating_add(elapsed)));
                if self.moving.remove(&actor.guid) {
                    out.replies
                        .push(movement(actor.guid, s.position, [-away[0], 0.0, -away[2]]));
                    out.replies.push(animation(actor.guid, 1, true));
                    out.changed = true;
                }
            }
            Kite::Run(_) => {
                let step = run_speed * t.skills.kit.book.speed(actor.guid) * elapsed.min(250) as f32 / 1000.0;
                self.run_from(actor, s, t, b.leash, step, out);
            }
        }
    }
}

/// Close, same-target melee pursuers each own a sector. The first approach sets the
/// formation's bearing. Short chords take the others around (not through) the target.
pub(super) fn ring_place(
    guid: u64, pack: &[(u64, [f32; 3])], target: [f32; 3], reach: f32,
    ground: &Ground, allowed: impl Fn([f32; 3]) -> bool,
) -> Option<[f32; 3]> {
    use std::f32::consts::{FRAC_PI_3, PI, TAU};
    if pack.len() < 2 { return None; }
    let rank = pack.binary_search_by_key(&guid, |&(g, _)| g).ok()?;
    let from = pack[rank].1;
    let bearing = |p: [f32; 3]| (p[2] - target[2]).atan2(p[0] - target[0]);
    let sector = TAU / pack.len() as f32;
    let slot = bearing(pack[0].1) + sector * rank as f32;
    let own = bearing(from);
    let r = (reach - 0.1).max(0.);
    let dy = (from[1] - target[1]).abs();
    if dy >= r { return None; }
    let radius = ((r - dy) * (r + dy)).sqrt();
    for offset in [0., -0.25, 0.25] {
        let mut angle = slot + sector * offset;
        if horizontal_distance(from, target) > 0.02 {
            let turn = (angle - own + PI).rem_euclid(TAU) - PI;
            angle = own + turn.clamp(-FRAC_PI_3, FRAC_PI_3);
        }
        let (sin, cos) = angle.sin_cos();
        for scale in [1., 0.8, 0.6] {
            let raw = [target[0] + radius * scale * cos, from[1], target[2] + radius * scale * sin];
            if let Some(p) = supported_position(ground, from, raw)
                && distance(p, target) <= reach && allowed(p)
                && clear_segment(ground, from, p) && clear_segment(ground, p, target)
            {
                return Some(p);
            }
        }
    }
    None
}

/// Retain authored height only when neither terrain nor room models are available.
fn supported_position(ground: &Ground, from: [f32; 3], p: [f32; 3]) -> Option<[f32; 3]> {
    if ground.has_floor_data() {
        ground.grounded_position(p, Some(from))
    } else {
        Some(p)
    }
}

pub(super) fn walk_step(ground: &Ground, from: [f32; 3], raw: [f32; 3]) -> Option<[f32; 3]> {
    if raw[0] == from[0] && raw[2] == from[2] {
        return None;
    }
    supported_position(ground, from, raw).filter(|&to| clear_walk(ground, from, to))
}

/// On a descending step off a deck, sweep to the edge before dropping.
/// A diagonal sweep alone can hit the very floor supporting the back foot.
/// Keep the straight sweep for attacks, walls and unsupported drops.
fn clear_walk(ground: &Ground, from: [f32; 3], to: [f32; 3]) -> bool {
    if clear_segment(ground, from, to) { return true; }
    let Some((terrain, zone)) = &ground.0 else { return false };
    let lift = crate::terrain::FLOOR_STEP_UP_M;
    (0.5..=1.25).contains(&(from[1] - to[1]))
        && terrain.obstacles().dry_surface_below(
            *zone, from[0], from[2], from[1] + lift, 2. * lift,
        ).is_some()
        && terrain.height_at(*zone, to[0], to[2]).is_some_and(|y| (y - to[1]).abs() <= lift)
        && clear_segment(ground, from, [to[0], from[1], to[2]])
}

/// Reconstructed body band, matching the outdoor walk's prop clearance and body height.
pub(super) fn clear_segment(ground: &Ground, from: [f32; 3], to: [f32; 3]) -> bool {
    !ground.0.as_ref().is_some_and(|(terrain, zone)|
        terrain.obstacles().segment_blocked(*zone, from, to, 0.5, 1.8))
}

pub(super) fn facing(from: [f32; 3], to: [f32; 3]) -> Option<[f32; 3]> {
    let d = horizontal_distance(from, to);
    (d > 0.001).then(|| [(to[0] - from[0]) / d, 0., (to[2] - from[2]) / d])
}

pub(super) struct Knockback {
    pub attacker: u64,
    pub position: [f32; 3],
    pub metres: f32,
}

impl Knockback {
    /// The client launches in a straight line. Stop at the last supported point
    /// before a wall, a gap or another deck, never route around the obstruction.
    pub(super) fn packet(&self, engine: &EncounterEngine, victim: u64, anim: i32) -> Option<Vec<u8>> {
        let from = self.position;
        let face = facing(from, engine.enemy(self.attacker)?.1.position)?;
        let ground = engine.ground();
        let mut end = from;
        let steps = (self.metres / 0.5).ceil() as u32;
        for step in 1..=steps {
            let d = (step as f32 * 0.5).min(self.metres);
            let p = [from[0] - face[0] * d, end[1], from[2] - face[2] * d];
            let Some(next) = supported_position(&ground, end, p) else { break };
            if (next[1] - end[1]).abs() > 0.5 || !clear_segment(&ground, from, next) {
                break;
            }
            end = next;
        }
        (horizontal_distance(from, end) > 0.001).then(|| wire::knockback(victim, anim, end, face))
    }
}

pub(super) fn face_target(memory: &mut Memory, guid: u64, at: [f32; 3], target: [f32; 3], out: &mut EncounterOutcome) {
    if let Some(face) = facing(at, target)
        && !memory.combat_pose.is_some_and(|(p, dir)| p == at && horizontal_distance(dir, face) < 0.01)
    {
        out.replies.push(movement(guid, at, face));
        memory.combat_pose = Some((at, face));
    }
}

/// An enemy's target (R): its last attacker while that member is standing in the fight, else
/// the nearest standing member. `players` holds only members who can be hit.
#[cfg_attr(not(test), allow(dead_code))] // the plain rule, kept for the run lifecycle's tests
pub(super) fn target_of(
    last_hit: &BTreeMap<u64, u64>,
    guid: u64,
    at: [f32; 3],
    players: &[FieldParticipant],
) -> Option<u64> {
    target_by(last_hit, None, guid, at, players.iter())
}

/// `target_of`, unless a `target` rule of `nearest` or `lowest_health` picks that way instead.
fn target_by<'a>(
    last_hit: &BTreeMap<u64, u64>,
    rule: Option<TargetRule>,
    guid: u64,
    at: [f32; 3],
    players: impl Iterator<Item = &'a FieldParticipant> + Clone,
) -> Option<u64> {
    let nearest = || players.clone()
        .min_by(|a, b| distance(a.position, at).total_cmp(&distance(b.position, at)))
        .map(|p| p.guid);
    match rule {
        Some(TargetRule::Nearest) => nearest(),
        Some(TargetRule::LowestHealth) => players
            .min_by_key(|p| (p.health, p.guid))
            .map(|p| p.guid),
        _ => last_hit.get(&guid)
            .filter(|hitter| players.clone().any(|p| p.guid == **hitter))
            .copied()
            .or_else(nearest),
    }
}

impl EncounterEngine {
    fn in_dungeon(&self) -> bool {
        (self.run.run.as_ref())
            .is_some_and(|run| matches!(run.def.kind, director::fight::Kind::Dungeon))
    }

    /// One tick of a shared run's enemies, on the arena's enemies (call it between `enter_arena`
    /// and `leave_arena`). Each enemy moves and swings once, at its own target; returns, per
    /// member hit, the damage it takes and the packets that tick made (a member's own damage
    /// popups are among them).
    pub fn tick_arena_enemies(
        &mut self,
        players: &[FieldParticipant],
        now_ms: u64,
        elapsed: u64,
    ) -> Vec<(u64, u32, Vec<Vec<u8>>)> {
        let Some(actors) = self.dungeon().map(|d| d.enemies.clone()) else {
            return Vec::new();
        };
        self.arena.incoming.clear();
        self.arena.rescued.retain(|pet| players.iter().any(|p| p.guid == pet.owner));
        let mut upkeep = EncounterOutcome::default();
        self.arena_upkeep(now_ms, &mut upkeep);
        self.arena.forget_targets(|guid| !players.iter().any(|p| p.guid == guid && p.health > 0), &mut upkeep);
        self.arena.fire_floor(players.iter().map(|p| (p.guid, p.position)), now_ms, &mut upkeep);
        let ground = self.ground();
        let (max_attackers, attack_ms) = (self.max_attackers(), self.paced_attack_ms());
        let battle = self.pacing().is_some();
        let dungeon = self.in_dungeon();
        let Some(active) = &mut self.state.active else {
            return Vec::new();
        };
        let states = &mut active.enemies;
        let alive = tags_alive(states, &self.behaviour_of, &self.arena.tagged);
        let targets: BTreeMap<u64, u64> = actors
            .iter()
            .filter_map(|a| {
                let s = states.iter().find(|s| s.guid == a.guid)?;
                if s.health == 0 || s.dormant {
                    return None;
                }
                let rule = self.arena.brains.get(&a.guid).and_then(|m| m.target_rule);
                let run = self.run.run.as_ref();
                let behaviour = self.behaviour_of.get(&a.guid);
                let route = behaviour.and_then(|b| patrol_route(run, b));
                let standing = players.iter().filter(|p| {
                    p.health > 0 && (!dungeon || on_chase_floor(run, a, route, p.position[1]))
                });
                // An attacker beyond pursuit range or under revive protection must
                // not pin the enemy while another party member can be fought.
                let chase_limit = (!battle).then(|| {
                    behaviour.map_or_else(|| Behaviour::default().chase_limit, |b| b.chase_limit)
                });
                let reachable = standing.clone().filter(|p| {
                    now_ms >= p.grace_until
                        && chase_limit.is_none_or(|limit| distance(p.position, s.position) <= limit)
                });
                let target = self.skills.kit.book.taunter(a.guid, now_ms)
                    .filter(|guid| reachable.clone().any(|p| p.guid == *guid))
                    .or_else(|| target_by(&self.arena.last_hit, rule, a.guid, s.position, reachable))
                    // Still advance committed movement and stop walks when nobody is in reach.
                    .or_else(|| target_by(&self.arena.last_hit, Some(TargetRule::Nearest), a.guid, s.position, standing))?;
                Some((a.guid, target))
            })
            .collect();
        let mut hits = Vec::new();
        let mut bites = Vec::new();
        for p in players {
            let mine: Vec<Actor> = actors
                .iter()
                .filter(|a| targets.get(&a.guid) == Some(&p.guid))
                .cloned()
                .collect();
            // Aggro can change during wind-up; still resolve the original victim's landing.
            if mine.is_empty() && !self.arena.landings.iter().any(|l| l.target == p.guid && l.due <= now_ms) {
                continue;
            }
            let tick = ArenaTick {
                run: self.run.run.as_ref(),
                position: p.position,
                target: p.guid,
                party: players,
                ground: &ground,
                wire: &self.wire_state.data,
                behaviours: &self.behaviour_of,
                skills: &self.skills,
                mitigation: p.mitigation,
                absorb: p.absorb,
                dodge: p.dodge,
                player_health: p.health,
                max_health: p.max_health,
                now_ms,
                elapsed,
                tags_alive: &alive,
                max_attackers,
                attack_ms,
                battle,
                dungeon,
                guarded: now_ms < p.grace_until,
            };
            let mut out = EncounterOutcome::default();
            let damage = self.arena.tick_enemies(mine, states, &tick, &mut bites, &mut out);
            hits.push((p.guid, damage, out.replies));
        }
        self.hit_flock(bites, now_ms, &mut upkeep);
        // What the brains decided besides moving and swinging; every member sees it.
        self.apply_decided(now_ms, &mut upkeep);
        if !upkeep.replies.is_empty() {
            match hits.first_mut() {
                Some((_, _, packets)) => packets.append(&mut upkeep.replies),
                None => {
                    if let Some(p) = players.first() {
                        hits.push((p.guid, 0, upkeep.replies));
                    }
                }
            }
        }
        hits
    }

    /// One tick of this player's own arena (or opening-stage) enemies; returns the damage the
    /// player takes. A shared run's enemies tick once per instance in the driver
    /// (`tick_arena_enemies`) instead.
    pub(super) fn tick_solo_arena(
        &mut self,
        position: [f32; 3],
        now_ms: u64,
        elapsed: u64,
        out: &mut EncounterOutcome,
    ) -> u32 {
        // A shared run ticks in the driver. Opening starters have no overworld combat AI.
        if self.arena.acting.is_some() || (!self.active() && !self.content.opening_starters.is_empty()) {
            return 0;
        }
        self.arena_upkeep(now_ms, out);
        let mitigation = self.skills.mitigation();
        let ground = self.ground();
        let (max_attackers, attack_ms) = (self.max_attackers(), self.paced_attack_ms());
        let battle = self.pacing().is_some();
        let dungeon = self.in_dungeon();
        let actors: Vec<Actor> = if let Some(d) = self.dungeon() {
            d.enemies.clone()
        } else {
            self.content
                .world_enemies
                .iter()
                .filter(|a| a.stages.contains(&self.state.world_stage))
                .cloned()
                .collect()
        };
        let target = self.solo_guid();
        self.arena.fire_floor(std::iter::once((target, position)), now_ms, out);
        let states = if let Some(a) = &mut self.state.active {
            &mut a.enemies
        } else {
            &mut self.state.world_enemies
        };
        let alive = tags_alive(states, &self.behaviour_of, &self.arena.tagged);
        let tick = ArenaTick {
            run: self.run.run.as_ref(),
            position,
            target,
            party: &[],
            ground: &ground,
            wire: &self.wire_state.data,
            behaviours: &self.behaviour_of,
            skills: &self.skills,
            mitigation,
            absorb: self.kit_state.gear.absorb,
            dodge: self.skills.kit.passive.dodge,
            player_health: self.state.player_health,
            max_health: self.max_health,
            now_ms,
            elapsed,
            tags_alive: &alive,
            max_attackers,
            attack_ms,
            battle,
            dungeon,
            guarded: now_ms < self.fight_state.guarded_until,
        };
        let mut bites = Vec::new();
        let damage = self.arena.tick_enemies(actors, states, &tick, &mut bites, out);
        self.hit_flock(bites, now_ms, out);
        self.apply_decided(now_ms, out);
        damage
    }

    /// An enemy takes no damage: a rule made it invulnerable or untargetable, it gave up,
    /// or an actor with its shield tag stands (the old summoner behind its minions; The
    /// owner: "you kill those, then keep attacking the summoner") (R). So does a realm event's
    /// enemy that only minds noise.
    pub(super) fn shielded(&self, guid: u64) -> bool {
        if self.field_sim.realm.bodies.get(&guid).is_some_and(|body| body.only_noise) {
            return true;
        }
        if let Some(run) = self.fight_run() {
            if run.held_back(guid) {
                return true;
            }
            // A summoned guardian can wake or fall between director ticks.
            if let Some(link) = run.protection(guid).filter(|link| link.damage_percent == 0)
                && let Some(active) = &self.state.active
                && active.enemies.iter().any(|s| {
                    s.health > 0 && !s.dormant
                        && run.slot_of(s.guid).is_some_and(|i| run.def.roster[i].tags.contains(&link.tag))
                })
            {
                return true;
            }
        }
        let memory = self
            .arena
            .brains
            .get(&guid)
            .or_else(|| self.field_sim.brains.get(&guid));
        if memory.is_some_and(|m| {
            m.yielded
                || m.down_until > self.last_tick.unwrap_or(0)
                || m.flags.invulnerable == Some(true)
                || m.flags.untargetable == Some(true)
        }) {
            return true;
        }
        let Some(tag) = self
            .behaviour_of
            .get(&guid)
            .and_then(|b| b.brain.shield.as_ref())
        else {
            return false;
        };
        let (Some(_), Some(active)) = (self.dungeon(), self.state.active.as_ref()) else {
            return false;
        };
        active.enemies.iter().any(|s| {
            s.guid != guid
                && s.health > 0
                && !s.dormant
                && tags_of(s.guid, &self.behaviour_of, &self.arena.tagged).any(|x| x == tag)
        })
    }
}
