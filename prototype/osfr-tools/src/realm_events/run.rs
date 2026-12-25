//! The running events: slots, places, the four goals and who helped. One tick takes the players
//! as they stand and answers with what the gateway must do. Nothing here is saved: a restart
//! forgets the run and all its actors, and the slot opens again if there is time left.
use super::*;
use crate::power_ups::Rng;

/// One loaded character. `at` is set in the public open world only.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub guid: u64,
    pub account: u64,
    /// The club (guild) guid, 0 for none.
    pub club: u64,
    pub level: u32,
    pub at: Option<[f32; 3]>,
    /// On a home lot or at a party.
    pub lot: bool,
}

/// What the gateway saw since the last tick.
pub struct Moment<'a> {
    pub now_ms: u64,
    /// The realm's wall clock.
    pub unix_ms: u64,
    pub people: &'a [Person],
    pub deeds: &'a [(u64, Done)],
    /// Who made another noise than an emote: chat, music.
    pub noise: &'a [u64],
    /// Hits on a foe that only minds noise: the foe, then the player.
    pub struck: &'a [(u64, u64)],
    /// Event enemies that fell and everyone credited.
    pub fallen: &'a [(u64, BTreeSet<u64>)],
    /// Who hurt each standing event enemy lately.
    pub hitters: BTreeMap<u64, Vec<u64>>,
    pub seasons: &'a BTreeSet<String>,
}

impl Moment<'_> {
    fn person(&self, guid: u64) -> Option<&Person> {
        self.people.iter().find(|p| p.guid == guid)
    }
}

/// What the gateway carries out. `key` names an actor group; `index` an actor in it.
#[derive(Clone, Debug)]
pub enum Act {
    /// One line: `loud` on the screen and in chat, else in chat only.
    Tell { to: Vec<u64>, text: String, loud: bool },
    Show { key: String, props: Vec<Prop>, music_area: i32, poof: i32 },
    Hide { key: String },
    Effect { key: String, index: usize, effect: i32 },
    Animate { key: String, index: usize, animation: i32 },
    Speak { key: String, index: usize, name: String, text: String },
    /// Put a hidden event enemy up, fresh, for these players.
    Stage { guid: u64, level: u32, hit_level: u32, health: f32, hit: f32 },
    /// A standing enemy's health for more players; its wounds stay.
    Grow { guid: u64, health: f32 },
    /// Noise beside it: this share of its own one-player health.
    Startle { guid: u64, share: f32, who: u64 },
    Clear { guid: u64 },
}

/// An event that ended: everyone who helped, by account.
#[derive(Clone, Debug)]
pub struct Finished {
    pub event: String,
    /// The same for every try of one slot, so one slot pays once.
    pub id: String,
    pub slot: Option<(String, u64)>,
    pub won: bool,
    /// The minute it began, on the clock of `Moment::unix_ms`.
    pub began: u64,
    pub helpers: BTreeMap<u64, Person>,
}

#[derive(Default)]
pub struct Out {
    pub acts: Vec<Act>,
    pub deeds: Vec<(Person, Done)>,
    pub finished: Vec<Finished>,
}

impl Out {
    fn tell(&mut self, to: Vec<u64>, text: String, loud: bool) {
        if !to.is_empty() && !text.is_empty() {
            self.acts.push(Act::Tell { to, text, loud });
        }
    }
}

#[derive(Debug)]
struct Run {
    event: usize,
    place: usize,
    id: String,
    slot: Option<(String, u64)>,
    began: u64,
    ends_ms: u64,
    /// Who helped, by account. The goal grows with them and with nobody else, so who only stands
    /// by makes nothing harder.
    helpers: BTreeMap<u64, Person>,
    done: u32,
    /// Quarters of the goal already announced.
    quarter: u32,
    told: BTreeSet<u64>,
    empty_since: Option<u64>,
    next_effect: u64,
    /// When each player's noise last scared a foe.
    cheered: BTreeMap<u64, u64>,
    /// When each player was last told that only noise helps.
    hinted: BTreeMap<u64, u64>,
    stage: Stage,
}

#[derive(Debug)]
enum Stage {
    Waves { wave: usize, next_ms: Option<u64>, standing: BTreeMap<u64, usize> },
    Collect { live: BTreeMap<usize, String>, again: Vec<u64>, serial: u32 },
    Sneak { mood: usize, until: u64, marks: BTreeMap<u64, [f32; 3]>, carrying: BTreeSet<u64>, seen: BTreeSet<u64> },
    /// `answered`: who scored since the last call.
    Leader { call: Option<usize>, until: u64, next: u64, answered: BTreeSet<u64> },
}

