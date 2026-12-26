//! Worn PassiveAbilityId values, distinct from job traits and slot-7 active abilities.
//! Numeric sources and reconstructions are in combat_scale.json, field `equipment`.
use super::*;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::encounter) struct Tuning {
    vitality: [u32; 5],
    regen: [u32; 5],
    absorb: [u32; 5],
    energy: [u32; 5],
    tool: [u32; 5],
    extra_damage: [u32; 5],
    power_pct: u32,
    speed_pct: u32,
    crit_pct: u32,
    shield_pct: u32,
    dodge_pct: u32,
    energy_refill: u32,
    heal_pct: u32,
    spider_chance_pct: u32,
}

impl Tuning {
    pub(in crate::encounter) fn valid(&self) -> bool {
        [self.vitality, self.regen, self.absorb, self.energy, self.tool, self.extra_damage]
            .iter().flatten().all(|&value| value <= 10_000)
            && [self.power_pct, self.speed_pct, self.crit_pct, self.shield_pct, self.dodge_pct,
                self.energy_refill, self.heal_pct, self.spider_chance_pct]
                .iter().all(|&pct| pct <= 100)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::encounter) struct Gear {
    pub(in crate::encounter) regen: u32,
    pub(in crate::encounter) absorb: u32,
    pub(in crate::encounter) energy: i32,
    shard: i32,
    spider_bite: bool,
}

impl EncounterEngine {
    /// A tool stat must never address the lab actor before login names the owner.
    pub(crate) fn stat_owner(&self) -> u64 {
        self.fight_state.player_guid
    }

    /// Maximum health and energy as rows (id, value) of the player's own stats (38/7). The profile page
    /// reads its rows from the client's stat map (`00c8eb50` -> `00a12aa0`) and shows 0 for a
    /// stat nobody sent; the bars have their own packets (38/1, 38/13).
    pub(crate) fn vital_stats(&self) -> [(i32, i32); 2] {
        [(1, self.max_health as i32), (5, self.energy_max())]
    }

    /// Recompute from the active outfit, never a saved stack of bonuses. The inventory
    /// validates one owned instance per slot; weapon Power already scales in KitTable::tier.
    pub(crate) fn set_worn_job(
        &mut self,
        profile: i32,
        level: u32,
        combat: bool,
        worn: impl Iterator<Item = (i32, i32)>,
        replies: &mut Vec<Vec<u8>>,
    ) -> Option<(i32, i32)> {
        let old_energy = self.energy_max();
        let same_job = profile == self.player_profile && self.job_level == level;
        if profile != self.player_profile {
            self.release_player_statuses(replies);
            self.skills.clear();
        }
        self.player_profile = profile;
        self.job_level = if combat { level.clamp(1, 20) } else { 1 };
        self.refresh_passives();
        let (health, crit) = self.rules.job_identity(profile);
        self.crit_percent = crit;
        self.damage_scale = self.scale.tier_factor(self.job_level);
        let passive = &mut self.skills.kit.passive;
        let mut max = (self.scale.level_health(self.job_level) as f32 * health * passive.health).round() as u32;
        let mut gear = Gear::default();
        let mut tool = None;
        if let Some(t) = &self.scale.equipment {
            let tier = table::tier_of_level(level.clamp(1, 20) as u8);
            let mut pieces = 0;
            let mut vitality = 0;
            for (slot, id) in worn {
                if !combat {
                    // CharacterStatDefinitions 24 Talent, 27 Timing. Tools level with their job.
                    if let (7, 356 | 357) = (slot, id) {
                        tool = Some((if id == 356 { 24 } else { 27 }, t.tool[usize::from(tier - 1)] as i32));
                    }
                    continue;
                }
                // The ID encodes the step, not the item's rank or price. Old square and
                // triangle shards reuse the same IDs as the named job-specific power shards.
                let step = |first: i32| (id - first + 1) as usize;
                match (slot, id) {
                    (1..=6, 312) => pieces += 1,
                    (7, 4075) => gear.spider_bite = true,
                    (8, 4503) | (12, 4513) => gear.regen += t.regen[0],
                    (8, 4534..=4537) => gear.regen += t.regen[step(4534)],
                    (12, 4525..=4528) => gear.regen += t.regen[step(4525)],
                    (8, 4506) => vitality += t.vitality[0],
                    (8, 4542..=4545) => vitality += t.vitality[step(4542)],
                    (12, 4529..=4533) => vitality += t.vitality[(id - 4529) as usize],
                    (8, 4504) => gear.absorb = t.absorb[0],
                    (8, 4538..=4541) => gear.absorb = t.absorb[step(4538)],
                    (8, 4610 | 4611) => gear.energy = t.energy[(id - 4610) as usize] as i32,
                    (8, 4613..=4615) => gear.energy = t.energy[(id - 4611) as usize] as i32,
                    (8, 4507) => passive.speed *= 1.0 + t.speed_pct as f32 / 100.0,
                    (8, 4508) => passive.dealt *= 1.0 + t.power_pct as f32 / 100.0,
                    (8, 4509) | (12, 4514) => passive.crit += t.crit_pct,
                    (8, 4510) => passive.energy_per_tick += t.energy_refill as i32,
                    (8, 4511) => passive.taken *= 1.0 - t.shield_pct as f32 / 100.0,
                    (8, 4512) => passive.dodge = (passive.dodge + t.dodge_pct).min(100),
                    (12, 4516 | 4518 | 4522 | 4599 | 4601) => gear.shard = id,
                    _ => {}
                }
            }
            if vitality > 0 {
                max = max.saturating_add(vitality).min(PLAYER_HEALTH_CAP);
            }
            if pieces > 0 {
                passive.taken *= self.scale.armor_factor(pieces, tier);
            }
        }
        self.kit_state.gear = gear;
        if max != self.max_health || self.state.player_health > max {
            let current = self.state.player_health;
            // An injured player must not become "full" by taking off a necklace,
            // then heal for free by putting it back on.
            self.state.player_health = if current >= self.max_health {
                max
            } else if same_job {
                current.min(max.saturating_sub(1).max(1))
            } else {
                current.min(max)
            };
            self.max_health = max;
            replies.push(player_hp(self.state.player_health, max));
        }
        let energy = self.energy_max();
        if energy != old_energy {
            self.energy = if self.energy == old_energy { energy } else { self.energy.min(energy - 1) };
            replies.push(crate::abilities::build_energy(self.energy, energy));
        }
        tool
    }

