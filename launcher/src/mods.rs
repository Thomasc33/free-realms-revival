//! Mods on the player's side (docs/Modding.md): small folders in the launcher's `mods` folder, and
//! look packs a server offers.
//!
//! The 2014 client opens a loose file in its folder before the one in its packs, whatever the
//! subfolder. So a mod's pictures and sounds are copied to `osfr-mods/` in the client before each
//! start, and that folder is emptied when the mods go: the game's own files are never changed.
//!
//! Only pictures and sounds, each checked by its content: no scripts, no programs, no movies, no
//! models. World changes (`server/`) are for the server; `osfr_tools::mods` reads those.
use crate::{Result, auth, bounded_read, io_error, no_link, patch, patch::valid_path};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

mod pictures;
mod zip;
pub use pictures::{MOST as MOST_PICTURES, take_out};
use zip::unzip;

/// Ours alone, inside the client.
const DRESSED: &str = "osfr-mods";
const MANIFEST: &str = "mod.json";
const LIST: &str = "Assets_manifest.txt";
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 2_000;
const MAX_DEPTH: usize = 6;
/// One mod, unpacked.
const MAX_TOTAL: u64 = 512 * 1024 * 1024;
/// A look pack's zip, and what a server may offer at once; the server has the same limits.
const MAX_PACK: u64 = 256 * 1024 * 1024;
const MAX_PACKS: usize = 32;
const MAX_SIDE: u32 = 4096;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    format: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
}

fn valid_id(id: &str) -> bool {
    (2..=40).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

fn plain(text: &str, most: usize) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).take(most).collect();
    text.trim().to_owned()
}

impl Manifest {
    fn parse(bytes: &[u8]) -> Result<Self> {
        let mut manifest: Self =
            serde_json::from_slice(bytes).map_err(|error| format!("{MANIFEST}: {error}"))?;
        if manifest.format != 1 {
            return Err("This mod needs a newer launcher.".into());
        }
        if !valid_id(&manifest.id) {
            return Err("The mod's \"id\" takes 2 to 40 small letters, digits and dashes.".into());
        }
        manifest.name = plain(&manifest.name, 60);
        manifest.version = plain(&manifest.version, 20);
        manifest.author = plain(&manifest.author, 60);
        manifest.description = plain(&manifest.description, 500);
        if manifest.name.is_empty() || manifest.version.is_empty() {
            return Err("The mod needs a \"name\" and a \"version\".".into());
        }
        Ok(manifest)
    }
}

/// One folder in `mods`, for the Mods page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub folder: PathBuf,
    pub on: bool,
    /// The folder's name, for a mod that cannot be read.
    pub title: String,
    pub manifest: Option<Manifest>,
    pub looks: usize,
    pub world: bool,
    pub problem: Option<String>,
}

/// Every mod in `mods`, by folder name. `.off` at the end of a folder's name turns it off, as on a
/// server.
pub fn list(mods: &Path) -> Vec<Found> {
    let mut found: Vec<Found> = fs::read_dir(mods)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (!name.starts_with('.')).then(|| (entry.path(), name))
        })
        .map(|(folder, name)| {
            let title = name.trim_end_matches(".off").to_owned();
            let read = bounded_read(&folder.join(MANIFEST), MAX_MANIFEST)
                .map_err(|_| "There is no mod.json in this folder.".to_owned())
                .and_then(|bytes| Manifest::parse(&bytes));
            let looks = files(&folder.join("client"));
            let problem = read.as_ref().err().or(looks.as_ref().err()).cloned();
            Found {
                on: !name.ends_with(".off"),
                title,
                manifest: read.ok(),
                looks: looks.map_or(0, |files| files.len()),
                world: folder.join("server").is_dir(),
                problem,
                folder,
            }
        })
        .collect();
    found.sort_by(|a, b| a.title.cmp(&b.title));
    found
}

pub fn turn(found: &Found, on: bool) -> Result<()> {
    let name = if on { found.title.clone() } else { format!("{}.off", found.title) };
    let to = found.folder.with_file_name(name);
    if to != found.folder {
        fs::rename(&found.folder, &to)
            .map_err(|error| format!("Could not turn the mod {}: {error}", if on { "on" } else { "off" }))?;
    }
    Ok(())
}

