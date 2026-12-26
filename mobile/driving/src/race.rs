//! One kart race as the player lives it: from the grid to the results. It drives the player's kart,
//! says so to the server, and keeps what the server says about everybody else.
use crate::{
    car::{Car, Controls, Event, Pose},
    gates::Gates,
    rival::Rival,
    spec::Spec,
    world::World,
};
use freerealms_net::wire::{
    kart::{self, Encounter, Item, Message, Standing},
    portal,
};
use glam::Vec3;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
};

/// The server takes the player's place as often as it tells the others' (`pose_interval_ms`).
pub(crate) const TELL: f32 = 0.05;
/// (R) Seconds until a request that got no answer goes out again.
const AGAIN: f32 = 1.0;
/// (R) How close to a box the kart must come; the server allows 3 m.
const BOX_REACH: f32 = 2.6;
/// (R) Seconds that who gave up waits for the race's number.
const PATIENCE: f32 = 3.0;
/// The server keeps three items for a player (`ITEM_QUEUE_CAP`).
pub const MOST_ITEMS: usize = 3;
/// (R) Metres within which an explosion throws a kart.
const BLAST: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// The karts are not on the grid yet.
    Joining,
    /// Waits for the player's start.
    Grid,
    Countdown,
    Racing,
    /// Over the line; the kart rolls out while the standings settle.
    Finished,
    /// The results are final.
    Done,
}

/// What happened, for sounds, shaking and messages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    Count(u32),
    Got(Item),
    Used(Item),
    Struck,
    /// A shot or a mine went off.
    Blast { mine: bool, at: Vec3 },
    Car(Event),
    Lap(u32),
    /// The player gave up, but the race never got its number: they are asked for in another way, and may
    /// drive on or give up again meanwhile.
    NotOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Box,
    Missile,
    Mine,
    Explosion,
}

pub struct Race {
    me: u64,
    encounter: Option<Encounter>,
    pub stage: Stage,
    /// Which of the client's maps shows this track.
    pub map: u32,
    pub car: Option<Car>,
    /// By slot, which is how the poses name them.
    pub rivals: BTreeMap<u8, Rival>,
    pub standings: HashMap<u64, Standing>,
    /// Oldest first; that one is used next.
    pub items: VecDeque<Item>,
    pub shield: bool,
    /// Boxes, shots and blasts, with their places.
    pub things: HashMap<(Thing, u32), Vec3>,
    pub news: Vec<News>,
    /// Seconds since the start.
    pub time: f32,
    joined: bool,
    started: bool,
    /// The player gave up before the server had named the race, so many seconds ago; it is told as soon as
    /// it has.
    leaving: Option<f32>,
    clock: f32,
    told: f32,
    asked: f32,
    box_asked: f32,
    gates: Gates,
    /// Checkpoints claimed.
    pub claims: u32,
    car_events: Vec<Event>,
}

impl Race {
    pub fn new(me: u64) -> Self {
        Self {
            me,
            encounter: None,
            stage: Stage::Joining,
            map: 0,
            car: None,
            rivals: BTreeMap::new(),
            standings: HashMap::new(),
            items: VecDeque::new(),
            shield: false,
            things: HashMap::new(),
            news: Vec::new(),
            time: 0.0,
            joined: false,
            started: false,
            leaving: None,
            clock: 0.0,
            told: 0.0,
            asked: AGAIN,
            box_asked: 0.0,
            gates: Gates::default(),
            claims: 0,
            car_events: Vec::new(),
        }
    }

    pub fn encounter(&self) -> Option<Encounter> {
        self.encounter
    }

    pub fn own_standing(&self) -> Standing {
        self.standings.get(&self.me).copied().unwrap_or_default()
    }

    /// Everybody, the leader first.
    pub fn board(&self) -> Vec<Standing> {
        let mut board: Vec<_> = self.standings.values().copied().collect();
        board.sort_by_key(|row| (row.place, row.guid));
        board
    }

