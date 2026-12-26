//! The time of day (family 52). Readers in the client: `00bd1700`, `00bd1830`; `game_clock` writes the answer.
use super::Reader;

/// The server's word on the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// Seconds since 1970, as the game counts them. The hour of the day is the local one of this moment.
    pub time: i64,
    /// Game seconds in a second.
    pub rate: i32,
}

/// Ask for it. What the client says of its own time is not looked at.
pub fn ask() -> Vec<u8> {
    [&52u16.to_le_bytes()[..], &[0; 13]].concat()
}

pub fn read(message: &[u8]) -> Option<Clock> {
    let mut r = Reader(message);
    if r.u16()? != 52 {
        return None;
    }
    let clock = Clock { time: i64::try_from(r.u64()?).ok()?, rate: r.i32()? };
    // With the last flag the client's own clock stands still.
    let runs = r.take(1)? == [0];
    (runs && (0..=86_400).contains(&clock.rate)).then_some(clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_servers_answer_reads_back() {
        let clock = osfr_tools::game_clock::GameClock::default();
        let answer = clock.sync_reply(1_792_540_800);
        assert_eq!(read(&answer), Some(Clock { time: 4_569_433_040, rate: 8 }));
        assert!((0..answer.len()).all(|length| read(&answer[..length]).is_none()));
    }
}
