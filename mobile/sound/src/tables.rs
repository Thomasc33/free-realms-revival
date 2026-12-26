//! The client's sound tables. `ActorSoundEmitterDefinitions.xml` says what a sound is,
//! `SoundSettings.xml` how loud its kind is, `ActorCompositeEffectDefinitions.xml` which sounds an
//! effect makes, and `<zone>Areas.xml` what is heard where. (R) marks what is inferred, not read.
use crate::random::Random;
use fr_assets::xml::{self, Tag};
use std::{collections::HashMap, sync::Arc};

/// `<` and friends: the only entities the client's files use.
fn plain(text: &str) -> String {
    let text = text.replace("&lt;", "<").replace("&gt;", ">").replace("&apos;", "'");
    text.replace("&quot;", "\"").replace("&amp;", "&")
}

fn id(tag: &Tag, name: &str) -> u32 {
    tag.get(name).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
}

/// Milliseconds as seconds. An hour is longer than anything in the game.
fn seconds(milliseconds: f32) -> f32 {
    (milliseconds / 1000.0).clamp(0.0, 3600.0)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SoundFile {
    pub name: String,
    pub weight: f32,
    /// Seconds of silence before it.
    pub delay: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Order {
    /// Any file by weight, the same one again too.
    Dice,
    /// By weight, but none comes back before all have played.
    #[default]
    Shuffle,
    InTurn,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Rounds {
    /// One file, this many times.
    One(u32),
    /// Every file of the list once.
    List,
    /// One file without end.
    #[default]
    Loop,
    /// The list without end.
    Endless,
}

/// What a sound number means.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sound {
    pub id: u32,
    pub name: String,
    /// It has a place in the world; the others are heard the same everywhere.
    pub placed: bool,
    pub order: Order,
    pub rounds: Rounds,
    pub category: u32,
    pub subcategory: u32,
    pub volume: f32,
    pub volume_spread: f32,
    pub rate: f32,
    pub rate_spread: f32,
    /// Full volume up to here, then it falls with distance.
    pub near: f32,
    /// Silent from here on.
    pub far: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    /// Seconds between two files, and how much longer it can be.
    pub pause: f32,
    pub pause_spread: f32,
    /// Hours, or parts of the day, in which it is heard.
    pub hours: Option<(f32, f32)>,
    pub files: Vec<SoundFile>,
}

/// The numbers of a definition, however its file writes them; `tidy` makes them safe to use.
/// What a file leaves out has the usual value.
#[derive(Default)]
pub(crate) struct Raw {
    pub control: u32,
    pub order: u32,
    pub playback: u32,
    pub loops: u32,
    pub sound: Sound,
}

impl Raw {
    pub(crate) fn new() -> Self {
        let sound = Sound { volume: 1.0, rate: 1.0, near: 0.5, ..Default::default() };
        Self { loops: 1, playback: 1, order: 2, sound, ..Default::default() }
    }

    pub(crate) fn tidy(self) -> Sound {
        let mut s = self.sound;
        s.placed = self.control == 2;
        s.order = match self.order {
            2 => Order::Shuffle,
            3 => Order::InTurn,
            _ => Order::Dice,
        };
        // (R) What 2 and 3 mean comes from which sounds use them.
        s.rounds = match (self.playback, self.loops) {
            (2, _) => Rounds::List,
            (3, _) => Rounds::Endless,
            (_, 0) => Rounds::Loop,
            (_, n) => Rounds::One(n),
        };
        s.volume = s.volume.clamp(0.0, 1.0);
        s.volume_spread = s.volume_spread.clamp(0.0, 1.0);
        s.rate = if s.rate > 0.0 { s.rate.clamp(0.1, 4.0) } else { 1.0 };
        s.rate_spread = s.rate_spread.clamp(0.0, 2.0);
        s.near = s.near.clamp(0.01, 10_000.0);
        s.far = if s.far > 0.0 { s.far.min(100_000.0) } else { s.near * 64.0 };
        s
    }
}

impl Sound {
    pub fn endless(&self) -> bool {
        matches!(self.rounds, Rounds::Loop | Rounds::Endless)
    }

    /// A volume and a speed for one playing (client `007cf5a0`).
    pub(crate) fn roll(&self, random: &mut Random) -> (f32, f32) {
        let low = (self.volume - self.volume_spread / 2.0).clamp(0.0, 1.0);
        let volume = low + random.unit() * self.volume_spread.min(1.0 - low);
        let rate = self.rate + (random.unit() - 0.5) * self.rate_spread;
        (volume, rate.clamp(0.1, 4.0))
    }

    /// How loud it is this far away: the inverse law of the client's sound library (R), with the last
    /// tenth faded so that it does not click off at the edge.
    pub fn at_distance(&self, distance: f32) -> f32 {
        let edge = ((self.far - distance) / (self.far * 0.1)).clamp(0.0, 1.0);
        edge * self.near / distance.max(self.near)
    }
}

pub fn parse_sounds(text: &str) -> Vec<Sound> {
    let mut raw: Vec<Raw> = Vec::new();
    for tag in xml::tags(text) {
        match tag.name {
            "EffectDefinition" => {
                let mut r = Raw::new();
                let number = |name, default| tag.number(name).unwrap_or(default);
                let s = &mut r.sound;
                (s.id, s.name) = (id(&tag, "id"), plain(tag.get("name").unwrap_or_default()));
                (s.category, s.subcategory) = (id(&tag, "category"), id(&tag, "subcategory"));
                (s.volume, s.volume_spread) = (number("volume", 1.0), number("volumeOffset", 0.0));
                s.rate = number("rateMultiplier", 1.0);
                s.rate_spread = number("rateMultiplierOffset", 0.0);
                s.near = number("attenuationDistance", 0.5);
                s.far = number("clipDistance", 0.0);
                s.fade_in = seconds(number("fadeTime", 0.0));
                s.fade_out = seconds(number("fadeOutTime", 0.0));
                s.pause = seconds(number("delayBetweenSounds", 0.0));
                s.pause_spread = seconds(number("delayBetweenSoundsOffset", 0.0));
                s.hours = hours(&tag);
                r.control = id(&tag, "controlType");
                r.order = id(&tag, "playListType");
                r.playback = id(&tag, "playbackType");
                r.loops = number("loopCount", 1.0).max(0.0) as u32;
                raw.push(r);
            }
            "SoundDefinition" => {
                if let (Some(last), Some(name)) = (raw.last_mut(), tag.get("fileName")) {
                    last.sound.files.push(SoundFile {
                        name: plain(name),
                        weight: tag.number("weight").unwrap_or(1.0).max(0.0),
                        delay: seconds(tag.number("timeOffset").unwrap_or(0.0)),
                    });
                }
            }
            _ => {}
        }
    }
    raw.into_iter().map(Raw::tidy).collect()
}

fn hours(tag: &Tag) -> Option<(f32, f32)> {
    let (from, to) = (tag.number("startTimeOfDay")?, tag.number("stopTimeOfDay")?);
    // -1 is "none".
    (from != -1.0 && to != -1.0 && from != to).then_some((from, to))
}

/// When dawn, day, dusk and night begin in a place, from its `Resources/SKY` file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Day([Option<f32>; 4]);

impl Default for Day {
    /// Those of Snowhill.
    fn default() -> Self {
        Self([Some(4.0), Some(5.0), Some(21.0), Some(22.5)])
    }
}

impl Day {
    pub fn parse(text: &str) -> Self {
        let mut day = [None; 4];
        for tag in xml::tags(text) {
            let part = ["Dawn", "Day", "Dusk", "Night"].iter().position(|name| *name == tag.name);
            if let (Some(part), Some((h, m))) = (part, tag.get("StartTime").and_then(|t| t.split_once(':')))
                && let (Ok(h), Ok(m)) = (h.trim().parse::<u8>(), m.trim().parse::<u8>())
            {
                day[part] = Some(f32::from(h % 24) + f32::from(m % 60) / 60.0);
            }
        }
        if day == [None; 4] { Self::default() } else { Self(day) }
    }

    /// Which part of the day it is: the one that began last. A place without a dusk has no dusk.
    fn part(&self, hour: f32) -> i32 {
        let since = |start: f32| (hour - start).rem_euclid(24.0);
        let begun = (0..4).filter_map(|part| Some((part, since(self.0[part as usize]?))));
        begun.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(1, |(part, _)| part)
    }

    /// Whether `hours` of a table holds now. Parts of the day are written -5 dawn, -4 day, -3 dusk and
    /// -2 night (client `00bd1400`), anything from 0 is an hour.
    pub fn holds(&self, hours: Option<(f32, f32)>, hour: f32) -> bool {
        let Some((from, to)) = hours else { return true };
        if from < -1.0 && to < -1.0 {
            let part = |code: f32| code as i32 + 5;
            let after = |p: i32| (p - part(from)).rem_euclid(4);
            return after(self.part(hour)) < after(part(to));
        }
        let start = |code: f32| {
            let part = (code as i32 + 5).clamp(0, 3) as usize;
            if code >= 0.0 { code } else { self.0[part].or(Self::default().0[part]).unwrap_or(0.0) }
        };
        let after = |hour: f32| (hour - start(from)).rem_euclid(24.0);
        after(hour) < after(start(to))
    }
}

/// Which of the player's volume controls a sound listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Group {
    Ui,
    Music,
    #[default]
    Game,
}

/// `SoundSettings.xml`: how loud each kind of sound is.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    master: Option<f32>,
    categories: HashMap<u32, (f32, Group)>,
    subcategories: HashMap<(u32, u32), f32>,
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        let mut category = 0;
        for tag in xml::tags(text) {
            let volume = tag.number("volume").unwrap_or(1.0).clamp(0.0, 1.0);
            match tag.name {
                "categories" => settings.master = tag.number("masterMixVolume").map(|v| v.clamp(0.0, 1.0)),
                "category" => {
                    category = id(&tag, "id");
                    let group = match id(&tag, "master") {
                        1 => Group::Ui,
                        2 => Group::Music,
                        _ => Group::Game,
                    };
                    settings.categories.insert(category, (volume, group));
                }
                "subcategory" => {
                    settings.subcategories.insert((category, id(&tag, "id")), volume);
                }
                _ => {}
            }
        }
        settings
    }

    /// Without the file every kind is as loud as its sounds, in the groups the client has.
    pub fn of(&self, category: u32, subcategory: u32) -> (f32, Group) {
        let group = match category {
            1 | 12 => Group::Music,
            7 => Group::Ui,
            _ => Group::Game,
        };
        let (volume, group) = self.categories.get(&category).copied().unwrap_or((1.0, group));
        let sub = self.subcategories.get(&(category, subcategory)).copied().unwrap_or(1.0);
        (self.master.unwrap_or(1.0) * volume * sub, group)
    }
}

