//! Overworld field enemies and battle markers at runtime: wander and chase AI and the battle start screen.
//!
//! Noticing, the leash, giving up, the run home and the respawn are the built-in field rules
//! (combat design 5.4). Inside them an enemy moves and attacks by its behaviour's stance, and
//! its rules run through `brain::step` from the moment it has a target until it is home.
use super::brain::{Act, Memory, Move, View};
use super::*;

// Content loading and staged reloads. `#[path]` keeps the `encounter` hub
// untouched; the module is still a descendant of `encounter`.
#[path = "field_camps.rs"]
mod field_camps;
#[path = "field_content.rs"]
mod field_content;
#[path = "field_realm.rs"]
pub(super) mod field_realm;

/// A battle marker's walk (R): four points WANDER_RADIUS around its home at
/// walking pace, pausing at each (The owner: the Troll Summoner "just walks
/// around"). Height stays at home: the server has no terrain heights.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wander {
    pub(super) position: [f32; 3],
    pub(super) waypoint: usize,
    pub(super) pause_until: u64,
}

pub(super) const WANDER_RADIUS: f32 = 5.0;

pub(super) const WANDER_SPEED: f32 = 1.5;

pub(super) const WANDER_PAUSE_MS: u64 = 3000;

/// Only walk while a player could see it (NPC visibility radius is 100 m).
pub(super) const WANDER_SEEN: f32 = 90.0;

/// Closer than this it stops and faces the player (an easy click target).
pub(super) const WANDER_NOTICE: f32 = 8.0;

/// Battle-marker interaction radius: the start screen opens, and its Go
/// (41/108) may start the battle, only within this distance of the marker.
pub(super) const BATTLE_SCREEN_RADIUS: f32 = 8.0;
/// (R) How near an `instance_enemy` the player must stand for its click to open the linked card.
const LINKED_CLICK_REACH: f32 = 12.0;
/// (R) An `instance_enemy` homed farther than this from its linked starter does not open it.
pub(super) const LINKED_AREA: f32 = 400.0;

/// The one level rule for a published battle: the active job level must reach
/// the row's configured floor. Portal admission, the battle marker and
/// `EncounterEngine::begin` all call this; `Some(required)` means refused.
pub(crate) fn level_refusal(level: u32, required: u32) -> Option<u32> {
    (level < required).then_some(required)
}

impl FieldEnemy {
    pub(super) fn is_starter(&self) -> bool {
        self.starter.is_some()
    }

    /// Keep the zone, quest, respawn and observer draws identical. Each caller
    /// appends one 35/12 cursor per actor, batched where possible.
    pub(super) fn append_spawn(
        &self,
        template: &[u8],
        enemy_name_scale: f32,
        packets: &mut Vec<Vec<u8>>,
    ) {
        let guid = self.actor.guid;
        if self.is_starter() {
            packets.push(wire::spawn_starter(template, &self.actor, self.state.position));
            packets.extend(field_marker::packet(guid, self.marker));
        } else {
            packets.push(spawn_actor(
                template, &self.actor, self.state.position, 0, Some(enemy_name_scale), 0, wire::STANDING,
            ));
            packets.extend(field_marker::enemy(guid, self.marker));
            packets.extend(enemy_health(guid, self.state.health, self.actor.max_health));
        }
    }

    pub(super) fn move_animation(&self) -> i32 {
        if self.is_starter() { 2 } else { 3 }
    }

    fn reset_motion(&mut self) {
        self.motion = FieldMotion::Idle;
        self.roam_goal = None;
        self.pause_until = 0;
        self.seed = self.actor.guid;
        self.target = None;
        self.reset_serial = self.reset_serial.wrapping_add(1);
        self.threat.clear();
    }

    /// The enemy's nominal hit times an attack's multiplier, after the victim's mitigation.
    fn attack_damage(&self, hit: f32, mitigation: f32) -> u32 {
        (self.actor.damage as f32 * hit * mitigation).round() as u32
    }

    /// (R) Per-actor deterministic random stream, same LCG as combat crits.
    fn random(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.seed >> 40) as f32 / 16_777_216.0
    }
}

impl EncounterEngine {
    /// (R) Nearby field pressure on a private ward, not a second field attack.
    /// A session that handed off its actors must wait for the canonical motion
    /// pass: its empty local list is *not* evidence that the road is safe.
    pub(crate) fn field_pressure(
        &self,
        shared: Option<&SharedFieldState>,
        at: [f32; 3],
        within: f32,
        names: &[i32],
        now_ms: u64,
    ) -> Option<u32> {
        let (sim, stuns, holds) = match shared {
            Some(field) => (&field.field_sim, &field.stuns, &field.holds),
            None if self.shared_fields.is_some() => return None,
            None => (&self.field_sim, &self.skills.stuns, &self.skills.holds),
        };
        let ground = self.ground();
        let threats = sim.enemies.iter().filter(|f| {
            let guid = f.actor.guid;
            names.contains(&f.actor.name_id)
                && f.present && f.state.health > 0 && !f.state.dormant && !f.is_starter()
                && match f.motion {
                    FieldMotion::Idle => f.attacks,
                    FieldMotion::Chasing => f.target.is_some(),
                    FieldMotion::Returning => false,
                }
                && distance(at, f.state.position) <= within
                && !sim.brains.get(&guid).is_some_and(|brain| brain.yielded)
                && !stuns.get(&guid).is_some_and(|until| now_ms < *until)
                && !holds.get(&guid).is_some_and(|hold| !hold.root && now_ms < hold.until)
                && arena_ai::clear_segment(&ground, at, f.state.position)
        });
        Some(threats.count() as u32)
    }

    /// L083: a landed hit on a field enemy puts its attacker on the threat table (the shared sender, or the
    /// solo player's guid, which the solo tick names too since L1214). Not an evading enemy:
    /// `strike_damage` refuses those first.
    pub(super) fn add_threat(&mut self, guid: u64, amount: u32) {
        let attacker = self.me();
        if let Some(f) = self
            .field_sim
            .enemies
            .iter_mut()
            .find(|f| f.actor.guid == guid)
        {
            f.threat.add(attacker, amount);
        }
    }

    /// Authored field level, for client presentation by the owning gameplay
    /// route once its wire carrier is verified. Never infer it from HP.
    pub fn field_level(&self, guid: u64) -> Option<u32> {
        self.field_sim
            .enemies
            .iter()
            .find(|f| f.present && f.actor.guid == guid)
            .map(|f| f.actor.level)
    }

