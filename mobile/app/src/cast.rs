//! Everybody else in the world: how the server's actors look, where they are, and what they do.
//! The files are read on threads of their own; until they are there an actor is only a name.
use crate::{
    actor::{Character, RUN, Rig, Room, STAND, WALK, WALK_SPEED, stand, turn_between},
    effects::{Effects, Handle, Standing},
    gpu::Gpu,
    ground::{self, Ground},
    hud::Rect,
    library::{Library, Look, guarded, nameless},
    limits,
    scene::{Frustum, Skinned, Sphere},
    sound::{At, Sound},
    stage::On,
};
use fr_assets::{adr, xml};
use freerealms_net::{Actor, ActorKind};
use glam::{Mat4, Vec2, Vec3};
use std::{
    collections::HashMap,
    f32::consts::FRAC_PI_2,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

struct ModelRow {
    file: String,
    race: &'static str,
    gender: &'static str,
    nameplate: f32,
    height: f32,
}

/// The client's tables that turn the server's ids into files and colours.
#[derive(Default)]
pub struct Tables {
    models: HashMap<i32, ModelRow>,
    tints: HashMap<i32, [f32; 3]>,
    animations: HashMap<i32, String>,
}

/// The colours of `Tints.xml` by their ids.
pub fn tints(text: &str) -> HashMap<i32, [f32; 3]> {
    let tint = |tag: xml::Tag| {
        let color = ["r", "g", "b"].map(|c| tag.number(c).unwrap_or(0.0));
        (tag.name == "TintVal").then_some((tag.get("id")?.parse().ok()?, color))
    };
    xml::tags(text).filter_map(tint).collect()
}

impl Tables {
    pub fn load(library: &Library) -> fr_assets::Result<Self> {
        let read = |name: &str| {
            library.read_loose(&format!("Resources/{name}")).map(|b| String::from_utf8_lossy(&b).into_owned())
        };
        Ok(Self::parse(&read("Models.txt")?, &read("Tints.xml")?, &read("AnimationTypes.xml")?))
    }

    fn parse(models: &str, tints: &str, animations: &str) -> Self {
        let model = |line: &str| {
            let cells: Vec<&str> = line.split('^').collect();
            let number = |i: usize| cells.get(i).and_then(|c| c.trim().parse::<f32>().ok()).filter(|n| n.is_finite());
            Some((
                cells[0].parse().ok()?,
                ModelRow {
                    // One row, that of the king of the low tide, ends its name with a space.
                    file: cells.get(1)?.trim().to_lowercase(),
                    race: if cells.get(2) == Some(&"2") { "fairy" } else { "human" },
                    gender: if cells.get(5) == Some(&"2") { "f" } else { "m" },
                    nameplate: number(14).unwrap_or(0.0),
                    height: number(15).unwrap_or(0.0),
                },
            ))
        };
        let id = |tag: &xml::Tag| tag.get("id")?.trim().parse().ok();
        let slot = |tag: xml::Tag| {
            (tag.name == "AnimationSlot").then_some(())?;
            Some((id(&tag)?, tag.get("name")?.to_lowercase()))
        };
        Self {
            models: models.lines().filter_map(model).collect(),
            tints: self::tints(tints),
            animations: xml::tags(animations).filter_map(slot).collect(),
        }
    }

    /// A tint in a set is an alias of the actor or the id of a colour.
    fn member(&self, member: adr::Member) -> Look {
        let look = Look::from(member);
        Look { color: look.tint.parse().ok().and_then(|id| self.tints.get(&id).copied()), ..look }
    }

    /// The files an actor is made of, its body first.
    fn outfit(&self, actor: &Actor, set: impl Fn(&str) -> Vec<adr::Member>) -> Vec<Look> {
        /// `EquipmentSlotDefinitions.txt`: the head.
        const HAT: i32 = 1;
        let Some(row) = self.models.get(&actor.model) else { return Vec::new() };
        let color = |id: i32| self.tints.get(&id).copied();
        let mut outfit: Vec<Look> = if row.file.ends_with(".agr") {
            set(&row.file).into_iter().map(|member| self.member(member)).collect()
        } else {
            vec![Look {
                actor: row.file.clone(),
                textures: vec![actor.texture.clone(), actor.skin_tone.clone()],
                tint: actor.tint.clone(),
                color: color(actor.tint_id),
            }]
        };
        let hair = if actor.attachments.iter().any(|a| a.slot == HAT) { "hat" } else { "full" };
        let mut wear = |file: &str, textures: &[&str], tint: &str, tint_id: i32| {
            let file = file.to_lowercase().replace("<race>", row.race).replace("<gender>", row.gender);
            if !file.is_empty() {
                outfit.push(Look {
                    actor: file.replace("<hairtype>", hair),
                    textures: textures.iter().map(|t| t.to_string()).collect(),
                    tint: tint.into(),
                    color: color(tint_id),
                });
            }
        };
        wear(&actor.head, &[&actor.skin_tone, &actor.face_paint, &actor.customization], "", actor.eye_color);
        wear(&actor.hair, &[], "", actor.hair_color);
        // (R) Wings, or a beard in the colour of the hair.
        if actor.customization.ends_with(".adr") {
            let beard = actor.customization.contains("facialhair");
            wear(&actor.customization, &[], "", if beard { actor.hair_color } else { 0 });
        }
        for a in &actor.attachments {
            wear(&a.model_name, &[&a.texture_alias], &a.tint_alias, a.tint_id);
        }
        outfit
    }
}

enum Job {
    Dress { whom: Whom, version: u32, actor: Box<Actor>, slots: Vec<String> },
    Clip(Arc<Rig>, String),
}

/// The clips everyone starts with.
const SLOTS: [&str; 3] = [STAND, WALK, RUN];

/// Whose body is loaded. The server's numbers may be any, so they say nothing about the other two.
#[derive(Clone, Copy)]
enum Whom {
    Own,
    /// Only to be painted, see [`Cast::pose`].
    Sitter(u32),
    Person(u64),
}

struct Dressed {
    whom: Whom,
    version: u32,
    body: Result<Character, String>,
}

/// How somebody sits on a ride: in a car, or on an animal. Whoever moves the ride says it again in every
/// frame, see [`Cast::ride`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ride {
    /// The body's own place in the world, with its size.
    pub place: Mat4,
    /// Where the effects on them show, when that is the ride and not the body.
    pub effects: Option<Mat4>,
    /// A row of `AnimationTypes.xml`; one that the body does not know changes nothing.
    pub clip: i32,
    pub playing: Playing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Playing {
    /// Again and again.
    Round,
    Once,
    /// This share of the clip, 0 to 1, stands still.
    Held(f32),
}

pub struct Person {
    pub actor: Actor,
    body: Option<Character>,
    /// Counts looks, so that a slow load does not undo a newer one.
    version: u32,
    pub feet: Vec3,
    yaw: f32,
    /// The step being walked: from here to there, and how much of how many seconds is done.
    from: (Vec3, f32),
    to: (Vec3, f32),
    elapsed: f32,
    length: f32,
    base: String,
    once: Option<String>,
    /// Whether nothing stands between the camera and this actor, and when to look again.
    clear: bool,
    look_again: f32,
    height: f32,
    /// What stands this near to it is its own, such as the walls of a forge.
    reach: f32,
    /// The body was let go to save memory, see [`Cast::rest`].
    resting: bool,
    /// The look is not loaded nor on its way.
    undressed: bool,
    /// The effects that its body brings along.
    glow: Vec<Handle>,
    ride: Option<Ride>,
}

/// (R) How far away names show and actors can be tapped.
pub const NAME_REACH: f32 = 30.0;
const TAP_REACH: f32 = 60.0;
/// The particle rows of one body, its clothes included.
const MOST_GLOW: usize = 8;
/// Farther than this an actor is not drawn.
const DRAW_REACH: f32 = 160.0;
/// (R) Farther than this a body goes when memory is short, and comes back when the actor is nearer.
const REST_REACH: f32 = 60.0;

impl Person {
    fn new(actor: Actor, row: Option<&ModelRow>) -> Self {
        let at = (Vec3::from(actor.position), FRAC_PI_2 - actor.heading);
        let height = row.map_or(1.9, |r| if r.height > 0.0 { r.height } else { 1.9 } + r.nameplate);
        Self {
            height: height * actor.scale,
            reach: 1.0,
            actor,
            body: None,
            version: 0,
            feet: at.0,
            yaw: at.1,
            from: at,
            to: at,
            elapsed: 1.0,
            length: 1.0,
            base: STAND.into(),
            once: None,
            clear: false,
            look_again: 0.0,
            resting: false,
            undressed: true,
            glow: Vec::new(),
            ride: None,
        }
    }

    fn place(&self) -> Mat4 {
        self.ride.map_or_else(|| stand(self.feet, self.yaw, self.actor.scale), |ride| ride.place)
    }

    /// Glide to a new place over the time since the last step.
    fn step_to(&mut self, feet: Vec3, yaw: f32) {
        /// (R) Farther than this in one step is a teleport.
        const JUMP_M: f32 = 15.0;
        self.length = self.elapsed.clamp(0.1, 1.0);
        self.elapsed = 0.0;
        self.from = (self.feet, self.yaw);
        self.to = (feet, yaw);
        if self.feet.distance(feet) > JUMP_M {
            (self.feet, self.yaw) = self.to;
            self.from = self.to;
        }
    }

    fn advance(&mut self, dt: f32, want: &mut impl FnMut(&Arc<Rig>, &str)) {
        /// (R) Steps come late now and then; the walk goes on in place that long.
        const LATE_S: f32 = 0.25;
        self.elapsed += dt;
        let share = (self.elapsed / self.length).min(1.0);
        self.feet = self.from.0.lerp(self.to.0, share);
        self.yaw = self.from.1 + turn_between(self.from.1, self.to.1) * share;
        let walking = self.elapsed < self.length + LATE_S;
        let speed = if walking { self.from.0.distance(self.to.0) / self.length } else { 0.0 };
        let Some(body) = &mut self.body else { return };
        body.advance(dt);
        let moves = |slot: &str| slot == WALK || slot == RUN;
        let gait = if speed > WALK_SPEED { [RUN, WALK] } else { [WALK, RUN] };
        if speed > 0.2 || body.slot() == self.once.as_deref().unwrap_or_default() && body.finished() {
            self.once = None;
        }
        let slot = match &self.once {
            Some(once) => once.as_str(),
            None if speed > 0.2 => gait.into_iter().find(|s| body.rig.has(s)).unwrap_or(STAND),
            // The server's walk ends with its last step.
            None if moves(&self.base) || !body.rig.has(&self.base) => STAND,
            None => &self.base,
        };
        if body.rig.has(slot) && !body.play(slot, self.once.is_some()) {
            want(&body.rig, slot);
        }
    }

    /// The place of the name.
    pub fn top(&self) -> Vec3 {
        self.feet + Vec3::Y * (self.height + 0.25)
    }
}

/// What the server has the player's own body do: a blow, a fall, a pose.
#[derive(Default)]
pub struct Motion {
    /// While nothing else is done.
    pub base: Option<String>,
    pub once: Option<String>,
}

pub struct Cast {
    pub library: Arc<Library>,
    tables: Arc<Tables>,
    motion: Motion,
    jobs: Queue,
    done: Receiver<Dressed>,
    /// Clips asked for, by rig and slot.
    asked: Vec<(usize, String)>,
    people: HashMap<u64, Person>,
    /// The player's own body, by the count of its looks.
    own: (u32, Option<Character>),
    own_ride: Option<Ride>,
    /// The newest look of that body, until it is on its way.
    own_look: Option<Box<Actor>>,
    /// Bodies loaded only to be painted, see [`Cast::pose`].
    posed: Vec<(u32, Option<Character>)>,
    /// Why the player has no body.
    pub fault: Option<String>,
    own_glow: Vec<Handle>,
    /// `effects.play(number, On::Actor(guid))` and so on, see `effects/mod.rs`.
    pub effects: Effects,
    pub sound: Sound,
    /// The sounds that go with effects which still play.
    heard: Vec<(Handle, fr_sound::Handle)>,
}

/// The work of the loading threads.
struct Queue {
    jobs: Sender<Job>,
    /// How much of it is not done.
    waiting: Arc<AtomicUsize>,
}

impl Queue {
    fn room(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) < limits::LOADS
    }

    fn send(&self, job: Job) {
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let _ = self.jobs.send(job);
    }

    fn dress(&self, whom: Whom, version: u32, actor: &Actor, slots: &[&str]) {
        let slots = slots.iter().map(|s| s.to_string()).collect();
        self.send(Job::Dress { whom, version, actor: Box::new(actor.clone()), slots });
    }
}

