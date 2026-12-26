//! Two taps in place of a drag, for a movie that only knows how to drag: chess and checkers. A tap on a
//! piece leaves it picked up, so the movie goes on showing where it may go, and a tap on one of those
//! squares puts it down there. And the head of a piece may be touched, not only its foot.
use fr_flash::Touch;
use glam::Vec2;
use std::collections::VecDeque;

/// A piece may be carried from here to there.
#[derive(Clone, Copy)]
pub struct Way {
    pub from: Vec2,
    pub to: Vec2,
    /// The movie holds this piece now.
    pub held: bool,
}

/// A piece on the board, whoever's it is: where it stands, and how far its head is above that.
#[derive(Clone, Copy)]
pub struct Piece {
    pub at: Vec2,
    pub tall: f32,
}

#[derive(Default)]
pub struct Taps {
    /// What may be done, from when no piece was picked up.
    ways: Vec<Way>,
    /// The pieces whose heads may be touched.
    pieces: Vec<Piece>,
    /// Where the piece is that a tap picked up.
    picked: Option<Vec2>,
    /// The square that the finger on the board puts it on.
    target: Option<Vec2>,
    /// A tap ended here, and the movie has not said yet whether it holds a piece now.
    lifted: Option<Vec2>,
    /// What the movie has yet to hear. It hears one a frame.
    steps: VecDeque<(Touch, Vec2)>,
}

impl Taps {
    /// Whether the next finger needs to know what may be done now.
    pub fn asks(&self) -> bool {
        self.picked.is_none()
    }

    pub fn may(&mut self, ways: Vec<Way>, pieces: Vec<Piece>) {
        (self.ways, self.pieces) = (ways, pieces);
    }

    /// The movie takes the piece of the square that is under the finger. On the head of a piece that is a
    /// square farther back, so where nobody stands on it, the finger means the one that is drawn there.
    fn meant(&self, at: Vec2, reach: Vec2) -> Vec2 {
        if self.pieces.iter().any(|piece| ((piece.at - at) / reach).abs().max_element() <= 1.0) {
            return at;
        }
        // (R) A head is about half as wide as a square.
        let drawn = |piece: &&Piece| (piece.at.x - at.x).abs() < reach.x * 0.6 && (0.0..piece.tall).contains(&(piece.at.y - at.y));
        self.pieces.iter().filter(drawn).map(|piece| piece.at).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap_or(at)
    }

    /// The finger did this. `tap`: it was lifted where it came down. A square counts within `reach`.
    pub fn finger(&mut self, touch: Touch, at: Vec2, tap: bool, reach: Vec2) {
        match touch {
            Touch::Down => {
                self.steps.extend(self.lifted.take().map(|at| (Touch::Up, at)));
                self.target = None;
                if let Some(piece) = self.picked.take() {
                    let far = |square: &Vec2| ((*square - at) / reach).abs().max_element();
                    let squares = self.ways.iter().filter(|way| way.from == piece).map(|way| way.to);
                    self.target = squares.filter(|to| far(to) <= 1.0).min_by(|a, b| far(a).total_cmp(&far(b)));
                    if let Some(square) = self.target {
                        return self.steps.push_back((Touch::Move, square));
                    }
                    // Another piece, or none: this one goes back.
                    self.steps.extend([(Touch::Move, piece), (Touch::Up, piece)]);
                }
                self.steps.push_back((Touch::Down, self.meant(at, reach)));
            }
            Touch::Move => self.steps.push_back((Touch::Move, at)),
            Touch::Up => match self.target.take().filter(|_| tap) {
                Some(square) => self.steps.push_back((Touch::Up, square)),
                None if tap => self.lifted = Some(at),
                None => self.steps.push_back((Touch::Up, at)),
            },
        }
    }

    /// The movie heard all of a tap: what may be done now, in the order of [`Taps::may`], tells what it holds.
    pub fn waits(&self) -> bool {
        self.lifted.is_some() && self.steps.is_empty()
    }

