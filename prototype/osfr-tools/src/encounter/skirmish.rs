//! (R) A field creature outside open combat is a way into a fight, not a second
//! target. Prefer its local, open entrance. For kinds without one, stage the
//! same level-scaled opponents in a private clearing, preserving kill IDs.
use super::*;
use crate::world_regions::RegionTable;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rules {
    open_combat_region: u32,
    patrols: BTreeMap<i32, f32>,
    /// (R) Shared enemy-family art, keyed by the same definition as the roster.
    /// Values are client Images.txt rows, not the overhead combat markers.
    #[serde(default)]
    panel_by_definition: BTreeMap<i32, i32>,
    zone: ZoneTransition,
    positions: Vec<[f32; 3]>,
    objective_id: i32,
    count: usize,
    #[serde(default)]
    encounters: BTreeMap<i32, Pack>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    count: usize,
    title_id: i32,
    objective_id: i32,
    name: String,
    name_id: i32,
}

pub(super) struct Policy {
    rules: Rules,
    regions: Option<RegionTable>,
}

impl Policy {
    pub(super) fn patrol(&self, definition: i32) -> Option<f32> {
        self.rules.patrols.get(&definition).copied()
    }
}

impl Rules {
    pub(super) fn load(self, directory: &Path) -> io::Result<Arc<Policy>> {
        validate_zone(&self.zone)?;
        let count_ok = |n| (1..=self.positions.len()).contains(&n);
        if self.positions.len() > 16 || !count_ok(self.count) || self.objective_id <= 0
            || self.positions.iter().any(|p| !valid_position(*p))
            || self.patrols.values().any(|r| !(*r > 0.0 && *r <= 40.0))
            || self.panel_by_definition.values().any(|&image| image <= 0)
            || self.encounters.values().any(|p| !count_ok(p.count) || p.name.trim().is_empty()
                || p.name_id <= 0 || p.title_id <= 0 || p.objective_id <= 0)
        {
            return Err(invalid("invalid field skirmish roster"));
        }
        let regions = RegionTable::load(directory)?;
        Ok(Arc::new(Policy { rules: self, regions }))
    }
}

// Battle IDs are stable across reloads and independent of which player sees
// the actor. Each kind reserves 32 slots for levels 1..20. Actor GUIDs use
// their own namespace, never the clicked overworld GUID.
fn battle_id(a: &Actor) -> io::Result<u32> {
    u32::try_from(a.definition_id).ok()
        .and_then(|id| id.checked_mul(32))
        .and_then(|id| id.checked_add(50_000_000 + a.level))
        .filter(|&id| id <= i32::MAX as u32 && (1..=20).contains(&a.level))
        .ok_or_else(|| invalid("invalid skirmish identity"))
}

impl Rules {
    fn register(&self, actor: &mut Actor, coins: &[u32; 5], rows: &mut BTreeMap<u32, FieldBattle>) -> io::Result<u32> {
        let id = battle_id(actor)?;
        let pack = self.encounters.get(&actor.definition_id);
        if let Some(p) = pack {
            actor.name.clone_from(&p.name);
            actor.name_id = p.name_id;
        }
        rows.entry(id).or_insert_with(|| {
            let mut spawner = actor.clone();
            spawner.guid = 0x534B_0000_0000_0000 | (u64::from(id) << 8);
            spawner.stages.clear();
            let count = pack.map_or(self.count, |p| p.count);
            let enemies = self.positions[..count].iter().enumerate().map(|(i, &position)| {
                let mut enemy = spawner.clone();
                enemy.guid += i as u64 + 1;
                enemy.position = position;
                enemy
            }).collect();
            let objective_id = pack.map_or(self.objective_id, |p| p.objective_id);
            let difficulty = combat_rules::difficulty_of(actor.level);
            FieldBattle {
                field_only: true, id, title_id: pack.map_or(actor.name_id, |p| p.title_id),
                description_id: objective_id, objective_id, difficulty, required_combat_level: 0,
                completion_only: false,
                spawner, enemies, zone: self.zone.clone(), marker: None, combat_marker: Default::default(),
                icon_id: self.panel_by_definition.get(&actor.definition_id).copied().unwrap_or_else(no_icon),
                nameplate_image_id: default_battle_icon(), prizes: Vec::new(),
                wheel_coins: 0, drops: Vec::new(), reward_coins: combat_rules::by_difficulty(coins, difficulty), source: serde_json::Value::Null,
            }
        });
        Ok(id)
    }
}

impl EncounterEngine {
    /// Bind after either side of the field/entrance join changes, including hot reload.
    pub(super) fn bind_skirmishes(&mut self) -> io::Result<()> {
        let Some(policy) = &self.skirmishes else { return Ok(()) };
        let mut rows = BTreeMap::new();
        let (rules, coins) = (&policy.rules, &self.rules.pay.field_coins);
        let content = Arc::make_mut(&mut self.content);
        let old: BTreeSet<_> = self.battles.iter().filter(|b| b.field_only).map(|b| b.id).collect();
        Arc::make_mut(&mut self.battles).retain(|b| !b.field_only);
        content.dungeons.retain(|d| !old.contains(&d.id));
        content.opening_starters.clear();
        for a in &mut content.world_enemies {
            let id = rules.register(a, coins, &mut rows)?;
            content.opening_starters.insert(a.guid, id);
        }
        for f in self.field_sim.enemies.iter_mut() {
            let [x, _, z] = f.actor.position;
            let region = policy.regions.as_ref().and_then(|r| r.region_at(content.world.zone_id, x, z));
            // A realm event's enemy fights where it stands, wherever its place is.
            if region == Some(rules.open_combat_region) || self.field_sim.realm.bodies.contains_key(&f.actor.guid) {
                f.starter = None;
                continue;
            }
            let authored = f.instance.and_then(|guid| self.battles.iter().find(|b| {
                b.spawner.guid == guid && !b.enemies.is_empty()
                    && distance(f.actor.position, b.spawner.position) <= field::LINKED_AREA
            }));
            f.starter = Some(match authored {
                Some(b) => b.id,
                None => rules.register(&mut f.actor, coins, &mut rows)?,
            });
        }
        for (_, b) in rows {
            if content.dungeons.iter().any(|d| d.id == b.id) || self.battles.iter().any(|a| a.id == b.id) {
                return Err(invalid("duplicate field skirmish id"));
            }
            content.dungeons.push(b.dungeon());
            Arc::make_mut(&mut self.battles).push(b);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encounter::shared::tests::{TEST_ENEMY, engine};

    /// The Big Quiet stood still and a click offered a private fight that could never open.
    #[test]
    fn an_enemy_of_a_realm_event_fights_where_it_stands() {
        let (dir, mut engine) = engine();
        let rules: Rules = serde_json::from_value(serde_json::json!({
            "open_combat_region": 1, "patrols": {}, "positions": [[0, 0, 0]], "objective_id": 14, "count": 1,
            "zone": {"zone_id": 412, "name": "0", "sky": "", "geometry_id": 214, "position": [0, 0, 0],
                "rotation": [0, 0, 1], "tutorial": false},
        })).unwrap();
        engine.skirmishes = Some(rules.load(&dir).unwrap());
        engine.bind_skirmishes().unwrap();
        assert!(engine.field_sim.enemies[0].is_starter());
        engine.field_sim.realm.bodies.insert(TEST_ENEMY, Default::default());
        engine.bind_skirmishes().unwrap();
        assert!(!engine.field_sim.enemies[0].is_starter());
        fs::remove_dir_all(dir).unwrap();
    }
}
