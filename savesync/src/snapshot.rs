//! One world's progress at one moment, as one file. Everything read here may be hostile.
//!
//! ```text
//! "FRWORLD\0"  u32 format  u32 header length  header (JSON)  zlib of all files  SHA-256 of the rest
//! ```
//! Integers are big-endian. The SHA-256 finds damage; secrecy and origin are the transport's work.
use crate::{Error, Result, accounts::{self, Accounts}, hex, sha256, shown, stats, unhex};
use miniz_oxide::{deflate::compress_to_vec_zlib, inflate::decompress_to_vec_zlib_with_limit};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::IgnoredAny};
use std::{collections::BTreeSet, fmt, str::FromStr};

const MAGIC: &[u8; 8] = b"FRWORLD\0";
pub(crate) const FORMAT: u32 = 1;
// (R) Local bounds: a new solo world is 0.1 MB in 7 files, a busy one a few MB.
pub const MAX_BYTES: usize = 32 << 20;
const MAX_FILES: usize = 4096;
pub(crate) const MAX_HEADER: usize = 1 << 20;
/// Longer than this many saves apart, two copies count as separate and the player is asked.
pub(crate) const MAX_ANCESTORS: usize = 512;

/// 16 bytes, as hex: a world's name or one revision of it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Id(pub [u8; 16]);

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}
impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}
impl FromStr for Id {
    type Err = Error;
    fn from_str(text: &str) -> Result<Self> {
        unhex(text).map(Self).ok_or(Error::Damaged("an id"))
    }
}
impl Serialize for Id {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(from)?.parse().map_err(serde::de::Error::custom)
    }
}

/// The server release a world was last played with (`v0.5.1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Whether a server of this release can play a world last saved by `theirs`. The patch number does not
    /// count: a patch release changes neither the save format nor what a save can name (`packaging/RELEASE.md`).
    pub fn plays(self, theirs: Self) -> bool {
        (theirs.0, theirs.1) <= (self.0, self.1)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}
impl FromStr for Version {
    type Err = Error;
    fn from_str(tag: &str) -> Result<Self> {
        let mut parts = tag.trim().trim_start_matches('v').split('.').map(str::parse);
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(Ok(a)), Some(Ok(b)), Some(Ok(c)), None) => Ok(Self(a, b, c)),
            _ => Err(Error::Damaged("a version")),
        }
    }
}

/// What the files say about one of the player's characters. [`crate::World::characters`] makes it
/// readable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Character {
    pub name: String,
    /// The active job, by the server's number for it.
    pub profile: i64,
    /// In that job.
    pub xp: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub path: String,
    pub size: u32,
    /// SHA-256, hex.
    pub sha256: String,
}

/// A revision: which world, what came before it, and what to tell the player about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub world: Id,
    /// Made from every other field, so a changed header is a different revision.
    pub revision: Id,
    /// The revisions this one replaces, its parent first. A copy whose newest revision is in here
    /// has nothing this one lacks.
    pub ancestors: Vec<Id>,
    pub device: String,
    pub server: Version,
    /// Unix seconds.
    pub saved_at: u64,
    /// This and `played_seconds` are only what the other device says. No save file holds them, so
    /// nothing can check them: a screen must not show them as fact.
    pub last_played: u64,
    /// Counted by the apps since they began to; the server keeps no play time.
    pub played_seconds: u64,
    /// Always as the files say: [`Snapshot::decode`] refuses a header that disagrees.
    pub characters: Vec<Character>,
    pub(crate) files: Vec<Entry>,
}

impl Header {
    /// `self` holds everything `other` does, and more.
    pub fn replaces(&self, other: &Header) -> bool {
        self.revision != other.revision && self.ancestors.contains(&other.revision)
    }

    /// Whether the saves of both are the same, whatever their history.
    pub fn same_saves(&self, other: &Header) -> bool {
        self.files == other.files
    }

    pub(crate) fn seal(mut self) -> Result<Self> {
        self.ancestors.truncate(MAX_ANCESTORS);
        self.revision = self.fingerprint()?;
        Ok(self)
    }

    fn fingerprint(&self) -> Result<Id> {
        let bytes = serde_json::to_vec(&Self { revision: Id::default(), ..self.clone() })
            .map_err(|_| Error::Damaged("the header"))?;
        let mut id = Id::default();
        id.0.copy_from_slice(&sha256(&bytes)[..16]);
        Ok(id)
    }

