//! What a pack's scene files must look like before a client of 2014 may load them. That client
//! trusts every count and offset in its files, so nothing is let through that
//! `scripts/scene_writer.py` could not have written: one plain layout, every number in range,
//! nothing left over. Layouts: `restoration/piece_098.rs` (ground), `restoration/piece_080.rs`
//! (collision, a serialised Bullet tree). The launcher can include this file as it is: it uses
//! `std` and `miniz_oxide` and nothing of this crate.

/// (R) Limits, all well above what a scene of 1 km needs.
const MAX_FILE: usize = 4 << 20;
const MAX_UNPACKED: usize = 16 << 20;
const MAX_CHUNKS: u32 = 8;
const MAX_TEXTURES: u32 = 16;
const MAX_OBJECTS: u32 = 400;
const MAX_ROWS: usize = 4 * (MAX_CHUNKS * MAX_CHUNKS) as usize;
/// Metres; the client's own continent ends within 5 km of its middle.
const FAR: f32 = 10_000.0;
const TILES: usize = 16;

type Check<T> = Result<T, &'static str>;

/// Whether `name` is a kind of scene file this module knows.
pub fn is_scene_file(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".gzne", ".gcnk", ".gck2", "_tileinfo.txt", "areas.xml"].iter().any(|end| name.ends_with(end))
}

/// Refuses a scene file that is not exactly what the scene writer writes.
pub fn check(name: &str, bytes: &[u8]) -> Result<(), &'static str> {
    let name = name.to_ascii_lowercase();
    if bytes.len() > MAX_FILE {
        return Err("is larger than 4 MB");
    }
    if name.ends_with(".gzne") {
        zone(bytes)
    } else if name.ends_with(".gcnk") {
        chunk(bytes)
    } else if name.ends_with(".gck2") {
        flat_picture(bytes)
    } else if name.ends_with("_tileinfo.txt") {
        tile_list(plain(bytes)?)
    } else if name.ends_with("areas.xml") {
        areas(plain(bytes)?)
    } else {
        Err("is not a scene file")
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Check<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count).ok_or("ends too early")?;
        self.0 = rest;
        Ok(head)
    }
    fn u32(&mut self) -> Check<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| "ends too early")?))
    }
    fn number(&mut self) -> Check<f32> {
        let value = f32::from_bits(self.u32()?);
        if value.is_finite() && value.abs() <= FAR { Ok(value) } else { Err("has a number out of range") }
    }
    fn exactly(&mut self, values: &[u32]) -> Check<()> {
        for value in values {
            if self.u32()? != *value {
                return Err("has a layout we do not write");
            }
        }
        Ok(())
    }
    fn count(&mut self, limit: u32) -> Check<u32> {
        let count = self.u32()?;
        if count <= limit { Ok(count) } else { Err("has too many entries") }
    }
    fn file_name(&mut self, ends: &[&str]) -> Check<()> {
        let end = self.0.iter().take(65).position(|b| *b == 0).ok_or("has a name that does not end")?;
        let name = std::str::from_utf8(self.take(end)?).map_err(|_| "has a bad name")?;
        self.take(1)?;
        file_name(name, ends)
    }
    fn done(&self) -> Check<()> {
        if self.0.is_empty() { Ok(()) } else { Err("goes on after its end") }
    }
}

/// A bare name of letters, digits and `_`, with one of these endings (none given: a word).
fn file_name(name: &str, ends: &[&str]) -> Check<()> {
    let lower = name.to_ascii_lowercase();
    let stem = if ends.is_empty() { Some(lower.as_str()) } else { ends.iter().find_map(|end| lower.strip_suffix(end)) };
    let good = |stem: &str| (1..=60).contains(&stem.len()) && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if stem.is_some_and(good) { Ok(()) } else { Err("names a file it may not name") }
}