fn work(
    library: &Library,
    tables: &Tables,
    jobs: &Mutex<Receiver<Job>>,
    done: &Sender<Dressed>,
    waiting: &AtomicUsize,
) {
    let set = |file: &str| match library.read(file) {
        Ok(bytes) => adr::parse_actor_set(&String::from_utf8_lossy(&bytes)),
        Err(error) => {
            library.failed(file, &error);
            Vec::new()
        }
    };
    loop {
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        match job {
            Ok(Job::Clip(rig, slot)) => rig.load_clip(library, &slot),
            Ok(Job::Dress { whom, version, actor, slots }) => {
                let slots: Vec<&str> = slots.iter().map(String::as_str).collect();
                // The names of what it wears are the server's words, so the log has only the number.
                let who = format!("model {}", actor.model);
                let body = guarded(|| Character::load(library, &who, &tables.outfit(&actor, set), &slots))
                    .inspect_err(|error| library.failed(&who, &nameless(error)))
                    .map_err(|error| error.to_string());
                if done.send(Dressed { whom, version, body }).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
        waiting.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Cast {
    pub fn new(library: Arc<Library>, tables: Tables) -> Self {
        let tables = Arc::new(tables);
        let (jobs, queue) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let jobs = Queue { jobs, waiting: Arc::default() };
        for _ in 0..2 {
            let (library, tables, queue, finished) = (library.clone(), tables.clone(), queue.clone(), finished.clone());
            let waiting = jobs.waiting.clone();
            std::thread::spawn(move || work(&library, &tables, &queue, &finished, &waiting));
        }
        let effects = Effects::new(library.clone());
        Self {
            library,
            tables,
            jobs,
            done,
            asked: Vec::new(),
            people: HashMap::new(),
            own: (0, None),
            own_ride: None,
            motion: Motion::default(),
            own_look: None,
            posed: Vec::new(),
            own_glow: Vec::new(),
            effects,
            sound: Sound::default(),
            heard: Vec::new(),
            fault: None,
        }
    }

    pub fn clear(&mut self) {
        self.effects.clear();
        self.people.clear();
        self.own_ride = None;
        self.motion = Motion::default();
        // The body stays the same, and so does what shines on it.
        self.glow_own();
    }

    fn glow_own(&mut self) {
        self.own_glow.drain(..).for_each(|effect| self.effects.stop(effect));
        let rows = self.own.1.iter().flat_map(|body| &body.standing).take(MOST_GLOW).cloned();
        self.own_glow.extend(rows.map(|row| self.effects.play_row(row, On::Me, None)));
    }

    /// An animation of the player's own body. [`Cast::update`] has its clip loaded.
    pub fn animated_own(&mut self, animation: i32, base: bool) {
        let (Some(body), Some(slot)) = (&self.own.1, self.tables.animations.get(&animation)) else { return };
        let known = body.rig.has(slot);
        if base {
            // Standing and walking are the player's own.
            self.motion.base = Some(slot.clone()).filter(|slot| known && ![STAND, WALK, RUN].contains(&slot.as_str()));
        } else if known {
            self.motion.once = Some(slot.clone());
        }
    }

    /// The player's own body and what the server has it do.
    pub fn own_motion(&mut self) -> Option<(&mut Character, &mut Motion)> {
        Some((self.own.1.as_mut()?, &mut self.motion))
    }

    /// The player's own body changes; the old one stays until the new one is loaded.
    pub fn dress_own(&mut self, actor: &Actor) {
        self.own.0 += 1;
        self.fault = None;
        self.own_look = Some(Box::new(actor.clone()));
    }

    /// Dress the player in an `.agr` outfit at once.
    pub fn wear(&mut self, outfit: &str) {
        let load = || {
            let set = adr::parse_actor_set(&String::from_utf8_lossy(&self.library.read(outfit)?));
            let looks: Vec<Look> = set.into_iter().map(|member| self.tables.member(member)).collect();
            Character::load(&self.library, outfit, &looks, &crate::actor::PLAYER_SLOTS)
        };
        self.own.1 = load().inspect_err(|error| self.library.failed(outfit, error)).ok();
    }

    /// Load a body that is only to be painted. False while the loader is busy; [`Cast::posed`] gives it.
    pub fn pose(&mut self, number: u32, actor: &Actor) -> bool {
        let room = self.own_look.is_none() && self.jobs.room();
        if room {
            self.jobs.dress(Whom::Sitter(number), 0, actor, &[STAND]);
        }
        room
    }

    /// The bodies that came since the last call; `None` for one that cannot be loaded.
    pub fn posed(&mut self) -> Vec<(u32, Option<Character>)> {
        std::mem::take(&mut self.posed)
    }

    pub fn own_body(&self) -> Option<&Character> {
        self.own.1.as_ref()
    }

    pub fn own(&mut self) -> Option<&mut Character> {
        self.own.1.as_mut()
    }

    pub fn add(&mut self, actor: Actor) {
        let guid = actor.guid;
        if self.people.len() >= limits::ACTORS && !self.people.contains_key(&guid) {
            return;
        }
        let mut person = Person::new(actor, None);
        if let Some(row) = self.tables.models.get(&person.actor.model) {
            person = Person::new(person.actor, Some(row));
        }
        // A new look keeps the old body until its files are there.
        if let Some(old) = self.people.remove(&guid) {
            (person.version, person.base) = (old.version + 1, old.base);
            (person.body, person.clear, person.glow) = (old.body, old.clear, old.glow);
            person.ride = old.ride;
        }
        self.sound.locate(guid, person.feet);
        self.people.insert(guid, person);
    }

    /// Let go of the bodies of those far from `eye`.
    pub fn rest(&mut self, eye: Vec3) {
        for person in self.people.values_mut().filter(|p| p.feet.distance(eye) > REST_REACH) {
            person.resting |= person.body.take().is_some();
            person.glow.drain(..).for_each(|effect| self.effects.stop(effect));
        }
    }

    pub fn remove(&mut self, guid: u64) {
        self.people.remove(&guid);
        self.effects.leave(On::Actor(guid));
    }

    pub fn moved(&mut self, guid: u64, position: [f32; 3], heading: f32) {
        let position = Vec3::from(position);
        if let Some(person) = self.people.get_mut(&guid).filter(|_| position.is_finite() && heading.is_finite()) {
            person.step_to(position, FRAC_PI_2 - heading);
        }
    }

    pub fn animated(&mut self, guid: u64, animation: i32, base: bool) {
        let (Some(person), Some(slot)) = (self.people.get_mut(&guid), self.tables.animations.get(&animation)) else {
            return;
        };
        if base {
            person.base = slot.clone();
        } else if person.body.as_ref().is_some_and(|b| b.rig.has(slot)) {
            person.once = Some(slot.clone());
        }
    }

    /// Put somebody on a ride, move them with it, or let them down. Where the server says they stand counts
    /// again only after that.
    pub fn ride(&mut self, who: On, ride: Option<Ride>) {
        let ride = ride.filter(|ride| ride.place.is_finite());
        match who {
            On::Me => self.own_ride = ride,
            On::Actor(guid) => {
                if let Some(person) = self.people.get_mut(&guid) {
                    person.ride = ride;
                    if let Some(ride) = ride {
                        person.feet = ride.place.w_axis.truncate();
                        (person.from.0, person.to.0) = (person.feet, person.feet);
                    }
                }
            }
            On::Place(_) => {}
        }
    }

    /// Whether a rider's clip that plays [`Playing::Once`] is over; also when their body has no such clip.
    pub fn rode(&self, who: On) -> bool {
        let (ride, body) = match who {
            On::Me => (self.own_ride, self.own.1.as_ref()),
            On::Actor(guid) => self.people.get(&guid).map_or((None, None), |person| (person.ride, person.body.as_ref())),
            On::Place(_) => (None, None),
        };
        let slot = ride.and_then(|ride| self.tables.animations.get(&ride.clip));
        let (Some(body), Some(slot)) = (body, slot) else { return true };
        !body.rig.has(slot) || body.slot() == slot && body.finished()
    }

    /// The ride of the player, and where its effects show.
    pub fn own_ride(&self) -> Option<(Mat4, Mat4)> {
        self.own_ride.map(|ride| (ride.place, ride.effects.unwrap_or(ride.place)))
    }

    /// The file of a row of `Models.txt`, in small letters.
    pub fn file(&self, model: i32) -> &str {
        self.tables.models.get(&model).map_or("", |row| &row.file)
    }

    /// Whether a body of `Models.txt` is a fairy's.
    pub fn is_fairy(&self, model: i32) -> bool {
        self.tables.models.get(&model).is_some_and(|row| row.race == "fairy")
    }

    pub fn get(&self, guid: u64) -> Option<&Person> {
        self.people.get(&guid)
    }

    /// The nearest actor whose name has these words.
    pub fn find(&self, name: &str, from: Vec3) -> Option<u64> {
        let name = name.to_lowercase();
        let named = self.people.values().filter(|p| p.actor.name.to_lowercase().contains(&name));
        named.min_by(|a, b| a.feet.distance(from).total_cmp(&b.feet.distance(from))).map(|p| p.actor.guid)
    }

    /// Whom the action button is for while nobody is chosen: the nearest that answers a click, but no player.
    pub fn nearest(&self, from: Vec3, reach: f32) -> Option<u64> {
        let near = self.people.values().filter(|p| p.actor.interactable && p.actor.kind != ActorKind::Player);
        let near = near.map(|p| (p.feet.distance(from), p.actor.guid)).filter(|(away, _)| *away <= reach);
        near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, guid)| guid)
    }

    pub fn len(&self) -> usize {
        self.people.len()
    }

    /// Whether other players are here, not only NPCs.
    pub fn company(&self) -> bool {
        self.people.values().any(|p| p.actor.kind == ActorKind::Player)
    }

    /// Somebody's new body has come, unless they have changed again.
    fn dressed(&mut self, guid: u64, version: u32, body: Option<Character>) {
        let Some(person) = self.people.get_mut(&guid).filter(|p| p.version == version) else { return };
        if let Some(body) = &body {
            person.glow.drain(..).for_each(|effect| self.effects.stop(effect));
            let rows = body.standing.iter().take(MOST_GLOW).cloned();
            person.glow.extend(rows.map(|row| self.effects.play_row(row, On::Actor(guid), None)));
            // The model knows its height better than the table, which has 0 or 1.9 for most.
            if body.height > 0.0 {
                person.height = body.height * person.actor.scale;
            } else {
                // (R) Nothing to see of it: it marks a thing of the land, such as a large forge.
                person.reach = 3.0;
            }
        }
        person.body = body;
    }

    pub fn update(&mut self, dt: f32) {
        let done: Vec<Dressed> = self.done.try_iter().collect();
        for Dressed { whom, version, body } in done {
            match whom {
                Whom::Own if version != self.own.0 => {}
                Whom::Own => match body {
                    Ok(body) if body.visible() => {
                        self.own.1 = Some(body);
                        self.glow_own();
                    }
                    // The old body goes on when there is one.
                    _ if self.own.1.is_some() => {}
                    Ok(_) => self.fault = Some("The models of your character are missing.".into()),
                    Err(error) => self.fault = Some(format!("Your character: {error}")),
                },
                Whom::Sitter(number) => self.posed.push((number, body.ok().filter(Character::visible))),
                Whom::Person(guid) => self.dressed(guid, version, body.ok()),
            }
        }
        if let Some(actor) = self.own_look.take_if(|_| self.jobs.room()) {
            self.jobs.dress(Whom::Own, self.own.0, &actor, &crate::actor::PLAYER_SLOTS);
        }
        for (guid, person) in self.people.iter_mut().filter(|(_, person)| person.undressed) {
            if !self.jobs.room() {
                break;
            }
            self.jobs.dress(Whom::Person(*guid), person.version, &person.actor, &SLOTS);
            person.undressed = false;
        }
        let (jobs, asked) = (&self.jobs, &mut self.asked);
        let mut want = |rig: &Arc<Rig>, slot: &str| {
            let key = (Arc::as_ptr(rig) as usize, slot.to_owned());
            if !asked.contains(&key) && jobs.room() {
                asked.push(key);
                jobs.send(Job::Clip(rig.clone(), slot.into()));
            }
        };
        let animations = &self.tables.animations;
        let sit = |body: &mut Character, ride: &Ride, want: &mut dyn FnMut(&Arc<Rig>, &str)| {
            body.advance(dt);
            let Some(slot) = animations.get(&ride.clip).filter(|slot| body.rig.has(slot)) else { return };
            if !body.play(slot, ride.playing == Playing::Once) {
                want(&body.rig, slot);
            } else if let Playing::Held(share) = ride.playing {
                body.hold(share);
            }
        };
        if let (Some(ride), Some(body)) = (&self.own_ride, &mut self.own.1) {
            sit(body, ride, &mut want);
        }
        for person in self.people.values_mut() {
            match (&person.ride, &mut person.body) {
                (Some(ride), Some(body)) => sit(body, ride, &mut want),
                (Some(_), None) => {}
                (None, _) => person.advance(dt, &mut want),
            }
            // Nobody sees them farther away.
            let near = person.feet.distance(self.effects.ears) < DRAW_REACH;
            for (row, seconds) in person.body.iter().filter(|_| near).flat_map(|body| body.due(dt)) {
                self.effects.play_row(row.clone(), On::Actor(person.actor.guid), seconds);
            }
        }
        if let Some(body) = &self.own.1 {
            [&self.motion.once, &self.motion.base].into_iter().flatten().for_each(|slot| want(&body.rig, slot));
        }
        // A rig that was dropped may come back at the same address.
        let bodies = || self.people.values().filter_map(|p| p.body.as_ref()).chain(&self.own.1);
        let used = |rig: usize| bodies().any(|b| Arc::as_ptr(&b.rig) as usize == rig);
        asked.retain(|(rig, _)| used(*rig));
    }

    /// Everyone near `ears`, and the player there, is heard doing what they do. Without `shown` another
    /// body sits on the ride in the player's place, and the hidden one takes no steps.
    pub fn make_sounds(&mut self, me: u64, ears: Vec3, shown: bool) {
        /// (R) A voice farther away is not worth asking about.
        const EARSHOT: f32 = 60.0;
        for (guid, person) in self.people.iter().filter(|(_, person)| person.feet.distance(ears) < EARSHOT) {
            match &person.body {
                Some(body) => self.sound.actor(*guid, person.feet, body),
                None => self.sound.locate(*guid, person.feet),
            }
        }
        match &self.own.1 {
            Some(body) if shown => self.sound.actor(me, ears, body),
            Some(body) => self.sound.thing(me, ears, &body.sounds),
            None => {}
        }
    }

    /// Pose everyone in view and return their models.
    pub fn draw<'a>(&'a self, gpu: &Gpu, eye: Vec3, frustum: &Frustum) -> Vec<&'a Skinned> {
        let mut pieces = Vec::new();
        for person in self.people.values() {
            let Some(body) = &person.body else { continue };
            let radius = (person.height * 0.75).max(1.0);
            let sphere = Sphere { center: person.feet + Vec3::Y * person.height * 0.5, radius };
            if sphere.center.distance(eye) < DRAW_REACH + radius && frustum.sees(&sphere) {
                body.place(gpu, person.place());
                pieces.extend(body.pieces());
            }
        }
        pieces
    }

    /// Move the effects along with everybody, and hear them. The player `guid` stands at `me`; `near`
    /// is what the loaded world holds.
    pub fn play_effects<'a>(&mut self, dt: f32, (guid, me): (u64, Mat4), near: impl Iterator<Item = &'a Standing>) {
        self.effects.stand(dt, me.w_axis.truncate(), near);
        for (row, seconds) in self.own.1.iter().flat_map(|body| body.due(dt)) {
            self.effects.play_row(row.clone(), On::Me, seconds);
        }
        let (people, own) = (&self.people, self.own.1.as_ref());
        self.effects.advance(dt, |on| match on {
            On::Actor(guid) => people.get(&guid).map(|p| match p.ride.and_then(|ride| ride.effects) {
                Some(ride) => (ride, None),
                None => (p.place(), p.body.as_ref()),
            }),
            On::Me => Some((me, own.filter(|_| self.own_ride.is_none_or(|ride| ride.effects.is_none())))),
            On::Place(at) => Some((Mat4::from_translation(at), None)),
        });
        for sound in std::mem::take(&mut self.effects.sounds) {
            if !sound.start {
                let ended = self.heard.extract_if(.., |(effect, _)| *effect == sound.effect);
                ended.for_each(|(_, heard)| self.sound.stop(heard));
                continue;
            }
            let at = match sound.on {
                On::Actor(guid) => At::Actor(guid),
                On::Me => At::Actor(guid),
                On::Place(at) => At::Point(at.to_array()),
            };
            self.heard.retain(|(_, heard)| self.sound.is_playing(*heard));
            self.heard.extend(self.sound.effect(sound.id as u32, at).map(|heard| (sound.effect, heard)));
        }
    }

    /// Look from the camera to everyone near, a few times a second.
    pub fn look<'g>(&mut self, dt: f32, eye: Vec3, grounds: impl Iterator<Item = &'g Ground> + Clone) {
        const AGAIN_S: f32 = 0.3;
        for person in self.people.values_mut() {
            person.look_again -= dt;
            if person.look_again > 0.0 {
                continue;
            }
            person.look_again = AGAIN_S;
            if person.resting && person.feet.distance(eye) < REST_REACH {
                person.resting = false;
                person.undressed = true;
            }
            let way = person.feet + Vec3::Y * person.height * 0.8 - eye;
            let reach = way.length();
            person.clear = reach < TAP_REACH && {
                // What the actor itself stands in, such as a stall, is not in the way.
                let reach = (reach - person.reach).max(0.0);
                ground::clear(grounds.clone(), eye, way.normalize_or_zero(), reach) >= reach - 0.01
            };
        }
    }

    /// Named actors in view, with the place of their names on screen in points, near to far.
    pub fn names(&self, view: &View, selected: Option<u64>) -> Vec<(Vec2, f32, &Person)> {
        let mut names: Vec<_> = self
            .people
            .values()
            .filter(|p| !p.actor.name.is_empty())
            .filter_map(|p| {
                let distance = p.feet.distance(view.eye);
                let chosen = selected == Some(p.actor.guid);
                (chosen || p.clear && distance < NAME_REACH).then_some(())?;
                Some((view.point(p.top())?, distance, p))
            })
            .collect();
        names.sort_by(|a, b| a.1.total_cmp(&b.1));
        names
    }

    /// Whose body is under a tap.
    pub fn pick(&self, view: &View, tap: Vec2) -> Option<u64> {
        /// Half a fingertip, in points.
        const FINGER: f32 = 22.0;
        // How far the finger is from what is seen of somebody, and how far that is from the eye.
        let touches = |p: &Person| {
            let parts = p.body.iter().flat_map(|body| body.rooms(p.place()));
            let part = |(place, room)| {
                let (seen, middle) = view.room(place, room)?;
                Some((seen.away(tap), middle.distance(view.eye)))
            };
            let nearest = parts.filter_map(part).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            // Nothing to see of it: a column where it stands.
            nearest.or_else(|| {
                let (feet, top) = (view.point(p.feet)?, view.point(p.top())?);
                let body = top - feet;
                let along = ((tap - feet).dot(body) / body.length_squared().max(1.0)).clamp(0.0, 1.0);
                let away = (feet + body * along).distance(tap) - body.length() * 0.25;
                Some((away.max(0.0), p.feet.distance(view.eye)))
            })
        };
        let named = |p: &&Person| p.clear && !(p.actor.name.is_empty() && !p.actor.interactable);
        let touched = self.people.values().filter(named);
        let touched = touched.filter_map(|p| touches(p).map(|(away, far)| (p.actor.guid, away, far)));
        meant(touched.filter(|(_, away, _)| *away < FINGER))
    }
}

