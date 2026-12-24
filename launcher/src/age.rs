//! Who may play with others. Players under `MIN_AGE` play their own world on their own computer; joining,
//! hosting for others, listing and the shared ID are for the rest. The phone app uses the same rule, the
//! same words and the same saved field.
//!
//! The month and year of birth are never kept, logged or sent: only the outcome and the day it was given.
//! This is the launcher's own rule. A server cannot check it.
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// The sign-in service has the same number (`MIN_AGE` in `identity/wrangler.toml`).
pub const MIN_AGE: i32 = 16;
/// The field in launcher.json: `{"allowed": false, "day": "2026-12-23"}`.
pub const FIELD: &str = "play_with_others";

// The question names no limit and does not say what an answer leads to.
pub const QUESTION_TITLE: &str = "One question first";
pub const QUESTION: &str = "Which month and year were you born?";
pub const QUESTION_NOTE: &str = "The month and year are not saved and not sent to anyone.";
pub const CHECK_TITLE: &str = "Please check";
pub const SOLO_TITLE: &str = "Your own world is open to you";
pub const SOLO: [&str; 2] = [
    "You can play your own world on this computer, with everything in it. Your characters and all they have stay as they are.",
    "Playing with others is not open here for now. To play, choose your own world and press PLAY.",
];
pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];

/// Year, month and day, in UTC as at the sign-in service.
pub type Day = (i32, u32, u32);

pub fn check(month: u32, year: i32) -> String {
    let month = MONTHS.get((month as usize).wrapping_sub(1)).unwrap_or(&"");
    format!("You entered {month} {year}. Is that right?")
}

pub fn today() -> Day {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    day((seconds / 86_400) as i64)
}

/// The date this many days after 1970-01-01, counting years from March.
pub fn day(days: i64) -> Day {
    let days = days + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    ((year + era * 400 + i64::from(month <= 2)) as i32, month as u32, day as u32)
}

/// The year as typed, if somebody can have been born in that month. The sign-in service takes the same years.
pub fn birth_year(month: u32, year: &str, today: Day) -> Option<i32> {
    let digits = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
    let year = year.parse().ok().filter(|_| digits)?;
    let past = (year, month) <= (today.0, today.1) && year >= today.0 - 120;
    (past && (1..=12).contains(&month)).then_some(year)
}

/// What is kept of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub allowed: bool,
    pub day: Day,
}

impl Answer {
    /// As at the sign-in service, whoever may still have the birthday to come counts as younger: here that is
    /// somebody whose birthday is in this very month.
    pub fn new(month: u32, year: i32, today: Day) -> Self {
        let months = (today.0 - year) * 12 + today.1 as i32 - month as i32;
        Self { allowed: months > MIN_AGE * 12, day: today }
    }

    /// Solo only is asked again after a year, and not before.
    pub fn stands(&self, today: Day) -> bool {
        self.allowed || today < (self.day.0 + 1, self.day.1, self.day.2)
    }

    pub fn saved(&self) -> Value {
        let (year, month, day) = self.day;
        serde_json::json!({ "allowed": self.allowed, "day": format!("{year:04}-{month:02}-{day:02}") })
    }

    /// Of the answers of two launcher windows: "solo only" for as long as it stands, else the later one.
    pub fn of_two(one: Option<Self>, other: Option<Self>, today: Day) -> Option<Self> {
        [one, other].into_iter().flatten().max_by_key(|answer| (!answer.allowed && answer.stands(today), answer.day))
    }
    /// Anything unreadable counts as never asked.
    pub fn read(saved: &Value) -> Option<Self> {
        let mut parts = saved["day"].as_str()?.splitn(3, '-');
        let year = parts.next()?.parse().ok().filter(|year| (1970..=9999).contains(year))?;
        let mut part = |most| parts.next()?.parse().ok().filter(|n| (1..=most).contains(n));
        let day = (year, part(12)?, part(31)?);
        Some(Self { allowed: saved["allowed"].as_bool()?, day })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_birth_month_gives_an_outcome_and_only_that_is_kept() {
        assert_eq!(day(0), (1970, 1, 1));
        assert_eq!(day(19_782), (2024, 2, 29));
        assert_eq!(day(20_810), (2026, 12, 23));
        let today = (2026, 12, 23);
        // Turned 16 last month; this month leaves it open; next month; and across a new year.
        for (month, year, allowed) in [(11, 2010, true), (12, 2010, false), (1, 2011, false), (12, 2009, true)] {
            assert_eq!(Answer::new(month, year, today).allowed, allowed, "{month} {year}");
        }
        assert!(Answer::new(12, 2010, (2027, 1, 1)).allowed);
        for (month, year) in [(0, "2009"), (13, "2009"), (3, "209"), (3, "+209"), (3, "1905"), (3, "2027"), (3, "")] {
            assert_eq!(birth_year(month, year, today), None, "{month} {year}");
        }
        assert_eq!(birth_year(12, "2026", (2026, 11, 1)), None);
        assert_eq!(birth_year(3, "2009", today), Some(2009));

        let solo = Answer::new(3, 2015, today);
        assert_eq!(solo.saved().to_string(), r#"{"allowed":false,"day":"2026-12-23"}"#);
        assert_eq!(Answer::read(&solo.saved()), Some(solo));
        // Asked again a year later, not sooner, and not because the clock went back.
        assert!(solo.stands((2027, 12, 22)) && solo.stands((2020, 1, 1)) && !solo.stands((2027, 12, 23)));
        let leap = Answer { allowed: false, day: (2028, 2, 29) };
        assert!(leap.stands((2029, 2, 28)) && !leap.stands((2029, 3, 1)));
        assert!(Answer::new(3, 1990, today).stands((2090, 1, 1)));
        for junk in [r#"null"#, r#"{"allowed":true}"#, r#"{"allowed":1,"day":"2026-12-23"}"#, r#"{"allowed":true,"day":"2026-13-01"}"#] {
            assert_eq!(Answer::read(&serde_json::from_str(junk).unwrap()), None, "{junk}");
        }
    }
}
