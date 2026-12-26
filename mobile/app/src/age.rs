//! Who may play with others. Players under [`MIN_AGE`] play their own world only. The rule, the words (in
//! `mobile/README.md`) and the saved field are the launcher's (`launcher/src/age.rs`).
//!
//! The month and year of birth are never kept, logged or sent: only the outcome and the day it was given.
//! This is the app's own rule. A server cannot check it.
use freerealms_net::{Character, CharacterRow, Client, NativeCreation, Realm, Solo, Verdict};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

pub const MIN_AGE: i32 = 16;
/// The field in `settings.json`: `{"allowed": false, "day": "2026-12-23"}`.
const FIELD: &str = "play_with_others";
/// Beside the save, not in it: the answer belongs to this device and does not travel with a world.
const FILE: &str = "settings.json";

/// Year, month and day, in UTC as in the launcher.
pub type Day = (i32, u32, u32);

/// Whether this device may contact another server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Open,
    /// Nobody has answered yet, or not for a year: closed until the question is answered.
    Ask,
    /// Closed, and the question is not asked again yet.
    OwnWorld,
}

/// Where to play.
pub enum Place<'a> {
    Own(&'a Solo),
    /// Any other server, also one that seems to be on this device: it may be a tunnel.
    Other(&'a Realm),
}

/// An answer that closes the gate and that this device had no room for, with its folder. It counts
/// until the app ends, or a full disk would let the player try another year.
static UNSAVED: Mutex<Option<(PathBuf, Answer)>> = Mutex::new(None);

fn unsaved(folder: &Path) -> Option<Answer> {
    let mut kept = UNSAVED.lock().unwrap_or_else(PoisonError::into_inner);
    let (_, answer) = kept.as_ref().filter(|(place, _)| place == folder)?;
    let answer = *answer;
    if answer.save(folder).is_ok() {
        *kept = None;
    }
    Some(answer)
}

/// The gate for everything that contacts another server, `characters` and `server_identity` too.
/// `folder` is the one of `Config::save`.
pub fn gate(folder: &Path, today: Day) -> Gate {
    match unsaved(folder).or_else(|| Answer::read(&settings(folder)[FIELD])) {
        Some(answer) if answer.allowed => Gate::Open,
        Some(answer) if answer.stands(today) => Gate::OwnWorld,
        _ => Gate::Ask,
    }
}

/// The only way into a world.
pub fn enter(place: Place, who: Character, folder: &Path) -> Result<Client, String> {
    match place {
        Place::Own(solo) => Client::connect(solo.realm(), who),
        Place::Other(realm) => {
            open(folder)?;
            Client::connect(realm, who)
        }
    }
}

/// The identity another server shows.
pub fn server_identity(broker: SocketAddr, folder: &Path) -> Result<[u8; 32], String> {
    open(folder)?;
    freerealms_net::server_identity(broker)
}

/// The player's characters on another server.
pub fn characters(realm: &Realm, folder: &Path) -> Result<Vec<CharacterRow>, String> {
    open(folder)?;
    freerealms_net::characters(realm)
}

/// Make a character there. Its guid, or why the server refuses.
pub fn create(realm: &Realm, new: &NativeCreation, folder: &Path) -> Result<Result<u64, Verdict>, String> {
    open(folder)?;
    freerealms_net::create(realm, new)
}

fn open(folder: &Path) -> Result<(), String> {
    let open = gate(folder, today()) == Gate::Open;
    open.then_some(()).ok_or_else(|| "Playing with others is not open here for now.".into())
}

fn settings(folder: &Path) -> Value {
    let text = std::fs::read(folder.join(FILE)).unwrap_or_default();
    serde_json::from_slice(&text).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

pub fn today() -> Day {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    day((seconds / 86_400) as i64)
}

/// The date this many days after 1970-01-01, counting years from March.
fn day(days: i64) -> Day {
    let days = days + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    ((year + era * 400 + i64::from(month <= 2)) as i32, month as u32, day as u32)
}

/// The year as typed, if somebody can have been born in that month.
pub fn birth_year(month: u32, year: &str, today: Day) -> Option<i32> {
    let digits = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
    let year = year.parse().ok().filter(|_| digits)?;
    let past = (year, month) <= (today.0, today.1) && year >= today.0 - 120;
    (past && (1..=12).contains(&month)).then_some(year)
}

/// What is kept of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    allowed: bool,
    day: Day,
}

impl Answer {
    /// Whoever may still have the birthday to come counts as younger: somebody whose birthday is in this
    /// very month.
    pub fn new(month: u32, year: i32, today: Day) -> Self {
        let months = (today.0 - year) * 12 + today.1 as i32 - month as i32;
        Self { allowed: months > MIN_AGE * 12, day: today }
    }

    /// Own world only is asked again after a year, and not before.
    fn stands(&self, today: Day) -> bool {
        self.allowed || today < (self.day.0 + 1, self.day.1, self.day.2)
    }

    /// Keep it: only an answer that opens the gate can fail here.
    pub fn give(self, folder: &Path) -> std::io::Result<()> {
        self.save(folder).or_else(|error| {
            if self.allowed {
                return Err(error);
            }
            log::error!("the settings: {error}");
            *UNSAVED.lock().unwrap_or_else(PoisonError::into_inner) = Some((folder.into(), self));
            Ok(())
        })
    }

    /// Put it into the settings, next to whatever else is there.
    fn save(&self, folder: &Path) -> std::io::Result<()> {
        let (year, month, day) = self.day;
        let mut all = settings(folder);
        all[FIELD] = json!({ "allowed": self.allowed, "day": format!("{year:04}-{month:02}-{day:02}") });
        std::fs::create_dir_all(folder)?;
        let new = folder.join("settings.json.new");
        std::fs::write(&new, all.to_string())?;
        std::fs::rename(new, folder.join(FILE))
    }

    /// Anything unreadable counts as never asked.
    fn read(saved: &Value) -> Option<Self> {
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
    fn others_are_closed_until_an_old_enough_answer_and_only_the_outcome_is_kept() {
        let folder = std::env::temp_dir().join(format!("fr-app-age-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(FILE);
        assert_eq!((day(19_782), day(20_810)), ((2024, 2, 29), (2026, 12, 23)));
        let today = (2026, 12, 23);
        assert_eq!(gate(&folder, today), Gate::Ask, "never asked");
        for junk in ["", "[1]", r#"{"play_with_others":{"allowed":true}}"#, r#"{"play_with_others":{"allowed":1,"day":"2026-12-23"}}"#] {
            std::fs::write(&file, junk).unwrap();
            assert_eq!(gate(&folder, today), Gate::Ask, "{junk}");
        }

        // The month of the 16th birthday still counts as under 16.
        std::fs::write(&file, r#"{"other":1}"#).unwrap();
        Answer::new(12, 2010, today).save(&folder).unwrap();
        let kept = std::fs::read_to_string(&file).unwrap();
        assert_eq!(kept, r#"{"other":1,"play_with_others":{"allowed":false,"day":"2026-12-23"}}"#);
        assert_eq!(gate(&folder, today), Gate::OwnWorld);
        assert_eq!(gate(&folder, (2027, 12, 22)), Gate::OwnWorld);
        assert_eq!(gate(&folder, (2027, 12, 23)), Gate::Ask, "asked again after a year");

        Answer::new(11, 2010, today).save(&folder).unwrap();
        assert_eq!(gate(&folder, (2090, 1, 1)), Gate::Open);

        // No room to save "too young": it counts anyway, and is saved once there is room.
        let full = folder.join("full");
        std::fs::write(&full, "").unwrap();
        assert!(Answer::new(1, 2000, today).give(&full).is_err());
        Answer::new(12, 2010, today).give(&full).unwrap();
        assert_eq!(gate(&full, today), Gate::OwnWorld);
        std::fs::remove_file(&full).unwrap();
        assert_eq!((gate(&full, today), full.join(FILE).exists()), (Gate::OwnWorld, true));

        // A closed gate contacts nobody.
        std::fs::remove_file(&file).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let broker = server.local_addr().unwrap();
        let (server_id, key, login_key) = ([0; 32], [1; 32], [0; 16]);
        let realm = Realm { login: broker, broker, server_id, handle: "somebody".into(), key, login_key };
        assert!(server_identity(broker, &folder).is_err() && characters(&realm, &folder).is_err());
        assert!(enter(Place::Other(&realm), Character::First, &folder).is_err());
        let [first_name, last_name, temporary_first_name, temporary_last_name] = Default::default();
        let new = NativeCreation { first_name, last_name, temporary_first_name, temporary_last_name, choices: [0; 21] };
        assert!(create(&realm, &new, &folder).is_err());
        assert!(server.accept().is_err(), "a connection came");
        std::fs::remove_dir_all(folder).unwrap();

        assert_eq!(birth_year(3, "2009", today), Some(2009));
        for (month, year) in [(0, "2009"), (13, "2009"), (3, "+209"), (3, "1905"), (1, "2027")] {
            assert_eq!(birth_year(month, year, today), None, "{month} {year}");
        }
    }
}
