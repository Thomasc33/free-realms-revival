use super::*;
use std::{path::PathBuf, time::Duration};

fn at(day: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(day as u64 * 86_400 + 60)
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("playcount-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn play(file: &Path, day: i64) -> Option<String> {
    played(file, at(day), System::Mac, |_| Sent::Counted).unwrap()
}

/// 2026-12-28 is a Monday, 2027-01-01 a Friday in the same week, 2027-02-01 a Monday.
const MONDAY: i64 = 20_815;

#[test]
fn a_day_is_the_first_of_its_month_its_week_both_or_neither() {
    assert_eq!(Day(MONDAY).to_string(), "2026-12-28");
    assert_eq!(Day(19_782).to_string(), "2024-02-29");
    let new_year = MONDAY + 4;
    assert_eq!(Day(new_year).to_string(), "2027-01-01");
    let february = MONDAY + 35;
    assert_eq!(Day(february).to_string(), "2027-02-01");
    for (last, today, kind) in [
        (MONDAY, MONDAY + 1, "day"),
        (MONDAY - 1, MONDAY, "week"),        // Sunday to Monday
        (new_year - 1, new_year, "month"),   // a new year inside one ISO week
        (february - 1, february, "month-week"),
        (MONDAY, MONDAY + 365, "month-week"), // the same week of the year, a year later
    ] {
        assert_eq!(due(Kept::Counted(Day(last)), Day(today)), Due::Send(kind), "{last} {today}");
    }
    assert_eq!(asset("month-week", System::Ios), "month-week-ios.txt");
}

#[test]
fn a_day_is_counted_once_and_a_failure_is_tried_again() {
    let folder = folder("once");
    let file = folder.join("player-count.txt");
    assert_eq!((choice(&file), play(&file, MONDAY - 1)), (None, None), "nobody is counted before choosing");
    choose(&file, true).unwrap();
    assert_eq!(play(&file, MONDAY - 1).as_deref(), Some("first-mac.txt"));
    choose(&file, true).unwrap(); // the same answer again changes nothing
    assert_eq!(play(&file, MONDAY - 1), None);
    // Monday offline: nothing is counted, the file is as before, and Tuesday still brings the week.
    let before = fs::read(&file).unwrap();
    assert_eq!(played(&file, at(MONDAY), System::Mac, |_| Sent::Not("offline".into())), Err("offline".into()));
    assert_eq!(fs::read(&file).unwrap(), before);
    assert_eq!(play(&file, MONDAY + 1).as_deref(), Some("week-mac.txt"));
    // After a first start offline the next one is still the first.
    fs::remove_file(&file).unwrap();
    choose(&file, true).unwrap();
    assert!(played(&file, at(MONDAY), System::Mac, |_| Sent::Not("offline".into())).is_err());
    assert_eq!(play(&file, MONDAY).as_deref(), Some("first-mac.txt"));
    // GitHub was reached but its answer got lost: it may have counted, so the day stays noted.
    assert!(played(&file, at(MONDAY + 1), System::Mac, |_| Sent::Unknown("timeout".into())).is_err());
    assert_eq!(play(&file, MONDAY + 1), None);
    assert_eq!(play(&file, MONDAY + 2).as_deref(), Some("day-mac.txt"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn off_wins_also_over_a_request_on_its_way() {
    let folder = folder("off");
    let file = folder.join("player-count.txt");
    choose(&file, true).unwrap();
    // Another window says "off" while the request fails: the day that is taken back must not undo it.
    let off = |_: &str| {
        choose(&file, false).unwrap();
        Sent::Not("offline".into())
    };
    assert!(played(&file, at(MONDAY), System::Mac, off).is_err());
    assert_eq!((choice(&file), play(&file, MONDAY + 1)), (Some(false), None));
    assert_eq!(fs::read_to_string(&file).unwrap(), "off\n", "no day is kept");
    // On again is not a new player, and may have been counted today already.
    choose(&file, true).unwrap();
    assert_eq!((choice(&file), play(&file, MONDAY + 1)), (Some(true), None));
    assert_eq!(play(&file, MONDAY + 2).as_deref(), Some("day-mac.txt"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_damaged_file_or_a_wrong_clock_never_counts_twice_and_heals() {
    let folder = folder("clock");
    let file = folder.join("player-count.txt");
    for junk in [&b""[..], b"yesterday", b"-5", b"99999999999999999999", &[0xff; 9], &[b'1'; 4096]] {
        fs::write(&file, junk).unwrap();
        assert_eq!((choice(&file), play(&file, MONDAY)), (None, None), "{junk:?}");
        choose(&file, true).unwrap();
        assert_eq!(play(&file, MONDAY), None, "{junk:?}");
        assert_eq!(play(&file, MONDAY + 1).as_deref(), Some("day-mac.txt"));
    }
    // Before 2026-12-24, for example a dead battery on the clock: nothing at all.
    assert_eq!(play(&file, 0), None);
    assert_eq!(played(&file, UNIX_EPOCH - Duration::from_secs(9), System::Mac, |_| panic!("sent")), Ok(None));
    // Around midnight a clock goes back a little: the day stays counted.
    assert_eq!(play(&file, MONDAY), None);
    assert_eq!(play(&file, MONDAY + 1), None);
    // Years ahead once, then right again: one start is lost, not years of them.
    assert_eq!(play(&file, MONDAY + 9_999).as_deref(), Some("month-week-mac.txt"));
    assert_eq!(play(&file, MONDAY + 2), None);
    assert_eq!(play(&file, MONDAY + 3).as_deref(), Some("day-mac.txt"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn what_cannot_be_written_down_is_not_sent() {
    let folder = folder("readonly");
    let never = |_: &str| -> Sent { panic!("sent") };
    assert!(choose(&folder.join("gone").join("player-count.txt"), true).is_err());
    // A folder in the file's place.
    let file = folder.join("player-count.txt");
    fs::create_dir_all(file.join("x")).unwrap();
    assert!(choose(&file, true).is_err());
    assert_eq!(played(&file, at(MONDAY), System::Linux, never), Ok(None));
    // A yes, and then a folder that nothing can be written to.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
        fs::remove_dir_all(&file).unwrap();
        choose(&file, true).unwrap();
        mode(0o500);
        let result = played(&file, at(MONDAY), System::Linux, never);
        mode(0o700);
        assert!(result.is_err());
    }
    fs::remove_dir_all(folder).unwrap();
}
