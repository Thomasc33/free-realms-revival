//! Drawing a trick: the shapes of the client's `PetTrickGesturePoints.txt`, and how well a finger
//! followed one. The original grades on the client too and tells the server nothing about it.
use glam::Vec2;
use std::collections::HashMap;

/// Of a round, `PetTrickGestureSettings.txt` `TIMEOUT_SECONDS`.
pub const TIME_S: f32 = 10.0;
/// (R) How far beside the line, in shares of the board, a finger still follows it. The original asks
/// for 0.05 (`HIT_NODE_DIST_SQR`) of a mouse; a finger hides what it draws.
const NEAR: f32 = 0.09;
/// (R) Farther than this from the line is a scribble.
const ASTRAY: f32 = 0.16;
/// (R) A finger may come down this much of the shape after its beginning; what it left out counts as
/// not drawn.
const LATE: f32 = 0.2;
/// Into how many pieces a shape is cut to compare; the original has 128.
const PIECES: usize = 64;
/// The first of the shapes for tricks without one of their own, and how many there are.
const SPARE: (u32, u32) = (501, 7);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Bad,
    Fair,
    Good,
    Great,
}

/// Shapes by trick, in a square from 0 to 1 with y down.
#[derive(Default)]
pub struct Shapes(HashMap<u32, Vec<Vec2>>);

impl Shapes {
    pub fn parse(table: &str) -> Self {
        let mut rows: Vec<(u32, u32, Vec2)> = table
            .lines()
            .filter_map(|line| {
                let mut cells = line.split('^');
                let (trick, order) = (cells.next()?.parse().ok()?, cells.next()?.parse().ok()?);
                let (x, y): (f32, f32) = (cells.next()?.parse().ok()?, cells.next()?.parse().ok()?);
                // (R) The table is taken with y up, as the world it is drawn in; its loops and tails
                // look like letters that way.
                let at = Vec2::new(x, 1.0 - y);
                at.is_finite().then_some((trick, order, at.clamp(Vec2::ZERO, Vec2::ONE)))
            })
            .collect();
        rows.sort_by_key(|(trick, order, _)| (*trick, *order));
        let mut shapes: HashMap<u32, Vec<Vec2>> = HashMap::new();
        for (trick, _, at) in rows {
            shapes.entry(trick).or_default().push(at);
        }
        shapes.retain(|_, shape| length(shape) > 0.1);
        Self(shapes)
    }

    /// The shape of a trick. (R) Only dogs' tricks have one; the others get one of the spare ones,
    /// always the same.
    pub fn of(&self, trick: u32) -> Option<&[Vec2]> {
        let spare = SPARE.0 + trick % SPARE.1;
        self.0.get(&trick).or_else(|| self.0.get(&spare)).map(Vec::as_slice)
    }
}

fn length(line: &[Vec2]) -> f32 {
    line.windows(2).map(|pair| pair[0].distance(pair[1])).sum()
}

/// Points along a line, evenly spaced, both ends among them.
fn even(line: &[Vec2], pieces: usize) -> Vec<Vec2> {
    let whole = length(line);
    let mut out = Vec::with_capacity(pieces + 1);
    let (mut passed, mut next) = (0.0, 0);
    for pair in line.windows(2) {
        let long = pair[0].distance(pair[1]);
        while next <= pieces && whole * next as f32 / pieces as f32 <= passed + long + 1e-5 {
            let share = (whole * next as f32 / pieces as f32 - passed) / long.max(1e-6);
            out.push(pair[0].lerp(pair[1], share.clamp(0.0, 1.0)));
            next += 1;
        }
        passed += long;
    }
    out
}

/// One attempt at a shape. The finger may be lifted and go on.
pub struct Drawing {
    shape: Vec<Vec2>,
    /// How much of the shape was followed, from its beginning.
    reached: usize,
    /// How much was left out at the beginning.
    missed: usize,
    pub strokes: Vec<Vec<Vec2>>,
    /// Length drawn, and how much of it near the shape.
    drawn: f32,
    close: f32,
}

impl Drawing {
    pub fn new(shape: &[Vec2]) -> Self {
        Self { shape: even(shape, PIECES), reached: 0, missed: 0, strokes: Vec::new(), drawn: 0.0, close: 0.0 }
    }