    /// One roll per landed target, never for damage over time, helpers or the proc itself.
    pub(super) fn item_hit(&mut self, guid: u64, now_ms: u64, out: &mut EncounterOutcome) -> io::Result<()> {
        let gear = self.kit_state.gear;
        if !gear.spider_bite && !matches!(gear.shard, 4516 | 4599) {
            return Ok(());
        }
        let (Some(table), Some(t)) = (&self.skills.kit.table, &self.scale.equipment) else {
            return Ok(());
        };
        let odds = table.rider_defaults.extra_chance;
        let spider_odds = t.spider_chance_pct as f32 / 100.0;
        let extra = t.extra_damage[usize::from(table::tier_of_level(self.job_level as u8) - 1)];
        let heal = t.heal_pct;
        if gear.shard == 4599 && self.kit_roll() < odds {
            self.item_heal(heal, now_ms, out);
        }
        let Some((actor, state)) = self.enemy(guid) else { return Ok(()) };
        if state.health == 0 || self.shielded(guid) { return Ok(()) }
        // Models.txt: black widows, shaggy spiders and tarantulas; not eggs, webs or trainers.
        let spider = gear.spider_bite && matches!(actor.model_id,
            52 | 53 | 412 | 743 | 1339 | 1340 | 1924 | 3235 | 3236 | 3255 | 3979);
        let smite = gear.shard == 4516 && self.kit_roll() < odds;
        let bite = spider && self.kit_roll() < spider_odds;
        if smite || bite {
            let damage = extra * (u32::from(smite) + u32::from(bite));
            self.kit_hit(guid, (damage, 0), 0, now_ms, out)?;
        }
        Ok(())
    }

    pub(super) fn item_struck(&mut self, attacker: u64, now_ms: u64, out: &mut EncounterOutcome) {
        let id = self.kit_state.gear.shard;
        if !matches!(id, 4518 | 4522 | 4601) { return; }
        let (Some(table), Some(t)) = (&self.skills.kit.table, &self.scale.equipment) else { return };
        let (chance, heal) = (table.rider_defaults.sometimes_chance, t.heal_pct);
        if self.kit_roll() >= chance { return; }
        match id {
            4518 => self.item_heal(heal, now_ms, out),
            4522 if self.enemy(attacker).is_some() => {
                self.apply_status(attacker, "root", 0, now_ms, out);
            }
            4601 => {
                self.apply_status(self.me(), "damage_reduction", 0, now_ms, out);
            }
            _ => {}
        }
    }

