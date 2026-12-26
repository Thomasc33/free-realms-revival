//! What is heard because of where the player is: beds of ambience and music, stray sounds around
//! them, and effects that belong to a spot.
//!
//! Each of the two tracks plays one thing. The more important wins, then the area entered last, as in
//! the client (`009f7750`, `00c680e0`); the fades at the seams are (R).
use crate::{
    player::{At, By, Handle, Sounds},
    tables::{Area, Stray, Track, distance},
};
use std::collections::{HashMap, HashSet};

/// A bed gives way to the next over at least this many seconds.
const CROSSFADE: f32 = 1.0;
/// Combat music lets go over this many seconds (client `009f7b40`).
const COMBAT_FADE: f32 = 4.0;
/// Seconds between two looks at where the player is.
const LOOK: f32 = 0.2;

struct Bed {
    sound: u32,
    handle: Handle,
    /// May end by itself when nothing else wants the track.
    finish: bool,
    combat: bool,
}

#[derive(Default)]
pub(crate) struct Places {
    areas: Vec<Area>,
    /// Those the player is in, the last entered last.
    inside: Vec<usize>,
    beds: HashMap<Track, Bed>,
    /// Beds that have played out and wait until their area is entered again.
    spent: HashSet<(usize, u32)>,
    /// Seconds until each stray sound comes, for the areas the player is in, and the last one.
    strays: HashMap<(usize, usize), (f32, Option<Handle>)>,
    effects: HashMap<usize, Vec<Handle>>,
    until_look: f32,
    /// The player is in the zone, and not yet anywhere in it.
    waiting: bool,
}

impl Places {
    /// Go to another zone; until [`Self::arrive`] the old beds go on. One that both have goes on then too.
    pub fn enter(&mut self, areas: Vec<Area>, sounds: &mut Sounds) {
        let strays = self.strays.drain().filter_map(|(_, (_, last))| last);
        let effects = self.effects.drain().flat_map(|(_, handles)| handles);
        strays.chain(effects).for_each(|handle| sounds.end_loops(handle));
        *self = Self { areas, beds: std::mem::take(&mut self.beds), waiting: true, ..Default::default() };
    }

    pub fn arrive(&mut self) {
        self.waiting = false;
    }

    /// The names of the areas the player is in, and the sound on each track.
    pub fn now(&self) -> (Vec<&str>, Option<u32>, Option<u32>) {
        let bed = |track| self.beds.get(&track).map(|bed: &Bed| bed.sound);
        let names = self.inside.iter().map(|i| self.areas[*i].name.as_str()).collect();
        (names, bed(Track::Ambience), bed(Track::Music))
    }

    pub fn update(&mut self, dt: f32, combat: bool, sounds: &mut Sounds) {
        if self.waiting {
            return;
        }
        self.until_look -= dt;
        if self.until_look <= 0.0 {
            self.until_look = LOOK;
            self.look(sounds);
            self.play_bed(Track::Ambience, false, sounds);
            self.play_bed(Track::Music, combat, sounds);
        }
        for (&(area, stray), (left, last)) in &mut self.strays {
            *left -= dt;
            if *left <= 0.0 {
                let area = &self.areas[area];
                let Stray { effect, distance, every, from_center } = area.strays[stray];
                *left = sounds.random.between(every.0, every.1).max(0.1);
                let from = if from_center { area.shape.center() } else { sounds.listener.position };
                let turn = sounds.random.between(0.0, std::f32::consts::TAU);
                let away = sounds.random.between(distance.0, distance.1);
                let place = [from[0] + away * turn.cos(), from[1], from[2] + away * turn.sin()];
                // Some go on for ever; the next one takes the place of the last.
                last.take().into_iter().for_each(|last| sounds.end_loops(last));
                *last = sounds.effect_by(By::World, effect, At::Point(place));
            }
        }
    }

    fn look(&mut self, sounds: &mut Sounds) {
        let here = sounds.listener.position;
        let areas = &self.areas;
        let (effects, strays, spent) = (&mut self.effects, &mut self.strays, &mut self.spent);
        self.inside.retain(|&i| {
            let stays = areas[i].shape.holds(here);
            if !stays {
                effects.remove(&i).into_iter().flatten().for_each(|handle| sounds.stop(handle));
                strays.retain(|(area, _), (_, last)| {
                    let stays = *area != i;
                    last.iter().filter(|_| !stays).for_each(|last| sounds.end_loops(*last));
                    stays
                });
                spent.retain(|(area, _)| *area != i);
            }
            stays
        });
        let mut new: Vec<usize> = (0..self.areas.len())
            .filter(|i| self.areas[*i].shape.holds(here) && !self.inside.contains(i))
            .collect();
        // Where several begin at once, such as on arrival, the nearest is the one meant.
        let far = |i: &usize| distance(self.areas[*i].shape.center(), here);
        new.sort_by(|a, b| far(b).total_cmp(&far(a)));
        for i in new {
            self.inside.push(i);
            let area = &self.areas[i];
            for (n, stray) in area.strays.iter().enumerate() {
                self.strays.insert((i, n), (sounds.random.between(0.0, stray.every.1), None));
            }
            let started = area.effects.iter().filter_map(|(id, at)| sounds.effect_by(By::World, *id, At::Point(*at)));
            self.effects.insert(i, started.collect());
        }
    }

    fn play_bed(&mut self, track: Track, combat: bool, sounds: &mut Sounds) {
        if let Some(bed) = self.beds.get(&track)
            && !sounds.is_playing(bed.handle)
        {
            let sound = bed.sound;
            self.beds.remove(&track);
            let over = self.inside.iter().filter(|i| self.areas[**i].beds.iter().any(|b| b.1 == sound));
            self.spent.extend(over.map(|i| (*i, sound)));
        }
        let mut best: Option<(i32, u32, bool, bool)> = None;
        for &i in &self.inside {
            let area = &self.areas[i];
            let beds = area.beds.iter().filter(|b| b.0 == track && !self.spent.contains(&(i, b.1)));
            let mut offer = |sound: u32, finish: bool, fight: bool| {
                let Some((definition, now)) = sounds.known(sound) else { return };
                let rank = if fight { 5 } else { 3 + i32::from(definition.placed) };
                if now && best.is_none_or(|(before, ..)| rank >= before) {
                    best = Some((rank, sound, finish, fight));
                }
            };
            beds.for_each(|&(_, sound, finish)| offer(sound, finish, false));
            if let Some(sound) = area.combat.filter(|s| combat && !self.spent.contains(&(i, *s))) {
                offer(sound, false, true);
            }
        }
        let old = self.beds.get(&track);
        let same = match (old, best) {
            (Some(bed), Some((_, sound, ..))) => bed.sound == sound,
            // The last tune of a place rings out.
            (Some(bed), None) => bed.finish && !sounds.is_endless(bed.handle),
            (None, None) => true,
            (None, Some(_)) => false,
        };
        if same {
            return;
        }
        if let Some(bed) = self.beds.remove(&track) {
            sounds.fade_away(bed.handle, if bed.combat { COMBAT_FADE } else { CROSSFADE });
        }
        if let Some((_, sound, finish, combat)) = best {
            match sounds.play_by(By::Bed, sound, At::Everywhere) {
                Some(handle) => drop(self.beds.insert(track, Bed { sound, handle, finish, combat })),
                // The player does not have it: do not ask again and again, and let the next one play.
                None => self.spent.extend(self.inside.iter().map(|i| (*i, sound))),
            }
        }
    }
}
