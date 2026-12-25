//! A log line for a save that kept the server's only loop, and so everybody, waiting on the disk.
//! It holds what kind of save it was and its time: no name, number or path.
use super::*;
use std::cell::RefCell;

/// (R) Ordinary saves take a few milliseconds; players notice a quarter of a second.
const SLOW: Duration = Duration::from_millis(250);
/// (R) One line for each kind in this time, but for one at least twice as slow as the last told.
const PAUSE: Duration = Duration::from_secs(10);

/// What was told last of one kind, and what was not told since.
struct Told {
    at: Instant,
    took: Duration,
    untold: u64,
}

#[derive(Default)]
struct SlowSaves(BTreeMap<&'static str, Told>);

impl SlowSaves {
    /// The line for a save that ended at `now`, if it is due. `untold` counts the slow ones before it
    /// that got no line.
    fn note(&mut self, kind: &'static str, took: Duration, now: Instant) -> Option<serde_json::Value> {
        if took < SLOW {
            return None;
        }
        let mut untold = 0;
        if let Some(told) = self.0.get_mut(kind) {
            if now.saturating_duration_since(told.at) < PAUSE && took < told.took * 2 {
                told.untold += 1;
                return None;
            }
            untold = told.untold;
        }
        self.0.insert(kind, Told { at: now, took, untold: 0 });
        Some(json!({"event": "slow_save", "kind": kind, "ms": took.as_millis() as u64, "untold": untold}))
    }
}

thread_local! {
    /// All saves of a server are made on its one thread.
    static SEEN: RefCell<SlowSaves> = RefCell::default();
}

/// Do `save` and tell if it was slow, whether it worked or not.
pub(super) fn timed<T>(kind: &'static str, save: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let done = save();
    let now = Instant::now();
    if let Some(line) = SEEN.with_borrow_mut(|seen| seen.note(kind, now.duration_since(began), now)) {
        event(line);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_disk_is_told_without_flooding_the_log() {
        let (ms, start) = (Duration::from_millis, Instant::now());
        let mut seen = SlowSaves::default();
        let mut told = |kind, took, at| seen.note(kind, ms(took), start + ms(at)).map(|line| (line["ms"].as_u64(), line["untold"].as_u64()));
        assert_eq!(told("position", 249, 0), None);
        assert_eq!(told("position", 300, 1_000), Some((Some(300), Some(0))));
        assert_eq!(told("position", 400, 2_000), None);
        assert_eq!(told("character", 400, 2_500), Some((Some(400), Some(0))), "each kind for itself");
        assert_eq!(told("position", 55_000, 9_000), Some((Some(55_000), Some(1))), "a much slower one at once");
        assert_eq!(told("position", 300, 18_000), None);
        assert_eq!(told("position", 300, 19_000), Some((Some(300), Some(1))));
    }
}
