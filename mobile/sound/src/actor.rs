//! The sounds in an actor's `.adr` file: its own sound definitions, what it always sounds like (a
//! fire crackles), and what is heard at which second of an animation (footsteps, a sword's swing).
use crate::tables::{Raw, Sound, SoundFile};
use fr_assets::{
    Result,
    adr::{float, number, records, text},
};
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Sound(u32),
    Effect(u32),
}

/// Something heard when an animation gets to a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    /// Seconds into the clip.
    pub time: f32,
    /// How long it sounds, when the animation ends it.
    pub length: Option<f32>,
    pub what: What,
}

#[derive(Debug, Clone, Default)]
pub struct ActorSounds {
    /// Definitions of this actor alone; their numbers go before the common ones.
    pub own: HashMap<u32, Arc<Sound>>,
    pub always: Vec<u32>,
    /// By animation slot, in small letters.
    pub animations: HashMap<String, Vec<Moment>>,
}

/// Those that count entries (254) carry nothing else.
fn entries(bytes: &[u8]) -> Result<impl Iterator<Item = (u8, &[u8])>> {
    Ok(records(bytes)?.into_iter().filter(|(kind, _)| *kind != 254))
}

impl ActorSounds {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut actor = Self::default();
        for (section, bytes) in records(bytes)? {
            match section {
                3 => {
                    for (_, bytes) in entries(bytes)?.filter(|(kind, _)| *kind == 1) {
                        for (_, bytes) in entries(bytes)?.filter(|(kind, _)| *kind == 1) {
                            let sound = definition(bytes)?;
                            actor.own.insert(sound.id, Arc::new(sound));
                        }
                    }
                }
                7 => {
                    for (_, bytes) in entries(bytes)?.filter(|(kind, _)| *kind == 1) {
                        let (mut is_sound, mut sound) = (false, 0);
                        for (kind, value) in entries(bytes)? {
                            match kind {
                                2 => is_sound = number(value) == 1,
                                5 => sound = number(value),
                                _ => {}
                            }
                        }
                        if is_sound {
                            actor.always.push(sound);
                        }
                    }
                }
                10 | 21 => {
                    for (_, bytes) in entries(bytes)?.filter(|(kind, _)| *kind == 1) {
                        let (mut slot, mut moments) = (String::new(), Vec::new());
                        for (kind, value) in entries(bytes)? {
                            match kind {
                                1 => trigger(value, section == 21, &mut moments)?,
                                2 => slot = text(value).to_lowercase(),
                                _ => {}
                            }
                        }
                        actor.animations.entry(slot).or_default().extend(moments);
                    }
                }
                _ => {}
            }
        }
        Ok(actor)
    }

    pub fn is_empty(&self) -> bool {
        self.always.is_empty() && self.animations.values().all(Vec::is_empty)
    }
}

fn trigger(bytes: &[u8], effects: bool, moments: &mut Vec<Moment>) -> Result<()> {
    let (mut kind_of, mut id, mut times) = (0, 0, Vec::new());
    for (kind, value) in entries(bytes)? {
        match kind {
            2 => kind_of = number(value),
            5 => id = number(value),
            1 => {
                let (mut start, mut stop) = (0.0, None);
                for (kind, value) in entries(value)? {
                    match kind {
                        1 => start = float(value)?.max(0.0),
                        2 => stop = Some(float(value)?),
                        _ => {}
                    }
                }
                times.push((start, stop.map(|stop: f32| stop - start).filter(|length| *length > 0.0)));
            }
            _ => {}
        }
    }
    let what = if effects { What::Effect(id) } else { What::Sound(id) };
    // In the sound section a 1 is a sound and the rest particles.
    if id != 0 && (effects || kind_of == 1) {
        moments.extend(times.into_iter().map(|(time, length)| Moment { time, length, what }));
    }
    Ok(())
}

fn definition(bytes: &[u8]) -> Result<Sound> {
    let mut raw = Raw::new();
    // An actor's sound is where the actor is.
    raw.control = 2;
    for (kind, value) in entries(bytes)? {
        let s = &mut raw.sound;
        let time = || Ok((float(value)? / 1000.0).clamp(0.0, 3600.0));
        match kind {
            1 => {
                let mut file = SoundFile { weight: 1.0, ..Default::default() };
                for (kind, value) in entries(value)? {
                    match kind {
                        1 => file.name = text(value),
                        2 => file.delay = (float(value)? / 1000.0).clamp(0.0, 3600.0),
                        3 => file.weight = float(value)?.max(0.0),
                        _ => {}
                    }
                }
                s.files.push(file);
            }
            2 => s.id = number(value),
            3 => s.name = text(value),
            12 => raw.order = number(value),
            13 => raw.playback = number(value),
            14 => s.category = number(value),
            15 => s.subcategory = number(value),
            16 => s.fade_in = time()?,
            17 => s.fade_out = time()?,
            18 => raw.loops = number(value),
            19 => s.volume = float(value)?,
            20 => s.volume_spread = float(value)?,
            21 => s.rate = float(value)?,
            22 => s.rate_spread = float(value)?,
            26 => s.near = float(value)?,
            27 => s.far = float(value)?,
            28 => s.pause = time()?,
            _ => {}
        }
    }
    Ok(raw.tidy())
}
