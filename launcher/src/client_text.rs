//! Text the server shows that the stock client locale lacks (L073).
//!
//! The local server release carries `content/locale-additions.json`: rows of (hash, tag, text),
//! today the opening's reconstructed objective labels, which the stock journal shows as
//! "<STRING 0 NOT FOUND>". Before launch the launcher adds any missing row to the player's own
//! `locale/en_us_data.dat` and `.dir`, written the way the community locale tool writes them
//! (FreeRealmsLocaleTools, MIT): `.dat` rows in hash order after a UTF-8 BOM, CRLF lines of
//! `hash\ttag\ttext`; `.dir` header lines with `Count` and `MD5Checksum` (of the whole `.dat`)
//! kept in step, then `hash\toffset\tlength\tflag` per row. Rows already present are never changed.
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

const BOM: &[u8] = b"\xef\xbb\xbf";
const DAT: &str = "locale/en_us_data.dat";
const DIR: &str = "locale/en_us_data.dir";
/// How the name of a file ends that is written but not in its place yet.
pub(crate) const STAGED: &str = ".text-tmp";
const LOCALE_LIMIT: u64 = 64 << 20;
const MAX_ROWS: usize = 10_000;

#[derive(Deserialize)]
struct Additions {
    schema_version: u32,
    locale: String,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
pub(crate) struct Row {
    pub(crate) hash: u32,
    pub(crate) tag: String,
    pub(crate) text: String,
}

/// Add the rows of `additions` (a release's `locale-additions.json`) that `client`'s en_US locale
/// lacks. No file, or nothing missing, writes nothing. Returns how many rows were added.
pub fn ensure_rows(client: &Path, additions: &Path) -> io::Result<usize> {
    if !additions.try_exists()? {
        return Ok(0);
    }
    let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    let additions: Additions = serde_json::from_slice(&read_bounded(additions)?)
        .map_err(|e| invalid(&format!("locale additions: {e}")))?;
    if additions.schema_version != 1
        || additions.locale != "en_US"
        || additions.rows.len() > MAX_ROWS
    {
        return Err(invalid("locale additions: unsupported schema or locale"));
    }
    for row in &additions.rows {
        let clean = |s: &str| !s.contains(['\t', '\r', '\n']);
        if row.tag.len() != 4
            || !row.tag.bytes().all(|b| b.is_ascii_lowercase())
            || !clean(&row.text)
        {
            return Err(invalid("locale additions: a row is not one plain line"));
        }
    }
    add_rows(client, &additions.rows)
}

/// Add the `rows` that `client`'s en_US locale lacks; rows already there are never changed.
/// Returns how many were added. The GM tools' wheel labels use it too.
pub(crate) fn add_rows(client: &Path, rows: &[Row]) -> io::Result<usize> {
    let (files, added) = with_rows(client, rows)?;
    if added > 0 {
        swap(&files.map(|(name, bytes)| (client.join(name), bytes)))?;
    }
    Ok(added)
}

/// What [`add_rows`] writes, by its name in the client, and how many rows are new. The `.dat` first.
pub(crate) fn with_rows(client: &Path, rows: &[Row]) -> io::Result<([(&'static str, Vec<u8>); 2], usize)> {
    let (dat, dir) = paths(client);
    let ((dat, dir), added) = merge(&read_bounded(&dat)?, &read_bounded(&dir)?, rows)?;
    Ok(([(DAT, dat), (DIR, dir)], added))
}

/// Where a row's text is in the `.dat`, with the tab before it.
fn find_row(dat: &[u8], dir: &[u8], hash: u32) -> Option<std::ops::Range<usize>> {
    let line = dir
        .split(|b| *b == b'\n')
        .find(|line| key(line) == Some(hash))?;
    let mut numbers = line.split(|b| *b == b'\t').skip(1);
    let mut number =
        || -> Option<usize> { std::str::from_utf8(numbers.next()?).ok()?.parse().ok() };
    let (start, length) = (number()?, number()?);
    let end = start.checked_add(length)?;
    let row = dat.get(start..end).filter(|row| key(row) == Some(hash))?;
    let tab = row.iter().enumerate().filter(|(_, b)| **b == b'\t').nth(1)?.0;
    Some(start + tab..end)
}

/// The text of one row, with the tab before it.
pub(crate) fn row(client: &Path, hash: u32) -> io::Result<Option<Vec<u8>>> {
    let (dat, dir) = paths(client);
    let (dat, dir) = (read_bounded(&dat)?, read_bounded(&dir)?);
    Ok(find_row(&dat, &dir, hash).map(|range| dat[range].to_vec()))
}

/// Change one row's text to one of the same length, so every offset in the `.dir` stays right and
/// only its `MD5Checksum` follows.
pub(crate) fn set_row(client: &Path, hash: u32, text: &[u8]) -> io::Result<()> {
    const CHECKSUM: &[u8] = b"## MD5Checksum:\t";
    let (dat_path, dir_path) = paths(client);
    let (mut dat, mut dir) = (read_bounded(&dat_path)?, read_bounded(&dir_path)?);
    let range = find_row(&dat, &dir, hash)
        .filter(|range| range.len() == text.len())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no such row of that length"))?;
    dat[range].copy_from_slice(text);
    let md5 = crate::patch::md5_upper(&dat).map_err(io::Error::other)?;
    let at = dir.windows(CHECKSUM.len()).position(|w| w == CHECKSUM);
    if let Some(at) = at.map(|at| at + CHECKSUM.len())
        && let Some(old) = dir.get_mut(at..at + md5.len())
    {
        old.copy_from_slice(md5.as_bytes());
    }
    swap(&[(dat_path, dat), (dir_path, dir)])
}

fn paths(client: &Path) -> (PathBuf, PathBuf) {
    (client.join(DAT), client.join(DIR))
}

/// The new `.dat` and `.dir`, and how many rows were added.
fn merge(dat: &[u8], dir: &[u8], rows: &[Row]) -> io::Result<((Vec<u8>, Vec<u8>), usize)> {
    let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
    if !dat.starts_with(BOM) {
        return Err(invalid("locale .dat has no UTF-8 BOM"));
    }
    // Rows are read through the .dir (text may hold line breaks): hash, offset, length, flag.
    let mut header = Vec::new();
    let mut lines: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let mut flags = BTreeMap::new();
    for line in dir.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"##") {
            header.push(line.to_vec());
            continue;
        }
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&[u8]> = line.split(|b| *b == b'\t').collect();
        let number =
            |i: usize| -> Option<usize> { std::str::from_utf8(fields.get(i)?).ok()?.parse().ok() };
        let (Some(hash), Some(offset), Some(length), Some(flag)) =
            (key(line), number(1), number(2), fields.get(3))
        else {
            return Err(invalid("locale .dir row is not hash, offset, length, flag"));
        };
        let row = offset
            .checked_add(length)
            .and_then(|end| dat.get(offset..end))
            .filter(|row| key(row) == Some(hash))
            .ok_or_else(|| invalid("locale .dir row does not point at its .dat row"))?;
        if lines.insert(hash, row.to_vec()).is_some() {
            return Err(invalid("locale .dir repeats a hash"));
        }
        flags.insert(hash, flag.to_vec());
    }
    let mut added = 0;
    for row in rows {
        if !lines.contains_key(&row.hash) {
            let line = format!("{}\t{}\t{}", row.hash, row.tag, row.text).into_bytes();
            lines.insert(row.hash, line);
            added += 1;
        }
    }
    if added == 0 {
        return Ok(((Vec::new(), Vec::new()), 0));
    }
    let mut new_dat = BOM.to_vec();
    let mut index = Vec::new();
    for (hash, line) in &lines {
        let offset = new_dat.len();
        new_dat.extend(line);
        new_dat.extend(b"\r\n");
        let flag = flags.get(hash).map_or(&b"d"[..], Vec::as_slice);
        index.push((
            format!("{hash}\t{offset}\t{}\t", line.len()).into_bytes(),
            flag.to_vec(),
        ));
    }
    let md5 = crate::patch::md5_upper(&new_dat).map_err(io::Error::other)?;
    let mut new_dir = Vec::new();
    for line in header {
        let line = if line.starts_with(b"## Count:") {
            format!("## Count:\t{}", lines.len()).into_bytes()
        } else if line.starts_with(b"## MD5Checksum:") {
            format!("## MD5Checksum:\t{md5}").into_bytes()
        } else {
            line
        };
        new_dir.extend(line);
        new_dir.extend(b"\r\n");
    }
    for (row, flag) in index {
        new_dir.extend(row);
        new_dir.extend(flag);
        new_dir.extend(b"\r\n");
    }
    Ok(((new_dat, new_dir), added))
}

fn key(line: &[u8]) -> Option<u32> {
    let field = line.split(|b| *b == b'\t').next()?;
    std::str::from_utf8(field).ok()?.parse().ok()
}

fn read_bounded(path: &Path) -> io::Result<Vec<u8>> {
    if fs::metadata(path)?.len() > LOCALE_LIMIT {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "file too large"));
    }
    fs::read(path)
}

