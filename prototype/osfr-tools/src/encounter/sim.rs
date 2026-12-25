//! The simulate-a-clear the balance tools and the pacing test share (rc-0136, enemy tuning): a
//! scripted solo player of a job and level plays one fight on a copy of the engine with the
//! job's real rotation, and reports how it ended, how long it took and the health left.
//! `realm sim` and `tests/instance_pacing.rs` both run it; nothing it does reaches a save.
use super::*;
use crate::opening_abilities::JobAbility;

/// The longest one simulated fight may run.
pub const LIMIT_MS: u64 = 600_000;
const STEP_MS: u64 = 100;

// Same forward and A/D measurements as studio/replay.py. A leg turns first,
// then walks. Re-aim each tick because a noticed enemy can meet us halfway.
fn approach(me: &mut [f32; 3], heading: &mut f32, to: [f32; 3], stop: f32) -> bool {
    let left = horizontal_distance(*me, to);
    if left == 0.0 {
        return true;
    }
    let aim = (to[0] - me[0]).atan2(to[2] - me[2]);
    let angle = aim - *heading;
    let turn = angle.sin().atan2(angle.cos());
    let ms = STEP_MS as f32 - turn.abs() * 725.0;
    if ms <= 0.0 {
        *heading += turn.signum() * STEP_MS as f32 / 725.0;
        return false;
    }
    *heading = aim;
    if left <= stop {
        return true;
    }
    let step = (ms / 125.0).min(left - stop);
    for (here, there) in me.iter_mut().zip(to) {
        *here += (there - *here) * (step / left);
    }
    step >= left - stop
}

/// How a simulated fight ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimEnd {
    Won,
    Lost,
    Timeout,
}

/// One simulated fight.
#[derive(Clone, Debug, PartialEq)]
pub struct SimClear {
    pub end: SimEnd,
    pub seconds: f32,
    /// Health at the end, the lowest it fell to, and the player's maximum.
    pub health: u32,
    pub lowest: u32,
    pub max_health: u32,
    pub dealt: i64,
    pub crits: usize,
    /// Health power-ups the player stepped onto.
    pub hearts: u32,
    /// Times the player went down (a fight file lets it get up again; a battle row ends).
    pub knockouts: u32,
}

