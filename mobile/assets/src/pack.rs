//! `Assets_NNN.pack`: a chain of big-endian directory blocks (`next block`, `count`, then
//! `name length, name, offset, length, crc` per file). Names compare without case.
use crate::{Error, Reader, Result, reader::latin1};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

struct Entry {
    pack: usize,
    offset: u32,
    length: u32,
}

/// What the packs hold, by name in lower case.
///
/// A folder made by `fetch/phone_folder.py` has only what a phone gets, and a list of the rest.
/// Whoever asks for something on that list is told on the console, once for each name.
#[derive(Default)]
struct Entries {
    found: HashMap<String, Entry>,
    left_out: Mutex<HashSet<String>>,
}

impl Entries {
    fn get(&self, name: &str) -> Option<&Entry> {
        let entry = self.found.get(name);
        if entry.is_none() {
            self.note(name);
        }
        entry
    }

    fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn note(&self, name: &str) {
        if self.left_out.lock().unwrap_or_else(|e| e.into_inner()).remove(name) {
            eprintln!("NOT ON THE PHONE: {name}");
        }
    }
}

/// Every pack in one folder. Reading is safe from any thread.
pub struct Packs {
    root: PathBuf,
    files: Vec<Mutex<File>>,
    entries: Entries,
}

impl Packs {
    /// Index `Assets*.pack` and the card game's `assetpack*.pack` under `root`, without the launcher's
    /// `.stock` copies. When a name is in two packs the first one wins.
    pub fn open(root: &Path) -> Result<Self> {
        let io = |e: std::io::Error| Error::Io(format!("{}: {e}", root.display()));
        let mut paths: Vec<PathBuf> = std::fs::read_dir(root)
            .map_err(io)?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                ["assets", "assetpack"].iter().any(|start| name.starts_with(start))
                    && name.ends_with(".pack")
                    && !name.ends_with(".stock.pack")
            })
            .collect();
        paths.sort();
        if paths.is_empty() {
            return Err(Error::Io(format!("no Assets_*.pack files in {}", root.display())));
        }
        let mut packs = Self { root: root.into(), files: Vec::new(), entries: Entries::default() };
        if let Ok(list) = std::fs::read_to_string(root.join("not-on-phone.txt")) {
            packs.entries.left_out = Mutex::new(list.lines().map(str::to_lowercase).collect());
        }
        for path in paths {
            let mut file = File::open(&path).map_err(io)?;
            let pack = packs.files.len();
            directory(&mut file, |name, offset, length| {
                packs.entries.found.entry(name.to_lowercase()).or_insert(Entry { pack, offset, length });
            })?;
            packs.files.push(Mutex::new(file));
        }
        Ok(packs)
    }

    /// The folder they are in.
    pub fn folder(&self) -> &Path {
        &self.root
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(&name.to_lowercase())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.found.keys().map(String::as_str)
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let missing = || Error::Missing(name.into());
        let entry = self.entries.get(&name.to_lowercase()).ok_or_else(missing)?;
        let mut file = self.files[entry.pack].lock().unwrap_or_else(|e| e.into_inner());
        // `take` + `read_to_end` rather than a buffer of the stated length: a damaged directory
        // cannot make this allocate more than the file holds.
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(entry.offset.into()))
            .and_then(|_| (&mut *file).take(entry.length.into()).read_to_end(&mut bytes))
            .map_err(|e| Error::Io(format!("{name}: {e}")))?;
        if bytes.len() == entry.length as usize { Ok(bytes) } else { Err(Error::Truncated("pack")) }
    }

    /// The length of a file, for [`Self::read_part`].
    pub fn size(&self, name: &str) -> Option<u32> {
        Some(self.entries.get(&name.to_lowercase())?.length)
    }

    /// Fill `into` from the middle of a file, for what is played while it is read. Gives how much
    /// there was; 0 at the end.
    pub fn read_part(&self, name: &str, from: u32, into: &mut [u8]) -> Result<usize> {
        let entry = self.entries.get(&name.to_lowercase()).ok_or_else(|| Error::Missing(name.into()))?;
        let left = entry.length.saturating_sub(from) as usize;
        let length = into.len().min(left);
        let mut file = self.files[entry.pack].lock().unwrap_or_else(|e| e.into_inner());
        file.seek(SeekFrom::Start(u64::from(entry.offset) + u64::from(from)))
            .and_then(|_| file.read(&mut into[..length]))
            .map_err(|e| Error::Io(format!("{name}: {e}")))
    }

    /// A file the client keeps beside the packs, such as `Resources/SKY/sky_wilds24.xml`.
    /// Never one outside the client: some names come from a server.
    pub fn read_loose(&self, relative: &str) -> Result<Vec<u8>> {
        if !Path::new(relative).components().all(|part| matches!(part, Component::Normal(_))) {
            return Err(Error::Invalid("path"));
        }
        std::fs::read(self.root.join(relative)).map_err(|e| {
            self.entries.note(&relative.to_lowercase());
            Error::Io(format!("{relative}: {e}"))
        })
    }
}