/// Write all of `files`, or put back what was there: the `.dat` and the `.dir` fit only together.
/// The new files and a copy of each old one are on the disk before the first change, so a full disk
/// is noticed in time, and the way back needs no room.
pub(crate) fn swap(files: &[(PathBuf, impl AsRef<[u8]>)]) -> io::Result<()> {
    let mut ready = Vec::new();
    for (path, bytes) in files {
        let old = if path.exists() { Some(Staged::write(path, &read_bounded(path)?)?) } else { None };
        ready.push((path, Staged::write(path, bytes.as_ref())?, old));
    }
    for (at, (path, new, _)) in ready.iter().enumerate() {
        let Err(error) = new.place(path) else { continue };
        for (path, _, old) in &ready[..at] {
            if let Err(stuck) = old.as_ref().map_or_else(|| fs::remove_file(path), |old| old.place(path)) {
                return Err(io::Error::other(format!("{error}, and {} could not be put back: {stuck}", path.display())));
            }
        }
        return Err(error);
    }
    Ok(())
}

/// On the disk before it takes the place of the old file, so a power cut leaves one of the two.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    Staged::write(path, bytes)?.place(path)
}

/// A file on the disk beside its place, under a name of its own. Gone when it is not needed.
struct Staged(PathBuf);

impl Staged {
    fn write(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(format!(".{}-{}{STAGED}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let staged = Self(path.with_file_name(name));
        let mut file = fs::File::create(&staged.0)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(staged)
    }

    fn place(&self, path: &Path) -> io::Result<()> {
        fs::rename(&self.0, path)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(hash: u32, text: &str) -> Row {
        Row {
            hash,
            tag: "ucdt".into(),
            text: text.into(),
        }
    }

    fn locale(rows: &[(u32, &str)]) -> (Vec<u8>, Vec<u8>) {
        let mut dat = BOM.to_vec();
        let mut dir = b"## Count:\t2\r\n## Game:\tFRLM\r\n## MD5Checksum:\tX\r\n".to_vec();
        for (hash, text) in rows {
            let line = format!("{hash}\tugdt\t{text}");
            dir.extend(format!("{hash}\t{}\t{}\td\r\n", dat.len(), line.len()).into_bytes());
            dat.extend(line.into_bytes());
            dat.extend(b"\r\n");
        }
        (dat, dir)
    }

    #[test]
    fn missing_rows_go_in_hash_order_and_the_header_follows() {
        let (dat, dir) = locale(&[(10, "ten"), (30, "thirty")]);
        let ((dat, dir), added) =
            merge(&dat, &dir, &[row(20, "twenty"), row(10, "not ten")]).unwrap();
        assert_eq!(added, 1);
        assert_eq!(
            dat,
            b"\xef\xbb\xbf10\tugdt\tten\r\n20\tucdt\ttwenty\r\n30\tugdt\tthirty\r\n"
        );
        let md5 = crate::patch::md5_upper(&dat).unwrap();
        let expected = format!(
            "## Count:\t3\r\n## Game:\tFRLM\r\n## MD5Checksum:\t{md5}\r\n10\t3\t11\td\r\n20\t16\t14\td\r\n30\t32\t14\td\r\n"
        );
        assert_eq!(String::from_utf8(dir).unwrap(), expected);
    }

    #[test]
    fn a_row_changes_in_place_and_only_the_checksum_follows() {
        let client = std::env::temp_dir().join(format!("client-text-row-{}", std::process::id()));
        fs::create_dir_all(client.join("locale")).unwrap();
        let (dat, dir) = locale(&[(10, "ten"), (30, "thirty")]);
        let checksum = |dat: &[u8]| crate::patch::md5_upper(dat).unwrap();
        let dir = String::from_utf8(dir)
            .unwrap()
            .replace("\tX", &format!("\t{}", checksum(&dat)));
        let (dat_path, dir_path) = paths(&client);
        fs::write(&dat_path, &dat).unwrap();
        fs::write(&dir_path, &dir).unwrap();
        assert_eq!(super::row(&client, 30).unwrap().unwrap(), b"\tthirty");
        assert_eq!(super::row(&client, 20).unwrap(), None);
        assert!(set_row(&client, 30, b"\tlonger than thirty").is_err());
        set_row(&client, 30, b"\tTHIRTY").unwrap();
        let new = fs::read(&dat_path).unwrap();
        assert_eq!(new, b"\xef\xbb\xbf10\tugdt\tten\r\n30\tugdt\tTHIRTY\r\n");
        assert_eq!(
            fs::read_to_string(&dir_path).unwrap(),
            dir.replace(&checksum(&dat), &checksum(&new))
        );
        fs::remove_dir_all(client).unwrap();
    }

    #[test]
    fn nothing_missing_writes_nothing() {
        let (dat, dir) = locale(&[(10, "ten")]);
        assert_eq!(merge(&dat, &dir, &[row(10, "ten")]).unwrap().1, 0);
    }

    #[test]
    fn md5_is_the_standard_digest() {
        assert_eq!(
            crate::patch::md5_upper(b"abc").unwrap(),
            "900150983CD24FB0D6963F7D28E17F72"
        );
    }

    /// By hand against the lab files: `OSFR_STOCK_LOCALE=<client>/locale OSFR_LAB_LOCALE=<package>/locale
    /// OSFR_ADDITIONS=<data/release/locale-additions.json> cargo test -- --ignored community_tool`.
    /// Our write of the release rows into a stock locale is byte-identical to the community tool's
    /// (the overlay the native harness proved in the client).
    #[test]
    #[ignore]
    fn matches_the_community_tool_byte_for_byte() {
        let var = |name| PathBuf::from(std::env::var(name).unwrap());
        let read = |dir: PathBuf, name: &str| fs::read(dir.join(name)).unwrap();
        let additions: Additions =
            serde_json::from_slice(&fs::read(var("OSFR_ADDITIONS")).unwrap()).unwrap();
        let ((dat, dir), added) = merge(
            &read(var("OSFR_STOCK_LOCALE"), "en_us_data.dat"),
            &read(var("OSFR_STOCK_LOCALE"), "en_us_data.dir"),
            &additions.rows,
        )
        .unwrap();
        assert_eq!(added, additions.rows.len());
        assert!(
            dat == read(var("OSFR_LAB_LOCALE"), "en_us_data.dat"),
            ".dat differs"
        );
        assert!(
            dir == read(var("OSFR_LAB_LOCALE"), "en_us_data.dir"),
            ".dir differs"
        );
    }
}
