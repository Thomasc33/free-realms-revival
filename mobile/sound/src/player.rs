//! Decides what is heard: which sounds play, how loud each is, and which give way when there are too
//! many. Everything here runs on the app's own thread, once a frame.
use crate::{
    actor::{ActorSounds, What},
    feeder::{AHEAD, Feeder, Job, Program},
    mixer::{Control, Mixer, Stats, Voice},
    places::Places,
    random::{Deck, Random},
    tables::{Day, Effect, Group, Rounds, Sound, Tables, distance, parse_areas},
};
use fr_assets::Packs;
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::Ordering::Relaxed,
        mpsc::{Sender, channel},
    },
};

/// Voices at once: the client's setting for small machines (`SoundSettings.xml`, `low`).
const VOICES: usize = 32;
/// The mixer has room for those that are still fading out.
const MIXER_VOICES: usize = 48;
/// (R) One and the same short sound at once: a crowd's footsteps are not worth more voices.
const ALIKE: usize = 6;
/// Quieter than this is not heard.
const SILENT: f32 = 0.002;
/// Seconds after which an actor nobody mentions is gone.
const FORGOTTEN: f32 = 0.5;
/// (R) Seconds the music of a fight goes on after it, so that it does not begin anew at every step
/// over the edge of the fight.
const COMBAT_HOLD: f32 = 5.0;
/// Seconds a sound that ends without a fade of its own takes.
const SHORT_FADE: f32 = 0.05;
/// Seconds without output after which short sounds are over: heard later, they would come all at once.
const DEAF: f32 = 1.0;

/// Where a sound is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum At {
    /// The same in both ears: music, and everything of the interface.
    Everywhere,
    Point([f32; 3]),
    /// Goes along with an actor of [`Sounds::actor`], and ends with it.
    Actor(u64),
}

/// A sound or effect that was started. It may have ended since; using it then does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle(NonZeroU32);

/// The ears: at the player's character, facing as the camera does (R).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener {
    pub position: [f32; 3],
    /// Points to the right of the screen, one unit long.
    pub right: [f32; 3],
}

/// The player's settings, 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volumes {
    pub music: f32,
    pub effects: f32,
}

impl Default for Volumes {
    /// The client's own.
    fn default() -> Self {
        Self { music: 0.75, effects: 1.0 }
    }
}

/// Who started a sound, which says how long it may go on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum By {
    /// Music and ambience of a place; [`Places`] ends them.
    Bed,
    /// What stands in a place, and what actors do; it ends with them.
    World,
    /// The app. It may forget: its loops end with the place.
    App,
}

struct Playing {
    handle: Handle,
    by: By,
    /// The effect or sound it was started as.
    group: Handle,
    sound: Arc<Sound>,
    at: At,
    volume: f32,
    speed: f32,
    /// The fade: where it is, where it goes, and how fast.
    level: f32,
    goal: f32,
    pace: f32,
    voice: Option<Arc<Control>>,
    /// As worked out in this frame.
    loud: f32,
    pan: f32,
}

impl Playing {
    /// Fade out with the fade it has, over at least this many seconds.
    fn end(&mut self, seconds: f32) {
        (self.goal, self.pace) = (0.0, 1.0 / self.sound.fade_out.max(seconds).max(SHORT_FADE));
    }
}

struct Running {
    handle: Handle,
    by: By,
    effect: Effect,
    at: At,
    age: f32,
    next: usize,
}

struct Actor {
    position: [f32; 3],
    unseen: f32,
    /// `None` until its animation is known.
    slot: Option<String>,
    time: f32,
    held: Vec<Held>,
    /// The sounds of the body it has, and those of them that always sound.
    own: Option<Arc<ActorSounds>>,
    always: Vec<Handle>,
}

/// Something an animation started and has to end.
struct Held {
    what: What,
    handle: Handle,
    /// Seconds left, if the animation knows them.
    left: Option<f32>,
}

pub struct Sounds {
    tables: Tables,
    packs: Arc<Packs>,
    to_mixer: Producer<Voice>,
    from_mixer: Consumer<Voice>,
    to_feeder: Sender<Job>,
    stats: Arc<Stats>,
    playing: Vec<Playing>,
    running: Vec<Running>,
    actors: HashMap<u64, Actor>,
    decks: HashMap<u32, Deck>,
    places: Places,
    last: u32,
    day: Day,
    hour: f32,
    combat: bool,
    /// Seconds the music of a fight goes on after [`Self::set_combat`] said it is over, and those left.
    pub combat_hold: f32,
    combat_left: f32,
    /// How often the output had asked for sound at the last look, and the seconds since it did.
    calls: u64,
    quiet: f32,
    /// Another app plays music: ours is silent.
    pub(crate) other_music: bool,
    pub volumes: Volumes,
    pub(crate) listener: Listener,
    pub(crate) random: Random,
}