fn zone(bytes: &[u8]) -> Check<()> {
    let mut r = Reader(bytes);
    if r.take(4)? != b"GZNE" {
        return Err("is not a zone file");
    }
    r.exactly(&[2, 512, 128, 64_f32.to_bits(), 64_f32.to_bits(), 0, 0])?;
    for _ in 0..2 {
        let tiles = r.count(MAX_CHUNKS * 4)?;
        if tiles == 0 || tiles % 4 != 0 {
            return Err("has a size that is not whole");
        }
    }
    r.exactly(&[4492])?;
    for number in 0..r.count(MAX_TEXTURES)? {
        r.exactly(&[number])?;
        r.file_name(&[])?;
        r.file_name(&[".dds"])?;
        if !(1..=64).contains(&r.u32()?) {
            return Err("has a texture that repeats too often");
        }
        r.exactly(&[0])?;
    }
    r.exactly(&[0, 0])?;
    r.done()
}

fn unpack(r: &mut Reader) -> Check<Vec<u8>> {
    let (long, packed) = (r.u32()? as usize, r.u32()? as usize);
    if long > MAX_UNPACKED {
        return Err("unpacks to more than 16 MB");
    }
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(r.take(packed)?, long)
        .map_err(|_| "does not unpack")?;
    if out.len() == long { Ok(out) } else { Err("does not unpack to its size") }
}

/// A chunk's ground as one DXT1 picture of 1024 x 1024 points, for clients with simple ground.
fn flat_picture(bytes: &[u8]) -> Check<()> {
    const POINTS: u32 = 1024 * 512;
    let mut r = Reader(bytes);
    if r.take(4)? != b"GCK2" {
        return Err("is not a ground picture");
    }
    r.exactly(&[1, 1024])?;
    let picture = unpack(&mut r)?;
    r.done()?;
    let mut r = Reader(&picture);
    r.exactly(&[u32::from_le_bytes(*b"DDS "), 124, 0x81007, 1024, 1024, POINTS])?;
    r.exactly(&[0; 13])?;
    r.exactly(&[32, 4, u32::from_le_bytes(*b"DXT1"), 0, 0, 0, 0, 0, 0x1000, 0, 0, 0, 0])?;
    r.take(POINTS as usize)?;
    r.done()
}

fn chunk(bytes: &[u8]) -> Check<()> {
    let mut r = Reader(bytes);
    if r.take(4)? != b"GCNK" || r.u32()? != 5 {
        return Err("is not a ground file of version 5");
    }
    let (ground, solid) = (unpack(&mut r)?, unpack(&mut r)?);
    r.done()?;
    collision(&solid, &triangles(&ground)?)
}

/// Reads the ground whole; gives the number of triangles of each tile.
fn triangles(bytes: &[u8]) -> Check<Vec<u32>> {
    let mut r = Reader(bytes);
    r.exactly(&[TILES as u32])?;
    for number in 0..TILES as u32 {
        let (x, z) = (r.count(MAX_CHUNKS * 4 - 1)?, r.count(MAX_CHUNKS * 4 - 1)?);
        if x % 4 * 4 + z % 4 != number {
            return Err("has its tiles in another order");
        }
        r.exactly(&[number, 0])?;
        r.number()?;
        r.exactly(&[1, 0])?;
        r.number()?;
        r.exactly(&[1])?;
        r.count(MAX_TEXTURES - 1)?;
        for _ in 0..r.count(MAX_OBJECTS)? {
            r.u32()?; // an id shared by the tiles that list the same object
            r.file_name(&[".adr", ".agr"])?;
            r.exactly_empty_text()?;
            for _ in 0..8 {
                r.number()?;
            }
            if !(0.05..=100.0).contains(&r.number()?) {
                return Err("has an object of a size out of range");
            }
            r.exactly(&[255])?;
            r.u32()?;
            r.exactly(&[0, 0])?;
        }
        r.exactly(&[0, 0, 0, number, 0])?;
    }
    r.exactly(&[TILES as u32])?;
    let (mut indices, mut vertices, mut batches) = (0_u32, 0_u32, Vec::new());
    for _ in 0..TILES {
        r.exactly(&[indices])?;
        let corners = r.count(200_000)?;
        r.exactly(&[vertices])?;
        let points = r.count(65_536)?;
        if corners == 0 || corners % 3 != 0 || points < 3 {
            return Err("has a tile without ground");
        }
        batches.push((corners, points));
        (indices, vertices) = (indices + corners, vertices + points);
    }
    r.exactly(&[0, indices])?;
    for (corners, points) in &batches {
        for corner in r.take(*corners as usize * 2)?.chunks_exact(2) {
            if u32::from(u16::from_le_bytes([corner[0], corner[1]])) >= *points {
                return Err("has a triangle without its corner");
            }
        }
    }
    r.exactly(&[vertices])?;
    for _ in 0..vertices {
        for _ in 0..3 {
            r.number()?;
        }
        r.take(20)?;
    }
    r.done()?;
    Ok(batches.iter().map(|(corners, _)| corners / 3).collect())
}

