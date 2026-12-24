//! The anonymous player count: which file, if any, a start of the game downloads to be counted.
//!
//! GitHub counts the downloads of every release file. The release `player-count` holds one tiny file per
//! kind and system, and a start of the game downloads at most one of them a day. The kind says what the
//! day is for this installation: the first that is counted, the first in its month, in its week, in both, or just a
//! new day. `scripts/player_count.py` adds them up; `docs/Player-Count.md` explains it to players.
//!
//! All that is kept is one word or number in a file of its own: the player's choice, and with a yes the last
//! counted day. The file is the only place for the choice, so that "off" holds for every window at once.
//! Without a choice nobody is counted. In doubt nothing is sent: a player who is missing from the count does
//! less harm than one who is in it twice.
use std::{
    fmt,
    fs::{self, File},
    io,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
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

/// What the file says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    /// No file: the player was not asked, or did not choose.
    Nothing,
    Damaged,
    Off,
    /// Chosen for the first time, not counted yet.
    New,
    /// On again after "off": not a new player, but the last day is gone.
    Again,
    Counted(Day),
}

#[derive(Debug, PartialEq, Eq)]
enum Due {
    /// Counted already, or not to be counted.
    Nothing,
    /// The last day is not known or cannot be true (a wrong clock): start again from today, uncounted.
    Forget,
    Send(&'static str),
}

fn due(kept: Kept, today: Day) -> Due {
    let last = match kept {
        Kept::Nothing | Kept::Damaged | Kept::Off => return Due::Nothing,
        Kept::New => return Due::Send("first"),
        Kept::Again => return Due::Forget,
        Kept::Counted(day) => day,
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

/// One reader and writer at a time, in this program and among several. Never held while something is sent.
struct Turn {
    _here: MutexGuard<'static, ()>,
    _everywhere: Option<File>,
}

fn turn(file: &Path) -> Turn {
    static HERE: Mutex<()> = Mutex::new(());
    let here = HERE.lock().unwrap_or_else(PoisonError::into_inner);
    // A disk or system without locks must not keep "off" from being written.
    let lock = File::options().write(true).create(true).truncate(false).open(file.with_extension("lock"));
    Turn { _here: here, _everywhere: lock.ok().filter(|lock| lock.lock().is_ok()) }
}

fn read(file: &Path) -> io::Result<Kept> {
    match fs::metadata(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Kept::Nothing),
        Ok(found) if !found.is_file() || found.len() > 64 => return Ok(Kept::Damaged),
        found => found?,
    };
    let text = fs::read(file)?;
    Ok(match std::str::from_utf8(&text).map(str::trim) {
        Ok("off") => Kept::Off,
        Ok("new") => Kept::New,
        Ok("on") => Kept::Again,
        Ok(text) => Day::read(text).map_or(Kept::Damaged, Kept::Counted),
        Err(_) => Kept::Damaged,
    })
}

fn write(file: &Path, kept: Kept) -> io::Result<()> {
    let text = match kept {
        Kept::Nothing | Kept::Damaged => return Ok(()), // never written
        Kept::Off => "off".into(),
        Kept::New => "new".into(),
        Kept::Again => "on".into(),
        Kept::Counted(day) => day.0.to_string(),
    };
    let new = file.with_extension("new");
    fs::write(&new, text + "\n")?;
    fs::rename(&new, file).inspect_err(|_| drop(fs::remove_file(&new)))
}

/// What the player chose, or `None` while there is no choice (or none that can be read).
pub fn choice(file: &Path) -> Option<bool> {
    match read(file).ok()? {
        Kept::Nothing | Kept::Damaged => None,
        Kept::Off => Some(false),
        Kept::New | Kept::Again | Kept::Counted(_) => Some(true),
    }
}

/// Keep the player's choice. "Off" forgets the last counted day.
pub fn choose(file: &Path, on: bool) -> io::Result<()> {
    let _turn = turn(file);
    let kept = match (on, read(file)) {
        (false, _) => Kept::Off,
        (true, Ok(Kept::Nothing)) => Kept::New,
        (true, Ok(Kept::Off | Kept::Damaged)) => Kept::Again,
        (true, kept) => return kept.map(drop), // on already
    };
    write(file, kept)
}

/// What became of a request.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    /// GitHub answered with a redirect, and counted. Do not follow it: what comes after it does not matter.
    Counted,
    /// Surely not counted: GitHub was not reached, or answered with something else.
    Not(String),
    /// GitHub was reached, but no answer came back. It may have counted.
    Unknown(String),
}

/// The game has started: count it, if the player said yes and this is the installation's first start today.
/// `send` asks GitHub for the file with that name. `Ok` has the name of a file that was counted.
///
/// The day is written down before the request, and taken back only if GitHub surely did not count: a folder
/// that cannot be written to, a launcher that ends half way, or a lost answer then never counts anybody twice.
/// A day that was taken back is tried again at the next start, and so are its week and month.
pub fn played(
    file: &Path,
    now: SystemTime,
    system: System,
    send: impl FnOnce(&str) -> Sent,
) -> Result<Option<String>, String> {
    let Some(today) = Day::of(now) else { return Ok(None) };
    let text = |error: io::Error| format!("the last counted day: {error}");
    let counted = Kept::Counted(today);
    let (before, kind) = {
        let _turn = turn(file);
        let kept = read(file).map_err(text)?;
        let kind = match due(kept, today) {
            Due::Nothing => return Ok(None),
            Due::Forget => return write(file, counted).map(|()| None).map_err(text),
            Due::Send(kind) => kind,
        };
        write(file, counted).map_err(text)?;
        (kept, kind)
    };
    let asset = asset(kind, system);
    let error = match send(&asset) {
        Sent::Counted => return Ok(Some(asset)),
        Sent::Unknown(error) => return Err(format!("no answer, so this day is not tried again: {error}")),
        Sent::Not(error) => error,
    };
    let _turn = turn(file);
    // The player may have said "off" in the meantime.
    if read(file).map_err(text)? == counted {
        write(file, before).map_err(text)?;
    }
    Err(error)
}

#[cfg(test)]
mod tests;