impl Sounds {
    /// The three parts: this one for the app, one for the audio thread, one for a thread between them.
    pub fn new(packs: Arc<Packs>, seed: u64) -> (Self, Mixer, Feeder) {
        let (to_mixer, arriving) = RingBuffer::new(MIXER_VOICES);
        let (leaving, from_mixer) = RingBuffer::new(MIXER_VOICES * 2);
        let (to_feeder, jobs) = channel();
        let stats = Arc::new(Stats::default());
        stats.master.set(1.0);
        let sounds = Self {
            tables: Tables::load(&packs),
            packs: packs.clone(),
            to_mixer,
            from_mixer,
            to_feeder,
            stats: stats.clone(),
            playing: Vec::new(),
            running: Vec::new(),
            actors: HashMap::new(),
            decks: HashMap::new(),
            places: Places::default(),
            last: 0,
            day: Day::default(),
            hour: 12.0,
            combat: false,
            combat_hold: COMBAT_HOLD,
            combat_left: 0.0,
            calls: 0,
            quiet: 0.0,
            other_music: false,
            volumes: Volumes::default(),
            listener: Listener { position: [0.0; 3], right: [1.0, 0.0, 0.0] },
            random: Random::new(seed),
        };
        let feeder = Feeder::new(packs, jobs, Random::new(seed ^ 0x5eed));
        (sounds, Mixer::new(arriving, leaving, stats, MIXER_VOICES), feeder)
    }

    pub fn stats(&self) -> &Arc<Stats> {
        &self.stats
    }

    pub fn tables(&self) -> &Tables {
        &self.tables
    }

    /// Whether the output has asked for sound lately.
    pub(crate) fn is_heard(&self) -> bool {
        self.calls > 0 && self.quiet < DEAF
    }

    fn handle(&mut self) -> Handle {
        self.last = self.last.wrapping_add(1).max(1);
        Handle(NonZeroU32::new(self.last).unwrap_or(NonZeroU32::MIN))
    }

    /// Play a sound of the common table. `None` when there is nothing to hear: no such number, no
    /// file, not at this hour, too far away, or enough of the same already.
    ///
    /// One that has no end of its own lasts until [`Self::stop`], [`Self::leave_place`], or as long as
    /// its actor.
    pub fn play(&mut self, id: u32, at: At) -> Option<Handle> {
        self.play_by(By::App, id, at)
    }

    pub(crate) fn play_by(&mut self, by: By, id: u32, at: At) -> Option<Handle> {
        let sound = self.tables.sounds.get(&id)?.clone();
        self.start(by, sound, at, None)
    }

    /// The same by name, as the interface calls its sounds.
    pub fn play_named(&mut self, name: &str, at: At) -> Option<Handle> {
        self.play(self.tables.named(name)?, at)
    }

    /// Play what is heard of a composite effect: the number the server sends when something happens.
    /// It lasts as [`Self::play`] says.
    pub fn effect(&mut self, id: u32, at: At) -> Option<Handle> {
        self.effect_by(By::App, id, at)
    }

    pub(crate) fn effect_by(&mut self, by: By, id: u32, at: At) -> Option<Handle> {
        let effect = self.tables.effects.get(&id)?;
        if !self.day.holds(effect.hours, self.hour) {
            return None;
        }
        let effect = effect.clone();
        let handle = self.handle();
        self.running.push(Running { handle, by, effect, at, age: 0.0, next: 0 });
        Some(handle)
    }

