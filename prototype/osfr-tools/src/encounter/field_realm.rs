//! The enemies of realm events (`crate::realm_events`) in the shared field: loaded hidden with
//! the camps, put up fresh for the players taking part, and with area attacks that land on
//! everyone still standing in them, so a warned player can walk away. All of it applies to
//! these bodies only; the restored field keeps its own rules.
use super::*;
use crate::abilities::effect_packets::encode_brief_composite_effect as brief_effect;
use crate::realm_events::Content as RealmContent;

const MAX_LEVEL: u32 = 20;
/// (R) A burst reaches this far up and down; a player on the roof is out of it.
const BURST_HEIGHT: f32 = 6.0;
/// (R) The marks along its edge stand this far apart.
const EDGE_STEP_M: f32 = 4.0;
/// (R) This far above the ground, or a slope hides half of them.
const EDGE_LIFT_M: f32 = 0.9;

/// One event enemy's numbers at each level, and who hurt it since it was put up.
#[derive(Clone, Debug, Default)]
pub(in crate::encounter) struct RealmBody {
    /// Health and hit of its kind at levels 1 to 20.
    levels: Arc<Vec<(u32, u32)>>,
    /// Its health for one player at the staged level, before the row's factor.
    base: u32,
    /// Hits do nothing to it, only `startle_realm_enemy` does.
    pub(in crate::encounter) only_noise: bool,
    hitters: BTreeSet<u64>,
}

/// The event side of the field simulation.
#[derive(Clone, Debug, Default)]
pub(in crate::encounter) struct RealmField {
    pub(in crate::encounter) bodies: BTreeMap<u64, RealmBody>,
    /// Fallen since the host last asked, with everyone credited.
    pub(in crate::encounter) fallen: Vec<(u64, BTreeSet<u64>)>,
    /// Hits that did nothing: the body, then the player.
    struck: BTreeSet<(u64, u64)>,
    pub(super) landings: Vec<AreaLanding>,
}

/// An area attack on its way to `point`.
#[derive(Clone, Debug)]
pub(super) struct AreaLanding {
    pub(super) due: u64,
    pub(super) guid: u64,
    pub(super) point: [f32; 3],
    pub(super) attack: brain::Attack,
    /// The attacker's hit when it struck, before the victim's own mitigation.
    pub(super) hit: f32,
}

/// The places of the marks along the edge of an area attack at `point`, level with it.
pub(in crate::encounter) fn edge_spots(attack: &brain::Attack, point: [f32; 3]) -> Vec<[f32; 3]> {
    if attack.edge_effect == 0 {
        return Vec::new();
    }
    let around = std::f32::consts::TAU;
    let marks = (attack.radius * around / EDGE_STEP_M).ceil().clamp(6.0, 32.0) as u32;
    (0..marks).map(|mark| {
        let (sin, cos) = (around * mark as f32 / marks as f32).sin_cos();
        [point[0] + attack.radius * sin, point[1] + EDGE_LIFT_M, point[2] + attack.radius * cos]
    }).collect()
}

/// The marks along the edge of an area attack at `point`, on the ground.
pub(super) fn edge(guid: u64, attack: &brain::Attack, point: [f32; 3], ground: &Ground) -> Vec<Vec<u8>> {
    let snapped = |[x, y, z]: [f32; 3]| {
        let [x, y, z] = ground.snapped([x, y - EDGE_LIFT_M, z]);
        [x, y + EDGE_LIFT_M, z]
    };
    // They go when the attack lands.
    let lifetime = (attack.windup_ms + attack.travel_ms).min(60_000) as u32;
    edge_spots(attack, point).into_iter().map(|spot| brief_effect(guid, attack.edge_effect, snapped(spot), lifetime)).collect()
}

#[derive(Deserialize)]
struct Kinds {
    definitions: Vec<Kind>,
}

#[derive(Deserialize)]
struct Kind {
    id: String,
    definition_id: i32,
    model_id: i32,
    #[serde(default)]
    texture_alias: String,
    max_health: u32,
    damage: u32,
}

