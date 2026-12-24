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
use crate::{character_store::replace_bytes, le, social_chat::{MAX_MESSAGE_BYTES, MAX_NAME_BYTES}};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::{fs, io};

const FAMILY: u16 = 68;
const FROM_CLIENT: u16 = 1;
/// Does this server take reports? Nothing follows; a server that does not stays silent.
const ASK: u16 = 100;
/// It does. A u8: the version of these packets.
const YES: u16 = 101;
/// A report: u64 character, u8 [`Kind`], the player's words.
const REPORT: u16 = 102;
/// What became of it: u64 character, u8 [`Outcome`].
const ANSWER: u16 = 103;
/// The longest words of a player, in characters.
pub const MAX_WORDS: usize = 500;
/// (R) Lines kept of one speaker, as in the client's own report, and speakers kept for one listener.
const LINES: usize = 10;
const SPEAKERS: usize = 32;
const HOUR: u64 = 3600;

/// (R) `reports` in `data/content/moderation.json`.
#[derive(Clone, Debug, Deserialize)]
pub struct Limits {
    pub keep_days: u64,
    /// Reports of one account.
    pub per_hour: usize,
    pub most_bytes: usize,
    /// How long the server remembers what somebody was sent.
    pub heard_minutes: u64,
}

pub static LIMITS: LazyLock<Limits> = LazyLock::new(|| {
    serde_json::from_str::<serde_json::Value>(include_str!("../data/content/moderation.json"))
        .ok()
        .and_then(|file| serde_json::from_value(file["reports"].clone()).ok())
        .unwrap_or(Limits { keep_days: 90, per_hour: 5, most_bytes: 2 << 20, heard_minutes: 60 })
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The original client cannot say one.
    NotSaid,
    RudeWords,
    Bullying,
    PrivateQuestions,
    CheatingOrScam,
    RudeName,
    SomethingElse,
}

impl Kind {
    fn read(value: u8) -> Option<Self> {
        use Kind::*;
        [RudeWords, Bullying, PrivateQuestions, CheatingOrScam, RudeName, SomethingElse].get(usize::from(value).checked_sub(1)?).copied()
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::NotSaid => "no reason given",
            Self::RudeWords => "rude words",
            Self::Bullying => "bullying",
            Self::PrivateQuestions => "asks for private things",
            Self::CheatingOrScam => "cheating or a scam",
            Self::RudeName => "a rude name",
            Self::SomethingElse => "something else",
        }
    }
}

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
            Self::Unknown => "Your report was not kept: that player is not here and wrote nothing to you lately.".into(),
            Self::NotKept | Self::Unreadable => "Your report could not be kept. Please tell the host yourself.".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Ask,
    /// From the original client: only a name.
    Named(String),
    About { guid: u64, kind: Kind, words: String },
    /// One of ours that does not hold together, with whom it was about.
    Bad(u64),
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
            for _ in 0..(lines <= LINES as u32).then_some(lines)? {
                at += 4;
                text(inner, &mut at, MAX_MESSAGE_BYTES)?;
                at += 8;
            }
            (at == inner.len()).then(|| Request::Named(clean(&name)))
        }
        ASK => (at == inner.len()).then_some(Request::Ask),
        REPORT => {
            let guid = le::u64(inner, at)?;
            let kind = Kind::read(*inner.get(at + 8)?);
            at += 9;
            let words = text(inner, &mut at, MAX_WORDS * 4).filter(|words| words.chars().count() <= MAX_WORDS && at == inner.len());
            Some(kind.zip(words).map_or(Request::Bad(guid), |(kind, words)| Request::About { guid, kind, words: clean(&words) }))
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

pub fn yes() -> Vec<u8> {
    [&FAMILY.to_le_bytes()[..], &YES.to_le_bytes(), &[1]].concat()
}

pub fn answer(guid: u64, outcome: Outcome) -> Vec<u8> {
    [&FAMILY.to_le_bytes()[..], &ANSWER.to_le_bytes(), &guid.to_le_bytes(), &[outcome as u8]].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Unix seconds, as every time here.
    pub time: u64,
    pub channel: String,
    pub text: String,
}

struct Speaker {
    guid: u64,
    name: String,
    lines: VecDeque<Arc<Line>>,
}

impl Speaker {
    fn last(&self) -> u64 {
        self.lines.back().map_or(0, |line| line.time)
    }
}

/// What each player was sent lately. Kept after somebody leaves: a phone loses its connection often.
#[derive(Default)]
struct Heard {
    /// Per listener, the speaker who wrote last at the back.
    by: HashMap<u64, VecDeque<Speaker>>,
    swept: u64,
}

impl Heard {
    fn note(&mut self, listeners: impl Iterator<Item = u64>, (guid, name): (u64, &str), line: Line, oldest: u64) {
        let now = line.time;
        if now.abs_diff(self.swept) >= 60 {
            self.swept = now;
            self.by.retain(|_, speakers| {
                speakers.retain(|speaker| speaker.last() >= oldest);
                !speakers.is_empty()
            });
        }
        let line = Arc::new(line);
        for listener in listeners.filter(|listener| *listener != guid) {
            let speakers = self.by.entry(listener).or_default();
            let known = speakers.iter().position(|speaker| speaker.guid == guid).and_then(|at| speakers.remove(at));
            let mut speaker = known.unwrap_or_else(|| Speaker { guid, name: String::new(), lines: VecDeque::new() });
            speaker.name = name.to_owned();
            speaker.lines.push_back(line.clone());
            if speaker.lines.len() > LINES {
                speaker.lines.pop_front();
            }
            speakers.push_back(speaker);
            if speakers.len() > SPEAKERS {
                speakers.pop_front();
            }
        }
    }

    fn find(&self, listener: u64, oldest: u64, is: impl Fn(&Speaker) -> bool) -> Option<&Speaker> {
        self.by.get(&listener)?.iter().rev().find(|speaker| speaker.last() >= oldest && is(speaker))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// The character's number, as `players` prints it.
    pub character: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub time: u64,
    /// The account behind `from`, which may have several characters.
    #[serde(default)]
    pub account: u64,
    pub from: Person,
    pub about: Person,
    pub kind: Kind,
    pub words: String,
    pub lines: Vec<Line>,
}

/// The host's file, and what a report needs until it is one.
pub struct Book {
    file: PathBuf,
    limits: Limits,
    heard: Heard,
    /// When each account reported in the last hour. A restart forgets it.
    sent: HashMap<u64, Vec<u64>>,
    pruned: u64,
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
        let mut book = Self { file: file.into(), limits, heard: Heard::default(), sent: HashMap::new(), pruned: now };
        book.store(None, now)?;
        Ok(book)
    }

    fn oldest_line(&self, now: u64) -> u64 {
        now.saturating_sub(self.limits.heard_minutes * 60)
    }

    /// Somebody wrote something, and these characters were sent it.
    pub fn heard(&mut self, listeners: impl Iterator<Item = u64>, speaker: (u64, &str), channel: &str, text: &str, now: u64) {
        let oldest = self.oldest_line(now);
        self.heard.note(listeners, speaker, Line { time: now, channel: channel.into(), text: clean(text) }, oldest);
    }

    /// Whom a player means by a name, among those who wrote to them.
    pub fn speaker(&self, listener: u64, name: &str, now: u64) -> Option<u64> {
        self.heard.find(listener, self.oldest_line(now), |speaker| speaker.name.eq_ignore_ascii_case(name.trim())).map(|speaker| speaker.guid)
    }

    /// `here`: the name of the reported character if they are in the world now.
    pub fn take(&mut self, account: u64, from: Person, about: u64, here: Option<String>, kind: Kind, words: String, now: u64) -> Outcome {
        if about == from.character {
            return Outcome::Yourself;
        }
        let speaker = self.heard.find(from.character, self.oldest_line(now), |speaker| speaker.guid == about);
        let Some(name) = here.or_else(|| speaker.map(|speaker| speaker.name.clone())) else {
            return Outcome::Unknown;
        };
        let lines = speaker.map(|speaker| speaker.lines.iter().map(|line| (**line).clone()).collect()).unwrap_or_default();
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
        let report = Report { time: now, account, from, about: Person { character: about, name }, kind, words, lines };
        match self.store(Some(&report), now) {
            Ok(()) => Outcome::Taken,
            Err(error) => {
                eprintln!("player reports: {error}");
                Outcome::NotKept
            }
        }
    }

    /// Delete what is too old, about once an hour, also when nobody reports anything.
    pub fn tick(&mut self, now: u64) {
        if now.abs_diff(self.pruned) >= HOUR {
            self.pruned = now;
            if let Err(error) = self.store(None, now) {
                eprintln!("player reports: {error}");
            }
        }
    }

    /// The file is read again each time, so what the host deletes in it stays deleted.
    fn store(&self, new: Option<&Report>, now: u64) -> io::Result<()> {
        let old = match fs::read(&self.file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            old => old?,
        };
        let kept = rows(&old).filter(|(_, report)| self.limits.keeps(report, now));
        let mut rows: Vec<(u64, Vec<u8>)> = kept.map(|(row, report)| (report.account, row.to_vec())).collect();
        if let Some(new) = new {
            rows.push((new.account, serde_json::to_vec(new)?));
        }
        // Too much: the oldest one of the account that fills the most, so nobody can push out what others reported.
        while rows.iter().map(|(_, row)| row.len() + 1).sum::<usize>() > self.limits.most_bytes {
            let mut fills = HashMap::<u64, usize>::new();
            for (account, row) in &rows {
                *fills.entry(*account).or_default() += row.len();
            }
            let most = fills.into_iter().max_by_key(|(account, long)| (*long, *account)).map(|(account, _)| account);
            let Some(at) = rows.iter().position(|(account, _)| Some(*account) == most) else { break };
            rows.remove(at);
        }
        let whole = rows.into_iter().flat_map(|(_, row)| row.into_iter().chain([b'\n'])).collect::<Vec<u8>>();
        if whole != old {
            replace_bytes(&self.file, &whole)?;
            #[cfg(unix)]
            fs::set_permissions(&self.file, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        }
        Ok(())
    }
}

impl Limits {
    fn keeps(&self, report: &Report, now: u64) -> bool {
        now.saturating_sub(report.time) < self.keep_days * 24 * HOUR
    }
}

fn rows(file: &[u8]) -> impl Iterator<Item = (&[u8], Report)> {
    file.split(|byte| *byte == b'\n').filter_map(|row| Some((row, serde_json::from_slice(row).ok()?)))
}

/// For the host, the newest first. No file means no reports.
pub fn read(file: &Path, now: u64) -> io::Result<Vec<Report>> {
    let bytes = match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        bytes => bytes?,
    };
    let mut reports: Vec<_> = rows(&bytes).map(|(_, report)| report).filter(|report| LIMITS.keeps(report, now)).collect();
    reports.reverse();
    Ok(reports)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(character: u64) -> Person {
        Person { character, name: format!("P{character}") }
    }

    #[test]
    fn the_book_is_bounded_and_forgets() {
        let dir = std::env::temp_dir().join(format!("osfr-reports-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("reports.jsonl");
        let day = 24 * HOUR;
        let start = 1000 * day;
        let limits = Limits { keep_days: 90, per_hour: 2, most_bytes: 1000, heard_minutes: 60 };
        let mut book = Book::open(&file, limits, start).unwrap();
        let send = |book: &mut Book, words: &str, now| book.take(1, person(1), 2, Some("P2".into()), Kind::Bullying, words.into(), now);
        let kept = || read(&file, start).unwrap().into_iter().map(|report| report.words).collect::<Vec<_>>();
        assert_eq!([0, 0, 0].map(|_| send(&mut book, "a", start)), [Outcome::Taken, Outcome::Taken, Outcome::TooMany]);
        assert_eq!(send(&mut book, "b", start + HOUR), Outcome::Taken);
        assert_eq!(kept(), ["b", "a", "a"]);
        // What the host deletes stays deleted.
        fs::write(&file, "not a report\n").unwrap();
        for hour in 2..12 {
            assert_eq!(send(&mut book, &hour.to_string(), start + hour * HOUR), Outcome::Taken);
        }
        let left = kept();
        assert!(left.len() > 2 && left.len() < 10 && left[0] == "11", "{left:?}");
        assert!(fs::metadata(&file).unwrap().len() <= 1000);
        // Somebody who sends the longest ones pushes out only their own.
        let other = |book: &mut Book, hour| book.take(9, person(9), 2, Some("P2".into()), Kind::RudeWords, "z".repeat(150), start + hour * HOUR);
        assert_eq!(send(&mut book, "small", start + 12 * HOUR), Outcome::Taken);
        let before = kept().iter().filter(|words| !words.starts_with('z')).count();
        for hour in 12..20 {
            assert_eq!(other(&mut book, hour), Outcome::Taken);
        }
        let mine = kept().iter().filter(|words| !words.starts_with('z')).count();
        assert!(mine >= 2 && mine <= before && kept().contains(&"small".to_owned()), "{:?}", kept());
        assert!(fs::metadata(&file).unwrap().len() <= 1000);
        // The oldest that is left came at least nine hours after the start.
        book.tick(start + 90 * day + 9 * HOUR);
        assert!(!kept().is_empty());
        book.tick(start + 91 * day);
        assert_eq!(fs::read(&file).unwrap(), b"");
        #[cfg(unix)]
        for (path, mode) in [(&dir, 0o700), (&file, 0o600)] {
            assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions()) & 0o777, mode);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_listener_keeps_ten_lines_of_each_speaker_for_an_hour() {
        let mut heard = Heard::default();
        let line = |time, text: String| Line { time, channel: "say".into(), text };
        for i in 0..12 {
            heard.note([1, 2].into_iter(), (2, "Two"), line(100 + i, i.to_string()), 0);
        }
        // Talking to others does not push out what this one was told.
        for i in 0..50 {
            heard.note([3].into_iter(), (2, "Two"), line(200, i.to_string()), 0);
        }
        let two = heard.find(1, 111, |speaker| speaker.guid == 2).unwrap();
        assert_eq!(two.lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["2", "3", "4", "5", "6", "7", "8", "9", "10", "11"]);
        assert!(heard.find(1, 112, |speaker| speaker.guid == 2).is_none(), "too old");
        assert!(heard.find(2, 0, |_| true).is_none(), "nobody hears themselves");
        heard.note([3].into_iter(), (4, "Four"), line(5000, "x".into()), 1400);
        assert_eq!(heard.by.len(), 1);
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
        let ours = |kind: u8, words: &str| {
            let mut bytes = vec![68, 0, 102, 0];
            bytes.extend(5u64.to_le_bytes());
            bytes.push(kind);
            bytes.extend((words.len() as u32).to_le_bytes());
            bytes.extend(words.bytes());
            bytes
        };
        let about = Request::About { guid: 5, kind: Kind::Bullying, words: "a b".into() };
        assert_eq!(parse(&ours(2, "a\nb")), Some(about));
        for bad in [ours(0, ""), ours(7, ""), ours(1, &"é".repeat(MAX_WORDS + 1)), [ours(1, "a"), vec![0]].concat()] {
            assert_eq!(parse(&bad), Some(Request::Bad(5)));
        }
        for whole in [whole, ours(1, "abc")] {
            for end in 0..whole.len() {
                assert!(matches!(parse(&whole[..end]), None | Some(Request::Bad(5))));
            }
        }
        let mut long = vec![68, 0, 1, 0];
        long.extend(u32::MAX.to_le_bytes());
        assert_eq!(parse(&long), None);
        assert_eq!(parse(&[68, 0, 1, 0, 0, 0, 0, 0, 255, 255, 255, 255]), None);
    }
}
