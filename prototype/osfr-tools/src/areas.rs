//! Areas from content: places of their own that a player walks into through a door. Each file in
//! `areas/*.json` holds complete areas, so a pack adds a place as data and two packs never touch
//! the same file. Without the folder nothing here does anything. All of it is new (R): the
//! original game kept its places in one continent and its battle instances.
//!
//! An area names a scene of the client (or of the pack), where players arrive, the box they may
//! stand in, and its actors. An actor is scenery, a `click` (`npc_presentation::Click`: a harvest
//! that regrows for each player), a door (`to`), or a creature that walks its `path`. People with
//! talk, quests or shops are ordinary `npcs/` rows whose `house_zone_id` is the area's id.
//! `gameplay/areas.rs` binds this to a session.
use crate::{
    npc_presentation::Click,
    world_events::piece_052 as patrol,
    startup_world::NpcSpawn,
    world::{NpcVisibility, OPEN_WORLD_ZONE, content_spawn_template, facing},
    zone_transition::ZoneTransition,
};
use serde::Deserialize;
use std::{collections::BTreeSet, io, path::Path};

/// `to` of the door that leads back to where the player came from.
pub const HOME: &str = "home";
/// (R) Area ids double as zone ids: clear of the house lots, the regions and the battle scenes.
const FIRST_ID: u32 = 100_000;
/// (R) How far from an actor a click still counts, as for the gathering nodes.
const DEFAULT_REACH: f32 = 12.0;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema_version: u32,
    areas: Vec<Area>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub id: u32,
    pub key: String,
    /// The pack whose client files this area needs (its scene). A player whose launcher has not
    /// installed it stays outside. Without it the client's own files are enough for everybody.
    #[serde(default)]
    pub pack: Option<String>,
    /// Shown on screen on arrival.
    pub name: String,
    pub scene: String,
    pub sky: String,
    #[serde(default = "default_geometry")]
    pub geometry_id: i32,
    /// x, y, z and heading in radians.
    pub arrive: [f32; 4],
    /// The box a player may stand in, two corners. Outside it (a fall through the floor, a
    /// climb over the edge) the player is put back at `arrive`.
    pub bounds: [[f32; 3]; 2],
    #[serde(default)]
    pub actors: Vec<Actor>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub guid: u64,
    pub model_id: i32,
    /// Without a name the actor has no nameplate.
    #[serde(default)]
    pub name: Option<String>,
    /// x, y, z and heading in radians.
    pub at: [f32; 4],
    /// The zone it stands in: this area unless given; 0 is the open world (the way in).
    #[serde(default)]
    pub zone: Option<u32>,
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub texture_alias: String,
    #[serde(default)]
    pub tint_alias: String,
    #[serde(default)]
    pub animation_id: Option<i32>,
    /// A lasting composite effect of the client: a glow, sparkles, or music.
    #[serde(default)]
    pub effect_id: i32,
    /// A door: the key of an area, or `home`.
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub click: Option<Click>,
    #[serde(default = "default_reach")]
    pub reach: f32,
    /// Points it walks round, starting and ending at `at`.
    #[serde(default)]
    pub path: Vec<[f32; 3]>,
    #[serde(default = "default_speed")]
    pub speed: f32,
}

fn default_geometry() -> i32 {
    214
}
fn one() -> f32 {
    1.0
}
fn default_reach() -> f32 {
    DEFAULT_REACH
}
fn default_speed() -> f32 {
    1.5
}

pub(crate) fn point([x, y, z, _]: [f32; 4]) -> [f32; 3] {
    [x, y, z]
}

pub(crate) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt()
}

impl Area {
    pub fn scene(&self) -> ZoneTransition {
        let [x, y, z, heading] = self.arrive;
        let [rx, ry, rz, _] = facing(heading);
        ZoneTransition {
            envelope_flag: 1,
            scene: self.scene.clone(),
            type_id: 2,
            position: [x, y, z, 1.0],
            rotation: [rx, ry, rz, 0.0],
            sky: self.sky.clone(),
            id: self.id as i32,
            geometry_id: self.geometry_id,
            override_update_radius: true,
            unknown: 1,
            ..Default::default()
        }
    }