    fn start(&mut self, by: By, sound: Arc<Sound>, at: At, group: Option<Handle>) -> Option<Handle> {
        let at = if sound.placed { at } else { At::Everywhere };
        if !sound.files.iter().any(|file| self.packs.contains(&file.name)) {
            return None;
        }
        if !sound.endless() {
            if by != By::Bed && self.quiet >= DEAF {
                return None;
            }
            let alike = self.playing.iter().filter(|p| p.sound.id == sound.id).count();
            let near = self.hear(&sound, at).is_some_and(|(loud, _)| loud > 0.0);
            if alike >= ALIKE || !near || !self.day.holds(sound.hours, self.hour) {
                return None;
            }
        }
        log::debug!("sound {} {} at {at:?}", sound.id, sound.name);
        let handle = self.handle();
        let (volume, speed) = sound.roll(&mut self.random);
        let fade = sound.fade_in;
        self.playing.push(Playing {
            handle,
            by,
            group: group.unwrap_or(handle),
            at,
            volume,
            speed,
            level: if fade > 0.0 { 0.0 } else { 1.0 },
            goal: 1.0,
            pace: 1.0 / fade.max(SHORT_FADE),
            voice: None,
            loud: 0.0,
            pan: 0.0,
            sound,
        });
        Some(handle)
    }

    /// End a sound or effect, with the fade it has.
    pub fn stop(&mut self, handle: Handle) {
        self.fade_away(handle, 0.0);
    }

    /// End it over at least this many seconds.
    pub fn fade_away(&mut self, handle: Handle, seconds: f32) {
        self.running.retain(|running| running.handle != handle);
        for p in self.playing.iter_mut().filter(|p| p.group == handle || p.handle == handle) {
            p.end(seconds);
        }
    }

    /// End what would go on for ever, and let the rest ring out.
    pub(crate) fn end_loops(&mut self, handle: Handle) {
        self.running.retain(|running| running.handle != handle);
        for p in self.playing.iter_mut().filter(|p| p.group == handle && p.sound.endless()) {
            p.end(0.0);
        }
    }

    /// The player leaves the place, or the server is gone: what the app started and would go on for ever
    /// ends, and so does every effect with more to come. Short sounds ring out; music and ambience stay
    /// until the next place has its own.
    pub fn leave_place(&mut self) {
        (self.combat, self.combat_left) = (false, 0.0);
        self.running.retain(|running| running.by != By::App);
        for p in self.playing.iter_mut().filter(|p| p.by == By::App && p.sound.endless()) {
            p.end(0.0);
        }
    }

    pub fn move_to(&mut self, handle: Handle, place: [f32; 3]) {
        let sounds = self.playing.iter_mut().filter(|p| p.group == handle && p.at != At::Everywhere);
        sounds.for_each(|p| p.at = At::Point(place));
        self.running.iter_mut().filter(|r| r.handle == handle).for_each(|r| r.at = At::Point(place));
    }

    pub fn is_playing(&self, handle: Handle) -> bool {
        self.running.iter().any(|r| r.handle == handle)
            || self.playing.iter().any(|p| (p.group == handle || p.handle == handle) && p.goal > 0.0)
    }

    pub(crate) fn is_endless(&self, handle: Handle) -> bool {
        self.playing.iter().any(|p| p.handle == handle && p.sound.endless())
    }

    /// A sound the player has, and whether it is heard at this hour.
    pub(crate) fn known(&self, id: u32) -> Option<(&Sound, bool)> {
        let sound = self.tables.sounds.get(&id)?;
        Some((sound, self.day.holds(sound.hours, self.hour)))
    }

    /// Say where an actor is, for what plays at it; [`Self::actor`] does it too.
    pub fn locate(&mut self, key: u64, place: [f32; 3]) {
        let new = || Actor {
            position: place,
            unseen: 0.0,
            slot: None,
            time: 0.0,
            held: Vec::new(),
            own: None,
            always: Vec::new(),
        };
        let actor = self.actors.entry(key).or_insert_with(new);
        (actor.position, actor.unseen) = (place, 0.0);
    }

