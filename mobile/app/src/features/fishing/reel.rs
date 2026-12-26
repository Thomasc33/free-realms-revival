//! The fight on the line: hold to reel, let go when the line is about to snap.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reel {
    /// How far the fish still is, 1 at the bite.
    pub out: f32,
    /// The line snaps at 1.
    pub strain: f32,
    time: f32,
    /// Of the fish, 1 to 4.
    size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pull {
    On,
    Landed,
    Snapped,
    /// The fish had all the time it needed.
    Lost,
}

impl Reel {
    /// The server lets the fish go 12 s after the hook; a little earlier here, for the message to
    /// arrive.
    pub const TIME: f32 = 11.0;

    /// `since`: seconds since the hook.
    pub fn new(size: u32, since: f32) -> Self {
        Self { out: 1.0, strain: 0.15, time: since, size: size.clamp(1, 4) as f32 }
    }

    /// (R) All of it: a small fish needs one pause, a huge one a few.
    pub fn step(&mut self, held: bool, dt: f32) -> Pull {
        self.time += dt;
        let fight = 0.8 + 0.4 * (self.time * 2.4).sin();
        if held {
            self.strain += (0.32 + 0.06 * self.size) * fight * dt;
            self.out -= 0.33 / (0.88 + 0.12 * self.size) * dt;
        } else {
            self.strain = (self.strain - 0.75 * dt).max(0.0);
            self.out = (self.out + 0.04 * self.size * dt).min(1.0);
        }
        match () {
            _ if self.strain >= 1.0 => Pull::Snapped,
            _ if self.out <= 0.0 => Pull::Landed,
            _ if self.time >= Self::TIME => Pull::Lost,
            _ => Pull::On,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Reel until the strain is at `limit`, let go until it is low again.
    fn play(size: u32, limit: f32) -> (Pull, f32) {
        let mut reel = Reel::new(size, 0.0);
        let mut held = true;
        loop {
            held = if held { reel.strain < limit } else { reel.strain < 0.2 };
            let end = reel.step(held, DT);
            if end != Pull::On {
                return (end, reel.time);
            }
        }
    }

    #[test]
    fn a_careful_player_lands_every_fish_and_a_greedy_one_snaps_the_line() {
        for size in 1..=4 {
            let (end, time) = play(size, 0.8);
            assert_eq!(end, Pull::Landed, "size {size} after {time} s");
            assert!((3.0..10.0).contains(&time), "size {size} took {time} s");
            assert_eq!(play(size, 2.0).0, Pull::Snapped, "size {size}");
        }
        // Nobody pulls: the fish goes before the server says so.
        let mut reel = Reel::new(1, 0.0);
        while reel.step(false, DT) == Pull::On {}
        assert!(reel.time >= Reel::TIME && reel.time < 12.0);
    }
}