    pub fn contains(&self, position: [f32; 3]) -> bool {
        let [low, high] = self.bounds;
        (0..3).all(|i| (low[i]..=high[i]).contains(&position[i]))
    }

    fn problem(&self) -> Option<String> {
        let word = |text: &str| {
            !text.is_empty()
                && text.len() <= 64
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        };
        if self.id < FIRST_ID || i32::try_from(self.id).is_err() {
            return Some(format!("id must be {FIRST_ID} or more"));
        }
        if !word(&self.key) || self.key == HOME || !word(&self.scene) || !word(&self.sky) {
            return Some("bad key, scene or sky name".into());
        }
        if self.name.is_empty() || self.name.len() > 60 {
            return Some("the name needs 1 to 60 characters".into());
        }
        if !self.arrive.iter().all(|v| v.is_finite()) || !self.contains(point(self.arrive)) {
            return Some("the arrival point is outside the bounds".into());
        }
        self.actors.iter().find_map(|actor| {
            actor.problem().map(|reason| format!("actor {}: {reason}", actor.guid))
        })
    }
}

impl Actor {
    fn problem(&self) -> Option<&'static str> {
        let text = |text: &str| text.len() <= 120 && !text.chars().any(char::is_control);
        let numbers = (self.at.iter()).chain(self.path.iter().flatten());
        if self.guid == 0 || self.model_id <= 0 {
            Some("needs a guid and a model")
        } else if !numbers.chain([&self.reach]).all(|v| v.is_finite()) {
            Some("a number is not finite")
        } else if !(0.1..=10.0).contains(&self.scale) {
            Some("scale outside 0.1..=10")
        } else if !(0.1..=patrol::MAX_PATROL_SPEED).contains(&self.speed) {
            Some("speed outside 0.1..=6.25")
        } else if ![Some(&self.texture_alias), Some(&self.tint_alias), self.name.as_ref()]
            .into_iter()
            .flatten()
            .all(|v| text(v))
        {
            Some("bad text")
        } else {
            None
        }
    }

    fn spawn(&self) -> NpcSpawn {
        let [x, y, z, heading] = self.at;
        let mut spawn = NpcSpawn {
            actor_id: self.guid,
            model_id: self.model_id,
            npc_name: self.name.clone().unwrap_or_default(),
            hide_nameplate: u8::from(self.name.is_none()),
            texture_alias: self.texture_alias.clone(),
            tint_alias: self.tint_alias.clone(),
            composite_effect_id: self.effect_id,
            scale: self.scale,
            position: [x, y, z, 1.0],
            rotation: facing(heading),
            ..content_spawn_template()
        };
        if let Some(id) = self.animation_id {
            spawn.animation_id = id;
        }
        if self.to.is_none() && self.click.is_none() {
            (spawn.is_interactable, spawn.interact_range) = (0, 0);
        }
        if !self.path.is_empty() {
            spawn.speed = self.speed;
            (spawn.walk_animation_id, spawn.run_animation_id, spawn.stand_animation_id) =
                patrol::locomotion_animation_ids();
        }
        spawn
    }

    /// Where a walking creature is at this moment and which way it goes. It depends on the clock
    /// alone, so everybody on a server sees it in the same place.
    pub fn walk(&self, now_ms: u64) -> Option<([f32; 3], [f32; 3])> {
        let start = point(self.at);
        let mut stops = vec![start];
        stops.extend(&self.path);
        stops.push(start);
        let length: f32 = stops.windows(2).map(|leg| distance(leg[0], leg[1])).sum();
        if self.path.is_empty() || length < 0.1 {
            return None;
        }
        let round_ms = (f64::from(length / self.speed) * 1000.0).max(1.0);
        let mut left = (now_ms as f64 % round_ms / 1000.0) as f32 * self.speed;
        for leg in stops.windows(2) {
            let step = distance(leg[0], leg[1]);
            if step > 0.0 && left <= step {
                let at = |i: usize| leg[0][i] + (leg[1][i] - leg[0][i]) * left / step;
                let toward = [leg[1][0] - leg[0][0], 0.0, leg[1][2] - leg[0][2]];
                let flat = (toward[0].powi(2) + toward[2].powi(2)).sqrt().max(0.001);
                return Some(([at(0), at(1), at(2)], toward.map(|v| v / flat)));
            }
            left -= step;
        }
        None
    }
}