#[derive(Debug)]
pub struct Runs {
    live: BTreeMap<String, Run>,
    rng: Rng,
    /// The warnings already given: rotation, slot, seconds before.
    warned: BTreeSet<(String, u64, u32)>,
    /// The slots that had their one chance to open, whatever came of it.
    tried: BTreeSet<(String, u64)>,
}

impl Runs {
    pub fn new(seed: u64) -> Self {
        Self { live: BTreeMap::new(), rng: Rng::seeded(seed), warned: BTreeSet::new(), tried: BTreeSet::new() }
    }

    pub fn is_live(&self, event: &str) -> bool {
        self.live.contains_key(event)
    }

    /// "The Great Sock Raid at Briarwood Meadow", for the board.
    pub fn titles(&self, content: &Content) -> Vec<String> {
        (self.live.values())
            .map(|run| {
                let event = &content.events[run.event];
                format!("{} at {}", event.title, event.places[run.place].name)
            })
            .collect()
    }

    /// The title of what runs within reach of `event`'s place: their circles touch.
    pub fn beside<'a>(&self, content: &'a Content, event: &Event, place: usize) -> Option<&'a str> {
        let spot = event.places.get(place)?;
        self.live.values().find_map(|run| {
            let other = &content.events[run.event];
            let theirs = run.place(other);
            (flat(theirs.position, spot.position) <= theirs.radius + spot.radius).then_some(other.title.as_str())
        })
    }

    /// The same, when it leaves `event` no place at all.
    pub fn crowded_out<'a>(&self, content: &'a Content, event: &Event) -> Option<&'a str> {
        (0..event.places.len()).map(|place| self.beside(content, event, place)).collect::<Option<Vec<_>>>()?.pop()
    }

    /// A player's click on the bell at `place`. A restart in the middle forgets the run and not
    /// the ring, so nobody waits an hour for an event they never finished.
    pub fn ring(&mut self, content: &Content, key: &str, place: usize, m: &Moment, out: &mut Out) -> bool {
        content.event(key).is_some_and(|event| {
            let slot = (event.bell_slot(), m.unix_ms / 60_000);
            self.open_at(content, key, Some(slot), Some(place), m, out)
        })
    }

    /// A host's button, or a slot. False while it runs already, or another runs within reach.
    pub fn open(&mut self, content: &Content, key: &str, slot: Option<(String, u64)>, m: &Moment, out: &mut Out) -> bool {
        self.open_at(content, key, slot, None, m, out)
    }

    fn open_at(
        &mut self, content: &Content, key: &str, slot: Option<(String, u64)>, place: Option<usize>, m: &Moment, out: &mut Out,
    ) -> bool {
        let Some(index) = content.events.iter().position(|event| event.key == key) else {
            return false;
        };
        if self.is_live(key) {
            return false;
        }
        let event = &content.events[index];
        let turn = match &slot {
            Some((_, number)) => *number / content.events.len().max(1) as u64,
            None => self.rng.next_u64(),
        };
        let first = place.unwrap_or((turn % event.places.len() as u64) as usize);
        // A host names no place, so any free one will do.
        let tries = if slot.is_none() { event.places.len() } else { 1 };
        let mut places = (0..tries).map(|i| (first + i) % event.places.len());
        let Some(place) = places.find(|place| self.beside(content, event, *place).is_none()) else {
            return false;
        };
        let id = match &slot {
            Some((rotation, number)) => format!("{key}/{rotation}/{number}"),
            None => format!("{key}/host/{}", m.unix_ms),
        };
        let mut run = Run {
            event: index,
            place,
            id,
            slot,
            began: m.unix_ms / 60_000,
            ends_ms: m.now_ms + u64::from(event.length_s) * 1000,
            helpers: BTreeMap::new(),
            done: 0,
            quarter: 0,
            told: BTreeSet::new(),
            empty_since: None,
            next_effect: 0,
            cheered: BTreeMap::new(),
            hinted: BTreeMap::new(),
            stage: Stage::fresh(event, m.now_ms),
        };
        run.dress(event, out);
        self.live.insert(key.to_owned(), run);
        true
    }

    /// A host ends an event early: nobody is paid, nothing stays, and its slot does not start
    /// it again (`tried`).
    pub fn close(&mut self, content: &Content, key: &str, out: &mut Out) -> bool {
        let Some(run) = self.live.remove(key) else {
            return false;
        };
        run.undress(&content.events[run.event], out);
        true
    }

    /// `closed`: the last slot of each rotation that ended (the ledger remembers it).
    pub fn tick(&mut self, content: &Content, closed: &BTreeMap<String, u64>, m: &Moment) -> Out {
        let mut out = Out::default();
        self.slots(content, closed, m, &mut out);
        let mut ended = Vec::new();
        for (key, run) in &mut self.live {
            let event = &content.events[run.event];
            run.tick(event, m, &mut self.rng, &mut out);
            let won = run.done >= run.target(event);
            if won || m.now_ms >= run.ends_ms {
                ended.push((key.clone(), won));
            }
        }
        for (key, won) in ended {
            let Some(run) = self.live.remove(&key) else { continue };
            let event = &content.events[run.event];
            run.undress(event, &mut out);
            let line = if won { &event.text.win } else { &event.text.lose };
            // Only those it concerns: a quiet end when nobody came.
            let here: BTreeSet<u64> = run.here(event, m).map(|p| p.guid).collect();
            let to = m.people.iter().filter(|p| here.contains(&p.guid) || run.helpers.contains_key(&p.account));
            run.say(to, run.line(event, line), &mut out);
            if won {
                for person in run.helpers.values() {
                    let done = Done { token: key.clone(), ..Done::new(Deed::Event, 0, 1) };
                    out.deeds.push((person.clone(), done));
                }
            }
            out.finished.push(Finished { event: key, id: run.id, slot: run.slot, won, began: run.began, helpers: run.helpers });
        }
        out
    }

    /// Open the slot each rotation is in while the event still has time; warn before one. A slot
    /// has one chance: if its event cannot start then, it waits for its next turn.
    fn slots(&mut self, content: &Content, closed: &BTreeMap<String, u64>, m: &Moment, out: &mut Out) {
        for rotation in &content.rotations {
            let length = u64::from(rotation.every_minutes) * 60_000;
            let shifted = m.unix_ms.saturating_sub(u64::from(rotation.offset_minutes) * 60_000);
            let (slot, into) = (shifted / length, shifted % length);
            if let Some(event) = pick(content, rotation, slot, m.seasons)
                && closed.get(&rotation.key).is_none_or(|last| *last < slot)
                && into < u64::from(event.length_s) * 1000
                && self.tried.insert((rotation.key.clone(), slot))
            {
                self.open(content, &event.key, Some((rotation.key.clone(), slot)), m, out);
            }
            let left = length - into;
            let Some(event) = pick(content, rotation, slot + 1, m.seasons) else { continue };
            for &before in &event.soon_s {
                let due = left <= u64::from(before) * 1000 && left + 5000 > u64::from(before) * 1000;
                if due && self.warned.insert((rotation.key.clone(), slot, before)) {
                    let turn = (slot + 1) / content.events.len().max(1) as u64;
                    let place = &event.places[(turn % event.places.len() as u64) as usize].name;
                    let minutes = before.div_ceil(60);
                    let text = fill(&event.text.soon, &[("place", place), ("minutes", &minutes)]);
                    out.tell(m.people.iter().map(|p| p.guid).collect(), text, false);
                }
            }
            self.warned.retain(|(key, old, _)| *key != rotation.key || *old >= slot);
            self.tried.retain(|(key, old)| *key != rotation.key || *old >= slot);
        }
    }
}