impl EncounterEngine {
    /// Add every body of `directory/realm_events.json`, hidden until its stage key is among the
    /// running events. A directory without the file has none. Load after the camps.
    pub fn load_realm_enemies(&mut self, directory: &Path) -> io::Result<()> {
        let Some(content) = RealmContent::load(directory)? else {
            return Ok(());
        };
        if content.events.iter().all(|event| event.bodies().is_empty()) {
            return Ok(());
        }
        let kinds: Kinds = serde_json::from_slice(&fs::read(directory.join("enemies.json"))?)
            .map_err(|e| invalid(&e.to_string()))?;
        let mut guids = self.claimed_guids();
        guids.extend(self.field_sim.enemies.iter().map(|f| f.actor.guid));
        let (mut areas, mut field, mut bodies) = (BTreeSet::new(), Vec::new(), BTreeMap::new());
        for event in &content.events {
            for body in event.bodies() {
                let row = body.row;
                let refuse = |why: &str| invalid(&format!("realm event {}, {}: {why}", event.key, row.name));
                let kind = (kinds.definitions.iter().find(|k| k.id == row.enemy))
                    .ok_or_else(|| refuse("no such enemies.json definition"))?;
                let actor = Actor {
                    guid: body.guid,
                    definition_id: kind.definition_id,
                    model_id: row.model_id.unwrap_or(kind.model_id),
                    name: row.name.clone(),
                    texture_alias: kind.texture_alias.clone(),
                    position: body.position,
                    max_health: kind.max_health,
                    damage: kind.damage,
                    level: 1,
                    scale: row.scale,
                    behaviour: Some(row.behaviour.clone().into()),
                    power_up_table: row.power_up_table.clone(),
                    live_event: Some(body.stage),
                    ..Default::default()
                };
                let levels = (1..=MAX_LEVEL).map(|level| {
                    let mut actor = Actor { level, ..actor.clone() };
                    self.scale.scale_field_enemy(&mut actor);
                    (actor.max_health, actor.damage)
                });
                let levels = Arc::new(levels.collect::<Vec<_>>());
                bodies.insert(body.guid, RealmBody { levels, only_noise: row.only_noise.is_some(), ..RealmBody::default() });
                let row = FieldActor {
                    actor,
                    // Longer than any event: the run decides what comes back.
                    respawn_seconds: Some(3600),
                    aggro_range: Some(row.aggro_range),
                    level_band: None,
                    spawn_area: None,
                    leash_radius: Some(row.leash_radius),
                    region: None,
                    zone_id: self.content.world.zone_id,
                    quest_ids: Vec::new(),
                    combat_marker: MarkerSetting::default(),
                    source: serde_json::Value::Null,
                    instance_enemy: false,
                    attacks_in_overworld: true,
                    instance: None,
                };
                let built = self.build_field_enemy(row, &mut guids, &mut areas, None);
                field.push(built.map_err(|e| refuse(&e.to_string()))?);
            }
        }
        self.field_sim.enemies.extend(field);
        self.field_sim.realm.bodies = bodies;
        self.rebuild_behaviours()
    }

    /// Land the area attacks that are due on every fighter still inside.
    pub(super) fn land_realm_attacks(
        &mut self,
        players: &[FieldParticipant],
        now_ms: u64,
        out: &mut EncounterOutcome,
        hits: &mut Vec<(u64, u32)>,
    ) {
        if self.field_sim.realm.landings.is_empty() {
            return;
        }
        let all = std::mem::take(&mut self.field_sim.realm.landings);
        let (due, flying) = all.into_iter().partition(|l| l.due <= now_ms);
        self.field_sim.realm.landings = flying;
        let due: Vec<AreaLanding> = due;
        for l in due {
            let standing = (self.field_sim.enemies.iter())
                .any(|f| f.actor.guid == l.guid && f.present && f.state.health > 0);
            if !standing && l.attack.kind != brain::AttackKind::Lob {
                continue;
            }
            if l.attack.land_effect != 0 {
                out.replies.push(composite_effect(l.guid, l.attack.land_effect, l.point));
            }
            for p in players {
                let inside = horizontal_distance(p.position, l.point) <= l.attack.radius
                    && (p.position[1] - l.point[1]).abs() <= BURST_HEIGHT;
                let known = p.known_npcs.as_ref().is_none_or(|known| known.contains(&l.guid));
                if !inside || !known || !p.combat || now_ms < p.grace_until {
                    continue;
                }
                let prior = hits.iter().filter(|(guid, _)| *guid == p.guid).fold(0_u32, |sum, (_, d)| sum.saturating_add(*d));
                let left = p.health.saturating_sub(prior);
                if left == 0 {
                    continue;
                }
                let damage = ((l.hit * p.mitigation).round() as u32).saturating_sub(p.absorb).min(left);
                out.replies.push(wire::enemy_hit(&wire::EnemyHit {
                    attacker: l.guid,
                    target: p.guid,
                    damage,
                    target_max: p.max_health,
                    target_current: left - damage,
                    effect: self.wire_state.data.hit_effects.impact(l.attack.effect, false, damage, left),
                    special: false,
                    knockout: damage > 0 && damage == left,
                }));
                hits.push((p.guid, damage));
            }
            out.changed = true;
        }
    }
}

/// How strong an event enemy is put up. The realm keeps it, because a field that starts anew
/// knows nothing of the event that runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RealmStaging {
    pub level: u32,
    /// The level its hits are for.
    pub hit_level: u32,
    /// Factors on the health and the hit of its kind.
    pub health: f32,
    pub hit: f32,
}

impl SharedFieldState {
    fn realm_enemy(&mut self, guid: u64) -> Option<(&mut FieldEnemy, &mut RealmBody)> {
        let body = self.field_sim.realm.bodies.get_mut(&guid)?;
        let enemy = self.field_sim.enemies.iter_mut().find(|f| f.actor.guid == guid)?;
        Some((enemy, body))
    }