    /// Developer teleport targets for living field enemies (zone 0).
    pub fn field_teleport_targets(&self) -> Vec<crate::dev_teleport::Target> {
        self.field_sim
            .enemies
            .iter()
            .filter(|f| f.present && f.state.health > 0)
            .map(|f| crate::dev_teleport::Target {
                guid: f.actor.guid,
                name: f.actor.name.clone(),
                zone_id: self.content.world.zone_id,
                position: f.state.position,
                heading: None,
                kind: "enemy".into(),
            })
            .chain(self.field_sim.homes.iter().cloned())
            // An entrance arrives on its own heading's side: without one the arrival followed the
            // player's facing, and from the north it put him in the Bixie Hive (rc-0137).
            .chain(self.drawn_battles().map(|b| crate::dev_teleport::Target {
                guid: b.spawner.guid,
                name: b.spawner.name.clone(),
                zone_id: 0,
                position: b.spawner.position,
                heading: self.fight_state.doors.pose(b.spawner.guid).map(|(h, _)| h),
                kind: "battle".into(),
            }))
            .chain(self.dungeon().into_iter().flat_map(|d| {
                // Inside an arena: the enemies currently standing.
                let states = self
                    .state
                    .active
                    .as_ref()
                    .map(|active| active.enemies.as_slice())
                    .unwrap_or_default();
                d.enemies
                    .iter()
                    .zip(states)
                    .filter(|(_, s)| s.health > 0 && !s.dormant)
                    .map(|(a, s)| crate::dev_teleport::Target {
                        guid: a.guid,
                        name: a.name.clone(),
                        zone_id: d.zone.zone_id,
                        position: s.position,
                        heading: None,
                        kind: "enemy".into(),
                    })
            }))
            .collect()
    }

    /// Battle spawners for the world's proximity visibility:
    /// (guid, name, name id, model id, position).
    /// (guid, name, name id, model, position, overhead icon image id).
    pub fn battle_spawners(&self) -> Vec<(u64, String, i32, i32, [f32; 3], i32)> {
        self.starters(false)
    }

    /// The doors and starters of `entrances.json`, in the shape of [`Self::battle_spawners`].
    pub fn entrance_spawners(&self) -> Vec<(u64, String, i32, i32, [f32; 3], i32)> {
        self.starters(true)
    }

    fn starters(&self, entrances: bool) -> Vec<(u64, String, i32, i32, [f32; 3], i32)> {
        self.drawn_battles()
            .filter(|b| self.entrance(b.spawner.guid).is_some() == entrances)
            .map(|b| {
                (
                    b.spawner.guid,
                    b.spawner.name.clone(),
                    b.spawner.name_id,
                    b.spawner.model_id,
                    b.spawner.position,
                    b.nameplate_image_id,
                )
            })
            .collect()
    }

    /// T879: each battle spawner with its combat marker, for the non-shared view
    /// (`NpcVisibility::add_battle_spawners`); the shared view sends it in `initialization`.
    pub fn battle_markers(&self) -> Vec<(u64, Notification)> {
        self.drawn_battles()
            .filter_map(|b| Some((b.spawner.guid, b.marker?)))
            .collect()
    }

    /// The battles whose own spawner stands in the world (`Doors::drawn`).
    pub(super) fn drawn_battles(&self) -> impl Iterator<Item = &FieldBattle> {
        self.fight_state.doors.drawn(&self.battles)
    }

    /// A field battle is playable only when every prize of the wheel its card showed can be
    /// granted: the definition resolves and its quantity fits one stack.
    /// Cave encounters have no `battles` row and are not subject to this check.
    pub fn battle_prizes_available(&self, id: u32, accepts: impl Fn(i32, u32) -> bool) -> bool {
        self.battles
            .iter()
            .find(|battle| battle.id == id)
            .is_none_or(|battle| {
                wheel_rows(&battle.prizes, self.player_profile)
                    .iter()
                    .all(|prize| accepts(prize.item_id, prize.quantity))
            })
    }

    /// The return location of a saved battle dropped at load, once.
    pub fn take_dropped_return(&mut self) -> Option<CharacterState> {
        self.dropped_return.take()
    }

    /// An overworld battle's arena is active (a dungeon without a guide).
    pub fn in_battle_arena(&self) -> bool {
        self.dungeon().is_some_and(|d| d.guide.is_none())
    }

    /// Show a battle's start screen again (e.g. after Go was refused: the
    /// screen hid the HUD, so the player needs it back to use Switch Jobs).
    pub fn reopen_battle_screen(&mut self, battle: u32, profile: i32) -> Vec<Vec<u8>> {
        let Some(b) = self.battles.iter().find(|b| b.id == battle) else {
            return Vec::new();
        };
        let instance = self.next_battle_instance();
        let packets = vec![
            details_packet(
                b.id,
                instance,
                [b.title_id, b.icon_id, b.description_id, self.card_difficulty(b)],
                false,
                false,
                &prize_bundle(&wheel_rows(&b.prizes, profile), b.card_coins()),
                &self.card_goals(b.id, b.objective_id, b.goal_total()),
            ),
            encounter_header(107, b.id, instance),
        ];
        self.pending_battle = Some((b.id, instance));
        packets
    }

    /// `Some(required)` when `level` is below the battle's configured floor.
    pub(crate) fn battle_level_refusal(&self, battle: u32, level: u32) -> Option<u32> {
        let required = self
            .battles
            .iter()
            .find(|row| row.id == battle)?
            .required_combat_level;
        level_refusal(level, required)
    }

    /// FRX-7: a battle's starter name and its event key, the first `live_event` among its
    /// starter and enemies. `None`: the battle stands all year (or there is no such battle).
    pub(crate) fn battle_event(&self, battle: u32) -> Option<(&str, &str)> {
        let row = self.battles.iter().find(|row| row.id == battle)?;
        let key = (std::iter::once(&row.spawner).chain(&row.enemies))
            .find_map(|actor| actor.live_event.as_deref())?;
        Some((row.spawner.name.as_str(), key))
    }

    /// Every production `begin` route asks this before the encounter changes.
    pub(super) fn admit_battle(&self, battle: u32) -> io::Result<()> {
        match self.battle_level_refusal(battle, self.job_level) {
            Some(required) => Err(invalid(&format!("combat level {required} required"))),
            None => Ok(()),
        }
    }