/// The event of `slot`: the next of the list whose season runs.
fn pick<'a>(content: &'a Content, rotation: &Rotation, slot: u64, seasons: &BTreeSet<String>) -> Option<&'a Event> {
    let count = rotation.events.len();
    (0..count)
        .filter_map(|i| content.event(&rotation.events[(slot as usize).wrapping_add(i) % count]))
        .find(|event| event.season.as_ref().is_none_or(|key| seasons.contains(key)))
}

fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

impl Stage {
    fn fresh(event: &Event, now_ms: u64) -> Self {
        match &event.goal {
            EventGoal::Waves(_) => Self::Waves { wave: 0, next_ms: Some(now_ms), standing: BTreeMap::new() },
            EventGoal::Collect(_) => Self::Collect { live: BTreeMap::new(), again: Vec::new(), serial: 0 },
            EventGoal::Sneak(_) => Self::Sneak {
                mood: 2,
                until: now_ms,
                marks: BTreeMap::new(),
                carrying: BTreeSet::new(),
                seen: BTreeSet::new(),
            },
            EventGoal::Leader(_) => Self::Leader { call: None, until: 0, next: now_ms + 5000, answered: BTreeSet::new() },
        }
    }
}

impl Run {
    fn place<'a>(&self, event: &'a Event) -> &'a Place {
        &event.places[self.place]
    }

    fn here<'a>(&self, event: &'a Event, m: &'a Moment) -> impl Iterator<Item = &'a Person> + use<'a> {
        let place = self.place(event);
        let lots = matches!(&event.goal, EventGoal::Leader(l) if l.lots);
        m.people.iter().filter(move |p| {
            p.at.is_some_and(|at| flat(at, place.position) <= place.radius) || lots && p.lot
        })
    }

    fn scene(&self, event: &Event) -> String {
        format!("{STAGE_PREFIX}{}", event.key)
    }

    /// The standing scenery: the place's own actors, then the goal's leading one.
    fn dress(&mut self, event: &Event, out: &mut Out) {
        let place = self.place(event);
        let mut props = Vec::new();
        let lead = match &event.goal {
            EventGoal::Sneak(sneak) => Some(&sneak.watcher),
            EventGoal::Leader(leader) => Some(&leader.leader),
            _ => None,
        };
        // Index 0 is the one who speaks and moves.
        props.extend(lead.map(|prop| Prop { position: place.position, ..prop.clone() }));
        props.extend(place.props.iter().cloned());
        let music_area = event.show.as_ref().map_or(0, |show| show.music_area);
        if !props.is_empty() {
            out.acts.push(Act::Show { key: self.scene(event), props, music_area, poof: 0 });
        }
    }

    fn undress(&self, event: &Event, out: &mut Out) {
        out.acts.push(Act::Hide { key: self.scene(event) });
        self.clear_stage(out);
    }

    fn clear_stage(&self, out: &mut Out) {
        match &self.stage {
            Stage::Waves { standing, .. } => out.acts.extend(standing.keys().map(|guid| Act::Clear { guid: *guid })),
            Stage::Collect { live, .. } => {
                out.acts.extend(live.values().map(|key| Act::Hide { key: key.clone() }))
            }
            _ => {}
        }
    }

    /// What wins it. A `waves` event counts bodies: its target is every wave cleared.
    fn target(&self, event: &Event) -> u32 {
        match &event.goal {
            EventGoal::Waves(waves) => waves.waves.len() as u32,
            EventGoal::Collect(c) => grown(c.target, c.target_per_player, self.crowd()),
            EventGoal::Sneak(s) => grown(s.target, s.target_per_player, self.crowd()),
            EventGoal::Leader(l) => grown(l.target, l.target_per_player, self.crowd()),
        }
    }

    fn line(&self, event: &Event, text: &str) -> String {
        let minutes = event.length_s.div_ceil(60);
        fill(text, &[
            ("place", &self.place(event).name),
            ("done", &self.done.min(self.target(event))),
            ("target", &self.target(event)),
            ("helpers", &self.helpers.len()),
            ("minutes", &minutes),
        ])
    }

    /// True for the player's first help in this run.
    fn helped(&mut self, person: &Person) -> bool {
        self.helpers.insert(person.account, person.clone()).is_none()
    }

    /// The players the goal is made for.
    fn crowd(&self) -> usize {
        self.helpers.len().max(1)
    }

    /// One line to `to`: on the screen of who helped and is out in the world, else in chat only.
    fn say<'a>(&self, to: impl Iterator<Item = &'a Person>, text: String, out: &mut Out) {
        let (loud, quiet): (Vec<&Person>, Vec<&Person>) =
            to.partition(|p| p.at.is_some() && !p.lot && self.helpers.contains_key(&p.account));
        for (to, loud) in [(loud, true), (quiet, false)] {
            out.tell(to.iter().map(|p| p.guid).collect(), text.clone(), loud);
        }
    }

    fn tick(&mut self, event: &Event, m: &Moment, rng: &mut Rng, out: &mut Out) {
        // The call to come, once for each player who is in the world while it runs.
        let news = m.people.iter().filter(|p| self.told.insert(p.guid));
        out.tell(news.map(|p| p.guid).collect(), self.line(event, &event.text.start), false);
        // Once someone helped, only a helper keeps it going.
        let kept = self.here(event, m).any(|p| match self.helpers.is_empty() {
            true => !p.lot,
            false => self.helpers.contains_key(&p.account),
        });
        if kept || self.untouched() {
            self.empty_since = None;
        } else if m.now_ms.saturating_sub(*self.empty_since.get_or_insert(m.now_ms)) >= u64::from(event.empty_s) * 1000 {
            self.start_over(event, m.now_ms, out);
        }
        if let Some(show) = &event.show
            && !show.effects.is_empty()
            && m.now_ms >= self.next_effect
        {
            self.next_effect = m.now_ms + show.every_ms;
            let index = (rng.next_u64() % self.place(event).props.len().max(1) as u64) as usize;
            let effect = show.effects[(rng.next_u64() % show.effects.len() as u64) as usize];
            // The leading actor, when there is one, stands before the place's own.
            let index = index + usize::from(matches!(event.goal, EventGoal::Sneak(_) | EventGoal::Leader(_)));
            out.acts.push(Act::Effect { key: self.scene(event), index, effect });
        }
        match &event.goal {
            EventGoal::Waves(waves) => self.fight(event, waves, m, out),
            EventGoal::Collect(collect) => self.collect(event, collect, m, rng, out),
            EventGoal::Sneak(sneak) => self.sneak(event, sneak, m, rng, out),
            EventGoal::Leader(leader) => self.lead(event, leader, m, rng, out),
        }
        let target = self.target(event);
        let quarter = self.done.saturating_mul(4) / target.max(1);
        if quarter > self.quarter && self.done < target {
            // On a lot only the half: they asked for no event.
            let half = quarter >= 2 && self.quarter < 2;
            let to = self.here(event, m).filter(|p| !p.lot || half).map(|p| p.guid).collect();
            out.tell(to, self.line(event, &event.text.progress), false);
        }
        self.quarter = self.quarter.max(quarter);
    }

    fn untouched(&self) -> bool {
        let staged = matches!(&self.stage, Stage::Waves { wave, standing, .. } if *wave > 0 || !standing.is_empty());
        self.helpers.is_empty() && self.done == 0 && !staged
    }

    /// Everyone left: the next to come find it as it began. What they did stays on their boards.
    fn start_over(&mut self, event: &Event, now_ms: u64, out: &mut Out) {
        self.clear_stage(out);
        self.stage = Stage::fresh(event, now_ms);
        (self.done, self.quarter, self.empty_since) = (0, 0, None);
        self.helpers.clear();
    }

    fn fight(&mut self, event: &Event, waves: &Waves, m: &Moment, out: &mut Out) {
        let here: Vec<Person> = self.here(event, m).cloned().collect();
        let (crowd_before, mut fell) = (self.crowd(), Vec::new());
        let helping: Vec<&Person> = here.iter().filter(|p| self.helpers.contains_key(&p.account)).collect();
        let mut helpers = Vec::new();
        let Stage::Waves { wave, next_ms, standing } = &mut self.stage else { return };
        for (guid, who) in m.fallen {
            if standing.remove(guid).is_some() {
                helpers.extend(who.iter().copied());
                fell.push(*guid);
            }
        }
        for guid in standing.keys() {
            helpers.extend(m.hitters.get(guid).into_iter().flatten().copied());
        }
        let emotes = m.deeds.iter().filter(|(_, done)| done.deed == Deed::Emote).map(|(who, _)| who);
        for who in emotes.chain(m.noise) {
            let ready = self.cheered.get(who).is_none_or(|last| m.now_ms.saturating_sub(*last) >= CHEER_MS);
            if !ready || !here.iter().any(|p| p.guid == *who) {
                continue;
            }
            let Some(now) = waves.waves.get(*wave) else { continue };
            let scared = standing.iter().map(|(guid, foe)| (*guid, now.enemies[*foe].cheer)).find(|(_, cheer)| *cheer > 0.0);
            if let Some((guid, share)) = scared {
                self.cheered.insert(*who, m.now_ms);
                helpers.push(*who);
                out.acts.push(Act::Startle { guid, share, who: *who });
            }
        }
        for (guid, who) in m.struck {
            let foe = standing.get(guid).and_then(|foe| waves.waves.get(*wave)?.enemies.get(*foe));
            if let Some(hint) = foe.and_then(|foe| foe.only_noise.clone())
                && self.hinted.get(who).is_none_or(|last| m.now_ms.saturating_sub(*last) >= HINT_MS)
            {
                self.hinted.insert(*who, m.now_ms);
                out.tell(vec![*who], hint, true);
            }
        }
        out.acts.extend(fell.into_iter().map(|guid| Act::Clear { guid }));
        let cleared = next_ms.is_none() && standing.is_empty();
        if cleared {
            *wave += 1;
            *next_ms = Some(m.now_ms + u64::from(waves.rest_s) * 1000);
        }
        // The next wave waits for someone to meet it.
        let due = next_ms.is_some_and(|at| m.now_ms >= at) && !here.is_empty();
        let number = *wave;
        if due && let Some(next) = waves.waves.get(number) {
            *next_ms = None;
            // As strong as those who fight it; before anyone has, as those who came. Its hits are
            // always for the weakest near it.
            let fighters = if helping.is_empty() { here.iter().collect() } else { helping };
            let level = fighters.iter().map(|p| p.level.max(1)).sum::<u32>() / fighters.len() as u32;
            let hit_level = here.iter().map(|p| p.level.max(1)).min().unwrap_or(1);
            let mut counts: BTreeMap<usize, u32> = BTreeMap::new();
            for body in event.bodies().into_iter().filter(|b| b.place == self.place && b.wave == number) {
                let shown = counts.entry(body.foe).or_default();
                if *shown < body.row.count_for(crowd_before) {
                    *shown += 1;
                    standing.insert(body.guid, body.foe);
                    out.acts.push(Act::Stage {
                        guid: body.guid,
                        level,
                        hit_level,
                        health: body.row.health_for(crowd_before),
                        hit: body.row.hit,
                    });
                }
            }
            self.say(here.iter(), self.line(event, &next.say), out);
        }
        if cleared {
            self.done = number as u32;
        }
        for guid in helpers {
            if let Some(person) = m.person(guid) {
                self.helped(person);
            }
        }
        // More hands, more health: only for kinds that say so, and only upward.
        if self.crowd() > crowd_before
            && let Stage::Waves { wave, standing, .. } = &self.stage
            && let Some(now) = waves.waves.get(*wave)
        {
            for (guid, foe) in standing.iter().filter(|(_, foe)| now.enemies[**foe].health_per_player > 0.0) {
                out.acts.push(Act::Grow { guid: *guid, health: now.enemies[*foe].health_for(self.crowd()) });
            }
        }
    }

    fn collect(&mut self, event: &Event, c: &Collect, m: &Moment, rng: &mut Rng, out: &mut Out) {
        let place = self.place(event);
        let want = grown(c.live, c.live_per_player, self.crowd()).min(place.spots.len() as u32) as usize;
        let mut picked = Vec::new();
        let Stage::Collect { live, again, serial } = &mut self.stage else { return };
        live.retain(|spot, key| {
            let finder = m.people.iter().find(|p| {
                p.at.is_some_and(|at| flat(at, place.spots[*spot]) <= c.reach_m && (at[1] - place.spots[*spot][1]).abs() <= 6.0)
            });
            let Some(finder) = finder else { return true };
            out.acts.push(Act::Hide { key: key.clone() });
            again.push(m.now_ms + u64::from(c.again_s) * 1000);
            picked.push(finder.clone());
            false
        });
        again.retain(|at| m.now_ms < *at);
        while live.len() + again.len() < want {
            let free: Vec<usize> = (0..place.spots.len()).filter(|i| !live.contains_key(i)).collect();
            let Some(&spot) = free.get((rng.next_u64() % free.len().max(1) as u64) as usize) else { break };
            let look = &c.looks[(rng.next_u64() % c.looks.len() as u64) as usize];
            *serial += 1;
            let key = format!("{STAGE_PREFIX}{}/{serial}", event.key);
            let heading = (rng.next_f64() * std::f64::consts::TAU) as f32;
            let prop = Prop { position: place.spots[spot], heading, ..look.clone() };
            out.acts.push(Act::Show { key: key.clone(), props: vec![prop], music_area: 0, poof: c.effect });
            live.insert(spot, key);
        }
        for finder in picked {
            self.done += 1;
            self.helped(&finder);
            out.deeds.push((finder, Done { token: c.token.clone(), ..Done::new(Deed::Pickup, 0, 1) }));
        }
    }

    fn sneak(&mut self, event: &Event, s: &Sneak, m: &Moment, rng: &mut Rng, out: &mut Out) {
        let (centre, scene) = (self.place(event).position, self.scene(event));
        let here: Vec<Person> = self.here(event, m).cloned().collect();
        let mut home = Vec::new();
        let Stage::Sneak { mood, until, marks, carrying, seen } = &mut self.stage else { return };
        if m.now_ms >= *until {
            *mood = (*mood + 1) % 3;
            let (look, lasts) = match *mood {
                0 => {
                    let [low, high] = s.asleep_ms;
                    (&s.asleep, low + rng.next_u64() % (high - low + 1))
                }
                1 => (&s.stir, s.stir_ms),
                _ => (&s.awake, s.awake_ms),
            };
            *until = m.now_ms + lasts;
            marks.clear();
            out.acts.push(Act::Animate { key: scene.clone(), index: 0, animation: look.animation });
            let say = look.say[(rng.next_u64() % look.say.len() as u64) as usize].clone();
            out.acts.push(Act::Speak { key: scene, index: 0, name: s.watcher.name.clone(), text: say });
        }
        for person in &here {
            let Some(at) = person.at else { continue };
            let guid = person.guid;
            let away = flat(at, centre);
            if away >= s.home_m {
                seen.remove(&guid);
                if carrying.remove(&guid) {
                    home.push(person.clone());
                }
                continue;
            }
            // The first look is where they stood when he opened his eyes.
            if *mood == 2 {
                let mark = *marks.entry(guid).or_insert(at);
                if flat(mark, at) > s.move_m && seen.insert(guid) {
                    carrying.remove(&guid);
                    out.tell(vec![guid], s.seen.clone(), true);
                }
            } else if away <= s.reach_m && !seen.contains(&guid) && carrying.insert(guid) {
                out.tell(vec![guid], s.got.clone(), true);
            }
        }
        carrying.retain(|guid| here.iter().any(|p| p.guid == *guid));
        for person in home {
            self.done += 1;
            out.tell(vec![person.guid], s.home.clone(), true);
            self.helped(&person);
            out.deeds.push((person, Done { token: s.token.clone(), ..Done::new(Deed::Pickup, 0, 1) }));
        }
    }

    fn lead(&mut self, event: &Event, l: &Leader, m: &Moment, rng: &mut Rng, out: &mut Out) {
        let here: Vec<Person> = self.here(event, m).cloned().collect();
        let scene = self.scene(event);
        let mut right = Vec::new();
        let mut called = None;
        let Stage::Leader { call, until, next, answered } = &mut self.stage else { return };
        for (guid, done) in m.deeds.iter().filter(|(_, done)| done.deed == Deed::Emote) {
            let Some(person) = here.iter().find(|p| p.guid == *guid) else { continue };
            // The calls are not heard on a lot, so there each of the leader's emotes will do.
            let fits = |(index, one): (usize, &Call)| {
                (person.lot || *call == Some(index)) && one.phrase_ids.contains(&done.id)
            };
            if l.calls.iter().enumerate().any(fits) && answered.insert(*guid) {
                right.push(person.clone());
            }
        }
        if m.now_ms >= *until {
            *call = None;
        }
        if m.now_ms >= *next && !here.is_empty() {
            let pick = (rng.next_u64() % l.calls.len() as u64) as usize;
            (*call, *next) = (Some(pick), m.now_ms + u64::from(l.every_s) * 1000);
            *until = m.now_ms + u64::from(l.answer_s) * 1000;
            answered.clear();
            if l.calls[pick].animation > 0 {
                out.acts.push(Act::Animate { key: scene.clone(), index: 0, animation: l.calls[pick].animation });
            }
            called = Some(l.calls[pick].say.clone());
        }
        if let Some(text) = called {
            out.acts.push(Act::Speak { key: scene, index: 0, name: l.leader.name.clone(), text: text.clone() });
            self.say(here.iter().filter(|p| !p.lot), text, out);
        }
        for person in right {
            self.done += 1;
            if self.helped(&person) || !person.lot {
                out.tell(vec![person.guid], l.well_done.clone(), false);
            }
        }
    }
}