/// The mods that are on and change the world, for this PC's own server.
pub fn world_folders(mods: &Path) -> Vec<PathBuf> {
    folders(mods, |found| found.world)
}

/// The mods that are on and change how the game looks or sounds.
pub fn look_folders(mods: &Path) -> Vec<PathBuf> {
    folders(mods, |found| found.looks > 0)
}

fn folders(mods: &Path, wanted: impl Fn(&Found) -> bool) -> Vec<PathBuf> {
    list(mods)
        .into_iter()
        .filter(|found| found.on && found.manifest.is_some() && wanted(found))
        .map(|found| found.folder)
        .collect()
}

/// The files under a mod's `client` folder. No links, no odd names.
fn files(root: &Path) -> Result<Vec<PathBuf>> {
    fn walk(at: &Path, depth: usize, out: &mut Vec<PathBuf>, total: &mut u64) -> Result<()> {
        for entry in fs::read_dir(at).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let (kind, path) = (entry.file_type().map_err(io_error)?, entry.path());
            let name = entry.file_name();
            // What Windows and macOS leave in folders by themselves.
            if matches!(name.to_str(), Some("Thumbs.db" | "desktop.ini" | ".DS_Store")) {
                continue;
            }
            no_link(&path)?;
            if !name.to_str().is_some_and(valid_path) {
                return Err(format!("{} has a name the game cannot use.", name.to_string_lossy()));
            }
            if kind.is_dir() && depth < MAX_DEPTH {
                walk(&path, depth + 1, out, total)?;
                continue;
            }
            if !kind.is_file() || Kind::of(&path).is_none() {
                return Err(format!(
                    "{} is not a picture (.dds, .png, .jpg) or a sound (.mp3, .ogg, .wav).",
                    name.to_string_lossy()
                ));
            }
            *total += entry.metadata().map_err(io_error)?.len();
            out.push(path);
            if out.len() > MAX_FILES || *total > MAX_TOTAL {
                return Err(format!("A mod holds at most {MAX_FILES} files and {} MB.", MAX_TOTAL >> 20));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if root.is_dir() {
        no_link(root)?;
        walk(root, 0, &mut out, &mut 0)?;
    }
    out.sort();
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Dds,
    Png,
    Jpg,
    Mp3,
    Ogg,
    Wav,
}

impl Kind {
    fn of(path: &Path) -> Option<Self> {
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "dds" => Self::Dds,
            "png" => Self::Png,
            "jpg" => Self::Jpg,
            "mp3" => Self::Mp3,
            "ogg" => Self::Ogg,
            "wav" => Self::Wav,
            _ => return None,
        })
    }

    /// Whether the bytes are what the name says. The game's own readers are from 2014 and trust
    /// what a picture claims about itself, so that is checked here.
    fn holds(self, bytes: &[u8]) -> bool {
        match self {
            Self::Dds => dds(bytes).is_some(),
            Self::Png | Self::Jpg => picture(bytes, self).is_some(),
            Self::Mp3 => bytes.starts_with(b"ID3") || (bytes.len() > 4 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0),
            Self::Ogg => bytes.starts_with(b"OggS"),
            Self::Wav => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
        }
    }
}

