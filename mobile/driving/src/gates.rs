//! Which checkpoints are worth a claim. The server counts every claim of a race against a limit
//! (`max_claims`: 128 on Wildwood, where three clean laps take 93), also those that it refuses, and it
//! does not say that it refused one. So the same checkpoint is claimed again only when that can help.
use std::collections::HashMap;

#[derive(Default)]
pub struct Gates {
    /// The claims of this lap: how many different ones there were by then, and when.
    claimed: HashMap<usize, (usize, u32)>,
    /// When the car last went through each. The time is the number of crossings.
    crossed: HashMap<usize, u32>,
    time: u32,
    laps: u32,
    last: Option<usize>,
}

impl Gates {
    /// The car goes through one, either way: the server does not ask which. Whether to claim it: the first
    /// time in a lap, and after that only with another one behind it that is new. That one may be the one
    /// for which the server refused all that came later. So driving to and fro at one place costs at most
    /// one more claim for each checkpoint there, until a new one is reached.
    ///
    /// Once all are claimed none is new, but the server may still have refused some: also more than half of
    /// a round, of the track's `all`, makes one worth another claim.
    pub fn cross(&mut self, gate: usize, all: usize) -> bool {
        self.last = Some(gate);
        self.time += 1;
        let known = self.claimed.len();
        let helps = self.claimed.get(&gate).is_none_or(|(seen, then)| {
            known > *seen || self.crossed.values().filter(|time| *time > then).count() * 2 > all
        });
        self.crossed.insert(gate, self.time);
        if helps {
            let new = usize::from(!self.claimed.contains_key(&gate));
            self.claimed.insert(gate, (known + new, self.time));
        }
        helps
    }

    /// How many laps the server counted. The last checkpoint ended the old one.
    pub fn lap(&mut self, laps: u32) {
        if laps > self.laps {
            self.laps = laps;
            self.claimed.clear();
            self.claimed.extend(self.last.map(|gate| (gate, (1, self.time))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The server's rule, with no more than `most` claims: `gates` in order, or with a `finish` that wants so
    /// many others before it.
    #[derive(Default)]
    struct Server {
        gates: usize,
        finish: Option<(usize, usize)>,
        covered: HashSet<usize>,
        next: usize,
        laps: u32,
        claims: u32,
        most: u32,
    }

    impl Server {
        fn new(gates: usize, finish: Option<(usize, usize)>) -> Self {
            Self { gates, finish, most: 128, ..Self::default() }
        }

        fn drive(&mut self, gates: &mut Gates, gate: usize) {
            if gates.cross(gate, self.gates) {
                self.claims += 1;
                if self.claims <= self.most {
                    self.claim(gate);
                }
            }
            gates.lap(self.laps);
        }

        fn claim(&mut self, gate: usize) {
            match self.finish {
                Some((finish, least)) if gate == finish => {
                    if self.covered.len() >= least {
                        self.covered.clear();
                        self.laps += 1;
                    }
                }
                Some(_) => drop(self.covered.insert(gate)),
                None if gate == self.next => {
                    self.next = (gate + 1) % self.gates;
                    self.laps += u32::from(self.next == 0);
                }
                None => {}
            }
        }
    }

    #[test]
    fn driving_to_and_fro_costs_no_race() {
        let (mut server, mut gates) = (Server::new(31, None), Gates::default());
        for lap in 0..3 {
            for gate in 0..31 {
                server.drive(&mut gates, gate);
                // Lost its way: back and forth at one place in every lap, twenty times.
                for _ in 0..if gate % 30 == 12 { 20 } else { 0 } {
                    [gate, gate - 1, gate - 1, gate].iter().for_each(|&gate| server.drive(&mut gates, gate));
                }
            }
            assert_eq!(server.laps, lap + 1);
        }
        assert!(server.claims <= 93 + 6, "{}", server.claims);

        // One missed, the car turns round for it; another time it goes round once more.
        let (mut server, mut gates) = (Server::new(31, None), Gates::default());
        for gate in [0, 1, 3, 3, 2, 2, 3] {
            server.drive(&mut gates, gate);
        }
        assert_eq!(server.next, 4);
        for gate in (4..31).chain((0..31).filter(|gate| *gate != 5)).chain(0..31).chain(0..31) {
            server.drive(&mut gates, gate);
        }
        assert!(server.laps == 3, "{} laps, {} claims", server.laps, server.claims);
    }

    /// All were claimed and the server still waits for one that it refused.
    #[test]
    fn a_race_that_went_wrong_for_long_can_finish() {
        let two_missed = (0..31).filter(|gate| *gate != 5).chain((0..31).filter(|gate| *gate != 8));
        let wrong_way = (0..31).rev().chain([30, 29, 29, 30]);
        for start in [two_missed.collect::<Vec<_>>(), wrong_way.collect()] {
            let (mut server, mut gates) = (Server { most: 279, ..Server::new(31, None) }, Gates::default());
            start.into_iter().chain((0..5).flat_map(|_| 0..31)).for_each(|gate| server.drive(&mut gates, gate));
            assert!(server.laps >= 3, "{} laps, {} claims", server.laps, server.claims);
        }
    }

    /// Backwards from the grid, then the right way: over the finish line of Tangletrack and of Frost Ridge,
    /// and through the last checkpoints of Wildwood.
    #[test]
    fn who_starts_backwards_can_finish() {
        let tracks = [(38, Some((37, 30)), 2, 1), (16, Some((15, 13)), 5, 1), (31, None, 3, 1), (31, None, 3, 2)];
        for (gates, finish, laps, back) in tracks {
            let (mut server, mut seen) = (Server::new(gates, finish), Gates::default());
            let behind = gates - back..gates;
            let way = behind.clone().rev().chain(behind);
            way.chain((0..laps).flat_map(|_| 0..gates)).for_each(|gate| server.drive(&mut seen, gate));
            assert_eq!(server.laps, laps, "{gates} checkpoints, {back} of them backwards");
        }
    }
}