    /// T440: this player's live field-battle run as (battle id, run instance, title string id),
    /// the one a grouped member may be invited into. Caves and finished runs are never joinable.
    pub fn joinable_run(&self) -> Option<(u32, i32, i32)> {
        if self.in_rehearsal() {
            return None;
        }
        let run = self.state.active.as_ref()?;
        let live = matches!(
            run.phase,
            EncounterPhase::Loading | EncounterPhase::Fighting
        );
        let battle = self.battles.iter().find(|b| b.id == run.encounter_id)?;
        live.then_some((battle.id, run.instance_id, battle.title_id))
    }

    /// The battle whose start screen is open, consumed by Go (41/108). The
    /// player must still stand within `BATTLE_SCREEN_RADIUS` of the marker (or near
    /// where the click opened the card): an out-of-reach Go starts nothing, and the
    /// caller reports the refusal (A33). `None` covers both cases.
    pub fn take_pending_battle(&mut self, position: [f32; 3]) -> Option<u32> {
        let (id, _) = self.pending_battle.take()?;
        // Owner 2026-11-13: Go from a hooligan's card "didn't send me into an instance": the
        // hooligan had wandered off while the card was read. Go counts from the click's spot.
        let from = self.fight_state.card_from.take();
        let clicked_near = from.is_some_and(|from| distance(position, from) <= LINKED_CLICK_REACH);
        let near = clicked_near
            || self.battles.iter().filter(|b| b.id == id && !b.field_only).any(|b| {
                let marker = self.marker_position(b);
                distance(position, marker) <= BATTLE_SCREEN_RADIUS
                    || self.linked_actor_near(b.spawner.guid, marker, position)
            });
        near.then_some(id)
    }

    /// The battle whose waiting card is open, without consuming it.
    pub fn pending_battle_id(&self) -> Option<u32> {
        self.pending_battle.map(|(id, _)| id)
    }

    /// L1191: whether `position` is within reach of an actor whose click opens `starter`'s card
    /// (a present `instance_enemy` homed in its area, or a linked object), so Go from that
    /// card starts the battle as Go beside the starter does.
    fn linked_actor_near(&self, starter: u64, marker: [f32; 3], position: [f32; 3]) -> bool {
        let enemy = self.field_sim.enemies.iter().any(|f| {
            f.present
                && f.instance == Some(starter)
                && distance(f.actor.position, marker) <= LINKED_AREA
                && distance(position, f.state.position) <= LINKED_CLICK_REACH
        });
        enemy
            || (self.content.object_links.values())
                .any(|&(at, s)| s == starter && distance(position, at) <= LINKED_CLICK_REACH)
    }

    /// The marker's current spot: where its walk has taken it, else home.
    fn marker_position(&self, battle: &FieldBattle) -> [f32; 3] {
        self.field_sim
            .wander
            .get(&battle.spawner.guid)
            .map_or(battle.spawner.position, |w| w.position)
    }

    pub fn is_battle_spawner(&self, guid: u64) -> bool {
        self.battles.iter().any(|b| !b.field_only && b.spawner.guid == guid)
    }

    /// Actors whose interactions the encounter owns (overworld enemies and
    /// battle spawners); Legacy also lists some of their GUIDs as plain NPCs.
    pub fn is_field_actor(&self, guid: u64) -> bool {
        self.is_field_enemy(guid)
            || self.content.opening_starters.contains_key(&guid)
            || self.is_battle_spawner(guid)
            || self.content.object_links.contains_key(&guid)
    }

    /// Owner 2026-11-12: a click on an `instance_enemy` within reach opens its linked starter's or
    /// entrance's start card, exactly as a click on that starter does; `None` leaves the click to
    /// the ordinary interaction.
    pub(super) fn linked_battle_screen(
        &mut self,
        guid: u64,
        position: [f32; 3],
        profile: i32,
    ) -> Option<EncounterOutcome> {
        if self.active() {
            return None;
        }
        let enemy = self.field_sim.enemies.iter().find(|f| f.actor.guid == guid && f.present);
        let starter = if let Some(f) = enemy {
            f.starter.map(|id| (id, f.state.position))
        } else if let Some(&id) = self.content.opening_starters.get(&guid) {
            let (_, state) = self.content.world_enemies.iter().zip(&self.state.world_enemies)
                .find(|(a, s)| a.guid == guid && a.stages.contains(&self.state.world_stage) && s.health > 0)?;
            Some((id, state.position))
        } else {
            None
        };
        if let Some((id, at)) = starter {
            if distance(position, at) > LINKED_CLICK_REACH {
                return None;
            }
            let battle = self.battles.iter().find(|b| b.id == id)?;
            let out = if battle.field_only {
                EncounterOutcome {
                    replies: self.reopen_battle_screen(id, profile),
                    ..Default::default()
                }
            } else {
                self.battle_screen(battle.spawner.guid, self.marker_position(battle), profile)
            };
            self.fight_state.card_from = Some(position);
            return Some(out);
        }
        // Object links and worlds without the field-instance rules use their authored starter.
        let (object_at, starter, home) = match enemy {
            Some(enemy) => (enemy.state.position, enemy.instance?, Some(enemy.actor.position)),
            None => {
                let (at, starter) = *self.content.object_links.get(&guid)?;
                (at, starter, None)
            }
        };
        if distance(position, object_at) > LINKED_CLICK_REACH {
            return None;
        }
        let at = self.marker_position(self.battles.iter().find(|b| b.spawner.guid == starter)?);
        // A camp spreads over the map: only its members homed in the instance's own area link.
        if home.is_some_and(|home| distance(home, at) > LINKED_AREA) {
            return None;
        }
        let card = self.battle_screen(starter, at, profile);
        self.fight_state.card_from = Some(position);
        Some(card)
    }