    /// Put event enemy `guid` up as new: home, unhurt, and strong enough for these players.
    pub fn stage_realm_enemy(&mut self, guid: u64, how: RealmStaging) {
        let RealmStaging { level, hit_level, health, hit } = how;
        self.field_sim.brains.remove(&guid);
        self.field_sim.homing.remove(&guid);
        self.field_sim.moving.remove(&guid);
        self.field_sim.attacks.remove(&guid);
        self.field_sim.kills.hits.remove(&guid);
        self.stuns.remove(&guid);
        self.holds.remove(&guid);
        let Some((f, body)) = self.realm_enemy(guid) else {
            return;
        };
        let at = |level: u32| body.levels[(level.clamp(1, MAX_LEVEL) - 1) as usize];
        body.base = at(level).0;
        f.actor.level = level.clamp(1, MAX_LEVEL);
        f.actor.max_health = ((body.base as f32 * health) as u32).max(1);
        f.actor.damage = (at(hit_level).1 as f32 * hit).round() as u32;
        body.hitters.clear();
        f.reset_motion();
        f.respawn_at = None;
        f.state = enemy_state(&f.actor);
    }

    /// Put the enemies that are `up` up again if this field never did: it has started anew.
    pub fn restage_realm_enemies(&mut self, up: &BTreeMap<u64, RealmStaging>) {
        for (guid, how) in up {
            if self.field_sim.realm.bodies.get(guid).is_some_and(|body| body.base == 0) {
                self.stage_realm_enemy(*guid, *how);
            }
        }
    }

    /// Its health for more players: the wounds it has stay, the rest grows. The new bar.
    pub fn grow_realm_enemy(&mut self, guid: u64, health: f32) -> Vec<Vec<u8>> {
        let Some((f, body)) = self.realm_enemy(guid) else {
            return Vec::new();
        };
        let most = ((body.base as f32 * health) as u32).max(1);
        if f.state.health == 0 || most <= f.actor.max_health {
            return Vec::new();
        }
        f.state.health += most - f.actor.max_health;
        f.actor.max_health = most;
        enemy_health(guid, f.state.health, most).into()
    }

    /// Noise takes `share` of its one-player health, for `who`. It can be the end of it.
    pub fn startle_realm_enemy(&mut self, guid: u64, share: f32, who: u64) -> Vec<Vec<u8>> {
        let Some((f, body)) = self.realm_enemy(guid) else {
            return Vec::new();
        };
        if !f.present || f.state.health == 0 {
            return Vec::new();
        }
        body.hitters.insert(who);
        f.state.health = f.state.health.saturating_sub(((body.base as f32 * share) as u32).max(1));
        let (left, most) = (f.state.health, f.actor.max_health);
        if left == 0 {
            f.reset_motion();
            let credited = body.hitters.clone();
            self.field_sim.realm.fallen.push((guid, credited));
        }
        enemy_health(guid, left, most).into()
    }

    /// The event enemies that fell since the last call, each with everyone who helped.
    pub fn take_realm_fallen(&mut self) -> Vec<(u64, BTreeSet<u64>)> {
        std::mem::take(&mut self.field_sim.realm.fallen)
    }

    /// The hits since the last call on bodies that only mind noise: the body, then the player.
    pub fn take_realm_struck(&mut self) -> Vec<(u64, u64)> {
        std::mem::take(&mut self.field_sim.realm.struck).into_iter().collect()
    }

    /// Who hurt each standing event enemy since it was put up.
    pub fn realm_hitters(&mut self) -> BTreeMap<u64, Vec<u64>> {
        let sim = &mut self.field_sim;
        for (guid, body) in &mut sim.realm.bodies {
            body.hitters.extend(sim.kills.hits.get(guid).into_iter().flat_map(|hits| hits.keys()));
        }
        (sim.realm.bodies.iter())
            .filter(|(_, body)| !body.hitters.is_empty())
            .map(|(guid, body)| (*guid, body.hitters.iter().copied().collect()))
            .collect()
    }

    /// Take one down without a word: its event ended or starts over.
    pub fn clear_realm_enemy(&mut self, guid: u64) {
        self.stage_realm_enemy(guid, RealmStaging { level: 1, hit_level: 1, health: 1.0, hit: 1.0 });
        self.field_sim.realm.landings.retain(|l| l.guid != guid);
    }
}

impl FieldSim {
    /// `who` struck event enemy `guid`; kept when it only minds noise.
    pub(in crate::encounter) fn realm_struck(&mut self, guid: u64, who: Option<u64>) {
        if let Some(who) = who
            && self.realm.bodies.get(&guid).is_some_and(|body| body.only_noise)
        {
            self.realm.struck.insert((guid, who));
        }
    }

    /// A credited kill of an event enemy: `who` and everyone who hurt it before.
    pub(in crate::encounter) fn realm_fell(&mut self, guid: u64, who: &BTreeSet<u64>) {
        if let Some(body) = self.realm.bodies.get_mut(&guid) {
            body.hitters.extend(who);
            self.realm.fallen.push((guid, body.hitters.clone()));
        }
    }
}