/// Whom a finger means, of those it touches: who, how far from the finger in points (0 is on the body), and
/// how far from the eye. The one closest to the finger; of several under it, the one in front.
fn meant(touched: impl Iterator<Item = (u64, f32, f32)>) -> Option<u64> {
    /// (R) Points.
    const SAME: f32 = 1.0;
    let touched: Vec<_> = touched.collect();
    let closest = touched.iter().map(|(_, away, _)| *away).min_by(f32::total_cmp)?;
    let close = touched.iter().filter(|(_, away, _)| *away <= closest + SAME);
    close.min_by(|a, b| a.2.total_cmp(&b.2)).map(|(who, ..)| *who)
}

/// The camera, to find places of the world on the screen.
#[derive(Debug, Clone, Copy, Default)]
pub struct View {
    pub view_proj: Mat4,
    pub eye: Vec3,
    /// In points.
    pub size: Vec2,
}

impl View {
    pub fn point(&self, at: Vec3) -> Option<Vec2> {
        let clip = self.view_proj * at.extend(1.0);
        (clip.w > 0.1).then(|| (Vec2::new(clip.x, -clip.y) / clip.w * 0.5 + 0.5) * self.size)
    }

    /// The part of the screen that a room fills, and the middle of the room in the world.
    fn room(&self, place: Mat4, [low, high]: Room) -> Option<(Rect, Vec3)> {
        let corner = |i: u8| {
            let pick = |axis: usize| if i >> axis & 1 == 1 { high[axis] } else { low[axis] };
            self.point(place.transform_point3(Vec3::new(pick(0), pick(1), pick(2))))
        };
        let seen = (0..8).filter_map(corner).map(|at| Rect { min: at, max: at });
        let seen = seen.reduce(|a, b| Rect { min: a.min.min(b.min), max: a.max.max(b.max) })?;
        Some((seen, place.transform_point3((low + high) * 0.5)))
    }