    /// Spawner click: show the battle's start screen (difficulty, description,
    /// goal) without launching it. Go comes back as 41/108.
    pub(super) fn battle_screen(
        &mut self,
        guid: u64,
        position: [f32; 3],
        profile: i32,
    ) -> EncounterOutcome {
        if self.active() {
            return EncounterOutcome::default();
        }
        let Some(b) = self.battles.iter().find(|b| b.spawner.guid == guid) else {
            return EncounterOutcome::default();
        };
        let at = self.marker_position(b);
        if distance(position, at) > BATTLE_SCREEN_RADIUS {
            return EncounterOutcome::default();
        }
        // A closed entrance refuses; the straight launch offers its one-entry menu.
        if let Some(answer) = self.entrance_click(guid) {
            return answer;
        }
        let Some(b) = self.battles.iter().find(|b| b.spawner.guid == guid) else {
            return EncounterOutcome::default();
        };
        let instance = self.next_battle_instance();
        let preview = prize_bundle(&wheel_rows(&b.prizes, profile), b.card_coins());
        let (id, icon, title, description, objective, difficulty, count) = (
            b.id,
            b.icon_id,
            b.title_id,
            b.description_id,
            b.objective_id,
            self.card_difficulty(b),
            b.goal_total(),
        );
        // The client's card has words for levels 5, 9 and 13 only (locale 4199-4201).
        let level = (b.required_combat_level > difficulty_level(b.difficulty)
            && self.job_level < b.required_combat_level)
            .then(|| crate::chat::system(&format!("This fight needs a level {} job.", b.required_combat_level)));
        // A marker cannot inherit the previous linked actor's click location.
        self.fight_state.card_from = None;
        self.pending_battle = Some((id, instance));
        EncounterOutcome {
            replies: vec![
                details_packet(
                    id,
                    instance,
                    [title, icon, description, difficulty],
                    false,
                    false,
                    &preview,
                    &self.card_goals(id, objective, count),
                ),
                // 41/107 ZoneIsReady: the battle is in place, nothing to load.
                // DispatchEncounterPacket case 107 calls SetMiniGameReady
                // (00aa3fdf), turning the start screen's "Loading..." into Go!
                // (native run 023211 stayed on Loading without it).
                encounter_header(107, id, instance),
            ]
            .into_iter()
            .chain(level)
            .collect(),
            ..Default::default()
        }
    }

    pub fn is_field_enemy(&self, guid: u64) -> bool {
        self.field_sim
            .enemies
            .iter()
            .any(|f| f.present && f.actor.guid == guid)
    }

    /// Show or hide quest-gated field enemies for the player's active quests.
    /// A newly present enemy spawns at full health at home.
    pub fn set_active_quests(&mut self, active: &BTreeSet<u32>) -> EncounterOutcome {
        let mut out = EncounterOutcome::default();
        if self.active() || self.shared_fields.is_some() {
            return out;
        }
        let mut shown = Vec::new();
        for i in 0..self.field_sim.enemies.len() {
            let f = &mut self.field_sim.enemies[i];
            if f.quest_ids.is_empty() {
                continue;
            }
            let present = f.quest_ids.iter().any(|id| active.contains(id));
            if present == f.present {
                continue;
            }
            f.present = present;
            out.changed = true;
            if present {
                f.state = enemy_state(&f.actor);
                f.respawn_at = None;
                f.reset_motion();
                self.field_sim.attacks.remove(&f.actor.guid);
                shown.push(i);
            } else {
                if f.state.health > 0 {
                    out.replies.push(remove(f.actor.guid));
                }
                self.field_sim.moving.remove(&f.actor.guid);
            }
        }
        for i in &shown {
            let f = &self.field_sim.enemies[*i];
            f.append_spawn(
                &self.content.template,
                self.wire_state.data.enemy_name_scale,
                &mut out.replies,
            );
        }
        if !shown.is_empty() {
            let guids: Vec<u64> = shown
                .iter()
                .map(|i| self.field_sim.enemies[*i].actor.guid)
                .collect();
            out.replies.push(relevance(&guids, false));
        }
        out
    }

    pub fn field_guids(&self) -> Vec<u64> {
        self.field_sim
            .enemies
            .iter()
            .map(|f| f.actor.guid)
            .collect()
    }

    pub(super) fn field_initialization(&mut self) -> Vec<Vec<u8>> {
        self.field_combat = false;
        let mut packets = Vec::new();
        let mut alive = Vec::new();
        for f in self.field_sim.enemies.iter() {
            if f.present && f.state.health > 0 {
                f.append_spawn(
                    &self.content.template,
                    self.wire_state.data.enemy_name_scale,
                    &mut packets,
                );
                alive.push(f.actor.guid);
            }
        }
        if !alive.is_empty() {
            packets.push(relevance(&alive, false));
        }
        packets
    }

    pub(super) fn tick_wanderers_for(
        &mut self,
        players: &[FieldParticipant],
        now_ms: u64,
        elapsed: u64,
        out: &mut EncounterOutcome,
    ) {
        let ground = self.ground();
        for b in self.battles.iter() {
            let doors = &self.fight_state.doors;
            if doors.fixed(b.spawner.guid) || doors.replaces(b) {
                continue;
            }
            let home = b.spawner.position;
            let w = self.field_sim.wander.entry(b.spawner.guid).or_insert(Wander {
                position: home,
                waypoint: 0,
                pause_until: 0,
            });
            let Some(player) = players
                .iter()
                .min_by(|a, b| {
                    distance(a.position, w.position)
                        .total_cmp(&distance(b.position, w.position))
                        .then(a.guid.cmp(&b.guid))
                })
                .map(|p| p.position)
            else {
                continue;
            };
            let near = distance(player, w.position);
            if near > WANDER_SEEN {
                continue;
            }
            let guid = b.spawner.guid;
            if near < WANDER_NOTICE {
                // It notices the player: stop and face them, so it can be clicked.
                if self.field_sim.moving.contains(&guid) {
                    // Notice exception: this facing divides by the 3-D `near`
                    // clamped at 1 cm, not by `heading`'s true distance. Below
                    // 1 cm the direction is shorter than a unit vector; the
                    // client normalizes it and ignores it under its 0.01
                    // squared-length threshold (`0x0095dae0`), so these bytes
                    // must not change.
                    let d = near.max(0.01);
                    let face = [
                        (player[0] - w.position[0]) / d,
                        0.0,
                        (player[2] - w.position[2]) / d,
                    ];
                    out.replies.push(movement(guid, w.position, face));
                }
                stand(guid, &mut self.field_sim.moving, out);
                continue;
            }
            if now_ms < w.pause_until {
                continue;
            }
            let angle =
                std::f32::consts::FRAC_PI_4 + w.waypoint as f32 * std::f32::consts::FRAC_PI_2;
            // Waypoints sit on the ground, so the walker can reach them exactly.
            let goal = ground.snapped([
                home[0] + WANDER_RADIUS * angle.cos(),
                home[1],
                home[2] + WANDER_RADIUS * angle.sin(),
            ]);
            let left = distance(w.position, goal);
            let step = WANDER_SPEED * elapsed.min(250) as f32 / 1000.0;
            if left <= step {
                w.position = goal;
                w.waypoint = (w.waypoint + 1) % 4;
                w.pause_until = now_ms.saturating_add(WANDER_PAUSE_MS);
                // Waypoint exception: the arrival facing divides the goal
                // offset by WANDER_RADIUS, not by the 3-D distance to it.
                let face = [
                    (goal[0] - home[0]) / WANDER_RADIUS,
                    0.0,
                    (goal[2] - home[2]) / WANDER_RADIUS,
                ];
                out.replies.push(movement(guid, w.position, face));
                stand(guid, &mut self.field_sim.moving, out);
                continue;
            }
            let Some(face) = heading(w.position, goal, left) else {
                continue;
            };
            for (coord, to) in w.position.iter_mut().zip(goal) {
                *coord += (to - *coord) / left * step;
            }
            ground.snap(&mut w.position);
            out.replies.push(movement(guid, w.position, face));
            walk(guid, 2, &mut self.field_sim.moving, out); // loc_walk
        }
    }