fn le(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The sides of a flat DDS picture in a format the client uses, whole to its last mip level.
fn dds(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(b"DDS ") || le(bytes, 4)? != 124 || le(bytes, 76)? != 32 {
        return None;
    }
    let (height, width, mips) = (le(bytes, 12)?, le(bytes, 16)?, le(bytes, 28)?.max(1));
    // Not a cube map or a volume.
    let flat = le(bytes, 112)? == 0 && le(bytes, 24)? <= 1;
    if !flat || width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE || mips > 13 {
        return None;
    }
    let (compressed, bits) = (le(bytes, 80)? & 4 != 0, le(bytes, 88)?);
    let block = match bytes.get(84..88)? {
        b"DXT1" if compressed => 8,
        b"DXT2" | b"DXT3" | b"DXT4" | b"DXT5" if compressed => 16,
        _ if !compressed && matches!(bits, 8 | 16 | 24 | 32) => 0,
        _ => return None,
    };
    let needed: u64 = (0..mips)
        .map(|level| {
            let (w, h) = (u64::from(width >> level).max(1), u64::from(height >> level).max(1));
            if block > 0 { w.div_ceil(4) * h.div_ceil(4) * block } else { (w * u64::from(bits)).div_ceil(8) * h }
        })
        .sum();
    (bytes.len() as u64 >= 128 + needed).then_some((width, height))
}

fn picture(bytes: &[u8], kind: Kind) -> Option<image::RgbaImage> {
    let format = if kind == Kind::Png { image::ImageFormat::Png } else { image::ImageFormat::Jpeg };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    (image.width() > 0 && image.height() > 0).then_some(image)
}

/// An ordinary picture as the uncompressed 32-bit DDS the client reads, with its smaller copies.
fn to_dds(image: image::RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let mips = 32 - width.max(height).leading_zeros();
    let mut out = b"DDS ".to_vec();
    // Size; caps, height, width, pitch, pixel format and mip count are given.
    let mut head = vec![124, 0x2_100f, height, width, width * 4, 0, mips];
    head.extend([0; 11]);
    head.extend([32, 0x41, 0, 32, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]);
    head.extend([0x40_1008, 0, 0, 0, 0]);
    out.extend(head.into_iter().flat_map(u32::to_le_bytes));
    let mut level = image;
    loop {
        out.extend(level.pixels().flat_map(|p| [p[2], p[1], p[0], p[3]]));
        let (w, h) = level.dimensions();
        if (w, h) == (1, 1) {
            return out;
        }
        // The average of each square of four.
        level = image::RgbaImage::from_fn((w / 2).max(1), (h / 2).max(1), |x, y| {
            let at = |dx: u32, dy: u32| level.get_pixel((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1)).0;
            let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            image::Rgba(std::array::from_fn(|c| (four.iter().map(|p| u16::from(p[c])).sum::<u16>() / 4) as u8))
        });
    }
}

/// What the player should know about the mods that were just put in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dressed {
    pub files: usize,
    pub notes: Vec<String>,
}

/// Put the pictures and sounds of `folders` into the client, later mods over earlier ones, in place
/// of what an earlier start put there. A mod with a mistake is left out and named.
pub fn dress(client: &Path, folders: &[PathBuf]) -> Result<Dressed> {
    let target = client.join(DRESSED);
    if target.exists() {
        no_link(&target)?;
        fs::remove_dir_all(&target)
            .map_err(|error| format!("The mods of the last game could not be taken out: {error}"))?;
    }
    let mut done = Dressed::default();
    if folders.is_empty() {
        return Ok(done);
    }
    let known = known_names(client)?;
    let originals = pictures::Originals::default();
    // By the name the game asks for, whatever its case.
    let mut put: BTreeMap<String, String> = BTreeMap::new();
    fs::create_dir(&target).map_err(io_error)?;
    for folder in folders {
        let title = bounded_read(&folder.join(MANIFEST), MAX_MANIFEST)
            .and_then(|bytes| Manifest::parse(&bytes))
            .map_or_else(|_| "A mod".to_owned(), |manifest| manifest.name);
        let files = match files(&folder.join("client")) {
            Ok(files) => files,
            Err(error) => {
                done.notes.push(format!("{title} was left out: {error}"));
                continue;
            }
        };
        for path in files {
            match one(client, &target, &path, &known, &originals) {
                Ok(name) => {
                    if let Some(other) = put.insert(name.to_ascii_lowercase(), title.clone())
                        && other != title
                    {
                        done.notes.push(format!("{title} and {other} both change {name}; {title} wins."));
                    }
                }
                Err(error) => done.notes.push(format!("{title}: {error}")),
            }
        }
    }
    done.files = put.len();
    Ok(done)
}

