//! One demolition derby as the player lives it. As `race.rs`, but the server counts health and points
//! and the player reports their hits.
use crate::{
    car::{Car, Controls, Event, Pose},
    race::TELL,
    rival::Rival,
    spec::Spec,
    world::World,
};
use freerealms_net::wire::{
    derby::{self, Message, Score},
    server::derby::PickupKind,
};
use glam::Vec3;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

const AGAIN: f32 = 1.0;
/// (R) How close to a power-up the car must come; the server allows 5 m.
const REACH: f32 = 3.0;
/// (R) Seconds each number of the countdown stays. The client sets its pace.
const COUNT: f32 = 1.0;
/// (R) Softer contact than this is not reported, as the original's smallest crash sound.
const LEAST_IMPACT: f32 = 400.0;
/// The server refuses a report over its `max_impact` (`derby_entry.json`), and counts of any other no more
/// than it measured itself, once for each pair of cars.
const MOST_IMPACT: f32 = 20_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Waits for the player's start.
    Offered,
    /// The cars come onto the grid.
    Joining,
    Countdown,
    Running,
    Results,
    /// The results may be closed.
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    Count(u32),
    Got(PickupKind),
    /// This driver is knocked out; back on the grid soon.
    KnockedOut(u64),
    Reset(u64),
    Car(Event),
}

pub struct Derby {
    me: u64,
    pub instance: i32,
    pub stage: Stage,
    pub car: Option<Car>,
    pub rivals: BTreeMap<u64, Rival>,
    pub scores: BTreeMap<u64, Score>,
    pub power_ups: HashMap<u32, Vec3>,
    /// Shield, more damage and the ultimate, while they last.
    pub active: Vec<PickupKind>,
    pub news: Vec<News>,
    /// Seconds since the start.
    pub time: f32,
    grid: Option<Pose>,
    started: bool,
    registered: bool,
    count: Option<(u32, f32)>,
    clock: f32,
    told: f32,
    asked: f32,
    car_events: Vec<Event>,
}

impl Derby {
    pub fn new(me: u64, instance: i32) -> Self {
        Self {
            me,
            instance,
            stage: Stage::Offered,
            car: None,
            rivals: BTreeMap::new(),
            scores: BTreeMap::new(),
            power_ups: HashMap::new(),
            active: Vec::new(),
            news: Vec::new(),
            time: 0.0,
            grid: None,
            started: false,
            registered: false,
            count: None,
            clock: 0.0,
            told: 0.0,
            asked: AGAIN,
            car_events: Vec::new(),
        }
    }

    pub fn own_score(&self) -> Score {
        self.scores.get(&self.me).copied().unwrap_or_default()
    }

    /// Everybody, the leader first.
    pub fn board(&self) -> Vec<Score> {
        let mut board: Vec<_> = self.scores.values().copied().collect();
        board.sort_by_key(|row| (std::cmp::Reverse(row.points), row.knocked_out, row.guid));
        board
    }

    pub fn hear(&mut self, packet: &[u8], send: &mut Vec<Vec<u8>>) {
        if derby::STARTED.matches(packet) {
            self.stage = self.stage.max(Stage::Joining);
        }
        const MOST: usize = 64;
        let Some(message) = derby::message(packet) else { return };
        match message {
            Message::Car { guid, definition, basis, position } => {
                let Some((spec, _)) = Spec::read(&definition) else { return };
                let pose = Pose { position: position.into(), basis: basis.map(Into::into) };
                if pose.rotation().is_none() {
                    return;
                }
                if guid == self.me {
                    self.grid = Some(pose);
                    self.car = Some(Car::new(Arc::new(spec), pose));
                } else if self.rivals.len() < MOST {
                    self.rivals.extend(Rival::new(guid, Arc::new(spec), &pose).map(|rival| (guid, rival)));
                }
            }
            Message::CarGone(guid) => {
                self.rivals.remove(&guid);
                self.scores.remove(&guid);
            }
            Message::State(state @ 3..=8) => send.push(derby::ready(self.me, state)),
            Message::State(derby::RUNNING) => self.stage = self.stage.max(Stage::Running),
            Message::State(derby::RESULTS) => self.stage = self.stage.max(Stage::Results),
            Message::State(derby::CLOSING) => self.stage = Stage::Done,
            Message::State(_) => {}
            Message::Countdown(count) => {
                self.stage = self.stage.max(Stage::Countdown);
                self.count = Some((count, 0.0));
                self.news.push(News::Count(count));
            }
            Message::Pose { guid, pose } => {
                if let Some(rival) = self.rivals.get_mut(&guid) {
                    let place = Pose { position: pose.position.into(), basis: pose.basis.map(Into::into) };
                    rival.hear(&place, pose.velocity.into(), pose.boosting);
                }
            }
            Message::Score(score) => {
                if self.scores.len() < MOST || self.scores.contains_key(&score.guid) {
                    let before = self.scores.insert(score.guid, score);
                    if score.health == 0 && before.is_some_and(|old| old.health > 0) {
                        self.news.push(News::KnockedOut(score.guid));
                    }
                }
            }
            Message::PowerUp { id, position } => {
                if self.power_ups.len() < MOST {
                    self.power_ups.insert(id, position.into());
                }
            }
            Message::PowerUpGone(id) => drop(self.power_ups.remove(&id)),
            Message::Got { kind, amount } => {
                self.news.push(News::Got(kind));
                match (kind, &mut self.car) {
                    (PickupKind::Boost, Some(car)) => car.fill_meter(amount),
                    (PickupKind::Boost | PickupKind::Health, _) => {}
                    _ if self.active.contains(&kind) => {}
                    _ => self.active.push(kind),
                }
            }
            Message::Ended(kind) => self.active.retain(|one| *one != kind),
            Message::Reset(guid) if guid == self.me => {
                if let (Some(car), Some(grid)) = (&mut self.car, self.grid) {
                    car.place(grid);
                }
                self.active.clear();
                self.news.push(News::Reset(guid));
            }
            Message::Reset(guid) => self.news.push(News::Reset(guid)),
        }
    }