fn directory(file: &mut File, mut entry: impl FnMut(String, u32, u32)) -> Result<()> {
    let io = |e: std::io::Error| Error::Io(e.to_string());
    let size = file.metadata().map_err(io)?.len();
    let mut at = 0u64;
    // Blocks lie side by side, so a chain that is longer than the file reads some of it again.
    let mut length = 0;
    while length <= size {
        file.seek(SeekFrom::Start(at)).map_err(io)?;
        let mut head = [0; 8];
        file.read_exact(&mut head).map_err(|_| Error::Truncated("pack"))?;
        let mut head = Reader::new(&head, "pack");
        let (next, count) = (head.u32_be()?, head.u32_be()?);
        // The client writes 8 KB blocks; ours may be larger, so read a block in one gulp that
        // covers any sane one.
        let mut block = Vec::new();
        file.take(u64::from(count).saturating_mul(272).min(64 << 20))
            .read_to_end(&mut block)
            .map_err(io)?;
        let mut r = Reader::new(&block, "pack");
        for _ in 0..count {
            let length = r.u32_be()? as usize;
            let name = latin1(r.take(length)?);
            let (offset, length, _crc) = (r.u32_be()?, r.u32_be()?, r.u32_be()?);
            entry(name, offset, length);
        }
        length += 8 + (block.len() - r.remaining()) as u64;
        if next == 0 {
            return Ok(());
        }
        at = next.into();
    }
    Err(Error::Invalid("pack"))
}

/// Write one pack holding `files` (used to make the small pack a phone needs for one region).
pub fn write_pack(path: &Path, files: &[(String, Vec<u8>)]) -> Result<()> {
    let directory: usize = files.iter().map(|(name, _)| 16 + name.len()).sum();
    let total: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
    if directory + total > i32::MAX as usize {
        return Err(Error::Limit("pack"));
    }
    let mut head = Vec::with_capacity(8 + directory);
    head.extend(0u32.to_be_bytes());
    head.extend((files.len() as u32).to_be_bytes());
    let mut offset = 8 + directory;
    for (name, bytes) in files {
        head.extend((name.len() as u32).to_be_bytes());
        head.extend(name.as_bytes());
        head.extend((offset as u32).to_be_bytes());
        head.extend((bytes.len() as u32).to_be_bytes());
        head.extend(0u32.to_be_bytes()); // Our reader does not check the crc.
        offset += bytes.len();
    }
    let write = || -> std::io::Result<()> {
        let mut file = std::io::BufWriter::new(File::create(path)?);
        file.write_all(&head)?;
        for (_, bytes) in files {
            file.write_all(bytes)?;
        }
        file.flush()
    };
    write().map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("fr-assets-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_written_pack_reads_back_without_case() {
        let dir = folder("round-trip");
        let files = [("One.txt".into(), b"first".to_vec()), ("two.bin".into(), vec![])];
        write_pack(&dir.join("Assets_000.pack"), &files).unwrap();
        let packs = Packs::open(&dir).unwrap();
        assert_eq!(packs.read("ONE.TXT").unwrap(), b"first");
        assert_eq!(packs.read("two.bin").unwrap(), b"");
        let mut part = [0; 8];
        assert_eq!((packs.size("one.txt"), packs.read_part("one.txt", 3, &mut part)), (Some(5), Ok(2)));
        assert_eq!(&part[..2], b"st");
        assert_eq!(packs.read_part("one.txt", 9, &mut part), Ok(0));
        assert_eq!(packs.read("three"), Err(Error::Missing("three".into())));
        drop(packs);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_directories_are_errors() {
        let dir = folder("damaged");
        let looped = [0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0];
        let endless = [0, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 9];
        for bytes in [&looped[..], &endless[..], &[0, 0][..]] {
            std::fs::write(dir.join("Assets_000.pack"), bytes).unwrap();
            assert!(Packs::open(&dir).is_err());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_loop_through_a_big_directory_ends() {
        let dir = folder("loop");
        let count = 40_000u32;
        // An empty block that leads to a big one, which leads to itself.
        let mut bytes: Vec<u8> = [8, 0, 8, count].iter().flat_map(|w: &u32| w.to_be_bytes()).collect();
        for _ in 0..count {
            bytes.extend([0, 0, 0, 1, b'a', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        std::fs::write(dir.join("Assets_000.pack"), &bytes).unwrap();
        let start = std::time::Instant::now();
        assert_eq!(Packs::open(&dir).err(), Some(Error::Invalid("pack")));
        assert!(start.elapsed().as_secs() < 5, "read it again and again");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