fn one(
    client: &Path,
    target: &Path,
    path: &Path,
    known: &HashMap<String, String>,
    originals: &pictures::Originals,
) -> Result<String> {
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("a file name is not readable")?;
    let kind = Kind::of(path).ok_or_else(|| format!("{name} is not a picture or a sound."))?;
    let mut bytes = bounded_read(path, MAX_FILE).map_err(|error| format!("{name}: {error}"))?;
    let lower = name.to_ascii_lowercase();
    // A .png may stand for the game's .dds of that name, so modders need no special tools.
    let wanted = match known.get(&lower) {
        Some(name) => name.clone(),
        None if matches!(kind, Kind::Png | Kind::Jpg) => {
            let stem = lower.rsplit_once('.').map_or("", |(stem, _)| stem);
            let real = known
                .get(&format!("{stem}.dds"))
                .ok_or_else(|| format!("the game has nothing called {name}."))?;
            let mut image = picture(&bytes, kind)
                .ok_or_else(|| format!("{name} is not a picture the game can show (at most {MAX_SIDE} pixels a side)."))?;
            originals.lend_shine(client, real, &mut image);
            bytes = to_dds(image);
            real.clone()
        }
        None => return Err(format!("the game has nothing called {name}.")),
    };
    if !Kind::of(Path::new(&wanted)).is_some_and(|kind| kind.holds(&bytes)) {
        return Err(format!("{name} is damaged, or not what its name says."));
    }
    // The client takes one loose file per name; ours in custom/ would stand in the way.
    if ["custom", ""].iter().any(|dir| client.join(dir).join(&wanted).is_file()) {
        return Err(format!("{name} is one of the few files a mod cannot change."));
    }
    fs::write(target.join(&wanted), bytes).map_err(io_error)?;
    Ok(wanted)
}

/// Pictures and sounds the client's own list names: lower case to the real spelling.
fn known_names(client: &Path) -> Result<HashMap<String, String>> {
    let text = bounded_read(&client.join(LIST), 64 * 1024 * 1024)
        .map_err(|_| "Mods need the game's own file list, and this game folder has none.".to_owned())?;
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|line| line.split(',').next())
        .map(|name| name.strip_suffix(".z").unwrap_or(name))
        .filter(|name| valid_path(name) && !name.contains('/') && Kind::of(Path::new(name)).is_some())
        .map(|name| (name.to_ascii_lowercase(), name.to_owned()))
        .collect())
}

/// A look pack a server offers (`osfr_tools::mods::Pack`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub sha256: String,
    pub size: u64,
    pub url: String,
}

/// What the server at `broker` offers. None from a server without mods or from an older one.
pub fn offered(broker: &str) -> Result<Vec<Pack>> {
    let bytes = auth::fetch_look_packs(broker)
        .map_err(|_| "The server did not say which mods it uses.".to_owned())?;
    parse_offer(&bytes)
}

fn parse_offer(bytes: &[u8]) -> Result<Vec<Pack>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut packs: Vec<Pack> =
        serde_json::from_slice(bytes).map_err(|_| "The server's list of mods cannot be read.".to_owned())?;
    let mut seen = HashSet::new();
    packs.truncate(MAX_PACKS);
    packs.retain_mut(|pack| {
        pack.name = plain(&pack.name, 60);
        pack.version = plain(&pack.version, 20);
        pack.author = plain(&pack.author, 60);
        pack.description = plain(&pack.description, 500);
        pack.sha256.make_ascii_lowercase();
        valid_id(&pack.id)
            && !pack.name.is_empty()
            && patch::valid_hash(&pack.sha256)
            && (1..=MAX_PACK).contains(&pack.size)
            && pack.url.starts_with("https://")
            && patch::Url::parse(&pack.url).is_ok()
            && seen.insert(pack.id.clone())
    });
    Ok(packs)
}

impl Pack {
    /// Where it is unpacked: by its hash, so what the player agreed to is what they get.
    fn folder(&self, store: &Path) -> PathBuf {
        store.join(&self.sha256)
    }