impl Reader<'_> {
    fn exactly_empty_text(&mut self) -> Check<()> {
        if self.take(1)? == [0] { Ok(()) } else { Err("has a layout we do not write") }
    }
}

/// One tree for each tile. Its walk is checked whole: where a branch jumps to, which triangle a
/// leaf names, and that the pieces the client walks one by one lie inside it.
fn collision(bytes: &[u8], triangles: &[u32]) -> Check<()> {
    let mut file = Reader(bytes);
    for count in triangles {
        let size = file.u32()? as usize;
        file.exactly(&[0, 0, 0])?;
        let mut r = Reader(file.take(size)?);
        r.exactly(&[0; 4])?;
        for _ in 0..3 {
            for _ in 0..3 {
                // The third row is the scale, which may be large.
                if !f32::from_bits(r.u32()?).is_finite() {
                    return Err("has a number out of range");
                }
            }
            r.exactly(&[0])?;
        }
        r.exactly(&[274])?;
        let nodes = r.count(2 * count)?;
        r.exactly(&[1])?;
        let mut rest = [0; 29];
        for at in [4, 9, 14] {
            rest[at] = 1;
        }
        r.exactly(&rest[..26])?;
        let parts = r.count(nodes)?;
        r.exactly(&rest[27..])?;
        if nodes == 0 || parts == 0 {
            return Err("has a tile without collision");
        }
        let mut open = Vec::new(); // where the branches around this node end
        for node in 0..nodes {
            r.take(12)?;
            let link = r.u32()?.cast_signed();
            while open.last() == Some(&node) {
                open.pop();
            }
            if link >= 0 {
                if link.unsigned_abs() >= *count {
                    return Err("has a collision leaf without its triangle");
                }
            } else {
                let end = node.checked_add(link.unsigned_abs()).filter(|end| *end <= nodes);
                let end = end.ok_or("has a collision branch that leaves the tree")?;
                if end <= node + 1 || open.last().is_some_and(|outer| end > *outer) {
                    return Err("has collision branches that cross");
                }
                open.push(end);
            }
        }
        for _ in 0..parts {
            r.take(12)?;
            let (start, size) = (r.u32()?, r.u32()?);
            if size == 0 || start.checked_add(size).is_none_or(|end| end > nodes) {
                return Err("has a collision part outside the tree");
            }
            r.take(12)?;
        }
        r.done()?;
    }
    file.done()
}

fn plain(bytes: &[u8]) -> Check<&str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "is not plain text")?;
    if text.bytes().all(|b| matches!(b, b'\t' | b'\n' | b' '..=b'~')) { Ok(text) } else { Err("is not plain text") }
}

fn metres(text: &str) -> Check<f32> {
    let value = text.parse::<f32>().map_err(|_| "has a word where a number belongs")?;
    if value.is_finite() && value.abs() <= FAR { Ok(value) } else { Err("has a number out of range") }
}

fn tile_list(text: &str) -> Check<()> {
    if text.lines().count() > MAX_ROWS {
        return Err("has too many entries");
    }
    for line in text.lines() {
        let mut words = line.split('\t');
        file_name(words.next().unwrap_or_default(), &[".dds"])?;
        let numbers = words.map(metres).collect::<Check<Vec<_>>>()?;
        if numbers.len() != 5 {
            return Err("has a line that is not a name and five numbers");
        }
    }
    Ok(())
}

