//! A player where there is nothing to stand on, such as one a broken save left outside the land: ask
//! the server for its nearest warpstone, as the original client's "Teleport to Safety" does.

/// `ZoneSafeTeleportRequest`, in the server's `piece_077.rs`.
pub const REQUEST: [u8; 2] = 122u16.to_le_bytes();
/// (R) The solo server answers within a frame or two.
const ANSWER_S: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Wait,
    /// Send [`REQUEST`].
    Ask,
    /// The server does not help.
    GiveUp,
}

/// What is known about the ground where the player is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Footing {
    /// There is land here, as opposed to a gap in the map.
    pub land: bool,
    /// The player was put on a floor, or left without one, since the server moved them.
    pub settled: bool,
    /// All the land in view is loaded.
    pub complete: bool,
    /// The player has fallen for so long that no floor will come.
    pub fell: bool,
    /// This place was shown before.
    pub entered: bool,
    /// A match, a house or a vehicle: whoever runs it says where the player is, and the server has
    /// no warpstone to offer there.
    pub guided: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Go,
    /// Stay in the air: a ship's deck or a car is not part of the land.
    Hover,
    /// Go back to where the server last put the player.
    Return,
    /// Without help there is nothing to play here.
    Help,
}

impl Footing {
    pub fn next(self) -> Next {
        let Self { land, settled, complete, fell, entered, guided } = self;
        let no_floor = !settled && complete;
        match guided {
            false if !land || no_floor || fell => Next::Help,
            true if !land && !entered => Next::Help,
            true if fell => Next::Return,
            true if no_floor => Next::Hover,
            _ => Next::Go,
        }
    }
}

/// Since when an answer is awaited. A refusal puts the player where they were, so being moved does
/// not end it, only ground under the feet does ([`Rescue::default`]).
#[derive(Default)]
pub struct Rescue(Option<f32>);

impl Rescue {
    /// The player has had no ground for `dt` more seconds.
    pub fn tick(&mut self, dt: f32) -> Step {
        let asked = self.0.is_some();
        let waited = self.0.get_or_insert(0.0);
        if !asked {
            return Step::Ask;
        }
        *waited += dt;
        if *waited > ANSWER_S { Step::GiveUp } else { Step::Wait }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_open_world_needs_a_floor() {
        let over_water = Footing { land: true, complete: true, ..Footing::default() };
        let gap = Footing { land: false, ..over_water };
        let fell = Footing { settled: true, fell: true, ..over_water };
        assert_eq!([over_water, gap, fell].map(Footing::next), [Next::Help; 3]);
        let matches = [over_water, gap, fell].map(|footing| Footing { guided: true, ..footing }.next());
        assert_eq!(matches, [Next::Hover, Next::Help, Next::Return]);
        // A car may leave the land for a while.
        assert_eq!(Footing { guided: true, entered: true, settled: true, ..gap }.next(), Next::Go);
    }

    #[test]
    fn it_asks_once_and_gives_up_after_a_while() {
        let mut rescue = Rescue::default();
        let steps: Vec<Step> = (0..80).map(|_| rescue.tick(0.1)).collect();
        assert_eq!(steps[0], Step::Ask);
        assert_eq!(steps.iter().filter(|step| **step == Step::Ask).count(), 1);
        assert_eq!((steps[40], steps[79]), (Step::Wait, Step::GiveUp));
    }
}