/// One sound of an effect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub sound: u32,
    /// Seconds after the effect began.
    pub time: f32,
    /// It ends the sound instead of starting it.
    pub stop: bool,
}

/// What is heard of a composite effect.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Effect {
    pub cues: Vec<Cue>,
    pub hours: Option<(f32, f32)>,
    /// Seconds after which what still sounds ends; 0 is never.
    pub life: f32,
}

/// Every effect that has a sound. (R) A cue tied to a point of the caster's animation counts from the
/// start of the effect, which the server sends when that point is reached.
pub fn parse_effects(text: &str) -> HashMap<u32, Effect> {
    let mut effects = HashMap::<u32, Effect>::new();
    let (mut effect, mut sound) = (0, None);
    let mut head = Effect::default();
    for tag in xml::tags(text) {
        match tag.name {
            "EffectDefinition" => {
                (effect, sound) = (id(&tag, "id"), None);
                let life = tag.number("defaultLifeTime").unwrap_or(0.0).clamp(0.0, 3600.0);
                head = Effect { cues: Vec::new(), hours: hours(&tag), life };
            }
            "Effect" => {
                let is_sound = tag.get("effectType") == Some("SOUND");
                sound = is_sound.then(|| id(&tag, "effectId"));
            }
            "Trigger" => {
                if let Some(sound) = sound {
                    let time = tag.number("time").unwrap_or(0.0).clamp(0.0, 3600.0);
                    let stop = id(&tag, "eventSlot") != 0;
                    let effect = effects.entry(effect).or_insert_with(|| head.clone());
                    effect.cues.push(Cue { sound, time, stop });
                }
            }
            _ => {}
        }
    }
    effects.values_mut().for_each(|e| e.cues.sort_by(|a, b| a.time.total_cmp(&b.time)));
    effects
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Ball { center: [f32; 3], radius: f32 },
    Box { low: [f32; 3], high: [f32; 3] },
}