/// The music and sounds: `AreaDefinition` elements of `Property` lines, and nothing else of XML.
fn areas(text: &str) -> Check<()> {
    let (mut inside, mut lines) = (false, 0);
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        lines += 1;
        if lines > 500 {
            return Err("has too many entries");
        }
        if line == "</AreaDefinition>" && inside {
            inside = false;
        } else if let Some(rest) = line.strip_prefix("<AreaDefinition ").filter(|_| !inside) {
            inside = true;
            attributes(rest.strip_suffix('>'), &["name", "id", "shape", "x1", "y1", "z1", "radius"])?;
        } else if let Some(rest) = line.strip_prefix("<Property ").filter(|_| inside) {
            let names = ["type", "id", "TrackId", "SoundDefinitionId", "FinishPlaying", "RetriggerDelay"];
            attributes(rest.strip_suffix("/>"), &names)?;
        } else {
            return Err("has something else than areas and their sounds");
        }
    }
    if inside { Err("ends too early") } else { Ok(()) }
}

/// These attributes in this order: words for the first of each list and `shape`, else numbers.
fn attributes(text: Option<&str>, names: &[&str]) -> Check<()> {
    let mut rest = text.ok_or("has a tag that does not end")?.trim();
    for name in names {
        let after = rest.strip_prefix(name).and_then(|r| r.strip_prefix("=\"")).ok_or("has other attributes than ours")?;
        let (value, more) = after.split_once('"').ok_or("has a value that does not end")?;
        match *name {
            "name" => file_name(value, &[])?,
            "shape" if value == "sphere" => {}
            "type" if matches!(value, "Music(Background)" | "Sound(Background)") => {}
            "shape" | "type" => return Err("has a kind of area we do not write"),
            "id" | "TrackId" | "SoundDefinitionId" => {
                value.parse::<u32>().ok().filter(|n| *n <= 100_000_000).ok_or("has a bad number")?;
            }
            _ => {
                metres(value)?;
            }
        }
        rest = more.trim_start();
    }
    if rest.is_empty() { Ok(()) } else { Err("has other attributes than ours") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scene of the Bare Hill passes; cut short, or with a byte of its trees changed, it does not.
    #[test]
    fn our_own_scene_passes_and_broken_files_do_not() {
        // The launcher includes this file too, from another folder.
        let up = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).ancestors();
        let mut found = up.map(|at| at.join("packs/plus-area-bare-hill/client/scene")).filter(|at| at.is_dir());
        let Some(folder) = found.next() else { return };
        let mut seen = 0;
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if !is_scene_file(&name) {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(check(&name, &bytes), Ok(()), "{name}");
            for cut in [0, 1, bytes.len() / 2, bytes.len() - 3] {
                let text = name.ends_with(".txt") || name.ends_with(".xml");
                assert!(text || check(&name, &bytes[..cut]).is_err(), "{name} {cut}");
            }
            seen += 1;
        }
        assert_eq!(seen, 11);
        let ground = std::fs::read(folder.join("plus_area_bare_hill_isle_0_0.gcnk")).unwrap();
        let mut r = Reader(&ground[8..]);
        let (ground, solid) = (unpack(&mut r).unwrap(), unpack(&mut r).unwrap());
        let count = triangles(&ground).unwrap();
        // The first node says how far to jump: one too many leaves the tree.
        let mut wild = solid.clone();
        let link = i32::from_le_bytes(wild[220..224].try_into().unwrap());
        wild[220..224].copy_from_slice(&(link - 1).to_le_bytes());
        assert_eq!(collision(&solid, &count), Ok(()));
        assert!(collision(&wild, &count).is_err());
        assert!(areas("<!DOCTYPE x>").is_err() && tile_list("../a.dds\t0\t0\t0\t1\t1").is_err());
    }
}
