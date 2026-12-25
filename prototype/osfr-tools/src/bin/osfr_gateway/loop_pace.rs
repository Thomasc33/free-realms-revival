//! Time the server's only loop took for itself. A pass longer than `LONGEST_TURN` kept every
//! session's datagrams waiting, so the excess counts against no peer's login, idle or retry time.
use super::*;

/// (R) One simulation tick: a pass this long is ordinary.
const LONGEST_TURN: Duration = Duration::from_millis(50);
/// (R) A datagram that took this long to answer (a login) ends the pass's reading: the others
/// get their tick and their packets before the next one is read.
pub(super) const SLOW_DATAGRAM: Duration = Duration::from_millis(10);
/// (R) A session that sent nothing readable for this long is over.
const IDLE_LIMIT: Duration = Duration::from_secs(60);

pub(super) struct LoopPace {
    /// When the last pass had read its input, and how long that pass went on afterwards.
    turn: Instant,
    rest: Duration,
    stalled: Duration,
    /// Datagrams from an address and port that has no session.
    pub(super) strays: u64,
}

/// What happened since the session's last readable datagram, for the log line when it is given up:
/// it tells a server that stood still from a line that carried nothing.
#[derive(Default)]
pub(super) struct Silence {
    longest_pass: Duration,
    undecodable: u32,
    /// `LoopPace::strays` when the silence began.
    strays: u64,
}

impl Silence {
    /// A datagram came from the session's address; `readable` ends the silence.
    pub(super) fn note(&mut self, readable: bool, strays: u64) {
        if readable {
            *self = Self { strays, ..Self::default() };
        } else {
            self.undecodable = self.undecodable.saturating_add(1);
        }
    }

    /// Counts only: no address, name or content.
    fn report(&self, strays: u64, unacknowledged: usize) -> serde_json::Value {
        json!({
            "event": "session_silent", "longest_pass_ms": self.longest_pass.as_millis() as u64,
            "unknown_port_packets": strays.saturating_sub(self.strays),
            "undecodable": self.undecodable, "unacknowledged": unacknowledged,
        })
    }
}

impl LoopPace {
    pub(super) fn new() -> Self {
        Self { turn: Instant::now(), rest: Duration::ZERO, stalled: Duration::ZERO, strays: 0 }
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

    /// As if the last pass had gone on for `rest` after it read its input.
    #[cfg(test)]
    pub(super) fn after(rest: Duration) -> Self {
        Self { rest, ..Self::new() }
    }
}

impl Server {
    /// Called once per pass, after its input is read at `read` (`now_ms`). Returns the clock that
    /// packet retries run on. A stall is added to the deadline of sessions still at login and to
    /// everyone's idle limit: what they sent meanwhile may still wait to be read.
    pub(super) fn settle_stall(&mut self, step_started: Instant, read: Instant, now_ms: u64) -> u64 {
        let excess = self.pace.settle(step_started, read);
        if !excess.is_zero() {
            for session in self.sessions.values_mut() {
                if !session.selected_character {
                    session.session_start += excess;
                }
                // Somebody read late in this pass was not kept waiting by all of it.
                session.last_activity = (session.last_activity + excess).min(read);
                session.silence.longest_pass = session.silence.longest_pass.max(excess + LONGEST_TURN);
            }
        }
        self.pace.peer_ms(now_ms)
    }

    pub(super) fn login_overdue(&self, session: &Session) -> bool {
        !session.selected_character
            && self.pace.turn.saturating_duration_since(session.session_start) > LOGIN_DEADLINE
    }

    /// Measured up to when this pass had read its input: what it did since kept the peers waiting.
    pub(super) fn is_idle(&self, session: &Session) -> bool {
        self.pace.turn.saturating_duration_since(session.last_activity) > IDLE_LIMIT
    }

    pub(super) fn tell_silence(&self, session: &Session) {
        event(session.silence.report(self.pace.strays, session.sender.pending_packets()));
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

    #[test]
    fn a_silence_counts_from_the_last_readable_datagram() {
        let mut silence = Silence::default();
        silence.note(false, 4);
        silence.note(true, 7);
        silence.longest_pass = Duration::from_millis(62_000);
        silence.note(false, 9);
        assert_eq!(silence.report(9, 3), json!({
            "event": "session_silent", "longest_pass_ms": 62_000, "unknown_port_packets": 2,
            "undecodable": 1, "unacknowledged": 3,
        }));
    }
}