impl Shape {
    pub fn holds(&self, p: [f32; 3]) -> bool {
        match *self {
            Shape::Ball { center, radius } => distance(center, p) <= radius,
            Shape::Box { low, high } => (0..3).all(|i| low[i] <= p[i] && p[i] <= high[i]),
        }
    }

    pub fn center(&self) -> [f32; 3] {
        match *self {
            Shape::Ball { center, .. } => center,
            Shape::Box { low, high } => std::array::from_fn(|i| (low[i] + high[i]) / 2.0),
        }
    }
}

pub(crate) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// The two sounds a place can have at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Track {
    Ambience,
    Music,
}

/// An effect that comes again and again somewhere around the player: birds, wind, a far owl.
#[derive(Debug, Clone, PartialEq)]
pub struct Stray {
    pub effect: u32,
    pub distance: (f32, f32),
    /// Seconds from one to the next.
    pub every: (f32, f32),
    /// Around the middle of the area instead of around the player.
    pub from_center: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub name: String,
    pub shape: Shape,
    /// Track, sound, and whether it may end by itself after the player has left.
    pub beds: Vec<(Track, u32, bool)>,
    pub combat: Option<u32>,
    pub strays: Vec<Stray>,
    /// Effects that play at a place of the area while the player is in it.
    pub effects: Vec<(u32, [f32; 3])>,
}