    /// Say every frame where an actor is and what it does: its animation slot and the second of the
    /// clip. That is all its footsteps and its always-on sounds need. An actor that is not mentioned
    /// any more falls silent by itself.
    pub fn actor(&mut self, key: u64, sounds: &Arc<ActorSounds>, place: [f32; 3], slot: &str, time: f32) {
        self.locate(key, place);
        let Some(actor) = self.actors.get_mut(&key) else { return };
        // Somebody who takes another shape begins anew.
        let new = actor.own.as_ref().is_none_or(|own| !Arc::ptr_eq(own, sounds));
        let changed = new || actor.slot.as_ref().is_none_or(|old| !old.eq_ignore_ascii_case(slot));
        let before = if changed { -1.0 } else { actor.time };
        let mut ended = Vec::new();
        if changed {
            actor.slot = Some(slot.to_lowercase());
            ended.extend(actor.held.drain(..).map(|held| held.handle));
        }
        if new {
            actor.own = Some(sounds.clone());
            ended.append(&mut actor.always);
        }
        actor.time = time;
        ended.into_iter().for_each(|handle| self.end_loops(handle));
        if new {
            let begun = sounds.always.iter().filter_map(|id| self.start_own(sounds, *id, At::Actor(key))).collect();
            self.actors.entry(key).and_modify(|actor| actor.always = begun);
        }
        // A clip that began again passed its end and its beginning.
        let passed = |at: f32| {
            if time >= before { before < at && at <= time } else { at > before || at <= time }
        };
        let Some(moments) = self.actors[&key].slot.as_ref().and_then(|slot| sounds.animations.get(slot)) else {
            return;
        };
        for moment in moments.iter().filter(|moment| passed(moment.time)) {
            let (what, left) = (moment.what, moment.length);
            let loops = self.loops(sounds, what);
            let held = &self.actors[&key].held;
            // A loop does not start on top of itself when its clip comes round.
            if loops && left.is_none() && held.iter().any(|h| h.what == what && self.is_playing(h.handle)) {
                continue;
            }
            let started = match what {
                What::Sound(id) => self.start_own(sounds, id, At::Actor(key)),
                What::Effect(id) => self.effect_by(By::World, id, At::Actor(key)),
            };
            if let (Some(handle), Some(actor)) = (started, self.actors.get_mut(&key))
                && (loops || left.is_some())
            {
                actor.held.push(Held { what, handle, left });
            }
        }
    }

    fn loops(&self, sounds: &ActorSounds, what: What) -> bool {
        let common = |id: &u32| self.tables.sounds.get(id).is_some_and(|sound| sound.endless());
        match what {
            What::Sound(id) => sounds.own.get(&id).map_or_else(|| common(&id), |sound| sound.endless()),
            What::Effect(id) => {
                self.tables.effects.get(&id).is_some_and(|e| e.cues.iter().any(|cue| common(&cue.sound)))
            }
        }
    }

    fn start_own(&mut self, sounds: &ActorSounds, id: u32, at: At) -> Option<Handle> {
        match sounds.own.get(&id) {
            Some(sound) => self.start(By::World, sound.clone(), at, None),
            None => self.play_by(By::World, id, at),
        }
    }

    /// The `Resources/SKY` file over the player: it says when day and night begin.
    pub fn under(&mut self, sky: &str) {
        // The server chooses the name; it is one of a file, not a way out of the folder.
        let sky = if sky.contains(['/', '\\']) { "" } else { sky };
        // The world's comes as a bare name, an instance's as that of a file.
        let sky = &sky[..sky.to_ascii_lowercase().strip_suffix(".xml").map_or(sky.len(), str::len)];
        let file = self.packs.read_loose(&format!("Resources/SKY/{sky}.xml")).unwrap_or_default();
        self.day = Day::parse(&String::from_utf8_lossy(&file));
    }

    /// Leave the place for another zone: its areas are heard from [`Self::arrive`] on. `sky` names its
    /// `Resources/SKY` file, which knows when the birds make way for the owls.
    pub fn enter_zone(&mut self, zone: &str, sky: &str) {
        let text = |bytes: fr_assets::Result<Vec<u8>>| {
            String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
        };
        self.under(sky);
        self.leave_place();
        // An actor may be named again before its loops have noticed that it was gone.
        let actors: Vec<_> = self.actors.drain().map(|(_, actor)| actor).collect();
        for actor in actors {
            let held = actor.held.into_iter().map(|held| held.handle);
            actor.always.into_iter().chain(held).for_each(|handle| self.end_loops(handle));
        }
        let areas = parse_areas(&text(self.packs.read(&format!("{zone}Areas.xml"))));
        let mut places = std::mem::take(&mut self.places);
        places.enter(areas, self);
        self.places = places;
    }

    /// The player has been put somewhere in the zone, and the next [`Self::update`] says where.
    pub fn arrive(&mut self) {
        self.places.arrive();
    }

    /// The music of a fight, where a place has some.
    pub fn set_combat(&mut self, combat: bool) {
        self.combat = combat;
    }

    /// For the log and tests: the areas the player is in, and the numbers of the ambience and music.
    pub fn place(&self) -> (Vec<&str>, Option<u32>, Option<u32>) {
        self.places.now()
    }

