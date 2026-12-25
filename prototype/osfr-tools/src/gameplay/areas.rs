//! A visit to an area of the content (`crate::areas`), in the housing pattern: a door keeps the
//! world pose and zones the player in, every save made inside holds that pose, and the way out,
//! a fall, a lost connection or an area whose pack is gone all end at a safe place.
use super::*;
use crate::areas::{Area, Areas, HOME, distance, point};
use crate::world::OPEN_WORLD_ZONE;

/// (R) How often a walking creature's place is sent.
const WALK_MS: u64 = 250;
/// (R) How far away a walking creature is still sent.
const WALK_SEEN_M: f32 = 100.0;
const NEEDS_PACK: &str =
    "This place needs a mod that you do not have. You can add it in the launcher.";

#[derive(Clone, Debug)]
pub(super) struct Visit {
    area: Arc<Area>,
    /// The world pose at the first door.
    return_to: CharacterState,
    scene: crate::zone_transition::ZoneTransition,
    greeted: bool,
    walked_ms: u64,
}

pub(super) fn load(directory: &Path, npc_content: &Path) -> io::Result<Arc<Areas>> {
    cloned(directory, "areas", || Areas::load(npc_content).map(Arc::new))
}

impl Gameplay {
    pub(super) fn area_scene(&self) -> Option<&crate::zone_transition::ZoneTransition> {
        self.area_visit.as_ref().map(|visit| &visit.scene)
    }

    pub(super) fn area_return(&self) -> Option<CharacterState> {
        self.area_visit.as_ref().map(|visit| visit.return_to.clone())
    }

    pub(super) fn abandon_area(&mut self) -> Option<CharacterState> {
        self.area_visit.take().map(|visit| visit.return_to)
    }

    /// The key of the instance this player shares with others: a house lot or an area.
    pub fn shared_scene(&self) -> Option<u64> {
        (self.visiting_house()).or_else(|| Some(u64::from(self.area_visit.as_ref()?.area.id)))
    }

    /// The first load of the scene greets the player with the name of the place.
    pub(super) fn area_loaded(&mut self) -> Option<Vec<Vec<u8>>> {
        let visit = self.area_visit.as_mut()?;
        let first = !std::mem::replace(&mut visit.greeted, true);
        Some(first.then(|| chat::broadcast(&visit.area.name)).into_iter().collect())
    }

    /// Where an accepted step puts the player instead: a pad in a house, or the arrival point of
    /// an area the player fell out of.
    pub(crate) fn scene_teleport(&mut self, c: &CharacterState) -> Option<dev_teleport::Relocation> {
        if let Some(visit) = &self.area_visit {
            let area = &visit.area;
            let lost = c.zone_id == area.id && !area.contains(c.position);
            return lost.then(|| dev_teleport::Relocation {
                position: point(area.arrive),
                rotation: visit.scene.rotation[..3].try_into().unwrap_or(c.rotation),
            });
        }
        self.house_teleport(c, None)
    }

    fn enter_area(&mut self, key: &str, c: &CharacterState, out: &mut Outcome) -> bool {
        let Some(area) = self.areas.by_key(key).cloned() else {
            return false;
        };
        // Its scene files are only in that pack: without them the client would load forever.
        if (area.pack.as_ref()).is_some_and(|pack| !self.has_pack(pack)) {
            out.replies.push(chat::system(NEEDS_PACK));
            return true;
        }
        let scene = area.scene();
        out.scene_zoning = Some(scene.clone());
        out.changed = true;
        self.area_visit = Some(Box::new(Visit {
            return_to: self.area_return().unwrap_or_else(|| c.clone()),
            area: Arc::new(area),
            scene,
            greeted: false,
            walked_ms: 0,
        }));
        true
    }

    /// Back to the kept world pose; false outside an area.
    pub(super) fn leave_area(&mut self, out: &mut Outcome) -> io::Result<bool> {
        let Some(back) = self.area_return() else {
            return Ok(false);
        };
        out.scene_zoning = Some(self.world_zoning(&back)?);
        out.changed = true;
        self.area_visit = None;
        Ok(true)
    }