    /// (R) Field actors roam, chase within a home leash, then evade home and
    /// heal. Returning actors ignore aggro until they arrive.
    pub(super) fn tick_field(
        &mut self,
        position: [f32; 3],
        now_ms: u64,
        elapsed: u64,
        out: &mut EncounterOutcome,
        total_damage: &mut u32,
        participants: Option<&[FieldParticipant]>,
        hits: &mut Vec<(u64, u32)>,
    ) {
        let ground = self.ground();
        let solo = [self.field_participant(self.solo_guid(), position, true)];
        let players = participants.unwrap_or(&solo);
        let shared = participants.is_some();
        let mut engaged = false;
        let mut respawned = Vec::new();
        // The field rules that are data (absent: nothing new is sent), the acts the brains
        // leave for the engine, and who got a target this tick (their neighbours join).
        let field_rules = self.brain_data().field.clone();
        let mut decided: Vec<(u64, Act)> = Vec::new();
        let mut joined: Vec<(u64, [f32; 3], u64)> = Vec::new();
        let plain = Behaviour::default();
        let no_tags = BTreeMap::new();
        for p in players {
            self.field_sim.seen.insert(p.guid, p.position);
        }
        for (i, f) in self.field_sim.enemies.iter_mut().enumerate() {
            let guid = f.actor.guid;
            if f.state.health == 0 {
                if f.respawn_at.is_some_and(|at| now_ms >= at) {
                    f.respawn_at = None;
                    f.state = enemy_state(&f.actor);
                    f.reset_motion();
                    self.field_sim.brains.remove(&guid);
                    self.field_sim.homing.remove(&guid);
                    if f.present {
                        respawned.push(i);
                    }
                }
                continue;
            }
            let b = self.behaviour_of.get(&guid).unwrap_or(&plain);
            let program = &b.brain.program;
            let home = ground.snapped(f.actor.position);
            let leash = f.leash_radius.unwrap_or(b.leash);
            if !f.present {
                continue;
            }
            // No client can see idle steps for an actor outside every shared view.
            // Chasers and evaders still need to release targets and finish returning.
            if shared && f.motion == FieldMotion::Idle && players.iter().all(|p| {
                p.known_npcs.as_ref().is_some_and(|known| !known.contains(&guid))
            }) {
                continue;
            }
            // Starters are never combatants. Only explicitly patrolling starters move.
            let patrol = f.is_starter();
            let roam = if patrol {
                // A fixed member can share its definition with a roaming pack.
                if program.stance.movement == Move::Hold {
                    continue;
                }
                let radius = self.skirmishes.as_ref().and_then(|p| p.patrol(f.actor.definition_id));
                let Some(radius) = radius else { continue };
                radius
            } else {
                f.roam_radius
            };
            let threat = f.threat.clone();
            let valid = |p: &&FieldParticipant| {
                !patrol && p.combat
                    && p.known_npcs
                        .as_ref()
                        .is_none_or(|known| known.contains(&guid))
                    && p.health > 0
                    && now_ms >= p.grace_until
                    && valid_position(p.position)
                    && (!shared || horizontal_distance(p.position, home) <= leash + b.reach)
                    && (f.attacks && distance(p.position, f.state.position)
                        <= if f.motion == FieldMotion::Chasing {
                            f.aggro_range + 4.0
                        } else {
                            f.aggro_range
                        }
                        // L083: whoever hurt it stays a target anywhere within its leash.
                        || threat.holds(p.guid)
                            && horizontal_distance(p.position, f.state.position) <= leash)
            };
            let targets: Vec<&FieldParticipant> = players.iter().filter(valid).collect();
            let player = self.skills.kit.book.taunter(guid, now_ms)
                .filter(|id| targets.iter().any(|p| p.guid == *id))
                .or_else(|| threat.pick(targets.iter().map(|p| p.guid), f.target))
                .and_then(|most| targets.iter().copied().find(|p| p.guid == most))
                .or_else(|| targets.iter().copied().find(|p| Some(p.guid) == f.target))
                .or_else(|| {
                    targets.iter().copied().min_by(|a, b| {
                        distance(a.position, f.state.position)
                            .total_cmp(&distance(b.position, f.state.position))
                            .then(a.guid.cmp(&b.guid))
                    })
                });
            // Forget anyone who left, fell, or got past the leash: it would never catch them.
            f.threat
                .retain(|player| targets.iter().any(|p| p.guid == player));
            let position = player.map_or(home, |p| p.position);
            let delta = player.map_or(f32::MAX, |_| distance(position, f.state.position));
            f.target = player.map(|p| p.guid);
            let mitigation = player.map_or(1., |p| p.mitigation);
            // (R) A 4 m hysteresis margin avoids target flicker at aggro range.
            // `player` is None for a chaser whose target left aggro range plus the 4 m margin (or, for one
            // on the threat table, the leash): the old distance give-up, now through `valid`.
            if !patrol && !shared && now_ms < self.field_grace_until
                || horizontal_distance(f.state.position, home) > leash
                || (f.motion == FieldMotion::Chasing && player.is_none())
            {
                f.motion = FieldMotion::Returning;
                f.roam_goal = None;
                f.target = None;
                f.threat.clear();
            }
            if f.motion == FieldMotion::Idle && player.is_some() {
                f.motion = FieldMotion::Chasing;
                f.roam_goal = None;
            }
            // Giving up ends what the brain remembers; the client is told once that the
            // enemy is running home.
            if f.motion == FieldMotion::Returning
                && self
                    .field_sim
                    .brains
                    .remove(&guid)
                    .is_some_and(|memory| memory.is_engaged())
            {
                if let Some(rules) = &field_rules {
                    self.field_sim.homing.insert(guid);
                    out.replies.extend([
                        wire::state(guid, rules.home_state),
                        wire::speed(guid, rules.home_speed),
                        wire::attach(guid, rules.home_tag, rules.home_effect, guid),
                    ]);
                }
            }
            // The decision: every tick for an enemy with a target, and for an idle one whose
            // rules can answer a player coming near.
            let nearest = players
                .iter()
                .filter(|p| p.health > 0)
                .map(|p| distance(p.position, f.state.position))
                .min_by(f32::total_cmp);
            let chasing = f.motion == FieldMotion::Chasing;
            let idle_rules = !patrol && f.motion == FieldMotion::Idle
                && program.wakes_idle()
                && nearest.is_some_and(|d| d <= 40.0);
            if chasing || idle_rules {
                let memory = self
                    .field_sim
                    .brains
                    .entry(guid)
                    .or_insert_with(|| Memory::seeded(guid));
                memory.spawned(now_ms);
                if chasing && !memory.is_engaged() {
                    memory.engaged(now_ms);
                    if let Some(rules) = &field_rules {
                        out.replies.push(wire::state(guid, rules.fight_state));
                    }
                    if let Some(target) = f.target {
                        joined.push((guid, f.state.position, target));
                    }
                }
                if !program.rules.is_empty() && !memory.yielded {
                    let view = View {
                        now_ms,
                        health_pct: super::arena_ai::health_pct(f.state.health, f.actor.max_health),
                        position: f.state.position,
                        home,
                        target: f.target,
                        target_distance: player.map(|_| delta),
                        nearest_player: nearest,
                        tags_alive: &no_tags,
                        signals: &[],
                        phase: memory.phase(),
                        night: false,
                    };
                    let mut acts = Vec::new();
                    brain::step(program, memory, &view, &mut acts);
                    for act in acts {
                        match act {
                            Act::Stance(_) | Act::Phase(_) => {}
                            Act::Attack(id) => memory.ordered = Some(id),
                            other => decided.push((guid, other)),
                        }
                    }
                }
            }
            let (stance, ordered, pace) = match self.field_sim.brains.get_mut(&guid) {
                Some(memory) if memory.yielded => continue,
                Some(memory) => (
                    memory.stance(program).clone(),
                    memory.ordered.take(),
                    memory.flags.speed,
                ),
                None => (program.stance.clone(), None, None),
            };
            let holds = !patrol && stance.movement == Move::Hold;
            let attack = ordered
                .as_deref()
                .or(stance.attack.as_deref())
                .and_then(|id| program.attack(id));
            let reach = attack.map_or(b.reach, brain::Attack::reach);
            if self.skills.stunned(guid, now_ms) && f.motion != FieldMotion::Returning {
                engaged |= f.motion == FieldMotion::Chasing;
                continue;
            }
            if f.motion == FieldMotion::Idle
                && f.roam_goal.is_none()
                && now_ms >= f.pause_until
                && roam > 0.0
                && !holds
            {
                // (R) Uniform disc samples, stable per GUID; no band/level roll.
                let angle = f.random() * std::f32::consts::TAU;
                let radius = f.random().sqrt() * roam.min(leash);
                f.roam_goal = ground.field_position([
                    home[0] + radius * angle.cos(),
                    home[1],
                    home[2] + radius * angle.sin(),
                ]);
                if f.roam_goal.is_none() {
                    f.pause_until = now_ms.saturating_add(3000);
                }
            }
            // L092: a scared enemy runs straight away from its scarer.
            let flee = self
                .skills
                .fleeing_from(guid, now_ms)
                .filter(|_| f.motion != FieldMotion::Returning);
            let (backing, hold_at) = match stance.movement {
                Move::KeepAway { min, max } if player.is_some() => (delta < min, max.max(reach)),
                _ => (false, reach),
            };
            let goal = match f.motion {
                // A root stops fleeing too; the scare still suppresses attacks below.
                _ if f.motion != FieldMotion::Returning && self.skills.rooted(guid, now_ms) => None,
                _ if flee.is_some() => {
                    flee.map(|from| super::battle_items::away_from(f.state.position, from, 10.0))
                }
                FieldMotion::Returning => Some(home),
                // Keeping its distance: back off when the target is too close, close in
                // when it is too far, stand in between.
                FieldMotion::Chasing if backing => {
                    Some(super::battle_items::away_from(f.state.position, position, 10.0))
                }
                FieldMotion::Chasing if delta > hold_at => Some(position),
                FieldMotion::Idle if now_ms >= f.pause_until => f.roam_goal,
                _ => None,
            };
            if let Some(goal) = goal {
                let left = distance(f.state.position, goal);
                let speed = if patrol {
                    WANDER_SPEED
                } else if f.motion == FieldMotion::Returning {
                    field_rules.as_ref().map_or(b.run_speed, |r| r.home_speed)
                } else {
                    pace.unwrap_or(b.move_speed) * self.skills.kit.book.speed(guid)
                };
                let stop = if f.motion == FieldMotion::Chasing && !backing {
                    (hold_at - 0.1).max(0.0)
                } else {
                    0.0
                };
                let step = (speed * elapsed.min(250) as f32 / 1000.0).min((left - stop).max(0.0));
                if left > 0.001 && step > 0.0 && !holds {
                    let (next, grounded) =
                        match advance(f.state.position, goal, left, step, &ground) {
                            Ok(next) => (next, true),
                            Err(next) => (next, false),
                        };
                    // Check BEFORE moving. Never take even one step outside home leash.
                    if backing && horizontal_distance(next, home) > leash {
                        // Cornered at the leash while backing off: it stands its ground.
                        stand(guid, &mut self.field_sim.moving, out);
                    } else if f.motion == FieldMotion::Chasing
                        && horizontal_distance(next, home) > leash
                    {
                        f.motion = FieldMotion::Returning;
                        f.roam_goal = None;
                    } else if grounded {
                        let face = heading(f.state.position, goal, left).unwrap_or_default();
                        f.state.position = next;
                        out.replies.push(movement(guid, next, face));
                        walk(guid, f.move_animation(), &mut self.field_sim.moving, out);
                        out.changed = true;
                    } else {
                        f.roam_goal = None;
                        f.pause_until = now_ms.saturating_add(3000);
                        if f.motion == FieldMotion::Chasing {
                            f.motion = FieldMotion::Returning;
                        }
                        stand(guid, &mut self.field_sim.moving, out);
                    }
                }
                if f.motion != FieldMotion::Chasing && distance(f.state.position, goal) <= 0.001 {
                    stand(guid, &mut self.field_sim.moving, out);
                    if f.motion == FieldMotion::Returning {
                        if f.state.health != f.actor.max_health {
                            f.state.health = f.actor.max_health;
                            out.replies
                                .extend(enemy_health(guid, f.state.health, f.actor.max_health));
                            out.changed = true;
                        }
                        self.field_sim.attacks.remove(&guid);
                        self.skills.forget_target(guid);
                        if let (Some(rules), true) =
                            (&field_rules, self.field_sim.homing.remove(&guid))
                        {
                            out.replies.extend([
                                wire::detach(guid, rules.home_tag),
                                wire::state(guid, rules.idle_state),
                                wire::speed(guid, b.move_speed),
                            ]);
                        }
                        f.motion = FieldMotion::Idle;
                        f.target = None;
                        f.reset_serial = f.reset_serial.wrapping_add(1);
                    }
                    f.roam_goal = None;
                    f.pause_until = now_ms.saturating_add(1500 + (f.random() * 1500.0) as u64);
                    continue;
                }
            }
            if f.motion != FieldMotion::Chasing {
                continue;
            }
            engaged = true;
            if flee.is_some() {
                continue;
            }
            // A chaser always has a target: one without was sent Returning above.
            let Some(victim) = player else {
                continue;
            };
            // (R) In the open world an attack lands at once: wind-up and flight are an
            // arena matter until field attacks get their own landing clock.
            let Some(attack) = attack else {
                continue;
            };
            // An event enemy's burst or lob marks its spot now and lands there later, on whoever
            // is still in it (`field_realm.rs`).
            if attack.kind != brain::AttackKind::Melee && self.field_sim.realm.bodies.contains_key(&guid) {
                let around = attack.kind == brain::AttackKind::Burst && !attack.at_target();
                let waits = (self.field_sim.attacks.get(&guid))
                    .is_some_and(|last| now_ms.saturating_sub(*last) < attack.interval_ms);
                if !(around && ordered.is_some()) && delta > reach || ordered.is_none() && waits {
                    continue;
                }
                stand(guid, &mut self.field_sim.moving, out);
                self.field_sim.attacks.insert(guid, now_ms);
                out.replies.push(animation(guid, attack.animation, false));
                let point = if around { f.state.position } else { position };
                if attack.projectile_effect != 0 {
                    out.replies.push(composite_effect(guid, attack.projectile_effect, point));
                }
                out.replies.extend(field_realm::edge(guid, attack, point, &ground));
                self.field_sim.realm.landings.push(field_realm::AreaLanding {
                    due: now_ms.saturating_add(attack.windup_ms + attack.travel_ms),
                    guid,
                    point,
                    attack: attack.clone(),
                    hit: f.actor.damage as f32 * attack.hit * self.skills.kit.book.dealt(guid),
                });
                continue;
            }
            if distance(position, f.state.position) <= reach {
                if !backing {
                    stand(guid, &mut self.field_sim.moving, out);
                }
                if ordered.is_none()
                    && self
                        .field_sim
                        .attacks
                        .get(&guid)
                        .is_some_and(|last| now_ms.saturating_sub(*last) < attack.interval_ms)
                {
                    continue;
                }
                self.field_sim.attacks.insert(guid, now_ms);
                out.replies.push(animation(guid, attack.animation, false));
                let special = match &attack.special {
                    Some(special) if f.random() < special.chance => Some(special),
                    _ => None,
                };
                let hit = special.map_or(attack.hit, |s| s.hit);
                let prior = if shared {
                    hits.iter()
                        .filter(|(guid, _)| *guid == victim.guid)
                        .map(|(_, d)| *d)
                        .fold(0_u32, u32::saturating_add)
                } else {
                    *total_damage
                };
                let left = victim.health.saturating_sub(prior);
                if victim.dodge > 0 && f.random() * 100.0 < victim.dodge as f32 {
                    continue;
                }
                let attack_damage = f.attack_damage(hit * self.skills.kit.book.dealt(guid), mitigation)
                    .saturating_sub(victim.absorb);
                let damage = attack_damage.min(left);
                if damage > 0 && self.skills.kit.table.is_some() {
                    if shared {
                        self.field_sim.incoming.entry(victim.guid).or_default().push((guid, damage));
                    } else {
                        self.arena.incoming.push(arena_ai::IncomingHit {
                            victim: victim.guid,
                            attacker: guid,
                            damage,
                            riders: Vec::new(),
                        });
                    }
                }
                out.replies.push(wire::enemy_hit(&wire::EnemyHit {
                    attacker: guid,
                    target: victim.guid,
                    damage,
                    target_max: victim.max_health,
                    target_current: left.saturating_sub(damage),
                    effect: self.wire_state.data.hit_effects.impact(
                        special.map_or(attack.effect, |s| s.effect), special.is_some(), damage, left,
                    ),
                    special: special.is_some(),
                    knockout: damage > 0 && damage == left,
                }));
                if shared {
                    hits.push((victim.guid, damage));
                } else {
                    *total_damage = total_damage.saturating_add(attack_damage);
                }
            }
        }
        self.land_realm_attacks(players, now_ms, out, hits);
        // Neighbours join (design 5.4): an idle enemy close to one that just got a target
        // takes up the same target at its next tick, and its own rules hear `ally_engaged`.
        if let Some(rules) = &field_rules {
            for (first, at, target) in joined {
                let tags = self
                    .behaviour_of
                    .get(&first)
                    .map(|b| b.brain.tags.clone())
                    .unwrap_or_default();
                for f in self.field_sim.enemies.iter_mut() {
                    let near = distance(f.state.position, at);
                    if f.actor.guid == first
                        || f.is_starter()
                        || !f.present
                        || f.state.health == 0
                        || f.motion != FieldMotion::Idle
                        || near > rules.join_radius
                    {
                        continue;
                    }
                    f.threat.add(target, 0);
                    self.field_sim
                        .brains
                        .entry(f.actor.guid)
                        .or_insert_with(|| Memory::seeded(f.actor.guid))
                        .ally_engaged(near, &tags);
                }
            }
        }
        for (guid, act) in decided {
            self.apply_act(guid, &act, now_ms, out);
        }
        for i in respawned {
            let f = &self.field_sim.enemies[i];
            if shared {
                // (R) One observer diff emits AddNpc/full HP, never a second
                // simulation spawn or HP correction for the same respawn.
                out.changed = true;
                continue;
            }
            f.append_spawn(
                &self.content.template,
                self.wire_state.data.enemy_name_scale,
                &mut out.replies,
            );
            out.replies.push(relevance(&[f.actor.guid], false));
            out.changed = true;
        }
        if !shared && engaged != self.field_combat && !self.world_stage_fighting() {
            self.field_combat = engaged;
            out.replies.extend([
                rules(engaged),
                combat_flag(132, 0, 0, engaged),
                combat_flag(133, 0, 0, engaged),
            ]);
        }
    }
}

