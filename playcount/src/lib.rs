//! The anonymous player count: which file, if any, a start of the game downloads to be counted.
//!
//! GitHub counts the downloads of every release file. The release `player-count` holds one tiny file per
//! kind and system, and a start of the game downloads at most one of them a day. The kind says what the
//! day is for this installation: the first ever, the first in its month, in its week, in both, or just a
//! new day. `scripts/player_count.py` adds them up; `docs/Player-Count.md` explains it to players.
//!
//! All that is kept is the last counted day, in a file of its own. In doubt nothing is sent: a player who
//! is missing from the count does less harm than one who is in it twice.
use std::{
    fmt, fs, io,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// The release with the files. It is never "latest": it is marked as a prerelease.
pub const TAG: &str = "player-count";
/// Every kind, the rarest first. A first day is also the first of its month and week, and so on down.
pub const KINDS: [&str; 5] = ["first", "month-week", "month", "week", "day"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Windows,
    Mac,
    Linux,
    Ios,
    Android,
}

impl System {
    pub const ALL: [Self; 5] = [Self::Windows, Self::Mac, Self::Linux, Self::Ios, Self::Android];

    pub fn name(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Mac => "mac",
            Self::Linux => "linux",
            Self::Ios => "ios",
            Self::Android => "android",
        }
    }
}

/// A day in UTC, counted from 1970-01-01, so that everybody's day ends at the same moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(i64);

impl Day {
    /// Before this feature existed: the clock is wrong.
    const EARLIEST: Self = Self(20_811);

    pub fn of(time: SystemTime) -> Option<Self> {
        let days = time.duration_since(UNIX_EPOCH).ok()?.as_secs() / 86_400;
        Some(Self(days as i64)).filter(|day| *day >= Self::EARLIEST)
    }

    /// Year, month and day, counting years from March.
    fn date(self) -> (i64, i64, i64) {
        let days = self.0 + 719_468;
        let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let from_march = (5 * of_year + 2) / 153;
        let month = if from_march < 10 { from_march + 3 } else { from_march - 9 };
        (year + era * 400 + i64::from(month <= 2), month, of_year - (153 * from_march + 2) / 5 + 1)
    }

    fn month(self) -> (i64, i64) {
        let (year, month, _) = self.date();
        (year, month)
    }

    /// Weeks run from Monday to Sunday, as in ISO 8601; 1970-01-01 was a Thursday.
    fn week(self) -> i64 {
        (self.0 + 3).div_euclid(7)
    }

    fn read(text: &str) -> Option<Self> {
        let day = Self(text.trim().parse().ok()?);
        (day >= Self::EARLIEST && day.0 < 3_000_000).then_some(day)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.date();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

/// What the file of an earlier start says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Last {
    Never,
    Counted(Day),
    Unreadable,
}

#[derive(Debug, PartialEq, Eq)]
enum Due {
    /// Counted already.
    Nothing,
    /// The file is no use (damaged, or written with a wrong clock): start again from today, uncounted.
    Forget,
    Send(&'static str),
}

fn due(last: Last, today: Day) -> Due {
    let last = match last {
        Last::Never => return Due::Send("first"),
        Last::Unreadable => return Due::Forget,
        Last::Counted(day) => day,
    };
    // A clock put right by a few minutes around midnight is no reason to forget anything.
    if last.0 > today.0 + 1 {
        return Due::Forget;
    }
    if last >= today {
        return Due::Nothing;
    }
    Due::Send(match (last.month() != today.month(), last.week() != today.week()) {
        (true, true) => "month-week",
        (true, false) => "month",
        (false, true) => "week",
        (false, false) => "day",
    })
}

/// The name of the file on GitHub.
pub fn asset(kind: &str, system: System) -> String {
    format!("{kind}-{}.txt", system.name())
}

fn read(file: &Path) -> io::Result<Last> {
    match fs::metadata(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Last::Never),
        Ok(found) if !found.is_file() || found.len() > 64 => return Ok(Last::Unreadable),
        found => found?,
    };
    let text = fs::read(file)?;
    let day = std::str::from_utf8(&text).ok().and_then(Day::read);
    Ok(day.map_or(Last::Unreadable, Last::Counted))
}

fn write(file: &Path, day: Day) -> io::Result<()> {
    let new = file.with_extension("new");
    fs::write(&new, format!("{}\n", day.0))?;
    fs::rename(&new, file).inspect_err(|_| drop(fs::remove_file(&new)))
}

/// The game has started: count it, if this is the installation's first start today. `send` downloads the
/// file with that name and says whether that worked. `Ok` has the name of a file that was sent.
///
/// The day is written down before the request, and taken back if the request fails: a folder that cannot
/// be written to, or a launcher that ends half way, then never counts anybody twice. After a failure the
/// next start tries again; the week and the month are still to be counted then, also on a later day.
pub fn played<E: fmt::Display>(
    file: &Path,
    now: SystemTime,
    system: System,
    send: impl FnOnce(&str) -> Result<(), E>,
) -> Result<Option<String>, String> {
    let Some(today) = Day::of(now) else { return Ok(None) };
    let text = |error: io::Error| format!("the last counted day: {error}");
    let last = read(file).map_err(text)?;
    let kind = match due(last, today) {
        Due::Nothing => return Ok(None),
        Due::Forget => return write(file, today).map(|()| None).map_err(text),
        Due::Send(kind) => kind,
    };
    write(file, today).map_err(text)?;
    let asset = asset(kind, system);
    let Err(error) = send(&asset) else { return Ok(Some(asset)) };
    let back = match last {
        Last::Counted(day) => write(file, day),
        _ => fs::remove_file(file),
    };
    back.map_err(text)?;
    Err(error.to_string())
}

#[cfg(test)]
mod tests;