    /// A click on a door, in the world or in an area.
    pub(super) fn area_door_26_8(
        &mut self,
        inner: &[u8],
        c: &CharacterState,
    ) -> io::Result<Option<Outcome>> {
        let (true, Some(target)) = (inner.starts_with(&[26, 0, 8, 0]), le::u64(inner, 4)) else {
            return Ok(None);
        };
        let Some((zone, door)) = self.areas.door(target) else {
            return Ok(None);
        };
        npc_interaction::decode_npc_interact_26_8(inner)
            .map_err(|_| invalid("invalid NPC interaction request"))?;
        let near = zone == c.zone_id && distance(point(door.at), c.position) <= door.reach;
        let to = door.to.clone().unwrap_or_default();
        let mut out = Outcome::default();
        let busy = self.busy_outside_housing()
            || self.visiting_house().is_some()
            || self.is_occupied(occupation::Occupation::FieldEngaged)
            || (self.encounter.as_ref()).is_some_and(|e| e.state().player_health == 0);
        if !near {
            (out.replies).push(chat::system(&crate::harvest_nodes::Denied::TooFar.message()));
        } else if busy {
            (out.replies).push(chat::system("Finish what you are doing before you leave."));
        } else if to == HOME {
            self.leave_area(&mut out)?;
        } else {
            self.enter_area(&to, c, &mut out);
        }
        Ok(Some(out))
    }

    /// Walks the area's creatures.
    pub(super) fn tick_area(&mut self, c: &CharacterState, now_ms: u64, out: &mut Outcome) {
        let Some(visit) = self.area_visit.as_mut().filter(|visit| {
            visit.area.id == c.zone_id && now_ms.saturating_sub(visit.walked_ms) >= WALK_MS
        }) else {
            return;
        };
        visit.walked_ms = now_ms;
        for actor in &visit.area.actors {
            if let Some((at, toward)) = actor.walk(now_ms)
                && distance(at, c.position) < WALK_SEEN_M
            {
                let walk = crate::world_events::piece_052::movement_packet(actor.guid, at, toward);
                out.replies.push(walk);
            }
        }
    }

    /// `realm area`: the list, a jump into one, or the way back.
    pub(super) fn developer_area(
        &mut self,
        words: &[&str],
        c: &CharacterState,
        out: &mut Outcome,
    ) -> io::Result<()> {
        let line = match words {
            [HOME] if self.leave_area(out)? => return Ok(()),
            _ if self.busy_outside_housing() || self.visiting_house().is_some() => {
                "Finish the active activity first.".to_owned()
            }
            [key] if self.area_visit.is_some() || c.zone_id == OPEN_WORLD_ZONE => {
                if self.enter_area(key, c, out) {
                    return Ok(());
                }
                format!("No area named {key}.")
            }
            _ => {
                let keys: Vec<_> = self.areas.all().iter().map(|a| a.key.as_str()).collect();
                format!("Areas: {}. Usage: realm area <name> / realm area home.", keys.join(", "))
            }
        };
        out.replies.push(chat::system(&line));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_door_to_a_pack_the_player_lacks_stays_shut() {
        let folder = std::env::temp_dir().join(format!("osfr-area-pack-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("areas")).unwrap();
        let area = r#"{"schema_version":1,"areas":[{"id":3509999,"key":"far","pack":"plus-far","name":"Far",
            "scene":"plus_far","sky":"sky_seaside24.xml","arrive":[0,1,0,0],"bounds":[[-9,0,-9],[9,9,9]],"actors":[]}]}"#;
        std::fs::write(folder.join("areas/far.json"), area).unwrap();
        let mut game = super::super::t013_objective_events::game();
        game.areas = Arc::new(Areas::load(&folder).unwrap());
        std::fs::remove_dir_all(&folder).unwrap();
        let home = CharacterState { guid: 1, zone_id: 0, position: [5.0; 3], rotation: [0., 0., 1.] };

        let mut out = Outcome::default();
        assert!(game.enter_area("far", &home, &mut out));
        assert!(out.scene_zoning.is_none() && game.area_scene().is_none());
        assert_eq!(chat::system_text(&out.replies[0]).as_deref(), Some(NEEDS_PACK));

        game.set_packs(["plus-far".to_owned()].into());
        let mut out = Outcome::default();
        assert!(game.enter_area("far", &home, &mut out));
        assert!(out.scene_zoning.is_some() && out.replies.is_empty());
        assert_eq!(game.area_return().unwrap().position, home.position);
    }
}