    /// Every rule a header from elsewhere must meet before it is believed or shown.
    pub(crate) fn check(&self) -> Result<()> {
        if self.fingerprint()? != self.revision {
            return Err(Error::Damaged("its revision does not match"));
        }
        let plain = |text: &str, most| shown(text, most) == text;
        if self.ancestors.len() > MAX_ANCESTORS
            || self.characters.len() > MAX_FILES
            || !plain(&self.device, 40)
            || !self.characters.iter().all(|c| plain(&c.name, 80))
        {
            return Err(Error::Damaged("the header"));
        }
        if self.files.is_empty() || self.files.len() > MAX_FILES {
            return Err(Error::Damaged("the number of files"));
        }
        if self.files.iter().map(|file| u64::from(file.size)).sum::<u64>() > MAX_BYTES as u64 {
            return Err(Error::Damaged("its size"));
        }
        let mut seen = BTreeSet::new();
        for file in &self.files {
            // Without case: two names may be one file on Windows, Android and iOS.
            if kind(&file.path) != Kind::Progress || !seen.insert(file.path.to_ascii_lowercase()) {
                return Err(Error::Damaged("a file name"));
            }
        }
        Ok(())
    }
}

/// The progress of a whole world. There is deliberately no way to take one character out of it.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub(crate) header: Header,
    /// In the order of `header.files`.
    pub(crate) files: Vec<Vec<u8>>,
}

impl Snapshot {
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Characters who have a save in `other` but none here, although they are listed: they would start anew.
    /// For two that need not say that they are one world: a character is the same one by number and name.
    pub fn without_by_name(&self, other: &Snapshot) -> Result<Vec<String>> {
        let (here, there) = (self.accounts()?, other.accounts()?);
        let listed: BTreeSet<(u64, String)> = here.listed().collect();
        let saved = accounts::saved(&other.header.files);
        let had = there.listed().filter(|one| saved.contains(&one.0) && listed.contains(one)).map(|(guid, _)| guid).collect();
        Ok(here.without(&self.header.files, &had))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let header = serde_json::to_vec(&self.header).map_err(|_| Error::Damaged("the header"))?;
        if header.len() > MAX_HEADER {
            return Err(Error::Damaged("the header is too long"));
        }
        let mut out = MAGIC.to_vec();
        out.extend(FORMAT.to_be_bytes());
        out.extend((header.len() as u32).to_be_bytes());
        out.extend(header);
        out.extend(compress_to_vec_zlib(&self.files.concat(), 6));
        out.extend(sha256(&out));
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let rest = bytes.strip_prefix(MAGIC).ok_or(Error::Damaged("not a saved world"))?;
        let (format, rest) = number(rest)?;
        // Before anything else: the rest of a newer file may look different.
        if format > FORMAT {
            return Err(Error::NewerFormat(format));
        }
        let (length, rest) = number(rest)?;
        let (rest, sum) = rest.split_last_chunk::<32>().ok_or(Error::Damaged("cut short"))?;
        if format != FORMAT || bytes.len() > 2 * MAX_BYTES || sha256(&bytes[..bytes.len() - 32]) != *sum {
            return Err(Error::Damaged("its checksum is wrong"));
        }
        let length = length as usize;
        if length > MAX_HEADER {
            return Err(Error::Damaged("the header is too long"));
        }
        let (header, body) = rest.split_at_checked(length).ok_or(Error::Damaged("cut short"))?;
        let header: Header = serde_json::from_slice(header).map_err(|_| Error::Damaged("the header"))?;
        header.check()?;
        let total: usize = header.files.iter().map(|file| file.size as usize).sum();
        // The limit is what the header promised, so a small file cannot unpack into a huge one.
        let body = decompress_to_vec_zlib_with_limit(body, total).map_err(|_| Error::Damaged("its contents"))?;
        let (mut files, mut left) = (Vec::new(), body.as_slice());
        for file in &header.files {
            let (bytes, after) = left.split_at_checked(file.size as usize).ok_or(Error::Damaged("its contents"))?;
            if hex(&sha256(bytes)) != file.sha256 {
                return Err(Error::Damaged("a file's checksum is wrong"));
            }
            is_json(bytes)?;
            files.push(bytes.to_vec());
            left = after;
        }
        if !left.is_empty() {
            return Err(Error::Damaged("its contents"));
        }
        let world = Self { header, files };
        let accounts = world.accounts()?;
        // The number first: `check` has limited that of the header.
        if accounts.characters().len() != world.header.characters.len()
            || stats::characters(&accounts, |path| world.file(path)) != world.header.characters
        {
            return Err(Error::Damaged("its header does not match its files"));
        }
        Ok(world)
    }

