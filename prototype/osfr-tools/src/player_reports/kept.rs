//! What the host keeps of one player's report about another, and how it is read. The launcher includes this
//! file too (`launcher/src/lib.rs`), so it needs nothing else of the server.
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;
use std::{fs, io};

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
    serde_json::from_str::<serde_json::Value>(include_str!("../../data/content/moderation.json"))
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
    pub fn read(value: u8) -> Option<Self> {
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Unix seconds, as every time here.
    pub time: u64,
    pub channel: String,
    pub text: String,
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

impl Limits {
    pub fn keeps(&self, report: &Report, now: u64) -> bool {
        now.saturating_sub(report.time) < self.keep_days * 86_400
    }
}

pub fn rows(file: &[u8]) -> impl Iterator<Item = (&[u8], Report)> {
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