    /// Download and unpack it once. Nothing is kept unless the hash is the offered one.
    pub fn fetch(&self, store: &Path, cancel: &AtomicBool) -> Result<PathBuf> {
        let folder = self.folder(store);
        if folder.join(MANIFEST).is_file() {
            return Ok(folder);
        }
        let name = &self.name;
        let zip = patch::fetch_bytes(&patch::Url::parse(&self.url)?, self.size, cancel)
            .map_err(|error| format!("{name} could not be downloaded: {error}"))?;
        if zip.len() as u64 != self.size || !patch::sha256(&zip)?.eq_ignore_ascii_case(&self.sha256) {
            return Err(format!("{name} is not the file the server promised, so it was not used."));
        }
        let files = unzip(&zip).map_err(|error| format!("{name}: {error}"))?;
        let half = folder.with_extension("new");
        let _ = fs::remove_dir_all(&half);
        fs::create_dir_all(&half).map_err(io_error)?;
        let kept = unpack(&files, &half).and_then(|()| {
            let _ = fs::remove_dir_all(&folder);
            fs::rename(&half, &folder).map_err(io_error)
        });
        if let Err(error) = kept {
            let _ = fs::remove_dir_all(&half);
            return Err(format!("{name}: {error}"));
        }
        Ok(folder)
    }
}

fn unpack(files: &[(String, Vec<u8>)], to: &Path) -> Result<()> {
    let manifest = files.iter().find(|(name, _)| name == MANIFEST).ok_or("there is no mod.json in it.")?;
    Manifest::parse(&manifest.1)?;
    for (name, bytes) in files.iter().filter(|(name, _)| name != MANIFEST) {
        // World changes mean nothing here, and nothing else belongs in a pack.
        if !name.starts_with("client/") || !valid_path(name) || name.split('/').count() > MAX_DEPTH + 1 {
            return Err(format!("{} does not belong in a look pack.", plain(name, 100)));
        }
        if !Kind::of(Path::new(name)).is_some_and(|kind| kind.holds(bytes)) {
            return Err(format!("{} is not a picture or a sound.", plain(name, 100)));
        }
        let path = to.join(name);
        fs::create_dir_all(path.parent().ok_or("no folder")?).map_err(io_error)?;
        fs::write(path, bytes).map_err(io_error)?;
    }
    fs::write(to.join(MANIFEST), &manifest.1).map_err(io_error)
}

/// Add a mod from a `.zip` the player chose, as `mods/<id>`. Its files may sit in one folder inside
/// the zip, as when a folder is zipped.
pub fn add_zip(zip: &Path, mods: &Path) -> Result<Manifest> {
    let mut files = unzip(&bounded_read(zip, MAX_PACK)?)?;
    let at = files
        .iter()
        .filter_map(|(name, _)| name.strip_suffix(MANIFEST))
        .filter(|at| at.is_empty() || (at.ends_with('/') && at.matches('/').count() == 1))
        .min_by_key(|at| at.len())
        .ok_or("There is no mod.json in this file, so it is not a mod.")?
        .to_owned();
    files.retain_mut(|(name, _)| {
        name.strip_prefix(&at).map(str::to_owned).is_some_and(|short| {
            *name = short;
            true
        })
    });
    let manifest = files.iter().find(|(name, _)| name == MANIFEST).ok_or("There is no mod.json in this file.")?;
    let manifest = Manifest::parse(&manifest.1)?;
    let folder = mods.join(&manifest.id);
    if folder.exists() || mods.join(format!("{}.off", manifest.id)).exists() {
        return Err(format!("You already have {}. Delete its folder first to put this one in.", manifest.name));
    }
    let half = mods.join(format!(".{}.new", manifest.id));
    let _ = fs::remove_dir_all(&half);
    let written = (|| {
        fs::create_dir_all(&half).map_err(io_error)?;
        for (name, bytes) in &files {
            let world = name.starts_with("server/") && name.to_ascii_lowercase().ends_with(".json");
            let look = name.starts_with("client/") && Kind::of(Path::new(name)).is_some_and(|kind| kind.holds(bytes));
            let words = !name.contains('/') && matches!(name.rsplit('.').next(), Some("json" | "txt" | "md"));
            if !valid_path(name) || !(world || look || words) {
                return Err(format!("{} does not belong in a mod, so nothing was added.", plain(name, 100)));
            }
            let path = half.join(name);
            fs::create_dir_all(path.parent().ok_or("no folder")?).map_err(io_error)?;
            fs::write(path, bytes).map_err(io_error)?;
        }
        fs::rename(&half, &folder).map_err(io_error)
    })();
    if written.is_err() {
        let _ = fs::remove_dir_all(&half);
    }
    written.map(|()| manifest)
}

#[cfg(test)]
mod tests;
