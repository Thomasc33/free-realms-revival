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
    /// Of one speaker: so many private lines, and so many others.
    pub lines: usize,
    /// For one listener.
    pub speakers: usize,
}

pub static LIMITS: LazyLock<Limits> = LazyLock::new(|| {
    serde_json::from_str::<serde_json::Value>(include_str!("../../data/content/moderation.json"))
        .ok()
        .and_then(|file| serde_json::from_value(file["reports"].clone()).ok())
        .unwrap_or(Limits { keep_days: 90, per_hour: 5, most_bytes: 8 << 20, heard_minutes: 60, lines: 30, speakers: 64 })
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
    /// The account behind `about`: it stays when the character is deleted or renamed.
    #[serde(default)]
    pub about_account: u64,
    pub kind: Kind,
    pub words: String,
    pub lines: Vec<Line>,
}

/// (R) The longest line that is remembered, in characters, and what stands for the middle of a longer one.
pub const MAX_LINE: usize = 500;
pub const CUT: &str = " [...] ";

impl Limits {
    /// The bytes of the longest report, nearly: four for each character, and what is around a line.
    pub fn longest(&self) -> usize {
        2 * self.lines * (4 * MAX_LINE + 100) + 4000
    }

    pub fn keeps(&self, report: &Report, now: u64) -> bool {
        now.saturating_sub(report.time) < self.keep_days * 86_400
    }
}

/// Every line that is not blank, with the report in it if it can be read. Editors in Windows put a byte order
/// mark in front of a file.
pub fn rows(file: &[u8]) -> impl Iterator<Item = (&[u8], Option<Report>)> {
    let file = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    file.split(|byte| *byte == b'\n').filter(|row| !row.trim_ascii().is_empty()).map(|row| (row, serde_json::from_slice(row).ok()))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The newest first.
    pub reports: Vec<Report>,
    /// Lines of the file that are no report this program knows. They stay in it.
    pub unreadable: usize,
    pub unreadable_bytes: usize,
}

impl Found {
    pub fn unreadable_line(&self, limits: &Limits) -> Option<String> {
        let line = match self.unreadable {
            0 => return None,
            1 => "1 report cannot be read. It is still in the file.".into(),
            many => format!("{many} reports cannot be read. They are still in the file."),
        };
        if self.unreadable_bytes + limits.longest() <= limits.most_bytes {
            return Some(line);
        }
        Some(line + " The file is full of such lines, so new reports are lost. Repair or delete them in player-reports.jsonl.")
    }
}

/// All that is in the file, for the host. No file means no reports.
pub fn read(file: &Path) -> io::Result<Found> {
    let bytes = match fs::read(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        bytes => bytes?,
    };
    let mut found = Found::default();
    for (row, report) in rows(&bytes) {
        match report {
            Some(report) => found.reports.push(report),
            None => (found.unreadable, found.unreadable_bytes) = (found.unreadable + 1, found.unreadable_bytes + row.len() + 1),
        }
    }
    found.reports.reverse();
    Ok(found)
}

/// A character of the world as it is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owned {
    pub account: u64,
    pub character: Person,
}

/// Who has which character now, from the world's account file.
pub fn characters(accounts: &Path) -> io::Result<Vec<Owned>> {
    let file: serde_json::Value = serde_json::from_slice(&fs::read(accounts)?)?;
    let all = file["store"]["characters"].as_object().into_iter().flatten();
    Ok(all
        .filter_map(|(number, row)| {
            let name = |part: &str| row["identity"][part].as_str().unwrap_or_default();
            let name = format!("{} {}", name("first_name"), name("last_name")).trim().to_owned();
            Some(Owned { account: row["owner_account_id"].as_u64()?, character: Person { character: number.parse().ok()?, name } })
        })
        .collect())
}

impl Report {
    /// Who is behind the reported character today. Its name may belong to somebody else by now, and after a
    /// restored backup its number too, so only the account counts. `None`: the account file cannot be read.
    pub fn today(&self, now: Option<&[Owned]>) -> String {
        if self.about_account == 0 {
            return "The server does not know the account.".into();
        }
        let Some(now) = now else {
            return format!("Account {}. The accounts of this world cannot be read, so its characters are not known.", self.about_account);
        };
        let theirs = || now.iter().filter(|one| one.account == self.about_account).map(|one| &one.character);
        let list: Vec<_> = theirs().map(|one| format!("{} (number {})", plain(&one.name), one.character)).collect();
        let gone = if theirs().any(|one| one.character == self.about.character) { "" } else { "That character is deleted. " };
        match list.len() {
            0 => format!("{gone}Account {} has no character now.", self.about_account),
            _ => format!("{gone}Account {} has now: {}.", self.about_account, list.join(", ")),
        }
    }
}

/// Text of a player for the host's screen: one line, nothing invisible, nothing that turns the reading direction,
/// and no runs of spaces that could push words to where they look like ours.
pub fn plain(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(u32::from(c),
                0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
                | 0x2028..=0x202F | 0x2060..=0x206F | 0x2800 | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0
                | 0xFFF0..=0xFFFB | 0xE000..=0xF8FF | 0xE0000..=0x10FFFF)
    };
    text.split(|c: char| c.is_whitespace() || hidden(c)).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}