    /// `reach`: how far from the finger that piece may stand.
    pub fn holds(&mut self, now: &[Way], reach: Vec2) {
        let Some(at) = self.lifted.take() else { return };
        // While it is carried its own place is elsewhere, so the one from before counts.
        let held = self.ways.iter().zip(now).filter(|(_, now)| now.held).map(|(way, _)| way.from);
        let near = held.filter(|from| ((*from - at) / reach).abs().max_element() <= 1.0);
        self.picked = near.min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)));
        self.steps.push_back(self.picked.map_or((Touch::Up, at), |piece| (Touch::Move, piece)));
    }

    /// Two fingers zoom: whether the movie still holds something that it has to let go of.
    pub fn cancel(&mut self) -> bool {
        let held = self.picked.is_some() || self.lifted.is_some() || !self.steps.is_empty();
        *self = Self::default();
        held
    }

    pub fn step(&mut self) -> Option<(Touch, Vec2)> {
        self.steps.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Touch::{Down, Move, Up};

    const PIECE: Vec2 = Vec2::new(100.0, 100.0);
    const OTHER: Vec2 = Vec2::new(200.0, 100.0);
    const SQUARE: Vec2 = Vec2::new(150.0, 50.0);
    const REACH: Vec2 = Vec2::new(30.0, 20.0);
    /// The last one cannot move, and stands behind [`OTHER`].
    const BLOCKED: Vec2 = Vec2::new(200.0, 50.0);
    const PIECES: [Piece; 3] = [Piece { at: PIECE, tall: 70.0 }, Piece { at: OTHER, tall: 70.0 }, Piece { at: BLOCKED, tall: 70.0 }];

    fn ways(held: &[usize]) -> Vec<Way> {
        let ways = [PIECE, OTHER].into_iter().enumerate();
        ways.map(|(i, from)| Way { from, to: SQUARE, held: held.contains(&i) }).collect()
    }

    /// Tap there, where the movie says that it holds these pieces, and give what it hears.
    fn tap(taps: &mut Taps, at: Vec2, held: &[usize]) -> Vec<(Touch, Vec2)> {
        if taps.asks() {
            taps.may(ways(&[]), PIECES.to_vec());
        }
        taps.finger(Down, at, false, REACH);
        taps.finger(Up, at, true, REACH);
        let mut heard: Vec<_> = std::iter::from_fn(|| taps.step()).collect();
        if taps.waits() {
            taps.holds(&ways(held), Vec2::splat(70.0));
            heard.extend(taps.step());
        }
        heard
    }

    #[test]
    fn two_taps_carry_a_piece() {
        // The head of a piece is far above its foot, where the movie finds nothing.
        let (mut taps, head, beside) = (Taps::default(), PIECE - Vec2::Y * 60.0, Vec2::new(25.0, -15.0));
        assert_eq!(tap(&mut taps, head, &[0]), [(Down, PIECE), (Move, PIECE)]);
        assert_eq!(tap(&mut taps, SQUARE + beside, &[]), [(Move, SQUARE), (Up, SQUARE)]);
        assert!(taps.asks());
        // A piece that cannot move does not give way to the one in front of it, nor does the square behind a head.
        for at in [BLOCKED, PIECE - Vec2::Y * 75.0] {
            assert_eq!(tap(&mut taps, at, &[]), [(Down, at), (Up, at)]);
        }
    }

    #[test]
    fn another_piece_takes_the_place_of_the_first_and_an_empty_square_of_none() {
        let mut taps = Taps::default();
        tap(&mut taps, PIECE, &[0]);
        // Checkers still says so of the pieces that it held before.
        assert_eq!(tap(&mut taps, OTHER, &[0, 1]), [(Move, PIECE), (Up, PIECE), (Down, OTHER), (Move, OTHER)]);
        let empty = Vec2::new(400.0, 400.0);
        assert_eq!(tap(&mut taps, empty, &[0, 1]), [(Move, OTHER), (Up, OTHER), (Down, empty), (Up, empty)]);
        assert!(taps.asks() && !taps.cancel());
    }

    #[test]
    fn a_drag_stays_a_drag() {
        let mut taps = Taps::default();
        taps.may(ways(&[]), PIECES.to_vec());
        for (touch, at) in [(Down, PIECE), (Move, SQUARE), (Up, SQUARE)] {
            taps.finger(touch, at, false, REACH);
            assert_eq!(taps.step(), Some((touch, at)));
        }
        assert!(taps.asks() && !taps.waits());
    }
}
