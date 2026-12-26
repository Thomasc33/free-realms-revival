//! Player reports: one player tells the host about another one.
//!
//! The host's book is a file of one JSON row per report, outside the `state` folder: whatever copies
//! a world (backups, transfers to a phone) leaves it behind. The chat lines in a row are the server's
//! own memory of what the reporter was sent, before any word was starred; lines a client sends along
//! are read past and never kept.
//!
//! 68/1 is the original client's. Layout from its writer `0091b9d0`, called by `0093b730` (the name
//! menu and `/report NAME`): the name, an i32 count of at most ten, and per line an i32, the text and
//! a u64. The client says "reported" by itself and has no packet for an answer, so it gets a chat line.
//! 68/100 to 68/103 are ours (R), for programs that ask first; the original client never sees them.
use crate::{account_store::{AccountStore, AccountStoreLock}, character_store::replace_bytes, le, social_chat::{MAX_MESSAGE_BYTES, MAX_NAME_BYTES}};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};
use std::io::{Read, Seek, SeekFrom, Write};

mod kept;
pub use kept::*;

const FAMILY: u16 = 68;
const FROM_CLIENT: u16 = 1;
/// The original client's report of the house the player stands in (sender `00ac71a0`): two ids and two
/// names. The server knows the house and its owner better, so nothing of it is read.
const HOUSE: u16 = 3;
/// Does this server take reports? Nothing follows; a server that does not stays silent.
const ASK: u16 = 100;
/// It does. A u8: the version of these packets.
const YES: u16 = 101;
/// A report: u32 number of the sender's own, u64 character, u8 [`Kind`], the player's words.
const REPORT: u16 = 102;
/// What became of it: the number, u64 character, u8 [`Outcome`].
const ANSWER: u16 = 103;
/// The longest words of a player, in characters.
pub const MAX_WORDS: usize = 500;
/// The most lines in the original client's own report.
const CLIENT_LINES: u32 = 10;
const HOUR: u64 = 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Taken = 0,
    TooMany = 1,
    Yourself = 2,
    /// Neither here nor heard lately.
    Unknown = 3,
    /// The host's disk refused it.
    NotKept = 4,
    /// An unknown kind, or words that are too long.
    Unreadable = 5,
}