    /// The finger is here now; `first` begins a stroke.
    pub fn touch(&mut self, at: Vec2, first: bool) {
        /// So long a drawing says nothing any more, and costs memory.
        const MOST: usize = 4096;
        if !at.is_finite() || self.strokes.iter().map(Vec::len).sum::<usize>() > MOST {
            return;
        }
        if first || self.strokes.is_empty() {
            self.strokes.push(Vec::new());
        }
        let Some(stroke) = self.strokes.last_mut() else { return };
        let from = stroke.last().copied().unwrap_or(at);
        let long = from.distance(at);
        if long < 0.004 && !stroke.is_empty() {
            return;
        }
        stroke.push(at);
        // A quick finger jumps far in a frame: look at the way between, too.
        let steps = (long / (NEAR * 0.25)).ceil().clamp(1.0, 100.0);
        for step in 1..=steps as u32 {
            let at = from.lerp(at, step as f32 / steps);
            self.drawn += long / steps;
            if self.shape.iter().any(|point| point.distance(at) < ASTRAY) {
                self.close += long / steps;
            }
            if self.reached == 0 {
                let late = (self.shape.len() as f32 * LATE) as usize;
                let begun = self.shape.iter().take(late).position(|point| point.distance(at) < NEAR);
                (self.reached, self.missed) = (begun.unwrap_or(0), begun.unwrap_or(0));
            }
            // In order only: a scribble over everything does not count.
            while self.shape.get(self.reached).is_some_and(|point| point.distance(at) < NEAR) {
                self.reached += 1;
            }
        }
    }

    pub fn shape(&self) -> &[Vec2] {
        &self.shape
    }

    /// How much of the shape is done, 0 to 1.
    fn done(&self) -> f32 {
        (self.reached - self.missed) as f32 / self.shape.len().max(1) as f32
    }

    /// Where to go on; `None` when the shape is complete.
    pub fn next(&self) -> Option<Vec2> {
        self.shape.get(self.reached).copied()
    }

    pub fn grade(&self) -> Grade {
        let tidy = if self.drawn > 0.0 { self.close / self.drawn } else { 0.0 };
        // Going over it twice is not tidy either.
        let spare = (length(&self.shape) * 1.6 / self.drawn.max(1e-3)).min(1.0);
        match self.done() * tidy * spare {
            score if score >= 0.92 => Grade::Great,
            score if score >= 0.78 => Grade::Good,
            // (R) More than half of a shape; what lies NEAR the finger's last place counts as drawn.
            score if score >= 0.66 => Grade::Fair,
            _ => Grade::Bad,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "#PET_TRICK_ID^SEQUENCE_ID^X^Y^\r\n17^1^0.3^0.5^\r\n17^0^0.7^0.2^\r\n17^2^0.7^0.7^\r\n\
        501^0^0.4^0.8^\n501^1^0.4^0.2^\n9^0^nan^1^\nbad\n";

    fn draw(shape: &[Vec2], points: &[Vec2]) -> Drawing {
        let mut drawing = Drawing::new(shape);
        for (i, at) in points.iter().enumerate() {
            drawing.touch(*at, i == 0);
        }
        drawing
    }

    #[test]
    fn a_shape_followed_is_great_and_a_scribble_is_not() {
        let shapes = Shapes::parse(TABLE);
        let shape = shapes.of(17).unwrap();
        assert!(shape.len() == 3 && shape[0].distance(Vec2::new(0.7, 0.8)) < 1e-5, "in order, y down: {shape:?}");
        // Corner to corner, as a finger on a slow phone.
        let drawing = draw(shape, shape);
        assert_eq!((drawing.done(), drawing.grade(), drawing.next()), (1.0, Grade::Great, None));
        let shaky: Vec<Vec2> = shape.iter().map(|at| *at + Vec2::new(0.05, -0.03)).collect();
        assert!(draw(shape, &shaky).grade() >= Grade::Good);
        let late = [shape[0].lerp(shape[1], 0.3), shape[1], shape[2]];
        let late = draw(shape, &late);
        assert!(late.grade() >= Grade::Good && late.done() < 1.0, "it began a little late");
        let backwards: Vec<Vec2> = shape.iter().rev().copied().collect();
        assert_eq!(draw(shape, &backwards).grade(), Grade::Bad);
        assert_eq!(draw(shape, &shape[..2]).grade(), Grade::Bad, "half of it");
        let scribble: Vec<Vec2> = (0..60).map(|i| Vec2::new((i % 2) as f32, i as f32 / 60.0)).collect();
        assert_eq!(draw(shape, &scribble).grade(), Grade::Bad);
        assert_eq!(draw(shape, &[]).grade(), Grade::Bad);
        assert_eq!(draw(shape, &[Vec2::NAN, Vec2::splat(f32::INFINITY)]).grade(), Grade::Bad);
    }

    #[test]
    fn a_trick_without_a_shape_gets_a_spare_one() {
        let shapes = Shapes::parse(TABLE);
        assert!(shapes.of(3003).is_some_and(|shape| shape.len() == 2), "3003 is a multiple of 7");
        assert!(shapes.of(9).is_none() && Shapes::default().of(17).is_none());
    }
}
