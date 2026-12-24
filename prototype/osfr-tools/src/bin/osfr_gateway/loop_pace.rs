//! Time the server's only loop took for itself. A pass longer than `LONGEST_TURN` kept every
//! session's datagrams waiting, so the excess counts against no peer's login or retry time.
use super::*;

/// (R) One simulation tick: a pass this long is ordinary.
const LONGEST_TURN: Duration = Duration::from_millis(50);
/// (R) A datagram that took this long to answer (a login) ends the pass's reading: the others
/// get their tick and their packets before the next one is read.
pub(super) const SLOW_DATAGRAM: Duration = Duration::from_millis(10);

pub(super) struct LoopPace {
    /// When the last pass had read its input, and how long that pass went on afterwards.
    turn: Instant,
    rest: Duration,
    stalled: Duration,
}

impl LoopPace {
    pub(super) fn new() -> Self {
        Self { turn: Instant::now(), rest: Duration::ZERO, stalled: Duration::ZERO }
    }

    /// This pass began at `step_started` and had read its input at `read`. Returns the time beyond
    /// an ordinary pass since the last call. Time in which nobody ran the server is not a stall of
    /// the loop. `read` is also the pass's `now_ms`, so the peers' clock never runs backwards.
    fn settle(&mut self, step_started: Instant, read: Instant) -> Duration {
        let reading = read.saturating_duration_since(step_started);
        let excess = (std::mem::take(&mut self.rest) + reading).saturating_sub(LONGEST_TURN);
        self.turn = read;
        self.stalled += excess;
        excess
    }

    /// Server time without the loop's own stalls.
    fn peer_ms(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.stalled.as_millis() as u64)
    }

    pub(super) fn pass_ended(&mut self) {
        self.rest = self.turn.elapsed();
    }
}

impl Server {
    /// Called once per pass, after its input is read at `read` (`now_ms`). Returns the clock that
    /// packet retries run on; sessions still at login have a stall added to their deadline.
    pub(super) fn settle_stall(&mut self, step_started: Instant, read: Instant, now_ms: u64) -> u64 {
        let excess = self.pace.settle(step_started, read);
        if !excess.is_zero() {
            for session in self.sessions.values_mut().filter(|s| !s.selected_character) {
                session.session_start += excess;
            }
        }
        self.pace.peer_ms(now_ms)
    }

    pub(super) fn login_overdue(&self, session: &Session) -> bool {
        !session.selected_character
            && self.pace.turn.saturating_duration_since(session.session_start) > LOGIN_DEADLINE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_loop_does_not_use_up_a_peers_time() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let mut pace = LoopPace::new();
        assert_eq!(pace.settle(start, start + ms(30)), Duration::ZERO);
        assert_eq!(pace.peer_ms(1_000), 1_000);
        // Six seconds in one pass count as one ordinary pass.
        assert_eq!(pace.settle(start, start + ms(6_000)), ms(5_950));
        assert_eq!(pace.peer_ms(7_000), 1_050);
        // What the last pass did after reading belongs to the same wait.
        pace.rest = ms(40);
        assert_eq!(pace.settle(start, start + ms(30)), ms(20));
        assert_eq!(pace.settle(start, start + ms(30)), Duration::ZERO);
        assert_eq!(pace.peer_ms(7_100), 1_130);

        // Pass after pass on one reading each, long ones included, the clock only moves forward.
        let (mut pace, mut began, mut last) = (LoopPace::new(), start, 0);
        for (reading, rest) in [(5, 5), (3_000, 700), (51, 0), (0, 0), (60_000, 49), (1, 2_000), (0, 1)] {
            let read = began + ms(reading);
            pace.settle(began, read);
            let peer = pace.peer_ms(read.duration_since(start).as_millis() as u64);
            assert!(peer >= last, "{peer} after {last}");
            last = peer;
            pace.rest = ms(rest);
            began = read + ms(rest);
        }
    }
}
