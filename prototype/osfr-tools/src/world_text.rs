//! World Builder text: strings authored in-game get stable locale ids.
//!
//! The client shows quest titles, descriptions, objective text and NPC names
//! by locale id (`locale/en_us_data.dat`), so new text needs new locale rows.
//! The server hands out ids from a reserved range and keeps them in the live
//! world's `text.json`; `scripts/build_world_locale.py` writes them into a
//! client's locale pair with the pinned MIT FreeRealmsLocaleTools. Players see
//! new text after their client restarts with the rebuilt pair.
//!
//! A locale row is keyed by JenkinsLookup2("Global.Text.<id>") (Bob Jenkins'
//! public-domain lookup2, as FreeRealmsLocaleTools `Preimaging.GetHash`), so an
//! id is usable when its hash is not already a row in the stock file.
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufRead},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// (R) Authored ids start here, above every stock id (max 5,103,267) and the
/// opening journal labels (619..1236).
pub const FIRST_WORLD_TEXT_ID: i32 = 7_000_000;
const MAX_TEXT_CHARS: usize = 1000;

pub use crate::mods::basics::{jenkins_lookup2, locale_hash};

/// Row keys already used by a locale `.dat` (first column of each row).
pub fn stock_hashes(dat: &Path) -> io::Result<HashSet<u32>> {
    let file = fs::File::open(dat)?;
    let mut hashes = HashSet::new();
    for line in io::BufReader::new(file).split(b'\n') {
        let line = line?;
        let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line);
        let key = line.split(|b| *b == b'\t').next().unwrap_or_default();
        if let Some(hash) = std::str::from_utf8(key).ok().and_then(|k| k.parse::<u32>().ok()) {
            hashes.insert(hash);
        }
    }
    Ok(hashes)
}