impl Outcome {
    /// For the original client's chat.
    pub fn line(self, name: &str) -> String {
        match self {
            Self::Taken => format!("Your report about {name} is kept for the host of this server."),
            Self::TooMany => "Your report was not kept: you sent several in the last hour. Try again later.".into(),
            Self::Yourself => "You cannot report yourself.".into(),
            Self::Unknown => "Your report was not kept: that player is not here, and the server remembers nothing they wrote to you.".into(),
            Self::NotKept | Self::Unreadable => "Your report could not be kept. Please tell the host yourself.".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Ask,
    /// From the original client: only a name.
    Named(String),
    /// From the original client: the house it is visiting.
    House,
    About { number: u32, guid: u64, kind: Kind, words: String },
    /// One of ours that does not hold together: its number, and whom it was about.
    Bad(u32, u64),
}

/// `None` for anything that is not a report, or not whole.
pub fn parse(inner: &[u8]) -> Option<Request> {
    if le::u16(inner, 0)? != FAMILY {
        return None;
    }
    let mut at = 4;
    match le::u16(inner, 2)? {
        FROM_CLIENT => {
            let name = text(inner, &mut at, MAX_NAME_BYTES)?;
            let lines = le::u32(inner, at)?;
            at += 4;
            for _ in 0..(lines <= CLIENT_LINES).then_some(lines)? {
                at += 4;
                text(inner, &mut at, MAX_MESSAGE_BYTES)?;
                at += 8;
            }
            (at == inner.len()).then(|| Request::Named(clean(&name)))
        }
        HOUSE => Some(Request::House),
        ASK => (at == inner.len()).then_some(Request::Ask),
        REPORT => {
            let (number, guid) = (le::u32(inner, at)?, le::u64(inner, at + 4)?);
            let kind = Kind::read(*inner.get(at + 12)?);
            at += 13;
            let words = text(inner, &mut at, MAX_WORDS * 4).filter(|words| words.chars().count() <= MAX_WORDS && at == inner.len());
            Some(kind.zip(words).map_or(Request::Bad(number, guid), |(kind, words)| Request::About { number, guid, kind, words: clean(&words) }))
        }
        _ => None,
    }
}

fn text(inner: &[u8], at: &mut usize, most: usize) -> Option<String> {
    let long = usize::try_from(le::u32(inner, *at)?).ok().filter(|long| *long <= most)?;
    let from = *at + 4;
    *at = from + long;
    std::str::from_utf8(inner.get(from..*at)?).ok().map(str::to_owned)
}

/// Every row stays one line, and a control character does not grow sixfold in it.
fn clean(text: &str) -> String {
    text.replace(char::is_control, " ").trim().to_owned()
}

/// A changed client could fill the file with a few long lines. The player was sent the whole line, so padding must
/// not hide the rest of it from the host: spaces and invisible characters shrink first, and both ends are kept.
fn short(text: &str) -> String {
    let whole = clean(text);
    if whole.chars().count() <= MAX_LINE {
        return whole;
    }
    let shrunk: Vec<char> = plain(&whole).chars().collect();
    if shrunk.len() <= MAX_LINE {
        return shrunk.into_iter().collect();
    }
    let half = MAX_LINE / 2;
    shrunk[..half].iter().copied().chain(CUT.chars()).chain(shrunk[shrunk.len() - half..].iter().copied()).collect()
}

pub fn yes() -> Vec<u8> {
    [&FAMILY.to_le_bytes()[..], &YES.to_le_bytes(), &[1]].concat()
}

pub fn answer(number: u32, guid: u64, outcome: Outcome) -> Vec<u8> {
    [&FAMILY.to_le_bytes()[..], &ANSWER.to_le_bytes(), &number.to_le_bytes(), &guid.to_le_bytes(), &[outcome as u8]].concat()
}

/// Somebody in the world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Someone {
    pub account: u64,
    pub person: Person,
}

struct Speaker {
    who: Someone,
    /// Lines for this listener alone, and all others: neither pushes the other out.
    private: VecDeque<Arc<Line>>,
    open: VecDeque<Arc<Line>>,
}

impl Speaker {
    fn last(&self) -> u64 {
        [&self.private, &self.open].iter().filter_map(|lines| lines.back()).map(|line| line.time).max().unwrap_or(0)
    }

    fn lines(&self) -> Vec<Line> {
        let mut lines: Vec<_> = self.private.iter().chain(&self.open).map(|line| (**line).clone()).collect();
        lines.sort_by_key(|line| line.time);
        lines
    }
}

/// What each player was sent lately. Kept after somebody leaves: a phone loses its connection often.
struct Heard {
    /// Per listener, the speaker who wrote last at the back.
    by: HashMap<u64, VecDeque<Speaker>>,
    lines: usize,
    speakers: usize,
    swept: u64,
}

impl Heard {
    fn new(limits: &Limits) -> Self {
        Self { by: HashMap::new(), lines: limits.lines, speakers: limits.speakers, swept: 0 }
    }

    fn note(&mut self, listeners: impl Iterator<Item = u64>, who: &Someone, private: bool, line: Line, oldest: u64) {
        let now = line.time;
        if now.abs_diff(self.swept) >= 60 {
            self.swept = now;
            self.by.retain(|_, speakers| {
                speakers.retain(|speaker| speaker.last() >= oldest);
                !speakers.is_empty()
            });
        }
        let line = Arc::new(line);
        let guid = who.person.character;
        for listener in listeners.filter(|listener| *listener != guid) {
            let speakers = self.by.entry(listener).or_default();
            let known = speakers.iter().position(|speaker| speaker.who.person.character == guid).and_then(|at| speakers.remove(at));
            let mut speaker = known.unwrap_or_else(|| Speaker { who: who.clone(), private: VecDeque::new(), open: VecDeque::new() });
            speaker.who = who.clone();
            let lines = if private { &mut speaker.private } else { &mut speaker.open };
            lines.push_back(line.clone());
            if lines.len() > self.lines {
                lines.pop_front();
            }
            speakers.push_back(speaker);
            if speakers.len() > self.speakers {
                // Whoever wrote to this listener alone goes last.
                let at = speakers.iter().position(|speaker| speaker.private.is_empty()).unwrap_or(0);
                speakers.remove(at);
            }
        }
    }