    /// Take in a packet of family 33 or `kart::ENTERED`.
    pub fn hear(&mut self, packet: &[u8]) {
        if let Some(encounter) = kart::entered(packet) {
            self.encounter = Some(encounter);
        }
        let Some(message) = kart::message(packet) else { return };
        match message {
            Message::Kart(body) => self.meet(body),
            Message::Config { map } => self.map = map,
            Message::State(kart::FINISHED) => self.stage = self.stage.max(Stage::Finished),
            Message::State(kart::DONE) => self.stage = Stage::Done,
            Message::State(_) => {}
            Message::Countdown(count) => {
                self.news.push(News::Count(count));
                self.stage = self.stage.max(if count == 0 { Stage::Racing } else { Stage::Countdown });
            }
            Message::Pose { slot, pose } => {
                if let Some(rival) = self.rivals.get_mut(&slot) {
                    rival.hear(&placed(&pose), pose.velocity.into(), pose.boosting);
                }
            }
            Message::Standing(row) => {
                // The board of a server that lies must not grow for ever.
                if self.standings.len() >= 16 && !self.standings.contains_key(&row.guid) {
                    return;
                }
                let before = self.standings.insert(row.guid, row).map_or(0, |old| old.laps_done);
                if row.guid == self.me {
                    if row.laps_done > before {
                        self.news.push(News::Lap(row.laps_done));
                    }
                    self.gates.lap(row.laps_done);
                    if let Some(car) = &mut self.car {
                        car.set_behind(row.behind_leader);
                    }
                }
            }
            Message::Box { id, position } => self.put(Thing::Box, id, position),
            Message::Missile { id, position } => self.put(Thing::Missile, id, position),
            Message::Mine { id, position } => self.put(Thing::Mine, id, position),
            Message::Explosion { id, owner, position } => {
                let at = Vec3::from(position);
                // (R) The packet does not say what went off.
                let mine = self.things.iter().any(|((thing, _), place)| *thing == Thing::Mine && place.distance(at) < 3.0);
                self.put(Thing::Explosion, id, position);
                self.news.push(News::Blast { mine, at });
                self.blast(owner, at);
            }
            Message::BoxGone(id) => drop(self.things.remove(&(Thing::Box, id))),
            Message::WeaponGone(id) => {
                // Missiles, mines and blasts count together.
                self.things.retain(|(thing, one), _| *thing == Thing::Box || *one != id);
            }
            Message::Got(item) => self.got(item),
            Message::MeterTaken => {
                self.got(Item::Boost);
                if let Some(car) = &mut self.car {
                    car.empty_meter();
                }
            }
            Message::Used(item) => {
                self.items.pop_front();
                self.news.push(News::Used(item));
                match (item, &mut self.car) {
                    (Item::Boost, Some(car)) => car.boost(),
                    (Item::Shield, _) => self.shield = true,
                    _ => {}
                }
            }
            Message::ShieldEnded => self.shield = false,
            Message::KartGone(guid) => {
                self.rivals.retain(|_, rival| rival.guid != guid);
                self.standings.remove(&guid);
            }
        }
    }

    fn put(&mut self, thing: Thing, id: u32, position: [f32; 3]) {
        const MOST: usize = 256;
        if self.things.len() < MOST || self.things.contains_key(&(thing, id)) {
            self.things.insert((thing, id), position.into());
        }
    }

    fn got(&mut self, item: Item) {
        if self.items.len() < MOST_ITEMS {
            self.items.push_back(item);
            self.news.push(News::Got(item));
        }
    }

    fn meet(&mut self, body: &[u8]) {
        let Some((spec, rest)) = Spec::read(body) else { return };
        let Some(entrant) = kart::entrant(rest) else { return };
        let (spec, pose) = (Arc::new(spec), placed(&entrant.pose));
        if pose.rotation().is_none() {
            return;
        }
        if entrant.slot == 0 || entrant.guid == self.me {
            self.car = Some(Car::new(spec, pose));
            self.stage = self.stage.max(Stage::Grid);
        } else if let Some(rival) = Rival::new(entrant.guid, spec, &pose) {
            self.rivals.insert(entrant.slot, rival);
        }
    }

    /// (R) What an explosion does to the player: nothing with a shield, and nothing by their own.
    fn blast(&mut self, owner: u64, at: Vec3) {
        let Some(car) = &mut self.car else { return };
        if owner != self.me && !self.shield && car.pose().position.distance(at) < BLAST {
            let hit = car.spec().missile;
            car.strike(hit);
            self.news.push(News::Struck);
        }
    }

    /// The player starts the race.
    pub fn go(&mut self, send: &mut Vec<Vec<u8>>) {
        if self.stage == Stage::Grid
            && let Some(encounter) = self.encounter
        {
            self.started = true;
            self.asked = 0.0;
            send.push(kart::go(encounter, self.me));
        }
    }

    pub fn use_item(&self, send: &mut Vec<Vec<u8>>) {
        if self.stage == Stage::Racing && !self.items.is_empty() {
            send.push(kart::use_item(self.me));
        }
    }