    fn file(&self, path: &str) -> Option<&[u8]> {
        let at = self.header.files.iter().position(|file| file.path == path)?;
        self.files.get(at).map(Vec::as_slice)
    }

    pub(crate) fn accounts(&self) -> Result<Accounts> {
        Accounts::read(self.file(accounts::FILE).ok_or(Error::Damaged("it has no accounts"))?)
    }
}

pub(crate) fn is_json(bytes: &[u8]) -> Result<()> {
    serde_json::from_slice::<IgnoredAny>(bytes).map(drop).map_err(|_| Error::Damaged("a save file"))
}

fn number(bytes: &[u8]) -> Result<(u32, &[u8])> {
    let (first, rest) = bytes.split_first_chunk::<4>().ok_or(Error::Damaged("cut short"))?;
    Ok((u32::from_be_bytes(*first), rest))
}

/// What a file under `state/` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Travels.
    Progress,
    /// Belongs to this device and stays: who may join, staff logs, developer and damaged copies.
    Local,
    /// Locks and leftovers.
    Junk,
    /// The server must finish something first.
    Unfinished,
    Unknown,
}

/// `path` is relative to `state/`, with `/`.
pub(crate) fn kind(path: &str) -> Kind {
    // Without case: `Savesync.json` is this crate's own file on Windows, macOS, Android and iOS.
    let plain = path.to_ascii_lowercase();
    let parts: Vec<&str> = plain.split('/').collect();
    let name = parts[parts.len() - 1];
    let folder = |name: &str| parts[..parts.len() - 1].contains(&name);
    // `PACKS`: which mods the game of this device has. Every login writes it anew.
    if name.ends_with(".lock") || name.ends_with(".tmp") || plain == PACKS
        || matches!(name, "thumbs.db" | "desktop.ini" | ".ds_store" | LINEAGE) {
        return Kind::Junk;
    }
    if folder("admin-audit") || folder("admin-backups") || folder("savestates")
        || matches!(plain.as_str(), "whitelist.txt" | "whitelist-off.txt")
        || name.contains(".corrupt-")
    {
        return Kind::Local;
    }
    if name.ends_with(".trade-journal") || name == "claim-undo.json" {
        return Kind::Unfinished;
    }
    let safe = |part: &&str| {
        let stem = part.split('.').next().unwrap_or_default();
        let device = matches!(stem, "con" | "prn" | "aux" | "nul")
            || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")));
        (1..=100).contains(&part.len())
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && !part.starts_with('.')
            && !part.ends_with('.')
            && !device
    };
    let saved = name.ends_with(".json") || name.ends_with(".json.last-good");
    // The server's folders are lower case and have no dot. Another spelling could be a second
    // name for one of them, or a file and a folder of one name.
    let folders = path.rsplit_once('/').map_or("", |(folders, _)| folders);
    let ours = !folders.contains(|c: char| c == '.' || c.is_ascii_uppercase());
    if saved && ours && parts.len() <= 4 && parts.iter().all(safe) { Kind::Progress } else { Kind::Unknown }
}

