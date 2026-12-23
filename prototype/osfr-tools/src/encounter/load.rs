use super::*;

// These two published encounters.json files differ only by dungeon 411's card icon.
// Pin both ends: a different roster or ruleset still needs its own compatibility review.
const BEFORE_CARD_ICON: &str = "2d465c7e70edcd725345f512c26883fb0d31124e2af89d1b103e432927b5d9a4";
const WITH_CARD_ICON: &str = "0208f1f8e1d9ff61a342393e061f0d8d3ddd0fb85e99f280430c94948bdb3791";

/// The parsed content as an engine at its default state. Logins share one and restore their
/// save from it: parsing it for each of them held the server's only loop for seconds.
#[derive(Clone)]
pub struct EncounterTemplate {
    /// `encounters.json` alone. Saves are checked against it, not against the fights and
    /// battles later loads add to the engine's own list.
    base: Arc<Content>,
    pub(crate) engine: EncounterEngine,
}

impl EncounterEngine {
    pub fn load(directory: impl AsRef<Path>, state: Option<EncounterState>) -> io::Result<Self> {
        EncounterTemplate::load(directory.as_ref())?.restore(state)
    }
}

impl EncounterTemplate {
    pub fn load(directory: &Path) -> io::Result<Self> {
        let scale = CombatScale::load(directory)?;
        let rules = CombatRules::load(directory)?;
        let bytes = fs::read(directory.join("encounters.json"))?;
        if bytes.len() > 128 * 1024 {
            return Err(invalid("encounter content too large"));
        }
        let mut content: Content =
            serde_json::from_slice(&bytes).map_err(|e| invalid(&e.to_string()))?;
        // The same local-filename rule the other template descriptors use.
        content.template =
            crate::startup_snapshot::embedded_bytes(directory, &content.template_file, "", 4096)?;
        let t = &content.template;
        if t.len() != 334
            || t[..4] != [35, 0, 2, 0]
            || hash(t) != content.template_sha256
            || [73, 81, 85, 106, 163]
                .iter()
                .any(|&o| t[o..o + 4] != [0; 4])
            || t[224] != 1
            || t[133..137] != 100_i32.to_le_bytes()
        {
            return Err(invalid("unsupported encounter NPC template"));
        }
        if content.schema_version != 1
            || content.dungeons.is_empty()
            || content.dungeons.len() > 4
            || content.world_enemies.len() > 32
        {
            return Err(invalid("invalid encounter content bounds"));
        }
        validate_zone(&content.world)?;
        let mut ids = BTreeSet::new();
        let mut guids = BTreeSet::new();
        for a in &content.world_enemies {
            validate_actor(a)?;
            if !guids.insert(a.guid) {
                return Err(invalid("duplicate actor GUID"));
            }
        }
        for d in &content.dungeons {
            if d.id == 0
                || !ids.insert(d.id)
                || d.title_id <= 0
                || d.description_id <= 0
                || d.objective_id <= 0
                || d.enemies.is_empty()
                || d.enemies.len() > 32
                || d.reward_coins > 1_000_000
                || d.reward_items.len() > 16
                || d.reward_items
                    .iter()
                    .any(|(id, n)| *id <= 0 || *n == 0 || *n > 10000)
            {
                return Err(invalid("invalid dungeon content"));
            }
            validate_zone(&d.zone)?;
            if let Some(guide) = &d.guide {
                validate_actor(guide)?;
                if !guids.insert(guide.guid) {
                    return Err(invalid("duplicate actor GUID"));
                }
            }
            for a in &d.enemies {
                validate_actor(a)?;
                if !guids.insert(a.guid) {
                    return Err(invalid("duplicate actor GUID"));
                }
            }
        }
        for a in (content.world_enemies.iter_mut())
            .chain(content.dungeons.iter_mut().flat_map(|d| &mut d.enemies))
        {
            scale.scale_world_enemy(a);
        }
        let state = EncounterState {
            version: 1,
            content_sha256: hash(&bytes),
            active: None,
            world_stage: 0,
            world_enemies: content.world_enemies.iter().map(enemy_state).collect(),
            player_health: scale.player_base_health(),
            rewarded: BTreeSet::new(),
            next_instance_id: 1,
        };
        let base = Arc::new(content);
        let mut engine = EncounterEngine {
            content: Arc::clone(&base),
            state,
            last_attack: None,
            last_tick: None,
            field_sim: FieldSim::default(),
            arena: ArenaSim::default(),
            dropped_return: None,
            energy: rules.energy.max,
            rules,
            run: director::RunSlot::default(),
            wire_state: Box::default(),
            kit_state: Box::default(),
            brain_state: Box::default(),
            fight_state: Box::default(),
            energy_regen_at: 0,
            heal_over_time: None,
            max_health: scale.player_base_health(),
            scale,
            damage_scale: 1.0,
            crit_percent: 0,
            crit_seed: 0x5eed_c417_0000_0001,
            god: false,
            fight_log: Vec::new(),
            ability_ready: BTreeMap::new(),
            last_weapon_refusal: None,
            skills: SkillEffects::default(),
            player_profile: 0,
            job_level: 1,
            armed: false,
            results_presented: false,
            shared_fields: None,
            shared_sender: None,
            field_combat: false,
            field_grace_until: 0,
            knocked_out_at: None,
            paid_revive_cost: revive::RETAIL_REVIVE_COST,
            battles: Arc::default(),
            pending_battle: None,
            skirmishes: None,
            terrain: None,
            behaviour_presets: Arc::default(),
            behaviour_of: Arc::default(),
            power_ups: None,
            power_up_rng: None,
            pickups: Vec::new(),
            next_pickup: 0,
            held_power_up: None,
            field_rewards: Arc::new(field_rewards::FieldKillRewards::load(directory)?),
            pickup_zone: None,
            pickup_instance: None,
        };
        engine.load_wire(directory)?;
        engine.load_scale(directory)?;
        engine.load_kits(directory)?;
        engine.load_fights(directory)?;
        engine.load_brains(directory)?;
        Ok(Self { base, engine })
    }

