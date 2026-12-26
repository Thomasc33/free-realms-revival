//! `client.plan`, written by `make_plan.py`: the client files to keep, and the chunks they are in.
use crate::sha256;

/// A stretch of one file, from one chunk.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Part {
    pub file: usize,
    /// Where it goes in the file, and where it is in the chunk.
    pub to: u64,
    pub from: usize,
    pub length: usize,
    pub sha256: String,
}

/// One body on the host. Its address is the SHA-256 of what the host sends.
#[derive(Clone, Debug)]
pub struct Chunk {
    pub wire: u64,
    pub size: usize,
    pub zlib: bool,
    pub key: String,
    pub sha256: String,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug)]
pub struct File {
    pub path: String,
    pub size: u64,
    /// Only of the release's files: the launcher changes some of the client's.
    pub sha256: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// The SHA-256 of the plan itself, which names it. Without `program` and `server`, which change nothing on disk.
    pub id: String,
    /// The release whose content and terrain the server inside this app is made for.
    pub release: String,
    /// What those come to, to say how big the download is before the list is there.
    pub release_bytes: u64,
    /// The release's `content` and `terrain`, only to see what a player's own copy lacks and whether it is of that
    /// release. What is fetched goes by the signed list.
    pub server: Vec<File>,
    /// The chunk of the original program that holds the login key, for [`crate::program`]. It is no part of
    /// the game's files.
    pub program: Option<Chunk>,
    pub files: Vec<File>,
    pub chunks: Vec<Chunk>,
}

/// The largest chunk the host's index knows.
const CHUNK: usize = 8 << 20;

impl Plan {
    /// The plan this app was built with.
    pub fn own() -> Self {
        Self::parse(include_str!("../client.plan")).expect("the plan in the app is whole")
    }

    /// `None` when anything in it does not add up.
    pub fn parse(text: &str) -> Option<Self> {
        let on_disk = |line: &&str| !line.starts_with("program ") && !line.starts_with("server ");
        let files: String = text.split_inclusive('\n').filter(on_disk).collect();
        let mut plan = Self {
            id: sha256(files.as_bytes()),
            release: String::new(),
            release_bytes: 0,
            server: Vec::new(),
            program: None,
            files: Vec::new(),
            chunks: Vec::new(),
        };
        for line in text.lines() {
            let (kind, rest) = line.split_once(' ')?;
            let words: Vec<&str> = rest.split(' ').collect();
            match (kind, &words[..]) {
                ("index", [_]) => {}
                ("release", [tag, bytes]) => (plan.release, plan.release_bytes) = (tag.to_string(), bytes.parse().ok()?),
                ("file", [size, path]) if valid_path(path) => {
                    plan.files.push(File { path: path.to_string(), size: size.parse().ok()?, sha256: None })
                }
                ("server", [size, sha256, path]) if valid_path(path) && valid_hash(sha256) => plan.server.push(File {
                    path: path.to_string(),
                    size: size.parse().ok()?,
                    sha256: Some(sha256.to_string()),
                }),
                ("chunk" | "program", [wire, size, zlib @ ("zlib" | "raw"), key, sha256]) => {
                    let chunk = Chunk {
                        wire: wire.parse().ok()?,
                        size: size.parse().ok().filter(|size| *size <= CHUNK)?,
                        zlib: *zlib == "zlib",
                        key: valid_hash(key).then(|| key.to_string())?,
                        sha256: valid_hash(sha256).then(|| sha256.to_string())?,
                        parts: Vec::new(),
                    };
                    (chunk.wire <= CHUNK as u64).then(|| match kind {
                        "program" => plan.program = Some(chunk),
                        _ => plan.chunks.push(chunk),
                    })?;
                }
                ("part", [file, to, from, length, sha256]) => {
                    let chunk = plan.chunks.last_mut()?;
                    let part = Part {
                        file: file.parse().ok()?,
                        to: to.parse().ok()?,
                        from: from.parse().ok()?,
                        length: length.parse().ok()?,
                        sha256: valid_hash(sha256).then(|| sha256.to_string())?,
                    };
                    let fits = part.from.checked_add(part.length)? <= chunk.size
                        && part.to.checked_add(part.length as u64)? <= plan.files.get(part.file)?.size;
                    fits.then(|| chunk.parts.push(part))?;
                }
                _ => return None,
            }
        }
        (!plan.release.is_empty() && !plan.chunks.is_empty()).then_some(plan)
    }

    pub fn wire(&self) -> u64 {
        self.chunks.iter().map(|chunk| chunk.wire).sum()
    }
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The launcher's rule (`valid_path` in its `patch.rs`): plain names, `/` between folders, nothing
/// hidden, no way up, and none of the names Windows keeps for devices.
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 220
        && path.split('/').all(|part| {
            let base = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
            let numbered = base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT"));
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with(['.', ' '])
                && !part.to_ascii_lowercase().ends_with(".part")
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.() ".contains(&b))
                && !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(numbered && base.as_bytes()[3].is_ascii_digit())
        })
}