/// What the server notes at a login beside the accounts (`osfr_tools::mods::named`).
const PACKS: &str = "identity.accounts.packs.json";
/// Beside the progress, so that both always move together.
pub(crate) const LINEAGE: &str = "savesync.json";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_save_files_travel() {
        for path in ["identity.json", "characters/1.json", "characters/1.json.last-good", "gifts/1.json", "guilds.json"] {
            assert_eq!(kind(path), Kind::Progress, "{path}");
        }
        for path in ["whitelist.txt", "admin-audit/1.json", "characters/savestates/a.json", "characters/1.json.corrupt-5"] {
            assert_eq!(kind(path), Kind::Local, "{path}");
        }
        for path in ["characters/.osfr-gateway.lock", "character.json.gateway.lock", "savesync.json", "Savesync.JSON", "a.json.1.2.tmp", PACKS] {
            assert_eq!(kind(path), Kind::Junk, "{path}");
        }
        for path in [
            "", "/a.json", "../a.json", "a/../b.json", "a\\b.json", "C:/a.json", "C:a.json", "a.json:x.json", "nul.json",
            "com1.json", ".hidden.json", "a./b.json", "a//b.json", "1/2/3/4/5.json", "Characters/1.json", "a.json/b.json", "a.exe", "a.json\0", "é.json",
        ] {
            assert_eq!(kind(path), Kind::Unknown, "{path:?}");
        }
        for path in ["characters/trade-1-1-2.trade-journal", "gifts/Claim-Undo.json"] {
            assert_eq!(kind(path), Kind::Unfinished, "{path}");
        }
    }

    /// With the smallest accounts file that is one.
    fn world(files: &[(&str, &[u8])]) -> Snapshot {
        let player = serde_json::json!({"store": {"accounts": {"1": {"login_name_hash": sha256(b"local")}}}}).to_string();
        let files: Vec<(&str, &[u8])> = [(accounts::FILE, player.as_bytes())].into_iter().chain(files.iter().copied()).collect();
        let entry = |(path, bytes): &(&str, &[u8])| Entry {
            path: (*path).into(),
            size: bytes.len() as u32,
            sha256: hex(&sha256(bytes)),
        };
        let header = Header {
            world: Id([1; 16]),
            revision: Id::default(),
            ancestors: Vec::new(),
            device: "PC".into(),
            server: Version(0, 5, 1),
            saved_at: 1,
            last_played: 1,
            played_seconds: 0,
            characters: Vec::new(),
            files: files.iter().map(entry).collect(),
        };
        Snapshot { header: header.seal().unwrap(), files: files.iter().map(|(_, bytes)| bytes.to_vec()).collect() }
    }

    fn refused(world: &Snapshot) -> bool {
        matches!(Snapshot::decode(&world.encode().unwrap()), Err(Error::Damaged(_)))
    }

    /// Files whose checksums are all right: made by someone with this very program.
    #[test]
    fn well_made_hostile_files_are_refused() {
        assert!(!refused(&world(&[("a.json", b"{}")])));
        for path in ["../a.json", "/a.json", "C:/a.json", "keys\\a.json", "savesync.json", "whitelist.txt", "a.exe", "nul.json"] {
            assert!(refused(&world(&[(path, b"{}")])), "{path}");
        }
        assert!(refused(&world(&[("a.json", b"{}"), ("A.json", b"{}")])), "one file on most devices");
        assert!(refused(&world(&[("a.json", b"not json")])));
        assert!(refused(&world(&[("a.json", "[".repeat(100_000).as_bytes())])), "deep nesting");
        let mut none = world(&[]);
        assert!(!refused(&none), "a player without a character");
        none.header.files.clear();
        none.files.clear();
        none.header = none.header.seal().unwrap();
        assert!(refused(&none));
        let names: Vec<String> = (0..=MAX_FILES).map(|n| format!("{n}.json")).collect();
        let many: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b"1"[..])).collect();
        assert!(refused(&world(&many)));

        // 64 MB of zeros behind a header that promises two bytes, and one that admits it.
        let mut bomb = world(&[("a.json", b"{}")]);
        bomb.files[1] = vec![b' '; 2 * MAX_BYTES];
        assert!(bomb.encode().unwrap().len() < 100_000 && refused(&bomb));
        assert!(refused(&world(&[("a.json", &bomb.files[1])])));

        // A changed history or name is another revision.
        let mut forged = world(&[("a.json", b"{}")]);
        forged.header.ancestors.push(Id([2; 16]));
        assert!(refused(&forged));
        for name in ["PC\nfree coins", "PC\u{202e}", &"x".repeat(41)] {
            let mut odd = world(&[("a.json", b"{}")]);
            odd.header.device = name.into();
            odd.header = odd.header.seal().unwrap();
            assert!(refused(&odd), "{name:?}");
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        let version = |text: &str| text.parse::<Version>().unwrap();
        assert!(version("v0.10.0") > version("0.9.9"));
        let six = version("0.6.1");
        assert!(["0.6.0", "0.6.1", "0.6.12", "0.5.9"].iter().all(|theirs| six.plays(version(theirs))));
        assert!(!["0.7.0", "0.10.0", "1.0.0"].iter().any(|theirs| six.plays(version(theirs))));
        assert!(version("1.0.0").plays(version("0.9.9")));
        assert!("0.1".parse::<Version>().is_err() && "v0.1.2.3".parse::<Version>().is_err());
    }
}