    /// One character's engine: this content, with its save checked against it.
    pub fn restore(&self, state: Option<EncounterState>) -> io::Result<EncounterEngine> {
        let mut engine = self.engine.clone();
        // Every player's drops roll their own stream.
        if engine.power_up_rng.is_some() {
            engine.power_up_rng = Some(Rng::from_entropy()?);
        }
        let Some(mut state) = state else {
            return Ok(engine);
        };
        let (content, scale) = (&self.base, &self.engine.scale);
        let content_hash = &self.engine.state.content_sha256;
        let ids: BTreeSet<u32> = content.dungeons.iter().map(|d| d.id).collect();
        if state.content_sha256 == BEFORE_CARD_ICON && *content_hash == WITH_CARD_ICON {
            state.content_sha256.clone_from(content_hash);
        }
        // Saves from before battles were kept out of `rewarded` can hold
        // an overworld battle id (field_battles.json loads later). The
        // content hash below still pins the opening content, so an unknown
        // id here can only be such a battle: drop it rather than refuse
        // the login.
        state.rewarded.retain(|id| ids.contains(id));
        // (R) A world knockout is held in memory and saved as zero health; the
        // respawn window is not persisted, so a reload wakes the character.
        if state.active.is_none() && state.player_health == 0 {
            state.player_health = scale.player_base_health();
        }
        if state.version != 1
            || state.content_sha256 != *content_hash
            || state.player_health > PLAYER_HEALTH_CAP
            || state.next_instance_id <= 0
            || state.rewarded.iter().any(|id| !ids.contains(id))
        {
            return Err(invalid("incompatible encounter state"));
        }
        restore_enemies(&mut state.world_enemies, &content.world_enemies)?;
        let mut dropped_return = None;
        if state
            .active
            .as_ref()
            .is_some_and(|a| !content.dungeons.iter().any(|d| d.id == a.encounter_id))
        {
            // The character is saved in the battle arena: send it back to
            // where the battle started (see take_dropped_return).
            dropped_return = state.active.as_ref().map(|a| a.return_location.clone());
            // Overworld battles are not in encounters.json (they come from
            // field_battles.json after load). A save taken mid-battle returns
            // the player to the world at full health instead of failing.
            state.active = None;
            state.player_health = scale.player_base_health();
        }
        if let Some(a) = &mut state.active {
            let d = content
                .dungeons
                .iter()
                .find(|d| d.id == a.encounter_id)
                .ok_or_else(|| invalid("unknown saved encounter"))?;
            a.return_location.validate()?;
            if a.return_location.zone_id != content.world.zone_id
                || a.instance_id <= 0
                || a.instance_id >= state.next_instance_id
            {
                return Err(invalid("invalid encounter return/instance"));
            }
            restore_enemies(&mut a.enemies, &d.enemies)?;
            let cleared = a.enemies.iter().all(|e| e.health == 0);
            if (a.phase == EncounterPhase::Won
                && (!cleared || !state.rewarded.contains(&d.id) || state.player_health == 0))
                || (a.phase == EncounterPhase::Lost && state.player_health != 0)
                || (matches!(a.phase, EncounterPhase::Fighting | EncounterPhase::Loading)
                    && (cleared || state.player_health == 0))
            {
                return Err(invalid("inconsistent encounter phase"));
            }
        }
        engine.state = state;
        engine.dropped_return = dropped_return;
        Ok(engine)
    }
}