    fn find(&self, listener: u64, oldest: u64, is: impl Fn(&Person) -> bool) -> Option<&Speaker> {
        self.by.get(&listener)?.iter().rev().find(|speaker| speaker.last() >= oldest && is(&speaker.who.person))
    }
}

/// The host's file, and what a report needs until it is one.
pub struct Book {
    file: PathBuf,
    limits: Limits,
    heard: Heard,
    /// When each account reported in the last hour. A restart forgets it.
    sent: HashMap<u64, Vec<u64>>,
    /// The last look for reports that are too old.
    looked: u64,
}

/// Never its contents: the world is printed in fault messages.
impl std::fmt::Debug for Book {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Book")
    }
}

impl Book {
    /// `file` in a folder that only this user can open.
    pub fn open(file: &Path, limits: Limits, now: u64) -> io::Result<Self> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
            #[cfg(unix)]
            fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        }
        remove_leftovers(file)?;
        let heard = Heard::new(&limits);
        let book = Self { file: file.into(), limits, heard, sent: HashMap::new(), looked: now };
        book.forget(now)?;
        // Before anybody is told that this server takes reports.
        book.store(None, |_| true)?;
        Ok(book)
    }

    fn oldest_line(&self, now: u64) -> u64 {
        now.saturating_sub(self.limits.heard_minutes * 60)
    }

    /// Somebody wrote something, and these characters were sent it.
    pub fn heard(&mut self, listeners: impl Iterator<Item = u64>, speaker: &Someone, private: bool, channel: &str, text: &str, now: u64) {
        let oldest = self.oldest_line(now);
        self.heard.note(listeners, speaker, private, Line { time: now, channel: channel.into(), text: short(text) }, oldest);
    }

    /// Whom a player means by a name, among those who wrote to them.
    pub fn speaker(&self, listener: u64, name: &str, now: u64) -> Option<u64> {
        self.heard.find(listener, self.oldest_line(now), |person| person.name.eq_ignore_ascii_case(name.trim())).map(|speaker| speaker.who.person.character)
    }

    /// `here`: the reported player, if they are in the world now.
    pub fn take(&mut self, from: Someone, about: u64, here: Option<Someone>, kind: Kind, words: String, now: u64) -> Outcome {
        let Someone { account, person: from } = from;
        if about == from.character {
            return Outcome::Yourself;
        }
        let speaker = self.heard.find(from.character, self.oldest_line(now), |person| person.character == about);
        let Some(them) = here.or_else(|| speaker.map(|speaker| speaker.who.clone())) else {
            return Outcome::Unknown;
        };
        let lines = speaker.map(Speaker::lines).unwrap_or_default();
        // Counted before the file is touched, so nobody can keep the disk busy with it.
        self.sent.retain(|_, times| {
            times.retain(|time| now.abs_diff(*time) < HOUR);
            !times.is_empty()
        });
        let times = self.sent.entry(account).or_default();
        if times.len() >= self.limits.per_hour {
            return Outcome::TooMany;
        }
        times.push(now);
        let report = Report { time: now, account, from, about: them.person, about_account: them.account, kind, words, lines };
        match self.add(&report) {
            Ok(()) => Outcome::Taken,
            Err(error) => {
                eprintln!("player reports: {error}");
                Outcome::NotKept
            }
        }
    }

    /// Look for reports that are too old, about once an hour, also when nobody reports anything.
    pub fn tick(&mut self, now: u64) {
        if now.abs_diff(self.looked) >= HOUR {
            self.looked = now;
            if let Err(error) = self.forget(now) {
                eprintln!("player reports: {error}");
            }
        }
    }

    /// Delete what is too old, but only if an earlier look saw nearly the same date: an hour ago or longer, and at
    /// most a third of the days a report is kept. A clock that jumps ahead therefore deletes nothing at once. The
    /// time of the last look is in a file, for servers that never run for an hour.
    fn forget(&self, now: u64) -> io::Result<()> {
        let mark = self.file.with_file_name("last-look");
        let last = fs::read_to_string(&mark).ok().and_then(|text| text.trim().parse::<u64>().ok());
        let ago = last.and_then(|last| now.checked_sub(last));
        if ago.is_some_and(|ago| ago < HOUR) {
            return Ok(());
        }
        if ago.is_some_and(|ago| ago <= self.limits.keep_days * 86_400 / 3) {
            self.store(None, |report| self.limits.keeps(report, now))?;
        }
        replace_bytes(&mark, now.to_string().as_bytes())
    }

    /// Behind the others while there is room, so the game does not wait for a large file to be read and written.
    fn add(&self, report: &Report) -> io::Result<()> {
        let row = serde_json::to_vec(report)?;
        let mut file = fs::OpenOptions::new().read(true).append(true).create(true).open(&self.file)?;
        let long = file.metadata()?.len();
        if long == 0 || long + row.len() as u64 + 2 > self.limits.most_bytes as u64 {
            drop(file);
            return self.store(Some(report), |_| true);
        }
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        // The host's editor may have left no line end.
        let end: &[u8] = if last == *b"\n" { b"" } else { b"\n" };
        let written = file.write_all(&[end, &row, b"\n"].concat()).and_then(|()| file.sync_data());
        if written.is_err() {
            // A full disk leaves no half row behind.
            let _ = file.set_len(long);
        }
        written
    }

    /// The file is read again each time, so what the host deletes in it stays deleted. Rows that cannot be read
    /// stay as they are, whatever their age.
    fn store(&self, new: Option<&Report>, keep: impl Fn(&Report) -> bool) -> io::Result<()> {
        let old = match fs::read(&self.file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            old => old?,
        };
        let kept = rows(&old).filter(|(_, report)| report.as_ref().is_none_or(&keep));
        let mut rows: Vec<(Option<u64>, Vec<u8>)> = kept.map(|(row, report)| (report.map(|report| report.account), row.to_vec())).collect();
        if let Some(new) = new {
            rows.push((Some(new.account), serde_json::to_vec(new)?));
            self.make_room(&mut rows)?;
        }
        let whole = rows.into_iter().flat_map(|(_, row)| row.into_iter().chain([b'\n'])).collect::<Vec<u8>>();
        if whole != old || !self.file.exists() {
            replace_bytes(&self.file, &whole)?;
            #[cfg(unix)]
            fs::set_permissions(&self.file, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        }
        Ok(())
    }

    /// Too much: the oldest one of the account that fills the most goes, so nobody can push out what others
    /// reported. A row that cannot be read has no account and never goes.
    fn make_room(&self, rows: &mut Vec<(Option<u64>, Vec<u8>)>) -> io::Result<()> {
        let long = |(_, row): &(Option<u64>, Vec<u8>)| row.len() + 1;
        let fixed: usize = rows.iter().filter(|row| row.0.is_none()).map(long).sum();
        if fixed + rows.last().map_or(0, long) > self.limits.most_bytes {
            return Err(io::Error::other("rows that cannot be read fill the file"));
        }
        let mut all: usize = rows.iter().map(long).sum();
        // Of each account: how much, and which rows, the oldest first.
        let mut fills = HashMap::<u64, (usize, VecDeque<usize>)>::new();
        for (at, row) in rows.iter().enumerate() {
            if let Some(account) = row.0 {
                let (bytes, places) = fills.entry(account).or_default();
                *bytes += long(row);
                places.push_back(at);
            }
        }
        let mut gone = vec![false; rows.len()];
        while all > self.limits.most_bytes {
            let Some((bytes, places)) = fills.iter_mut().max_by_key(|(account, (bytes, _))| (*bytes, **account)).map(|(_, fill)| fill) else { break };
            let Some(at) = places.pop_front() else { break };
            gone[at] = true;
            *bytes -= long(&rows[at]);
            all -= long(&rows[at]);
        }
        let mut gone = gone.into_iter();
        rows.retain(|_| gone.next() != Some(true));
        Ok(())
    }
}

