//! (R) A way around the things that stand on a straight stretch of a Take Me There route.
//!
//! The road graph knows the roads only. Between a road and a person, or where no road is near
//! (Jones's camp to the Hooligan Brawling Club), the line was straight, and the walker stopped
//! at the first tent or fence. This searches a small grid of steps over the ground, refusing
//! the ones a baked obstacle blocks, and keeps only the corners.

use crate::{obstacles::Work, terrain::Terrain};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

/// Metres between the grid's points.
const CELL: f32 = 2.0;
/// Near enough to the goal: the goal can be a hut or a person behind a counter.
const NEAR_M: f32 = 3.5;
/// Half a walker's width; the middle and both sides of a step must be free.
const HALF_WIDTH_M: f32 = 0.5;
/// (R) What a player steps over. The client's own height (`00b006d0`) comes from the actor's data
/// and is not known. The fence beside Jones stops a player, and its low end is 0.45 m high.
/// Where that leaves no way, the higher step (the enemies' chase uses it) is tried.
const STEPS_UP_M: [f32; 2] = [0.4, 0.5];
/// How tall a walker is: the value the enemies' chase uses.
const BODY_M: f32 = 1.8;
/// The steepest climb, height per metre of ground.
const MAX_CLIMB: f32 = 1.2;
/// What a step costs besides the triangles it is tested against, in triangles.
const STEP_WORK: usize = 40;
/// Places the search still looks at for one with a free walk all the way to the goal, once it
/// has one near the goal.
const LOOK_ON: u32 = 40;

type Point = [f32; 4];
type Cell = (i32, i32);

fn flat(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

struct Ground<'a> {
    terrain: &'a Terrain,
    zone: u32,
    work: &'a mut Work,
    step_up: f32,
}

impl Ground<'_> {
    fn on(&self, x: f32, z: f32) -> Option<Point> {
        Some([x, self.terrain.height_at(self.zone, x, z)?, z, 1.0])
    }

    /// One short step, tested along the middle and both sides of the walker.
    fn free(&mut self, a: Point, b: Point) -> bool {
        self.work.spend(STEP_WORK);
        let length = flat(a, b);
        if self.work.0 == 0 || (a[1] - b[1]).abs() > MAX_CLIMB * length {
            return false;
        }
        if length <= f32::EPSILON {
            return true;
        }
        let (x, z) = ((b[2] - a[2]) / length * HALF_WIDTH_M, (a[0] - b[0]) / length * HALF_WIDTH_M);
        [0.0, 1.0, -1.0].into_iter().all(|side| {
            let beside = |p: Point| [p[0] + x * side, p[1], p[2] + z * side];
            let hit = self.terrain.obstacles()
                .segment_blocked_for(self.zone, beside(a), beside(b), self.step_up, BODY_M, self.work);
            hit == Some(false)
        })
    }

    /// The straight walk from `a` until `near` metres before `b`, over the ground.
    fn clear(&mut self, a: Point, b: Point, near: f32) -> bool {
        let length = flat(a, b);
        let steps = ((length - near).max(0.0) / CELL).ceil() as u32;
        let mut here = a;
        for i in 1..=steps {
            let part = (i as f32 * CELL).min(length) / length;
            let next = self.on(a[0] + (b[0] - a[0]) * part, a[2] + (b[2] - a[2]) * part);
            match next {
                Some(next) if self.free(here, next) => here = next,
                _ => return false,
            }
        }
        true
    }
}

pub(super) enum Way {
    /// The straight walk is free.
    Straight,
    /// The corners of the way around.
    Around(Vec<Point>),
    /// No way around, or none found for the work allowed: the straight line stands.
    None,
}

/// The way from `from` to `to` for what `work` still allows.
pub(super) fn around(terrain: &Terrain, zone: u32, from: Point, to: Point, work: &mut Work) -> Way {
    if !terrain.obstacles().has(zone) {
        return Way::Straight;
    }
    for step_up in STEPS_UP_M {
        let mut ground = Ground { terrain, zone, work: &mut *work, step_up };
        if ground.clear(from, to, NEAR_M) {
            return Way::Straight;
        }
        if let Some(corners) = search(&mut ground, from, to) {
            return Way::Around(corners);
        }
    }
    Way::None
}

fn search(ground: &mut Ground<'_>, from: Point, to: Point) -> Option<Vec<Point>> {
    let place = |ground: &Ground<'_>, (x, z): Cell| {
        ground.on(from[0] + x as f32 * CELL, from[2] + z as f32 * CELL)
    };
    // Costs in millimetres: whole numbers order the same on every machine.
    let cost = |metres: f32| (metres * 1_000.0) as u64;
    let mut best: HashMap<Cell, (u64, Cell)> = HashMap::from([((0, 0), (0, (0, 0)))]);
    let mut open = BinaryHeap::from([Reverse((cost(flat(from, to)), 0, (0, 0)))]);
    // The first place near the goal, and how many more to look at for a better one.
    let (mut near, mut look_on) = (None, LOOK_ON);
    let goal = loop {
        if near.is_some() && (look_on == 0 || ground.work.0 == 0) {
            break near?;
        }
        let Some(Reverse((_, spent, cell))) = open.pop() else { break near? };
        look_on -= u32::from(near.is_some());
        if best[&cell].0 < spent {
            continue;
        }
        let here = if cell == (0, 0) { from } else { place(ground, cell)? };
        if flat(here, to) <= NEAR_M {
            if ground.clear(here, to, 0.0) {
                break cell;
            }
            near = near.or(Some(cell));
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let next = (cell.0 + dx, cell.1 + dz);
            let Some(there) = place(ground, next) else { continue };
            let total = spent + cost(flat(here, there));
            if best.get(&next).is_some_and(|&(known, _)| known <= total) || !ground.free(here, there) {
                continue;
            }
            best.insert(next, (total, cell));
            open.push(Reverse((total + cost(flat(there, to)), total, next)));
        }
        if ground.work.0 == 0 && near.is_none() {
            return None;
        }
    };
    let mut path = vec![goal];
    while path[path.len() - 1] != (0, 0) {
        path.push(best[&path[path.len() - 1]].1);
    }
    path.reverse();
    let path: Vec<Point> = path.into_iter().skip(1).filter_map(|cell| place(ground, cell)).collect();
    // Keep a corner only where the straight walk to the one after it is blocked (all that are
    // left, when the work is used up).
    let (mut corners, mut here) = (Vec::new(), from);
    for pair in path.windows(2) {
        if !ground.clear(here, pair[1], 0.0) {
            corners.push(pair[0]);
            here = pair[0];
        }
    }
    corners.extend(path.last());
    Some(corners)
}
