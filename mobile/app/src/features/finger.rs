//! A finger of a test on the real screen, for the games that a script cannot play by its clock, and its way on foot.
use crate::{
    feature::Game,
    input::{Phase, Screen},
};
use glam::{Vec2, Vec3};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

pub struct Finger {
    id: u64,
    down: Option<Vec2>,
}

impl Finger {
    /// `id` apart from the fingers of the system and of other tests.
    pub const fn new(id: u64) -> Self {
        Self { id: (1 << 42) + id, down: None }
    }

    /// Be at `to`, or off the screen. It comes down at `from`.
    pub fn go(&mut self, game: &mut Game, screen: &Screen, from: Vec2, to: Option<Vec2>) {
        let (phase, at) = match (self.down, to) {
            (None, None) => return,
            (None, Some(_)) => (Phase::Down, from),
            (Some(_), Some(to)) => (Phase::Move, to),
            (Some(at), None) => (Phase::Up, at),
        };
        self.down = (phase != Phase::Up).then_some(at);
        game.input.touch(screen, self.id, phase, at);
    }
}

/// The way of a test on foot to within a metre or two of `goal`, in steps of one metre; as near as it gets where
/// none leads there.
pub fn way(game: &Game, goal: Vec3) -> Vec<Vec3> {
    /// The body is this wide to each side.
    const SIDE: f32 = 0.4;
    /// A step is no obstacle, what stands higher is one.
    const KNEE: Vec3 = Vec3::new(0.0, 0.9, 0.0);
    const RISE: f32 = 1.1;
    const DROP: f32 = 3.0;
    const NEAR: f32 = 1.2;
    const MOST: usize = 6000;
    let start = game.player.feet;
    let left = |at: Vec3| (goal - at).with_y(0.0).length();
    let open = |from: Vec3, to: Vec3| {
        let step = to - from;
        let side = Vec3::new(-step.z, 0.0, step.x).normalize_or_zero() * SIDE;
        [-side, Vec3::ZERO, side].iter().all(|off| game.free(from + KNEE + *off, step, step.length()) >= step.length())
    };
    // By cell: where one stands, how far it was, and the cell before.
    let mut seen = HashMap::from([((0, 0), (start, 0.0, (0, 0)))]);
    let mut next = BinaryHeap::from([(Reverse(0), (0i32, 0i32))]);
    let mut best = ((0, 0), left(start));
    let mut looked = 0;
    while let Some((_, cell)) = next.pop() {
        let (from, gone, _) = seen[&cell];
        looked += 1;
        if left(from) < best.1 {
            best = (cell, left(from));
        }
        if best.1 < NEAR || looked > MOST {
            break;
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let to_cell = (cell.0 + dx, cell.1 + dz);
            let at = Vec3::new(start.x + to_cell.0 as f32, from.y, start.z + to_cell.1 as f32);
            let far = gone + Vec2::new(dx as f32, dz as f32).length();
            if seen.get(&to_cell).is_some_and(|known| known.1 <= far) {
                continue;
            }
            let Some(floor) = game.floor(at, RISE).filter(|floor| from.y - floor < DROP) else { continue };
            let at = at.with_y(floor);
            if open(from, at) {
                seen.insert(to_cell, (at, far, cell));
                next.push((Reverse(((far + left(at)) * 100.0) as i32), to_cell));
            }
        }
    }
    let mut way = vec![];
    let mut cell = best.0;
    while cell != (0, 0) {
        let (at, _, before) = seen[&cell];
        way.push(at);
        cell = before;
    }
    way.reverse();
    way
}