#[cfg(test)]
mod ward_tests {
    use super::*;

    #[test]
    fn ward_pressure_uses_live_motion_and_the_authoritative_field() {
        let (dir, mut engine) = shared::tests::engine();
        std::fs::remove_dir_all(dir).unwrap();
        let f = &mut engine.field_sim.enemies[0];
        let guid = f.actor.guid;
        let names = [f.actor.name_id];
        let at = f.state.position;
        f.attacks = true;
        let pressure = |engine: &EncounterEngine, field: Option<&SharedFieldState>| {
            engine.field_pressure(field, at, 11., &names, 100)
        };
        assert_eq!(pressure(&engine, None), Some(1));
        let mut field = engine.take_shared_fields().unwrap();
        assert_eq!(pressure(&engine, None), None);
        assert_eq!(pressure(&engine, Some(&field)), Some(1));
        field.field_sim.enemies[0].attacks = false;
        assert_eq!(pressure(&engine, Some(&field)), Some(0), "idle retaliation-only camp");
        let f = &mut field.field_sim.enemies[0];
        f.motion = FieldMotion::Chasing;
        f.target = Some(1);
        assert_eq!(pressure(&engine, Some(&field)), Some(1));
        field.stuns.insert(guid, 200);
        assert_eq!(pressure(&engine, Some(&field)), Some(0));
        field.stuns.clear();
        field.field_sim.enemies[0].motion = FieldMotion::Returning;
        assert_eq!(pressure(&engine, Some(&field)), Some(0), "evading with a stale target");
        let f = &mut field.field_sim.enemies[0];
        f.motion = FieldMotion::Chasing;
        f.target = None;
        assert_eq!(pressure(&engine, Some(&field)), Some(0), "dropped aggro");
        let f = &mut field.field_sim.enemies[0];
        f.target = Some(1);
        f.state.position[0] += 20.;
        assert_eq!(pressure(&engine, Some(&field)), Some(0), "not the spawn site");
        let f = &mut field.field_sim.enemies[0];
        f.state.position = at;
        f.present = false;
        assert_eq!(pressure(&engine, Some(&field)), Some(0));
        let f = &mut field.field_sim.enemies[0];
        f.present = true;
        f.state.health = 0;
        assert_eq!(pressure(&engine, Some(&field)), Some(0));
    }
}