    fn item_heal(&mut self, pct: u32, now_ms: u64, out: &mut EncounterOutcome) {
        if self.state.player_health < self.max_health {
            self.kit_heal_self((u64::from(self.max_health) * u64::from(pct) / 100) as u32, now_ms, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encounter::shared::tests::{TEST_ENEMY, engine};

    #[test]
    fn outfit_rebuilds_once_without_reviving_or_refilling_an_injured_player() {
        let (dir, mut e) = engine();
        fs::remove_dir_all(dir).unwrap();
        e.set_player_job(43, 8);
        let (_, base) = e.player_health();
        let step = e.scale.equipment.as_ref().unwrap().vitality[2];
        let outfit = [(8, 4543), (12, 4531)];
        let mut replies = Vec::new();
        e.set_worn_job(43, 8, true, outfit.into_iter(), &mut replies);
        let full = base + 2 * step;
        assert_eq!(e.player_health(), (full, full));
        replies.clear();
        e.set_worn_job(43, 8, true, outfit.into_iter(), &mut replies);
        assert!(replies.is_empty());
        e.state.player_health -= 1;
        e.set_player_job(43, 8);
        e.set_worn_job(43, 8, true, outfit.into_iter(), &mut replies);
        assert!(e.player_health().0 < base);
        e.state.player_health = 0;
        e.set_player_job(43, 8);
        assert_eq!(e.player_health(), (0, base));
    }

    #[test]
    fn equipment_is_individual_in_a_shared_field_and_tools_use_noncombat_rank() {
        let (dir, mut e) = engine();
        fs::remove_dir_all(dir).unwrap();
        let mut replies = Vec::new();
        e.set_player_job(43, 12);
        let before = e.field_participant(41, [0.; 3], false);
        e.set_worn_job(43, 12, true, [(6, 312), (8, 4540)].into_iter(), &mut replies);
        let after = e.field_participant(42, [0.; 3], false);
        let t = e.scale.equipment.as_ref().unwrap();
        assert!(after.mitigation < before.mitigation);
        assert_eq!(after.absorb, t.absorb[3]);
        let timing = t.tool[3] as i32;
        let tool = e.set_worn_job(14, 12, false, [(7, 357)].into_iter(), &mut replies);
        assert_eq!(tool, Some((27, timing)));
        assert_eq!(e.field_participant(42, [0.; 3], false).absorb, 0);
    }

    #[test]
    fn shard_procs_require_a_landed_hit_and_spider_bite_checks_species() {
        let (dir, _) = engine();
        let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/content");
        let mut kits: serde_json::Value = serde_json::from_slice(&fs::read(shipped.join("weapon_kits.json")).unwrap()).unwrap();
        for chance in ["sometimes_chance", "extra_chance"] {
            kits["rider_defaults"][chance] = serde_json::json!(1.0);
        }
        fs::write(dir.join("weapon_kits.json"), kits.to_string()).unwrap();
        fs::copy(shipped.join("status_effects.json"), dir.join("status_effects.json")).unwrap();
        let mut scale: serde_json::Value = serde_json::from_slice(&fs::read(shipped.join("combat_scale.json")).unwrap()).unwrap();
        scale["equipment"]["spider_chance_pct"] = serde_json::json!(100);
        fs::write(dir.join("combat_scale.json"), scale.to_string()).unwrap();
        let path = dir.join("field_enemies.json");
        let mut field: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut spider = field["enemies"][0].clone();
        spider["model_id"] = serde_json::json!(52);
        spider["guid"] = serde_json::json!(TEST_ENEMY + 1);
        field["enemies"].as_array_mut().unwrap().push(spider);
        fs::write(&path, field.to_string()).unwrap();
        let mut e = EncounterEngine::load(&dir, None).unwrap();
        e.load_field_enemies(&path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        let mut replies = Vec::new();
        let mut out = EncounterOutcome::default();
        e.set_worn_job(43, 1, true, [(12, 4518), (7, 4075)].into_iter(), &mut replies);
        e.state.player_health = e.max_health / 2;
        let old = e.state.player_health;
        e.react_to_hit(TEST_ENEMY, 0, [0.; 3], 100, &mut out).unwrap();
        assert_eq!(e.state.player_health, old);
        e.react_to_hit(TEST_ENEMY, 1, [0.; 3], 200, &mut out).unwrap();
        assert!(e.state.player_health > old);
        let hp = e.enemy(TEST_ENEMY).unwrap().1.health;
        e.item_hit(TEST_ENEMY, 300, &mut out).unwrap();
        assert_eq!(e.enemy(TEST_ENEMY).unwrap().1.health, hp, "not a spider");
        let spider = TEST_ENEMY + 1;
        let spider_hp = e.enemy(spider).unwrap().1.health;
        e.item_hit(spider, 350, &mut out).unwrap();
        assert!(e.enemy(spider).unwrap().1.health < spider_hp);
        e.set_worn_job(43, 1, true, [(12, 4516)].into_iter(), &mut replies);
        e.item_hit(TEST_ENEMY, 400, &mut out).unwrap();
        assert!(e.enemy(TEST_ENEMY).unwrap().1.health < hp);
    }
}