/// L072: each locale row's text (`hash\ttag\ttext`), keyed by its hash.
pub fn locale_rows(dat: &Path) -> io::Result<HashMap<u32, String>> {
    let file = fs::File::open(dat)?;
    let mut rows = HashMap::new();
    for line in io::BufReader::new(file).split(b'\n') {
        let line = line?;
        let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let mut fields = line.splitn(3, |b| *b == b'\t');
        let (Some(key), Some(_tag), Some(text)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if let Some(hash) = std::str::from_utf8(key)
            .ok()
            .and_then(|k| k.parse::<u32>().ok())
        {
            rows.insert(hash, String::from_utf8_lossy(text).into_owned());
        }
    }
    Ok(rows)
}

/// [`locale_rows`] plus the rows of the content's `locale-additions.json` it lacks: what a client
/// shows once the launcher has added them. The phone app reads its texts from here and has no
/// launcher. Content without that file adds nothing.
pub fn client_rows(dat: &Path, content: Option<&Path>) -> io::Result<HashMap<u32, String>> {
    #[derive(Deserialize)]
    struct Additions {
        rows: Vec<Row>,
    }
    #[derive(Deserialize)]
    struct Row {
        hash: u32,
        text: String,
    }
    let mut rows = locale_rows(dat)?;
    let Some(content) = content else {
        return Ok(rows);
    };
    let added = match fs::read(content.join("locale-additions.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(rows),
        Err(error) => return Err(error),
    };
    let added: Additions = serde_json::from_slice(&added)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    for row in added.rows {
        rows.entry(row.hash).or_insert(row.text);
    }
    Ok(rows)
}

/// The host client's locale text, installed once by the gateway's `--client-locale`.
// ponytail: one process-wide table set at startup; a field on the gateway options if a process
// ever needs two locales.
static LOCALE: OnceLock<HashMap<u32, String>> = OnceLock::new();

pub fn install_locale(rows: HashMap<u32, String>) {
    let _ = LOCALE.set(rows);
}

/// The installed locale's text for a text id, if a locale was given and has that row.
pub fn locale_text(id: i32) -> Option<String> {
    LOCALE.get()?.get(&locale_hash(id)).cloned()
}

/// A name of the client's texts as a sentence needs it for `count` things. Many item names carry both forms,
/// `{n}Mug{pl="Mugs"}` (some rows write the quotes as `&quot;`), which only the client resolves by itself.
pub fn counted_name(text: &str, count: u32) -> String {
    let forms = text.strip_prefix("{n}").and_then(|text| text.strip_suffix('}')?.split_once("{pl="));
    let Some((one, many)) = forms else {
        return text.to_owned();
    };
    let many = many.replace("&quot;", "\"");
    let many = many.trim_matches('"');
    if count > 1 && !many.is_empty() { many } else { one }.to_owned()
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct TextEntry {
    pub id: i32,
    pub text: String,
    #[serde(default)]
    pub author: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
struct TextFile {
    schema_version: u32,
    next_id: i32,
    entries: Vec<TextEntry>,
}

/// Authored strings of one live world (`text.json`).
#[derive(Debug)]
pub struct TextPool {
    path: PathBuf,
    next_id: i32,
    pub entries: Vec<TextEntry>,
}

impl TextPool {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let path = dir.join("text.json");
        if !path.is_file() {
            return Ok(Self {
                path,
                next_id: FIRST_WORLD_TEXT_ID,
                entries: Vec::new(),
            });
        }
        let file: TextFile = serde_json::from_slice(&fs::read(&path)?)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("text.json: {e}")))?;
        Ok(Self {
            path,
            next_id: file.next_id.max(FIRST_WORLD_TEXT_ID),
            entries: file.entries,
        })
    }

    pub fn get(&self, id: i32) -> Option<&str> {
        self.entries.iter().find(|e| e.id == id).map(|e| e.text.as_str())
    }

    /// The id for `text`: an existing one for identical text, else the next
    /// id whose locale hash no stock row uses. Saves the file.
    pub fn add(
        &mut self,
        text: &str,
        author: Option<&str>,
        stock: Option<&HashSet<u32>>,
    ) -> io::Result<i32> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS || text.contains(['\t', '\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("text must be 1..{MAX_TEXT_CHARS} characters on one line"),
            ));
        }
        if let Some(entry) = self.entries.iter().find(|e| e.text == text) {
            return Ok(entry.id);
        }
        // A text.json whose next_id reached i32::MAX refuses instead of wrapping to a negative id.
        let exhausted =
            || io::Error::new(io::ErrorKind::InvalidData, "world text ids are exhausted");
        let mut id = self.next_id;
        while stock.is_some_and(|hashes| hashes.contains(&locale_hash(id))) {
            id = id.checked_add(1).ok_or_else(exhausted)?;
        }
        let next_id = id.checked_add(1).ok_or_else(exhausted)?;
        self.entries.push(TextEntry {
            id,
            text: text.to_owned(),
            author: author.map(str::to_owned),
        });
        self.next_id = next_id;
        self.save()?;
        Ok(id)
    }

    fn save(&self) -> io::Result<()> {
        let file = TextFile {
            schema_version: 1,
            next_id: self.next_id,
            entries: self.entries.clone(),
        };
        let text = serde_json::to_string_pretty(&file)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        // Atomic (temp + fsync + rename), like every other persisted file.
        crate::character_store::replace_bytes(&self.path, (text + "\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_the_python_and_community_tool_values() {
        assert_eq!(jenkins_lookup2(b""), 3_175_731_469);
        assert_eq!(locale_hash(7_000_000), 9_863_440);
        assert_eq!(locale_hash(15_623), 984_541_795);
    }

    #[test]
    fn a_counted_name_takes_the_form_for_its_number() {
        for marked in ["{n}Birthday Invitation{pl=\"Birthday Invitations\"}", "{n}Birthday Invitation{pl=&quot;Birthday Invitations&quot;}"] {
            assert_eq!(counted_name(marked, 1), "Birthday Invitation");
            assert_eq!(counted_name(marked, 3), "Birthday Invitations");
        }
        assert_eq!(counted_name("Silver Bar", 10), "Silver Bar");
    }

    #[test]
    fn pool_reuses_text_skips_stock_hashes_and_persists() {
        let dir = std::env::temp_dir().join(format!("osfr-text-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let stock = HashSet::from([locale_hash(FIRST_WORLD_TEXT_ID)]);
        let mut pool = TextPool::load(&dir).unwrap();
        let hunt = pool.add("Find Bob!", Some("alice"), Some(&stock)).unwrap();
        assert_eq!(hunt, FIRST_WORLD_TEXT_ID + 1, "skips an id whose hash is a stock row");
        assert_eq!(pool.add("  Find Bob! ", None, Some(&stock)).unwrap(), hunt, "same text, same id");
        let other = pool.add("Bob is hiding near the bridge.", None, None).unwrap();
        assert_eq!(other, hunt + 1);
        assert!(pool.add("two\nlines", None, None).is_err());
        let reloaded = TextPool::load(&dir).unwrap();
        assert_eq!(reloaded.get(hunt), Some("Find Bob!"));
        assert_eq!(reloaded.entries[0].author.as_deref(), Some("alice"));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Hygiene L116: the last id is refused before anything is stored or saved.
    #[test]
    fn a_pool_at_the_end_of_the_id_range_refuses_instead_of_wrapping() {
        let mut pool = TextPool {
            path: std::env::temp_dir().join("osfr-text-never-written.json"),
            next_id: i32::MAX,
            entries: Vec::new(),
        };
        assert!(pool.add("One more line", None, None).is_err());
        assert!(pool.entries.is_empty());
        assert_eq!(pool.next_id, i32::MAX);
    }

    #[test]
    fn stock_hashes_read_the_first_column() {
        let dir = std::env::temp_dir().join(format!("osfr-dat-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dat = dir.join("en_us_data.dat");
        fs::write(&dat, "\u{feff}42093\tugdt\tLevel 15\n63491\tucdt\tBryan\nbad row\n").unwrap();
        assert_eq!(stock_hashes(&dat).unwrap(), HashSet::from([42_093, 63_491]));
        fs::remove_dir_all(&dir).unwrap();
    }
}