    /// The way from the eye through a point of the screen, to find what a finger touches.
    pub fn ray(&self, at: Vec2) -> Vec3 {
        let flat = (at / self.size - 0.5) * Vec2::new(2.0, -2.0);
        // Reversed depth: 1 is the near plane.
        (self.view_proj.inverse().project_point3(flat.extend(1.0)) - self.eye).normalize_or_zero()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freerealms_net::Attachment;

    #[test]
    fn a_tap_means_the_body_under_the_finger_not_the_one_in_front() {
        let (aunt, book) = (1, 2);
        // The aunt stands nearer to the eye, the finger is beside her and on the book.
        assert_eq!(meant([(aunt, 5.0, 4.0), (book, 0.0, 7.0)].into_iter()), Some(book));
        // On both of them: the one that is seen.
        assert_eq!(meant([(book, 0.0, 7.0), (aunt, 0.0, 4.0)].into_iter()), Some(aunt));
        assert_eq!(meant(std::iter::empty()), None);
    }

    fn actor() -> Actor {
        Actor {
            guid: 7,
            kind: ActorKind::Player,
            name: "Willow Fern".into(),
            name_id: 0,
            model: 61,
            scale: 1.0,
            position: [0.0; 3],
            heading: FRAC_PI_2,
            texture: String::new(),
            tint: String::new(),
            tint_id: 0,
            attachments: vec![Attachment {
                model_name: "Pirate_<race>_f_head_hat.adr".into(),
                texture_alias: "plain".into(),
                tint_alias: "dyetint".into(),
                tint_id: 5,
                composite_effect_id: 0,
                slot: 1,
            }],
            head: "<race>_<gender>_head_a.adr".into(),
            hair: "<race>_<gender>_hair_long_<hairtype>.adr".into(),
            hair_color: 76,
            eye_color: 0,
            skin_tone: "skintone2".into(),
            face_paint: "none".into(),
            customization: String::new(),
            interactable: true,
            profile: 0,
        }
    }

    #[test]
    fn an_actor_becomes_files_with_their_colours() {
        let tables = Tables::parse(
            "#ID^FILE\n61^Fairy_F.adr^2^0^^2^0^fairy^1^0^0^0^0^1^0.2^1.9^0^\nbad^row\n",
            r#"<Tints><TintVal id="5" r="0.5" g="1.0" b="0"/><TintVal id="76" r="1" /></Tints>"#,
            r#"<AnimationSlot name="Loc_Stand" id="1" />"#,
        );
        let outfit = tables.outfit(&actor(), |_| Vec::new());
        let files: Vec<&str> = outfit.iter().map(|l| l.actor.as_str()).collect();
        assert_eq!(files, ["fairy_f.adr", "fairy_f_head_a.adr", "fairy_f_hair_long_hat.adr", "pirate_fairy_f_head_hat.adr"]);
        assert_eq!(outfit.iter().map(|l| l.color).collect::<Vec<_>>(), [None, None, Some([1.0, 0.0, 0.0]), Some([0.5, 1.0, 0.0])]);
        assert_eq!(tables.animations[&1], STAND);
        assert!(tables.outfit(&Actor { model: 9, ..actor() }, |_| Vec::new()).is_empty());
    }

    #[test]
    fn steps_are_glided_and_a_far_one_is_a_jump() {
        let mut person = Person::new(actor(), None);
        person.advance(0.2, &mut |_, _| {});
        person.elapsed = 0.2;
        person.step_to(Vec3::X, 0.0);
        person.advance(0.1, &mut |_, _| {});
        assert!((person.feet.x - 0.5).abs() < 1e-4, "{}", person.feet);
        person.step_to(Vec3::X * 100.0, 0.0);
        assert_eq!(person.feet.x, 100.0);
    }
}