/// Facing from `from` toward `to` for a walk or chase step: the horizontal
/// delta divided by the full 3-D distance. `left` is the caller's
/// `distance(from, to)`, so the hot path computes the square root once.
/// Movement is opcode 125 (`0x008e5940`); its direction is a horizontal
/// vector that the client normalizes before `atan2(X, Z)` (`0x0095dae0`), so
/// the y component is zero. `None` when the spots coincide, in which case the
/// caller sends a zero facing (there is no direction to communicate).
/// Documented exceptions kept inline: the notice facing in
/// `tick_wanderers_for` (divides by 3-D distance clamped at 1 cm) and the
/// waypoint-arrival heading (divides the goal offset by `WANDER_RADIUS`);
/// `kite_turn`'s negated facing in `encounter.rs` is separate.
fn heading(from: [f32; 3], to: [f32; 3], left: f32) -> Option<[f32; 3]> {
    (left > 0.001).then(|| [(to[0] - from[0]) / left, 0.0, (to[2] - from[2]) / left])
}

/// The integrated next spot toward `goal`. `left` is the caller's
/// `distance(position, goal)` and the caller guards it above 1 mm; `Ok` is
/// snapped by `ground`, and `Err` carries the same integrated spot when ground
/// refuses it (`Ground::grounded_position`), so the caller can still apply its
/// "home leash before moving" rule first, exactly as the old two-step check
/// did. The bare `Ground::snap` walk in `tick_wanderers_for` stays inline
/// because it never refuses a step.
fn advance(
    position: [f32; 3],
    goal: [f32; 3],
    left: f32,
    step: f32,
    ground: &Ground,
) -> Result<[f32; 3], [f32; 3]> {
    let mut next = position;
    for (coord, to) in next.iter_mut().zip(goal) {
        *coord += (to - *coord) / left * step;
    }
    ground.grounded_position(next, Some(position)).ok_or(next)
}

/// Stop the walk animation if this actor was walking: the `moving` set is the
/// only record of the start/stop pairs, so one helper keeps them in step. The
/// movement frame is pushed by the caller before this one.
fn stand(guid: u64, moving: &mut BTreeSet<u64>, out: &mut EncounterOutcome) {
    if moving.remove(&guid) {
        out.replies.push(animation(guid, 1, true)); // loc_stand
    }
}

/// Start the walk animation if this actor was standing. `id` is 2 (`loc_walk`)
/// for battle starters and 3 (`loc_run`) for fighting field actors.
fn walk(guid: u64, id: i32, moving: &mut BTreeSet<u64>, out: &mut EncounterOutcome) {
    if moving.insert(guid) {
        out.replies.push(animation(guid, id, true));
    }
}