/// The areas of a zone that are heard. The server can switch on some that are off; ours does not.
pub fn parse_areas(text: &str) -> Vec<Area> {
    let mut areas: Vec<Area> = Vec::new();
    let mut inside = false;
    for tag in xml::tags(text) {
        let number = |name| tag.number(name).unwrap_or(0.0);
        match tag.name {
            "AreaDefinition" => {
                let corner = |n| [number(["x1", "x2"][n]), number(["y1", "y2"][n]), number(["z1", "z2"][n])];
                let (a, b) = (corner(0), corner(1));
                let shape = match tag.get("shape") {
                    // Some radii are negative.
                    Some("sphere") => Some(Shape::Ball { center: a, radius: number("radius").abs() }),
                    Some("box") => Some(Shape::Box {
                        low: std::array::from_fn(|i| a[i].min(b[i])),
                        high: std::array::from_fn(|i| a[i].max(b[i])),
                    }),
                    _ => None,
                };
                inside = shape.is_some() && tag.get("AreaEnabled") != Some("0");
                if let Some(shape) = shape.filter(|_| inside) {
                    areas.push(Area {
                        name: plain(tag.get("name").unwrap_or_default()),
                        shape,
                        beds: Vec::new(),
                        combat: None,
                        strays: Vec::new(),
                        effects: Vec::new(),
                    });
                }
            }
            "Property" if inside => {
                let Some(area) = areas.last_mut() else { continue };
                let (sound, effect) = (id(&tag, "SoundDefinitionId"), id(&tag, "CompositeEffectDefId"));
                match tag.get("type") {
                    Some("Sound(Background)" | "Music(Background)") => {
                        let track = if id(&tag, "TrackId") == 2 { Track::Music } else { Track::Ambience };
                        area.beds.push((track, sound, id(&tag, "FinishPlaying") == 1));
                    }
                    Some("CombatMusic") => area.combat = Some(sound),
                    Some("RandomEffect") => {
                        let range = |low, high, least: f32| {
                            let low = number(low).max(least);
                            (low, number(high).max(low))
                        };
                        area.strays.push(Stray {
                            effect,
                            distance: range("MinDistance", "MaxDistance", 0.0),
                            every: range("MinFrequency", "MaxFrequency", 0.1),
                            from_center: id(&tag, "AreaRelative") == 1,
                        });
                    }
                    Some("CompositeEffect") => {
                        let offset = ["effectLocOffsetX", "effectLocOffsetY", "effectLocOffsetZ"].map(number);
                        let center = area.shape.center();
                        area.effects.push((effect, std::array::from_fn(|i| center[i] + offset[i])));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    areas.retain(|a| !(a.beds.is_empty() && a.combat.is_none() && a.strays.is_empty() && a.effects.is_empty()));
    areas
}

/// Everything that is the same in every zone.
#[derive(Default)]
pub struct Tables {
    pub sounds: HashMap<u32, Arc<Sound>>,
    names: HashMap<String, u32>,
    pub settings: Settings,
    pub effects: HashMap<u32, Effect>,
}

impl Tables {
    /// A table that is missing or damaged leaves its part of the sound out.
    pub fn load(packs: &fr_assets::Packs) -> Self {
        let text = |bytes: fr_assets::Result<Vec<u8>>| {
            String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
        };
        let mut tables = Self {
            settings: Settings::parse(&text(packs.read_loose("SoundSettings.xml"))),
            effects: parse_effects(&text(packs.read_loose("Resources/ActorCompositeEffectDefinitions.xml"))),
            ..Default::default()
        };
        for sound in parse_sounds(&text(packs.read("ActorSoundEmitterDefinitions.xml"))) {
            tables.names.entry(sound.name.to_lowercase()).or_insert(sound.id);
            tables.sounds.entry(sound.id).or_insert_with(|| Arc::new(sound));
        }
        tables
    }

    pub fn named(&self, name: &str) -> Option<u32> {
        self.names.get(&name.to_lowercase()).copied()
    }
}