    /// Out of the race: close its results, or give up.
    pub fn leave(&mut self, send: &mut Vec<Vec<u8>>) {
        self.leaving = self.encounter.is_none().then_some(0.0);
        if let Some(encounter) = self.encounter {
            let over = self.stage >= Stage::Finished;
            send.push(if over { kart::leave(encounter) } else { kart::quit(encounter) });
        }
    }

    /// `world` is `None` while the track loads; the race waits for it.
    pub fn update(&mut self, dt: f32, controls: &Controls, world: Option<&World>, send: &mut Vec<Vec<u8>>) {
        if let Some(waited) = &mut self.leaving {
            *waited += dt;
            if self.encounter.is_some() {
                self.leave(send);
            } else if *waited >= PATIENCE {
                self.leaving = None;
                send.push(portal::leave());
                self.news.push(News::NotOut);
            }
            return;
        }
        let Some(world) = world else { return };
        self.clock += dt;
        self.asked += dt;
        for rival in self.rivals.values_mut() {
            rival.update(dt);
        }
        let Some(car) = &mut self.car else {
            if self.encounter.is_some() && self.asked >= AGAIN {
                self.asked = 0.0;
                send.push(kart::register(self.me));
            }
            return;
        };
        if !std::mem::replace(&mut self.joined, true) {
            send.push(kart::joined(self.me));
        }
        if self.stage == Stage::Grid && self.started && self.asked >= AGAIN * 3.0 {
            // No answer: let the player press again.
            self.started = false;
        }
        let drives = self.stage == Stage::Racing;
        let controls = if drives { *controls } else { Controls { brake: 0.0, gas: 0.0, ..Controls::default() } };
        let others: Vec<_> = self.rivals.values().map(Rival::other).collect();
        let mut events = std::mem::take(&mut self.car_events);
        car.advance(dt, &controls, world, &others, &mut events);
        if drives {
            self.time += dt;
            self.told += dt;
            self.box_asked += dt;
            if self.told >= TELL {
                self.told %= TELL;
                let (pose, velocity) = (car.pose(), car.velocity());
                let pose = kart::Pose {
                    basis: pose.basis.map(Into::into),
                    position: pose.position.into(),
                    velocity: velocity.into(),
                    boosting: car.boosting(),
                };
                send.push(kart::pose(&pose, (self.clock * 1000.0) as u32));
            }
            let at = car.pose().position;
            let near = |(key, place): (&(Thing, u32), &Vec3)| key.0 == Thing::Box && place.distance(at) < BOX_REACH;
            if self.box_asked > 0.2 && self.items.len() < MOST_ITEMS && self.things.iter().any(near) {
                self.box_asked = 0.0;
                send.push(kart::take_box(self.me, at.into()));
            }
            if car.meter() >= 1.0 && self.items.len() < MOST_ITEMS && self.asked >= AGAIN {
                self.asked = 0.0;
                send.push(kart::meter_full(self.me));
            }
        }
        for event in events.drain(..) {
            if let (Event::Gate { gate, at }, true) = (event, drives)
                && self.gates.cross(gate, world.gates())
            {
                self.claims += 1;
                send.push(kart::gate(self.me, at.into()));
            }
            self.news.push(News::Car(event));
        }
        self.car_events = events;
        // Whoever draws takes the news every frame; nobody else needs old ones.
        if self.news.len() > 64 {
            self.news.drain(..32);
        }
    }

    pub fn waiting_for_start(&self) -> bool {
        self.stage == Stage::Grid && !self.started
    }
}

fn placed(pose: &kart::Pose) -> Pose {
    Pose { position: pose.position.into(), basis: pose.basis.map(Into::into) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_quits_before_the_race_has_a_number_is_let_out_when_it_has() {
        let (mut race, mut send) = (Race::new(1), Vec::new());
        let mut frame = |race: &mut Race| {
            race.update(0.1, &Controls::default(), None, &mut send);
            std::mem::take(&mut send)
        };
        race.leave(&mut Vec::new());
        assert!(frame(&mut race).is_empty());
        let words = [5, 9].map(u32::to_le_bytes).concat();
        race.hear(&[&[41, 0, 107, 0][..], &words].concat());
        assert_eq!(frame(&mut race), [kart::quit(Encounter { id: 5, instance: 9 })]);
        assert!(frame(&mut race).is_empty());

        // It never comes: the way out that needs none, and the player has the race back.
        let mut race = Race::new(1);
        race.leave(&mut Vec::new());
        let sent: Vec<_> = (0..50).flat_map(|_| frame(&mut race)).collect();
        assert_eq!((sent, race.news), (vec![portal::leave()], vec![News::NotOut]));
    }
}