impl EncounterEngine {
    /// A scripted solo player of `profile` at job `level` fights encounter `id` on a copy of
    /// this engine. The rotation is the job's own, from its bar `slots`: a basic swing on the
    /// gate, its strike ability whenever its energy allows, First Aid (its heal) below 60 %
    /// health. It stands beside the nearest standing enemy (the unshielded first), steps onto
    /// a dropped heart below 85 % health, and walks to the open exit. Where the exit
    /// needs a click, it uses the door just as it would interact with a captive.
    /// Knocked out, it waits to get up as a player does. Power-up hearts help it as they help
    /// a player. The run's own phase says how it ended.
    pub fn simulate_clear(
        &self,
        id: u32,
        level: u32,
        profile: i32,
        slots: &[JobAbility],
        home: CharacterState,
    ) -> io::Result<SimClear> {
        let mut e = self.clone();
        // The drops roll on a generator of their own; seeded per fight and level, every run of
        // the simulator plays the same fight.
        if e.power_up_rng.is_some() {
            e.power_up_rng = Some(Rng::seeded(u64::from(id) << 8 | u64::from(level)));
        }
        e.set_player_job(profile, level);
        e.begin(id, home.clone(), profile)?;
        e.on_zone_ready(profile, 0)?;
        let heal = (slots.iter()).find(|a| a.heal > 0 && a.damage_multiplier == 0.0);
        let strike = slots.iter().find(|a| a.damage_multiplier > 0.0);
        let mut me = e.dungeon().map_or(home.position, |d| d.zone.position);
        // Keep the existing close-combat benchmark for waves and rounds.
        // A fixed roster spread around a map also measures travel between packs.
        let walk = e.pacing().is_none() && e.fight_run().is_some_and(|run| run.definition().waves.is_empty());
        let mut heading = e.dungeon().map_or(0.0, |d| d.zone.rotation[0].atan2(d.zone.rotation[2]));
        let mut selected = None;
        let (mut t, mut lowest, mut hearts) = (0_u64, e.player_health().0, 0_u32);
        let (mut knockouts, mut down, mut clear_of_door) = (0_u32, false, false);
        let phase = |e: &Self| e.state.active.as_ref().map(|a| a.phase.clone());
        let mut end = SimEnd::Timeout;
        while t < LIMIT_MS {
            t += STEP_MS;
            match phase(&e) {
                Some(EncounterPhase::Won) => end = SimEnd::Won,
                Some(EncounterPhase::Lost) | None => end = SimEnd::Lost,
                _ => {}
            }
            if end != SimEnd::Timeout {
                break;
            }
            let (hp, max) = e.player_health();
            // A shielded enemy takes no hit, so the player strikes none: it frees a captive whose
            // guards are down, takes an open exit, or waits for what comes next (A75, Pixie
            // Hunters' Macannis, whom no player can hurt).
            let captive = e.fight_run().and_then(|run| run.freeable().into_iter().next());
            let exit = e.open_exit();
            // One that takes no hit yet may be waiting for the player to come near.
            let waiting = e.standing_enemies().into_iter().find(|e| e.2).map(|e| e.1);
            let mut enemies = e.standing_enemies().into_iter().filter(|e| !e.2);
            // Keep the selected enemy until it falls or becomes shielded.
            // Two circling attackers can swap nearest every tick, leaving
            // the bot turning back and forth without finishing either turn.
            let target = if walk {
                enemies.min_by(|a, b| {
                    (Some(b.0) == selected).cmp(&(Some(a.0) == selected))
                        .then_with(|| distance(me, a.1).total_cmp(&distance(me, b.1)))
                })
            } else {
                enemies.next()
            };
            selected = target.map(|e| e.0);
            let pickups = e.health_pickups();
            let heart = (hp * 20 < max * 17)
                .then(|| {
                    pickups
                        .iter()
                        .copied()
                        .min_by(|a, b| distance(me, *a).total_cmp(&distance(me, *b)))
                })
                .flatten();
            // In the filmed runs the player crosses the slain enemy to loot
            // before heading to the next pack. Let the normal landing tick pay.
            let loot = heart.or_else(|| {
                if !walk || e.pickups.is_empty() {
                    return None;
                }
                e.coin_pickups()
                    .min_by(|a, b| distance(me, *a).total_cmp(&distance(me, *b)))
            });
            let (destination, stop) = match (loot, target, exit) {
                (Some(at), ..) => (at, 0.0),
                // The melee ring spreads attackers 2.4 m from their target.
                // Trying to close to 1.5 m chases a moving ring indefinitely.
                (None, Some((_, at, _)), _) => (at, if walk { 2.5 } else { 1.5 }),
                (None, None, Some(door)) if clear_of_door => (door, 0.0),
                (None, None, Some(_)) => {
                    clear_of_door = true;
                    (me, 0.0)
                }
                (None, None, None) => captive.map(|(_, at)| at).or(waiting)
                    .map_or((me, 0.0), |at| (at, 1.5)),
            };
            let arrived = if walk {
                !down && approach(&mut me, &mut heading, destination, stop)
            } else {
                me = [destination[0] + stop, destination[1], destination[2]];
                true
            };
            e.tick(me, profile, t)?;
            if arrived && !down && loot.is_none() && target.is_none() && exit.is_some()
                && let Some(run) = e.fight_run().filter(|r| r.def.place.exit_requires_use)
            {
                e.interact(run.def.guid(None), me, t);
            }
            if let (None, Some((guid, at))) = (target, captive)
                && distance(me, at) <= 3.0
            {
                e.interact(guid, me, t);
            }
            hearts += pickups.len().saturating_sub(e.health_pickups().len()) as u32;
            let (hp, max) = e.player_health();
            lowest = lowest.min(hp);
            knockouts += u32::from(hp == 0 && !down);
            down = hp == 0;
            if down {
                continue;
            }
            if let Some(heal) = heal.filter(|_| hp * 10 < max * 6) {
                e.job_ability(heal, 1, me, profile, t)?;
            }
            if arrived && (!walk || loot.is_none()) && let Some((target, ..)) = target {
                if let Some(strike) = strike {
                    e.job_ability(strike, target, me, profile, t)?;
                }
                e.attack(target, me, profile, 0, t)?;
            }
        }
        if end == SimEnd::Timeout && phase(&e) == Some(EncounterPhase::Won) {
            end = SimEnd::Won;
        }
        let log = e.fight_log();
        let dealt = (log.iter())
            .filter(|ev| matches!(ev.kind, "hit" | "crit"))
            .map(|ev| ev.amount)
            .sum();
        let (health, max_health) = e.player_health();
        Ok(SimClear {
            end,
            seconds: t as f32 / 1000.0,
            health,
            lowest,
            max_health,
            dealt,
            crits: log.iter().filter(|ev| ev.kind == "crit").count(),
            hearts,
            knockouts,
        })
    }

    /// The open exit door of a fight file's run, where a player walks out.
    pub fn open_exit(&self) -> Option<[f32; 3]> {
        let run = (self.run.run.as_ref()).filter(|run| !run.legacy && run.exit_is_open())?;
        Some(run.def.exit_spot())
    }
}