/// A host may put an older world back. Then the numbers of accounts made since would go to new players, and a ban
/// because of an earlier report would hit one of them. So no number in the file is ever given out again.
pub fn keep_numbers(file: &Path, accounts: &Path) -> io::Result<()> {
    let found = read(file)?;
    // A slip of the host in the file must not use up all numbers.
    let numbers = found.reports.iter().flat_map(|report| [report.account, report.about_account]).filter(|number| *number < u64::from(u32::MAX));
    let Some(last) = numbers.max() else { return Ok(()) };
    let _lock = AccountStoreLock::acquire(accounts)?;
    let mut store = AccountStore::load(accounts)?;
    if store.skip_account_ids(last) { store.save(accounts) } else { Ok(()) }
}

/// Copies that a crash or a power cut left in the middle of a write ([`replace_bytes`]).
fn remove_leftovers(file: &Path) -> io::Result<()> {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name().and_then(|name| name.to_str())) else { return Ok(()) };
    for entry in fs::read_dir(dir)?.flatten() {
        if entry.file_name().to_str().and_then(|other| other.strip_prefix(name)).is_some_and(|rest| rest.starts_with('.') && rest.ends_with(".tmp")) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(character: u64) -> Person {
        Person { character, name: format!("P{character}") }
    }

    fn someone(number: u64) -> Someone {
        Someone { account: 10 * number, person: person(number) }
    }

    fn limits(most_bytes: usize) -> Limits {
        Limits { keep_days: 90, per_hour: 2, most_bytes, heard_minutes: 60, lines: 3, speakers: 2 }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("osfr-reports-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn send(book: &mut Book, from: u64, words: &str, now: u64) -> Outcome {
        book.take(someone(from), 2, Some(someone(2)), Kind::Bullying, words.into(), now)
    }

    fn kept(file: &Path) -> Vec<String> {
        read(file).unwrap().reports.into_iter().map(|report| report.words).collect()
    }

    const DAY: u64 = 24 * HOUR;
    const START: u64 = 1000 * DAY;

    #[test]
    fn the_book_is_bounded_and_nobody_pushes_out_what_others_reported() {
        let dir = folder("bounded");
        let file = dir.join("reports.jsonl");
        let mut book = Book::open(&file, limits(1100), START).unwrap();
        assert_eq!([0; 3].map(|_| send(&mut book, 1, "a", START)), [Outcome::Taken, Outcome::Taken, Outcome::TooMany]);
        assert_eq!(send(&mut book, 1, "b", START + HOUR), Outcome::Taken);
        assert_eq!(kept(&file), ["b", "a", "a"]);
        // What the host deletes stays deleted.
        fs::write(&file, "").unwrap();
        assert_eq!(send(&mut book, 1, "small", START + 2 * HOUR), Outcome::Taken);
        for hour in 3..15 {
            assert_eq!(send(&mut book, 9, &"z".repeat(150), START + hour * HOUR), Outcome::Taken);
        }
        let left = kept(&file);
        assert!(left.len() < 8 && left.contains(&"small".to_owned()), "{left:?}");
        assert!(fs::metadata(&file).unwrap().len() <= 1100);
        #[cfg(unix)]
        for (path, mode) in [(&dir, 0o700), (&file, 0o600)] {
            assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions()) & 0o777, mode);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rows_that_cannot_be_read_stay_and_count() {
        let dir = folder("unreadable");
        let file = dir.join("reports.jsonl");
        let mut book = Book::open(&file, limits(1000), START).unwrap();
        assert_eq!(send(&mut book, 1, "first", START), Outcome::Taken);
        let good = fs::read_to_string(&file).unwrap();
        // A newer version's kind, and a slip of the host, in a file saved by a Windows editor.
        let newer = good.trim().replace("bullying", "a_kind_of_tomorrow");
        let typo = good.trim().replace("}]", "").replacen('{', "", 1);
        fs::write(&file, format!("\u{feff}{good}{newer}\r\n{typo}")).unwrap();
        let mut book = Book::open(&file, limits(1000), START).unwrap();
        assert_eq!(send(&mut book, 1, "second", START), Outcome::Taken);
        let found = read(&file).unwrap();
        assert_eq!((kept(&file), found.unreadable), (vec!["second".to_owned(), "first".into()], 2));
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains(&format!("\n{newer}\r\n{typo}\n")), "{text}");
        // They fill the file: the new report is refused, and nothing goes for it.
        let full = format!("{text}{}\n", "x".repeat(1000 - text.len()));
        fs::write(&file, &full).unwrap();
        assert_eq!(send(&mut book, 3, &"y".repeat(400), START), Outcome::NotKept);
        assert_eq!(fs::read_to_string(&file).unwrap(), full);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn long_lines_are_cut_and_many_accounts_with_long_reports_push_nobody_out() {
        let dir = folder("long");
        let file = dir.join("reports.jsonl");
        let mut book = Book::open(&file, LIMITS.clone(), START).unwrap();
        assert_eq!(send(&mut book, 1, "the only one", START), Outcome::Taken);
        // Four bytes for each character is the longest that a line can get.
        for line in 0..2 * LIMITS.lines as u64 {
            book.heard(100..150, &someone(2), line % 2 == 0, "tell", &format!("{}the end", "\u{1F600}".repeat(MAX_LINE)), START);
        }
        for account in 100..150 {
            assert_eq!(send(&mut book, account, "x", START), Outcome::Taken);
        }
        let found = read(&file).unwrap();
        assert_eq!(found.reports.len(), 51);
        let (first, last) = found.reports[0].lines[0].text.split_once(CUT).unwrap();
        assert_eq!([first, last].map(|half| half.chars().count()), [MAX_LINE / 2; 2]);
        assert!(last.ends_with("the end"));
        assert_eq!(short(&format!("hi{}\u{200B}I know where you live", " ".repeat(MAX_LINE))), "hi I know where you live");
        let longest = fs::read(&file).unwrap().split(|byte| *byte == b'\n').map(<[u8]>::len).max().unwrap();
        assert!(longest <= LIMITS.longest(), "{longest}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_old_backup_gives_no_reported_number_to_a_new_player() {
        let dir = folder("numbers");
        let (file, accounts) = (dir.join("reports.jsonl"), dir.join("accounts.json"));
        let mut book = Book::open(&file, limits(2000), START).unwrap();
        assert_eq!(send(&mut book, 1, "account 10 about account 20", START), Outcome::Taken);
        let row = fs::read_to_string(&file).unwrap();
        fs::write(&file, format!("{row}{}", row.replace("\"about_account\":20", &format!("\"about_account\":{}", u64::MAX)))).unwrap();
        // The world of before both joined.
        AccountStore::new().save(&accounts).unwrap();
        keep_numbers(&file, &accounts).unwrap();
        let mut store = AccountStore::load(&accounts).unwrap();
        let slots = crate::account::SlotPolicy { max_characters: 1 };
        assert_eq!(store.create_account([7; 32], Default::default(), slots).unwrap(), 21);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_reports_go_but_not_because_the_clock_jumps() {
        let dir = folder("clock");
        let file = dir.join("reports.jsonl");
        let mut book = Book::open(&file, limits(1000), START).unwrap();
        send(&mut book, 1, "a", START);
        let left = dir.join("reports.jsonl.77.0.tmp");
        fs::write(&left, "a copy").unwrap();
        // The clock is 91 days ahead for a moment, then right again.
        let book = Book::open(&file, limits(1000), START + 91 * DAY).unwrap();
        assert!(!left.exists() && kept(&file) == ["a"]);
        drop(book);
        let mut book = Book::open(&file, limits(1000), START + DAY).unwrap();
        book.tick(START + DAY + HOUR);
        assert_eq!(kept(&file), ["a"]);
        // Short evenings, a week apart, are enough to see the days go by.
        for week in 1..=12 {
            Book::open(&file, limits(1000), START + 7 * week * DAY).unwrap();
        }
        assert_eq!(kept(&file), ["a"]);
        Book::open(&file, limits(1000), START + 91 * DAY).unwrap();
        assert!(kept(&file).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_chat_pushes_out_no_private_line_and_no_private_speaker() {
        let mut heard = Heard::new(&limits(0));
        let say = |heard: &mut Heard, from: u64, private: bool, text: &str, time: u64| {
            heard.note([1, 2].into_iter(), &someone(from), private, Line { time, channel: "say".into(), text: text.into() }, 0);
        };
        say(&mut heard, 2, true, "secret", 100);
        for i in 0..9 {
            say(&mut heard, 2, false, &i.to_string(), 101 + i);
        }
        for other in 3..9 {
            say(&mut heard, other, false, "hello", 120);
        }
        let two = heard.find(1, 109, |person| person.character == 2).unwrap();
        assert_eq!(two.lines().iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["secret", "6", "7", "8"]);
        assert_eq!(heard.by[&1].len(), 2);
        assert!(heard.find(1, 110, |person| person.character == 2).is_none(), "too old");
        assert!(heard.find(2, 0, |person| person.character == 2).is_none(), "nobody hears themselves");
    }

    #[test]
    fn a_report_points_to_the_account_after_a_rename_a_deletion_and_a_new_owner_of_the_name() {
        let dir = folder("today");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("accounts.json");
        let today = |characters: &[(u64, u64, &str)]| {
            let rows = characters.iter().map(|(number, account, first)| {
                let identity = serde_json::json!({"first_name": first, "last_name": ""});
                (number.to_string(), serde_json::json!({"owner_account_id": account, "identity": identity}))
            });
            let rows: serde_json::Map<_, _> = rows.collect();
            fs::write(&file, serde_json::json!({"store": {"characters": rows}}).to_string()).unwrap();
            let (from, about) = (person(1), person(2));
            let report = Report { time: 0, account: 10, from, about, about_account: 20, kind: Kind::Bullying, words: String::new(), lines: vec![] };
            report.today(super::characters(&file).ok().as_deref())
        };
        assert_eq!(today(&[(2, 20, "Renamed"), (3, 30, "P2")]), "Account 20 has now: Renamed (number 2).");
        assert_eq!(today(&[(4, 20, "Second"), (3, 30, "P2")]), "That character is deleted. Account 20 has now: Second (number 4).");
        // After an old backup the number can be somebody else's too.
        assert_eq!(today(&[(2, 30, "P2")]), "That character is deleted. Account 20 has no character now.");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn broken_reports_are_refused_and_never_panic() {
        let whole = {
            let mut bytes = vec![68, 0, 1, 0, 3, 0, 0, 0, b'B', b'o', b'b', 1, 0, 0, 0];
            bytes.extend([7, 0, 0, 0, 2, 0, 0, 0, b'h', b'i']);
            bytes.extend(9u64.to_le_bytes());
            bytes
        };
        assert_eq!(parse(&whole), Some(Request::Named("Bob".into())));
        assert_eq!(parse(&[68, 0, 3, 0, 1]), Some(Request::House));
        let ours = |kind: u8, words: &str| {
            let mut bytes = vec![68, 0, 102, 0, 9, 0, 0, 0];
            bytes.extend(5u64.to_le_bytes());
            bytes.push(kind);
            bytes.extend((words.len() as u32).to_le_bytes());
            bytes.extend(words.bytes());
            bytes
        };
        let about = Request::About { number: 9, guid: 5, kind: Kind::Bullying, words: "a b".into() };
        assert_eq!(parse(&ours(2, "a\nb")), Some(about));
        for bad in [ours(0, ""), ours(7, ""), ours(1, &"é".repeat(MAX_WORDS + 1)), [ours(1, "a"), vec![0]].concat()] {
            assert_eq!(parse(&bad), Some(Request::Bad(9, 5)));
        }
        for whole in [whole, ours(1, "abc")] {
            for end in 0..whole.len() {
                assert!(matches!(parse(&whole[..end]), None | Some(Request::Bad(9, 5))));
            }
        }
        let mut long = vec![68, 0, 1, 0];
        long.extend(u32::MAX.to_le_bytes());
        assert_eq!(parse(&long), None);
        assert_eq!(parse(&[68, 0, 1, 0, 0, 0, 0, 0, 255, 255, 255, 255]), None);
    }
}
