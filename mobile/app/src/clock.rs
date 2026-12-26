//! What time of day it is in the game: the server's time, running on between its answers.
use freerealms_net::wire::clock::Clock;
use std::time::Instant;

/// (R) Without a server it is early afternoon.
pub const USUAL: f32 = 13.0;
/// (R) Seconds between two questions. The phone's own clock stands still while it sleeps.
pub const ASK_S: f32 = 60.0;

pub struct Running {
    clock: Clock,
    since: Instant,
}

impl Running {
    pub fn new(clock: Clock) -> Self {
        Self { clock, since: Instant::now() }
    }

    /// 0 to 24. As in the client (`010bd270`) it is the hour in the player's own time zone, so a phone and
    /// a computer beside each other have the same.
    pub fn hour(&self) -> f32 {
        let run = self.since.elapsed().as_secs_f64() * f64::from(self.clock.rate);
        let second = local_second(self.clock.time.saturating_add(run as i64));
        ((second as f64 + run.fract()) / 3600.0) as f32 % 24.0
    }
}

/// Second of the day at `time` where the player is.
#[cfg(unix)]
fn local_second(time: i64) -> i64 {
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    let known = libc::time_t::try_from(time).is_ok_and(|time| {
        // SAFETY: both point to values that live through the call.
        !unsafe { libc::localtime_r(&time, &mut parts) }.is_null()
    });
    if known {
        i64::from(parts.tm_hour) * 3600 + i64::from(parts.tm_min) * 60 + i64::from(parts.tm_sec)
    } else {
        time.rem_euclid(86_400)
    }
}

#[cfg(not(unix))]
fn local_second(time: i64) -> i64 {
    time.rem_euclid(86_400)
}