#[derive(Debug, Default)]
pub struct Areas(Vec<Area>);

impl Areas {
    pub fn load(content_dir: &Path) -> io::Result<Self> {
        let folder = content_dir.join("areas");
        if !folder.is_dir() {
            return Ok(Self::default());
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            files.push(entry?.path());
        }
        files.retain(|path| path.extension().is_some_and(|e| e == "json"));
        files.sort();
        let mut areas: Vec<Area> = Vec::new();
        for path in files {
            let refuse = |reason: String| {
                let reason = format!("{}: {reason}", path.display());
                io::Error::new(io::ErrorKind::InvalidData, reason)
            };
            let file: File = serde_json::from_slice(&std::fs::read(&path)?)
                .map_err(|error| refuse(error.to_string()))?;
            if file.schema_version != 1 {
                return Err(refuse("unknown schema_version".into()));
            }
            for area in file.areas {
                if let Some(reason) = area.problem() {
                    return Err(refuse(format!("area {}: {reason}", area.key)));
                }
                if areas.iter().any(|a| a.id == area.id || a.key == area.key) {
                    return Err(refuse(format!("area {} exists twice", area.key)));
                }
                areas.push(area);
            }
        }
        let mut guids = BTreeSet::new();
        if let Some(twice) = areas.iter().flat_map(|a| &a.actors).find(|a| !guids.insert(a.guid)) {
            let reason = format!("area actor {} exists twice", twice.guid);
            return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
        }
        Ok(Self(areas))
    }

    pub fn all(&self) -> &[Area] {
        &self.0
    }

    pub fn by_key(&self, key: &str) -> Option<&Area> {
        self.0.iter().find(|area| area.key == key)
    }

    /// The door with this guid and the zone it stands in.
    pub fn door(&self, guid: u64) -> Option<(u32, &Actor)> {
        self.0.iter().find_map(|area| {
            let actor = area.actors.iter().find(|a| a.guid == guid && a.to.is_some())?;
            Some((actor.zone.unwrap_or(area.id), actor))
        })
    }

    /// Puts every actor in the world table. A door to an area that is not here (its pack is off)
    /// is left out.
    pub(crate) fn populate(&self, table: &mut NpcVisibility) {
        for area in &self.0 {
            for actor in &area.actors {
                let leads = |to: &String| to == HOME || self.by_key(to).is_some();
                if !actor.to.as_ref().is_none_or(leads) {
                    continue;
                }
                let zone = actor.zone.unwrap_or(area.id);
                debug_assert!(zone >= FIRST_ID || zone == OPEN_WORLD_ZONE);
                let name = actor.name.clone().unwrap_or_default();
                table.add_area_actor(zone, actor.spawn(), name, actor.click, actor.to.is_some());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor(more: &str) -> Actor {
        serde_json::from_str(&format!(
            r#"{{"guid":9790030001,"model_id":1,"at":[0,0,0,0]{more}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn a_creature_walks_its_round_and_comes_back() {
        let hen = actor(r#","path":[[10,0,0],[10,0,10]],"speed":2"#);
        assert_eq!(hen.walk(0).unwrap().0, [0.0; 3]);
        let (at, toward) = hen.walk(6_000).unwrap();
        assert!(distance(at, [10.0, 0.0, 2.0]) < 0.01 && toward[2] > 0.99);
        let round = 1000.0 * (20.0 + 200_f32.sqrt()) / 2.0;
        assert!(distance(hen.walk(round as u64 - 1).unwrap().0, [0.0; 3]) < 0.1);
        assert!(actor("").walk(5).is_none(), "no path, no walk");
    }
}