    pub fn start(&mut self, send: &mut Vec<Vec<u8>>) {
        if self.stage == Stage::Offered {
            self.started = true;
            send.push(derby::start(self.instance));
        }
    }

    pub fn leave(&self, send: &mut Vec<Vec<u8>>) {
        let over = self.stage == Stage::Done || self.stage == Stage::Offered;
        send.push(if over { derby::close() } else { derby::quit(self.instance) });
    }

    /// `world` is `None` while the arena loads; the match waits for it.
    pub fn update(&mut self, dt: f32, controls: &Controls, world: Option<&World>, send: &mut Vec<Vec<u8>>) {
        let Some(world) = world else { return };
        self.clock += dt;
        self.asked += dt;
        for rival in self.rivals.values_mut() {
            rival.update(dt);
        }
        if self.stage == Stage::Joining && !std::mem::replace(&mut self.registered, true) {
            send.push(derby::register(self.me));
        }
        if let Some((count, shown)) = &mut self.count {
            *shown += dt;
            if *shown >= COUNT || *count == 0 {
                send.push(derby::counted(self.me, *count));
                self.count = None;
            }
        }
        let alive = self.own_score().health > 0;
        let Some(car) = &mut self.car else { return };
        let runs = self.stage == Stage::Running;
        // The original takes the controls from a car without health (00af6cb0).
        let controls = if runs && alive { *controls } else { Controls::default() };
        let others: Vec<_> = self.rivals.values().map(Rival::other).collect();
        let mut events = std::mem::take(&mut self.car_events);
        car.advance(dt, &controls, world, &others, &mut events);
        if runs {
            self.time += dt;
            self.told += dt;
            let place = car.pose();
            if self.told >= TELL {
                self.told %= TELL;
                let pose = derby::Pose {
                    basis: place.basis.map(Into::into),
                    position: place.position.into(),
                    velocity: car.velocity().into(),
                    spin: car.spin().into(),
                    gas: controls.gas,
                    brake: controls.brake,
                    steer: controls.steer,
                    boosting: car.boosting(),
                };
                send.push(derby::pose(self.me, &pose, (self.clock * 1000.0) as u64));
            }
            if alive && self.asked > 0.25 && self.power_ups.values().any(|at| at.distance(place.position) < REACH) {
                self.asked = 0.0;
                send.push(derby::take_power_up(self.me, place.position.into()));
            }
        }
        for event in events.drain(..) {
            if let (Event::Hit { other, impact }, true) = (event, runs && alive)
                && impact > LEAST_IMPACT
            {
                send.push(derby::hit(self.me, other, impact.min(MOST_IMPACT)));
            }
            self.news.push(News::Car(event));
        }
        self.car_events = events;
        if self.news.len() > 64 {
            self.news.drain(..32);
        }
    }

    pub fn waiting_for_start(&self) -> bool {
        self.stage == Stage::Offered && !self.started
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{car::tests::field, spec::tests::definitions};

    #[test]
    fn the_hardest_hits_stay_within_what_the_server_takes() {
        let spec = Arc::new(Spec::read(&definitions()["dm_crusher_claw"]).unwrap().0);
        let (mut derby, mut send) = (Derby::new(1, 7), Vec::new());
        let dt = crate::car::STEP * 1.5;
        // So far off that it has just arrived after this frame.
        let from = -1.9 * spec.half.z - spec.absolute_top * dt;
        let at = |z: f32| Pose::new(Vec3::new(0.0, 0.3, z), 0.0);
        derby.stage = Stage::Running;
        derby.scores.insert(1, Score { guid: 1, health: 100, ..Score::default() });
        derby.car = Some(Car::new(spec.clone(), at(0.0)));
        let mut rival = Rival::new(2, spec.clone(), &at(from)).unwrap();
        rival.hear(&at(from), Vec3::Z * 1000.0, false);
        derby.rivals.insert(2, rival);
        derby.update(dt, &Controls::default(), Some(&field()), &mut send);
        let felt = derby.news.iter().find_map(|news| match news {
            News::Car(Event::Hit { impact, .. }) => Some(*impact),
            _ => None,
        });
        assert!(felt.is_some_and(|felt| felt > MOST_IMPACT), "{felt:?}");
        assert!(send.contains(&derby::hit(1, 2, MOST_IMPACT)));
    }
}