    /// Once a frame, after everything that started, moved or stopped. `hour` is the game's, 0 to 24.
    pub fn update(&mut self, dt: f32, listener: Listener, hour: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 1.0) } else { 0.0 };
        if listener.position.iter().chain(&listener.right).all(|n| n.is_finite()) {
            self.listener = listener;
        }
        self.hour = if hour.is_finite() { hour.rem_euclid(24.0) } else { self.hour };
        // One slow picture is not a lost output.
        let calls = self.stats.calls.load(Relaxed);
        self.quiet = if calls == self.calls { self.quiet + dt.min(0.1) } else { 0.0 };
        self.calls = calls;
        self.combat_left = if self.combat { self.combat_hold } else { self.combat_left - dt };
        let mut places = std::mem::take(&mut self.places);
        places.update(dt, self.combat || self.combat_left > 0.0, self);
        self.places = places;
        self.run_actors(dt);
        self.run_effects(dt);
        self.run_sounds(dt);
        while self.from_mixer.pop().is_ok() {}
    }

    fn run_actors(&mut self, dt: f32) {
        let mut over = Vec::new();
        self.actors.retain(|_, actor| {
            actor.unseen += dt;
            actor.held.retain_mut(|held| {
                let Some(left) = &mut held.left else { return true };
                *left -= dt;
                if *left <= 0.0 {
                    over.push(held.handle);
                }
                *left > 0.0
            });
            actor.unseen <= FORGOTTEN
        });
        over.into_iter().for_each(|handle| self.stop(handle));
    }

    fn run_effects(&mut self, dt: f32) {
        let mut running = std::mem::take(&mut self.running);
        running.retain_mut(|r| {
            r.age += dt;
            while let Some(cue) = r.effect.cues.get(r.next).filter(|cue| cue.time <= r.age) {
                r.next += 1;
                if cue.stop {
                    let ours = |p: &&mut Playing| p.group == r.handle && p.sound.id == cue.sound;
                    for p in self.playing.iter_mut().filter(ours) {
                        p.end(0.0);
                    }
                } else if let Some(sound) = self.tables.sounds.get(&cue.sound).cloned() {
                    self.start(r.by, sound, r.at, Some(r.handle));
                }
            }
            if r.effect.life > 0.0 && r.age >= r.effect.life {
                for p in self.playing.iter_mut().filter(|p| p.group == r.handle && p.sound.endless()) {
                    p.end(0.0);
                }
                return r.next < r.effect.cues.len();
            }
            let sounding = self.playing.iter().any(|p| p.group == r.handle && p.sound.endless());
            r.next < r.effect.cues.len() || (r.effect.life > 0.0 && sounding)
        });
        // Playing sounds may have been stopped by their handle, but none began an effect.
        self.running = running;
    }

    /// How loud and how far to the right a sound is from here; `None` when its actor is gone.
    fn hear(&self, sound: &Sound, at: At) -> Option<(f32, f32)> {
        let place = match at {
            At::Everywhere => return Some((1.0, 0.0)),
            At::Point(place) => place,
            At::Actor(key) => self.actors.get(&key)?.position,
        };
        let away = distance(place, self.listener.position);
        if !away.is_finite() {
            return Some((0.0, 0.0));
        }
        let side: f32 = (0..3).map(|i| (place[i] - self.listener.position[i]) * self.listener.right[i]).sum();
        // Close by, it is all around rather than at one side.
        Some((sound.at_distance(away), (side / away.max(1.0)).clamp(-1.0, 1.0)))
    }

    fn run_sounds(&mut self, dt: f32) {
        let mut playing = std::mem::take(&mut self.playing);
        let deaf = self.quiet >= DEAF;
        playing.retain_mut(|p| {
            if deaf && p.by != By::Bed && !p.sound.endless() {
                p.voice.iter().for_each(|voice| voice.stop.store(true, Relaxed));
                return false;
            }
            let heard = self.hear(&p.sound, p.at);
            if heard.is_none() && p.goal > 0.0 {
                p.end(0.0);
            }
            let (near, pan) = heard.unwrap_or((p.loud.min(1.0), p.pan));
            // A loop that is not of this hour waits for its time.
            let now = !p.sound.endless() || self.day.holds(p.sound.hours, self.hour);
            let goal = if now { p.goal } else { 0.0 };
            let step = p.pace * dt;
            p.level += (goal - p.level).clamp(-step, step);
            if p.level <= 0.0 && p.goal <= 0.0 {
                p.voice.iter().for_each(|voice| voice.stop.store(true, Relaxed));
                return false;
            }
            let (kind, group) = self.tables.settings.of(p.sound.category, p.sound.subcategory);
            let setting = match group {
                Group::Music if self.other_music => 0.0,
                Group::Music => self.volumes.music,
                Group::Ui | Group::Game => self.volumes.effects,
            };
            let setting = if setting.is_finite() { setting.clamp(0.0, 1.0) } else { 0.0 };
            (p.loud, p.pan) = (near * p.volume * p.level * kind * setting, pan);
            let ended = p.voice.as_ref().is_some_and(|voice| voice.finished.load(Relaxed));
            if ended {
                let failed = p.voice.take().is_some_and(|voice| voice.failed.load(Relaxed));
                if failed || !p.sound.endless() {
                    return false;
                }
            }
            if let Some(voice) = &p.voice {
                // A loop nobody hears gives its voice back and begins again later. Music that is only
                // turned down keeps its place.
                if p.loud < SILENT && p.sound.endless() && (near == 0.0 || !now) {
                    voice.stop.store(true, Relaxed);
                    p.voice = None;
                } else {
                    set_gain(voice, p);
                }
            }
            true
        });
        self.playing = playing;
        self.give_voices();
    }

    /// Start what has no voice yet, the loudest first; the quietest gives way when all are taken.
    fn give_voices(&mut self) {
        let audible = |p: &Playing| p.loud >= SILENT || p.at == At::Everywhere;
        let mut waiting: Vec<usize> = (0..self.playing.len())
            .filter(|i| self.playing[*i].voice.is_none() && self.playing[*i].goal > 0.0)
            .filter(|i| audible(&self.playing[*i]) || self.playing[*i].level < 1.0)
            .collect();
        waiting.sort_by(|a, b| self.playing[*b].loud.total_cmp(&self.playing[*a].loud));
        let mut used = self.playing.iter().filter(|p| p.voice.is_some()).count();
        for i in waiting {
            if used >= VOICES {
                let loud = self.playing[i].loud;
                // Music and ambience are quiet at times, and still never give way.
                let taken = self.playing.iter_mut().filter(|p| p.voice.is_some() && p.at != At::Everywhere);
                let quietest = taken.min_by(|a, b| a.loud.total_cmp(&b.loud));
                let Some(quietest) = quietest.filter(|p| p.loud < loud * 0.8) else { break };
                quietest.voice.take().iter().for_each(|voice| voice.stop.store(true, Relaxed));
                used -= 1;
            }
            if self.give_voice(i) {
                used += 1;
            }
        }
        // What is short and did not get one, or lost it, is over.
        self.playing.retain(|p| p.voice.is_some() || p.sound.endless() || p.goal <= 0.0);
    }

    fn give_voice(&mut self, i: usize) -> bool {
        let p = &mut self.playing[i];
        let sound = p.sound.clone();
        let packs = &self.packs;
        let mut files: Vec<_> = sound.files.iter().filter(|f| packs.contains(&f.name)).cloned().collect();
        if matches!(sound.rounds, Rounds::One(_) | Rounds::Loop) {
            // Which of its files, is remembered from one time to the next.
            let deck = self.decks.entry(sound.id).or_default();
            let Some(file) = deck.draw(&files, sound.order, &mut self.random) else { return false };
            files = vec![files.swap_remove(file)];
        }
        let control = Arc::new(Control::default());
        set_gain(&control, p);
        let (frames, voice) = RingBuffer::new(AHEAD);
        if self.to_mixer.push(Voice::new(voice, control.clone())).is_err() {
            return false;
        }
        let (pause, pause_spread) = (sound.pause, sound.pause_spread);
        let program = Program { files, order: sound.order, rounds: sound.rounds, pause, pause_spread };
        if self.to_feeder.send(Job::new(program, frames, control.clone())).is_err() {
            // Without a feeder the voice would wait for ever.
            control.stop.store(true, Relaxed);
        }
        p.voice = Some(control);
        true
    }
}

fn set_gain(voice: &Control, p: &Playing) {
    // (R) The far ear still hears a quarter.
    let side = |pan: f32| p.loud * (1.0 - 0.75 * pan.max(0.0));
    voice.left.set(side(p.pan));
    voice.right.set(side(-p.pan));
    voice.speed.set(p.speed);
}
