//! Mods on the player's side (docs/Modding.md): small folders in the launcher's `mods` folder, and
//! look packs a server offers.
//!
//! The 2014 client opens a loose file in its folder before the one in its packs, whatever the
//! subfolder. So a mod's pictures and sounds are copied to `osfr-mods/` in the client before each
//! start, and that folder is emptied when the mods go. New things (format 2: text, models, icons,
//! clothes, places) need a place in the game's own lists, which are put back before the next start
//! (`tables`, `looks`). Whoever lacks the files of a new thing sees one of the game's in its place.
//!
//! Only pictures, sounds, text, models and places, each checked by its content: no scripts, no
//! programs, no movies. World changes (`server/`) are for the server; `osfr_tools::mods` reads those.
use crate::{Result, auth, bounded_read, io_error, no_link, patch, patch::valid_path};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[path = "../../prototype/osfr-tools/src/mods/basics.rs"]
pub mod basics;
mod looks;
mod ours;
mod pictures;
#[path = "../../prototype/osfr-tools/src/scene_files.rs"]
mod scene_files;
mod tables;
mod turn;
mod zip;
pub use ours::{Ours, Trouble, missing, ours};
pub use pictures::{MOST as MOST_PICTURES, take_out};
pub use tables::undress;
pub use turn::Turn;
use zip::unzip;

/// Ours alone, inside the client.
const DRESSED: &str = "osfr-mods";
const MANIFEST: &str = "mod.json";
const TOO_NEW: &str = "This mod needs a newer launcher. Open the launcher again: it offers its own update when it starts.";
/// The newest format; the server has the same (`osfr_tools::mods::FORMAT`), and says there what needs it.
pub const FORMAT: u32 = 3;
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
/// (R) What is wrong with a mod, in letters. The reason may quote a name out of the mod, and a
/// stranger's name can be megabytes long: more than the Mods page can show.
const MAX_NOTE: usize = 400;
/// (R) How often a new look is put on a model of the game in one start, all mods and the server
/// together. A server names looks without asking the player, and each one takes a moment.
const MAX_WORN: usize = 4_000;
/// (R) Files and bytes that one start makes out of the game's own models, for looks and for new
/// clothes. A server names both without asking the player.
const MAX_MADE: usize = 4_000;
const MAX_MADE_BYTES: usize = 32 * 1024 * 1024;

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
    /// How the names of its new files begin. Nothing before format 2, which had none.
    fn own_start(&self) -> Option<String> {
        (self.format >= 2).then(|| basics::own_start(&self.id))
    }

    /// What it adds to the game's lists, checked.
    fn things(&self, folder: &Path) -> Result<basics::Things> {
        let things = tables::things(folder, &basics::own_start(&self.id))?;
        if self.format < 2 && !things.is_empty() {
            return Err("New things need \"format\": 2 in mod.json.".into());
        }
        if self.format < 3 && !things.wear.is_empty() {
            return Err("\"models\" in clothing.json needs \"format\": 3 in mod.json.".into());
        }
        Ok(things)
    }

    /// One file for the client, checked (`Kind::check`). A release that is out calls a model with
    /// sounds or some with several materials damaged, and has the sentence for a format that is too new.
    fn check(&self, kind: Kind, name: &str, bytes: &[u8]) -> Result<Vec<String>> {
        let needs = kind.check(name, bytes)?;
        let sound = |file: &String| matches!(Kind::of(Path::new(file)), Some(Kind::Mp3 | Kind::Ogg | Kind::Wav));
        if self.format < 3 && needs.iter().any(sound) {
            return Err(format!("{name}: a model with sounds needs \"format\": 3 in mod.json."));
        }
        if self.format < 3 && kind == Kind::Model && fr_models::is_newer(name, bytes) {
            return Err(format!("{name}: a model like this, with several materials, needs \"format\": 3 in mod.json."));
        }
        Ok(needs)
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let mut manifest: Self =
            serde_json::from_slice(bytes).map_err(|error| format!("{MANIFEST}: {error}"))?;
        if !(1..=FORMAT).contains(&manifest.format) {
            return Err(TOO_NEW.into());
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
    /// Lines of new text.
    pub text: usize,
    /// New models, icons and looks for clothes.
    pub things: usize,
    pub world: bool,
    pub problem: Option<String>,
    /// Another mod that is on, changes the same files and wins, and whether that is all of this one.
    pub beaten: Option<(String, bool)>,
}

/// Every mod in `mods`, by folder name. `.off` at the end of a folder's name turns it off, as on a
/// server.
pub fn list(mods: &Path) -> Vec<Found> {
    let mut found: Vec<(Found, BTreeSet<String>)> = fs::read_dir(mods)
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
            let things = read.as_ref().map_or_else(|_| Ok(basics::Things::default()), |manifest| manifest.things(&folder));
            let problem = read.as_ref().err().or(looks.as_ref().err()).or(things.as_ref().err()).map(|error| plain(error, MAX_NOTE));
            let things = things.unwrap_or_default();
            // As `one` finds them in the game: a .png stands for the .dds of its name.
            let as_asked = |path: &PathBuf| Some(basics::as_dds(&path.file_name()?.to_str()?.to_ascii_lowercase()));
            let names = looks.iter().flatten().filter_map(as_asked).collect();
            let found = Found {
                on: !name.ends_with(".off"),
                title,
                manifest: read.ok(),
                looks: looks.map_or(0, |files| files.len()),
                text: things.text.len(),
                things: things.models.len() + things.images.len() + things.looks.len() + things.wear.len(),
                world: folder.join("server").is_dir(),
                problem,
                beaten: None,
                folder,
            };
            (found, names)
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| a.title.cmp(&b.title));
    // The order of `dress`: the last one wins.
    let beaten = |(at, (one, names)): (usize, &(Found, BTreeSet<String>))| {
        let part = |found: &Found| found.on && found.problem.is_none();
        let (winner, theirs) = found[at + 1..].iter().rev().find(|(other, theirs)| part(one) && part(other) && !names.is_disjoint(theirs))?;
        Some((winner.manifest.as_ref()?.name.clone(), names.is_subset(theirs)))
    };
    let beaten: Vec<_> = found.iter().enumerate().map(beaten).collect();
    found.into_iter().zip(beaten).map(|((found, _), beaten)| Found { beaten, ..found }).collect()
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

/// The mods that are on but have a mistake, for the player to read. They take part in nothing: what
/// the world has of one waits, as for a mod that is off.
pub fn left_out(mods: &Path) -> Vec<String> {
    let named = |found: Found| {
        let problem = found.problem.filter(|_| found.on)?;
        Some(format!("{} was left out: {problem}", found.manifest.map_or(found.title, |manifest| manifest.name)))
    };
    list(mods).into_iter().filter_map(named).collect()
}

/// The mods that are on and change the world, or have words for it, for this PC's own server.
/// `format` is the newest one that server knows.
pub fn world_folders(mods: &Path, format: u32) -> Vec<PathBuf> {
    folders(mods, |found| {
        (found.world || found.text + found.things > 0) && found.manifest.as_ref().is_some_and(|m| m.format <= format)
    })
}

/// The mods that are on and change how the game looks or sounds, or bring new text.
pub fn look_folders(mods: &Path) -> Vec<PathBuf> {
    folders(mods, |found| found.looks + found.text + found.things > 0)
}

fn folders(mods: &Path, wanted: impl Fn(&Found) -> bool) -> Vec<PathBuf> {
    list(mods)
        .into_iter()
        .filter(|found| found.on && found.problem.is_none() && wanted(found))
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
            // Read by itself (`tables::things`).
            if depth == 0 && kind.is_file() && name == basics::CLOTHING {
                continue;
            }
            if kind.is_dir() && depth < MAX_DEPTH {
                walk(&path, depth + 1, out, total)?;
                continue;
            }
            if !kind.is_file() || Kind::of(&path).is_none() {
                return Err(format!(
                    "{} is not a picture (.dds, .png, .jpg), a sound (.mp3, .ogg, .wav), a model or a place.",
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
    /// Part of a model (`tools/fr-models`), or of a place (`scene_files`): only as a new file, never
    /// in place of one of the game's.
    Model,
    Scene,
}

impl Kind {
    fn of(path: &Path) -> Option<Self> {
        if scene_files::is_scene_file(path.file_name()?.to_str()?) {
            return Some(Self::Scene);
        }
        Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "dds" => Self::Dds,
            "png" => Self::Png,
            "jpg" => Self::Jpg,
            "mp3" => Self::Mp3,
            "ogg" => Self::Ogg,
            "wav" => Self::Wav,
            "adr" | "dme" | "dma" | "dsk" | "gr2" => Self::Model,
            _ => return None,
        })
    }

    fn may_replace(self) -> bool {
        !matches!(self, Self::Model | Self::Scene)
    }

    /// The file `name`, checked: whether the bytes are what the name says. The game's own readers
    /// are from 2014 and trust what a file claims about itself, so that is checked here. Gives the
    /// names of the other files it needs.
    fn check(self, name: &str, bytes: &[u8]) -> Result<Vec<String>> {
        let short = || name.rsplit('/').next().unwrap_or(name).to_owned();
        match self {
            Self::Model => fr_models::check(name, bytes).map_err(|error| format!("{}: {error}.", short())),
            Self::Scene => {
                scene_files::check(&short(), bytes).map(|()| Vec::new()).map_err(|error| format!("{} {error}.", short()))
            }
            _ if self.holds(bytes) => Ok(Vec::new()),
            _ => Err(format!("{} is damaged, or not what its name says.", short())),
        }
    }

    fn holds(self, bytes: &[u8]) -> bool {
        match self {
            Self::Dds => dds(bytes).is_some(),
            Self::Png | Self::Jpg => picture(bytes, self).is_some(),
            Self::Mp3 => bytes.starts_with(b"ID3") || (bytes.len() > 4 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0),
            Self::Ogg => bytes.starts_with(b"OggS"),
            Self::Wav => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
            Self::Model | Self::Scene => false,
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

static IN_CLIENT: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());

/// The packs of the last [`dress`], as a login server is told of them (AUTH2 type 10).
pub fn in_client() -> Vec<u8> {
    IN_CLIENT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What the player should know about the mods that were just put in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dressed {
    pub files: usize,
    /// Lines of new text.
    pub text: usize,
    /// The packs whose files are in the client now, as the server is told at the login.
    pub packs: Vec<u32>,
    pub notes: Vec<String>,
}

/// Put the files and new things of `folders` into the client, later mods over earlier ones, in
/// place of what an earlier start put there. A mod with a mistake is left out and named. `server`
/// is what the server's own mods add, which goes before the player's own.
pub fn dress(client: &Path, turn: &Turn, folders: &[PathBuf], server: basics::Things) -> Result<Dressed> {
    IN_CLIENT.lock().unwrap_or_else(|e| e.into_inner()).clear();
    undress(client, turn)?;
    let target = client.join(DRESSED);
    if target.exists() {
        no_link(&target)?;
        fs::remove_dir_all(&target)
            .map_err(|error| format!("The mods of the last game could not be taken out: {error}"))?;
    }
    let mut done = Dressed::default();
    let mut new = vec![("This server".to_owned(), server)];
    if folders.is_empty() && new[0].1.is_empty() {
        return Ok(done);
    }
    let known = if folders.is_empty() { HashMap::new() } else { known_names(client)? };
    let originals = pictures::Originals::default();
    // By the name the game asks for, whatever its case.
    let mut put: BTreeMap<String, String> = BTreeMap::new();
    let mut needs: Vec<(String, Vec<String>)> = Vec::new();
    let mut whole: Vec<Whole> = Vec::new();
    let read = |folder: &PathBuf| bounded_read(&folder.join(MANIFEST), MAX_MANIFEST).and_then(|bytes| Manifest::parse(&bytes));
    let starts: Vec<String> = folders.iter().filter_map(|folder| read(folder).ok()?.own_start()).collect();
    fs::create_dir(&target).map_err(io_error)?;
    for folder in folders {
        let read = read(folder);
        let title = read.as_ref().map_or_else(|_| "A mod".to_owned(), |manifest| manifest.name.clone());
        let left_out = |error: String| format!("{title} was left out: {error}");
        // A mod is whole or not there: half of one would show things without their names.
        let (manifest, things, files) = match read
            .and_then(|manifest| Ok((manifest.things(folder)?, manifest)))
            .and_then(|(things, manifest)| Ok((manifest, things, files(&folder.join("client"))?)))
        {
            Ok(read) => read,
            Err(error) => {
                done.notes.push(left_out(error));
                continue;
            }
        };
        let own = manifest.own_start();
        let mut pack = Whole::new(&manifest, &things);
        let mut all = !files.is_empty();
        let mut both: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for path in files {
            // `plus_area_x.dds` is of `plus-area` if that is here too, not of `plus`.
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
            let longer = |start: &&String| own.as_ref().is_some_and(|own| start.len() > own.len() && start.starts_with(own.as_str()));
            if let Some(start) = starts.iter().filter(longer).find(|start| name.starts_with(start.as_str())) {
                all = false;
                done.notes.push(format!("{title}: {name} is left out, names that begin with {start} belong to another mod."));
                continue;
            }
            match one(client, &target, &path, &manifest, &known, &originals) {
                Ok((name, more)) => {
                    let lower = name.to_ascii_lowercase();
                    whole.iter_mut().for_each(|other| other.lose(&lower));
                    pack.files.insert(lower.clone());
                    if !more.is_empty() {
                        needs.push((lower.clone(), more));
                    }
                    if let Some(other) = put.insert(lower, title.clone())
                        && other != title
                    {
                        both.entry(other).or_insert((name, 0)).1 += 1;
                    }
                }
                Err(error) => {
                    all = false;
                    done.notes.push(format!("{title}: {error}"));
                }
            }
        }
        for (other, (name, count)) in both {
            let more = if count > 1 { format!(" and {} more", count - 1) } else { String::new() };
            done.notes.push(format!("{title} and {other} both change {name}{more}; {title} wins."));
        }
        if all {
            whole.push(pack);
        }
        new.push((title, things));
    }
    drop_unfinished(&target, &known, needs, &mut put, &mut done.notes);
    let things = tables::join(new, &mut done.notes);
    let mut have: BTreeSet<String> = put.keys().cloned().collect();
    let mut room = Room::default();
    let not_worn = dye(client, &target, &things.looks, &originals, &mut have, &mut room, &mut done.notes);
    stand_in(client, &target, &things.wear, &originals, &mut have, &mut room, &mut done.notes);
    if room.over > 0 {
        done.notes.push(format!("{} looks and models of new clothes are more than one start takes, so they are left out.", room.over));
    }
    done.files = put.len();
    match tables::add(client, turn, &things, &have, &mut done.notes) {
        Ok(added) => {
            done.text = added;
            let named = |pack: &&Whole| {
                !pack.lost && pack.files.iter().all(|name| put.contains_key(name)) && pack.looks.is_disjoint(&not_worn)
            };
            done.packs = whole.iter().filter(named).map(|pack| pack.mark).take(basics::MAX_NAMED).collect();
        }
        Err(error) => done.notes.push(format!("The new things of the mods could not be put in: {error}")),
    }
    *IN_CLIENT.lock().unwrap_or_else(|e| e.into_inner()) = done.packs.iter().flat_map(|mark| mark.to_le_bytes()).collect();
    done.notes.iter_mut().for_each(|note| *note = plain(note, MAX_NOTE));
    Ok(done)
}

/// A pack whose files all went in. The server is told of it if that is still so at the end.
struct Whole {
    mark: u32,
    files: BTreeSet<String>,
    looks: BTreeSet<String>,
    /// Another mod has a file of the same name.
    lost: bool,
}

impl Whole {
    fn new(manifest: &Manifest, things: &basics::Things) -> Self {
        Self {
            mark: basics::pack_mark(&manifest.id, &manifest.version),
            files: BTreeSet::new(),
            looks: things.looks.iter().map(|look| look.texture_alias.clone()).collect(),
            lost: false,
        }
    }

    fn lose(&mut self, name: &str) {
        self.lost |= self.files.contains(name);
    }
}

/// Take a model out again when it needs a file that is neither in a mod nor the game's own, and
/// then whatever needs that one. The game's own model it is `like` shows in its place.
fn drop_unfinished(
    target: &Path,
    known: &HashMap<String, String>,
    needs: Vec<(String, Vec<String>)>,
    put: &mut BTreeMap<String, String>,
    notes: &mut Vec<String>,
) {
    let mut users: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut out: Vec<(&str, &str)> = Vec::new();
    for (name, more) in &needs {
        for file in more.iter().filter(|file| !known.contains_key(*file)) {
            users.entry(file).or_default().push(name);
        }
        let missing = more.iter().find(|file| !put.contains_key(*file) && !known.contains_key(*file));
        out.extend(missing.map(|missing| (name.as_str(), missing.as_str())));
    }
    while let Some((name, missing)) = out.pop() {
        let Some(title) = put.remove(name) else {
            continue;
        };
        let _ = fs::remove_file(target.join(name));
        notes.push(format!("{title}: {name} needs {missing}, which is not there, so it is left out."));
        out.extend(users.get(name).into_iter().flatten().map(|user| (*user, name)));
    }
}

/// What [`dye`] and [`stand_in`] have written, and how much was left out.
#[derive(Default)]
struct Room {
    files: usize,
    bytes: usize,
    full: bool,
    over: usize,
}

impl Room {
    /// Whether a file of this size may still be written. After the first that may not, none may.
    fn takes(&mut self, bytes: usize) -> bool {
        self.files += 1;
        self.bytes += bytes;
        self.full |= self.files > MAX_MADE || self.bytes > MAX_MADE_BYTES;
        self.over += usize::from(self.full);
        !self.full
    }
}

/// Add the new `looks` to copies of the game's own lists of clothes pictures (`looks::add`). Gives
/// the names of those that a player does not see on all their clothes.
fn dye(
    client: &Path,
    target: &Path,
    all: &[basics::Look],
    originals: &pictures::Originals,
    have: &mut BTreeSet<String>,
    room: &mut Room,
    notes: &mut Vec<String>,
) -> BTreeSet<String> {
    let mut actors: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let (mut wrong, mut missed, mut worn) = (Vec::new(), BTreeSet::new(), 0);
    for look in all {
        let picture = basics::as_dds(&look.picture);
        let mask = look.tint_mask.as_deref().map(basics::as_dds);
        let there = have.contains(&picture) && mask.as_ref().is_none_or(|mask| have.contains(mask));
        if !there {
            missed.insert(look.texture_alias.clone());
        }
        let wears = there.then(|| (picture.as_str(), mask.as_deref(), look.hidden().unwrap_or_default()));
        let new = looks::New { alias: &look.texture_alias, wears };
        for name in &look.models {
            worn += 1;
            if worn > MAX_WORN {
                missed.insert(look.texture_alias.clone());
                room.over += 1;
                continue;
            }
            let name = name.to_ascii_lowercase();
            let old = actors.get(&name).cloned().or_else(|| originals.file(client, &name));
            let made = old.ok_or_else(|| "the game has no such model.".to_owned()).and_then(|old| looks::add(&old, &new));
            match made {
                Ok(made) => drop(actors.insert(name, made)),
                Err(error) => {
                    missed.insert(look.texture_alias.clone());
                    wrong.push(format!("{name}: {error}"));
                }
            }
        }
    }
    for (name, bytes) in actors {
        let on_it = |look: &&basics::Look| look.models.iter().any(|model| model.eq_ignore_ascii_case(&name));
        if !room.takes(bytes.len()) {
            missed.extend(all.iter().filter(on_it).map(|look| look.texture_alias.clone()));
            continue;
        }
        let loose = ["custom", ""].iter().any(|dir| client.join(dir).join(&name).is_file());
        match if loose { Err("it is changed already.".to_owned()) } else { fs::write(target.join(&name), bytes).map_err(io_error) } {
            Ok(()) => drop(have.insert(name)),
            Err(error) => {
                missed.extend(all.iter().filter(on_it).map(|look| look.texture_alias.clone()));
                wrong.push(format!("{name}: {error}"));
            }
        }
    }
    if let Some(one) = wrong.first() {
        notes.push(format!("{} new looks for clothes could not be put in: {one}", wrong.len()));
    }
    missed
}

/// New clothes whose model is not here get the game's own under their name, with its usual look.
/// Never under a name that the game has: `all` may come from anybody's server.
fn stand_in(
    client: &Path,
    target: &Path,
    all: &[basics::Wear],
    originals: &pictures::Originals,
    have: &mut BTreeSet<String>,
    room: &mut Room,
    notes: &mut Vec<String>,
) {
    let mut wrong = Vec::new();
    for new in all {
        for (name, like) in basics::bodies(&new.file).into_iter().zip(basics::bodies(&new.like)) {
            if room.full {
                room.over += 1;
                continue;
            }
            let loose = ["custom", ""].iter().any(|dir| client.join(dir).join(&name).is_file());
            if !valid_path(&name) || have.contains(&name) || loose || originals.file(client, &name).is_some() {
                continue;
            }
            let Some(mut actor) = originals.file(client, &like) else {
                wrong.push(format!("the game has no {like}"));
                continue;
            };
            for alias in &new.textures {
                // A look the game's clothes have already needs nothing.
                actor = looks::add(&actor, &looks::New { alias, wears: None }).unwrap_or(actor);
            }
            if !room.takes(actor.len()) {
                continue;
            }
            match fs::write(target.join(&name), actor) {
                Ok(()) => drop(have.insert(name)),
                Err(error) => wrong.push(format!("{name}: {}", io_error(error))),
            }
        }
    }
    if let Some(one) = wrong.first() {
        notes.push(format!("{} new clothes have nothing to show for players without their files: {one}", wrong.len()));
    }
}

/// Put one file of the mod `manifest` in. Gives the name it has there and the files it needs.
fn one(
    client: &Path,
    target: &Path,
    path: &Path,
    manifest: &Manifest,
    known: &HashMap<String, String>,
    originals: &pictures::Originals,
) -> Result<(String, Vec<String>)> {
    let own = manifest.own_start();
    let own = own.as_deref();
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("a file name is not readable")?;
    let kind = Kind::of(path).ok_or_else(|| format!("{name} is not a kind of file a mod can bring."))?;
    let mut bytes = bounded_read(path, MAX_FILE).map_err(|error| format!("{name}: {error}"))?;
    let lower = name.to_ascii_lowercase();
    let game = |name: &str| known.get(name).filter(|_| kind.may_replace()).cloned();
    let drawn = matches!(kind, Kind::Png | Kind::Jpg);
    let not_drawn = || format!("{name} is not a picture the game can show (at most {MAX_SIDE} pixels a side).");
    // A .png may stand for the game's .dds of that name, so modders need no special tools.
    let wanted = if let Some(real) = game(&lower) {
        real
    } else if let Some(real) = game(&basics::as_dds(&lower)).filter(|_| drawn) {
        let mut image = picture(&bytes, kind).ok_or_else(not_drawn)?;
        originals.lend_shine(client, &real, &mut image);
        bytes = to_dds(image);
        real
    } else if own.is_some_and(|own| name.starts_with(own)) && !known.contains_key(&lower) {
        let ends: Vec<String> = Path::new(name).extension().and_then(|end| end.to_str()).map(|end| format!(".{end}")).into_iter().collect();
        if !basics::plain_name(name, &ends.iter().map(String::as_str).collect::<Vec<_>>()) {
            return Err(format!("{name}: the name of a new file has small letters, digits and _, at most 64."));
        }
        if drawn {
            bytes = to_dds(picture(&bytes, kind).ok_or_else(not_drawn)?);
        }
        if drawn { basics::as_dds(name) } else { name.to_owned() }
    } else {
        let new = own.map_or(String::new(), |own| format!(" The name of a new file begins with {own}"));
        return Err(format!("the game has nothing called {name}.{new}"));
    };
    let kind = Kind::of(Path::new(&wanted)).ok_or_else(|| format!("{name} is not a kind of file a mod can bring."))?;
    let needs = manifest.check(kind, &wanted, &bytes)?;
    // The client takes one loose file per name; ours in custom/ would stand in the way.
    if ["custom", ""].iter().any(|dir| client.join(dir).join(&wanted).is_file()) {
        return Err(format!("{name} is one of the few files a mod cannot change."));
    }
    fs::write(target.join(&wanted), bytes).map_err(io_error)?;
    Ok((wanted, needs))
}

/// The files the client's own list names: lower case to the real spelling.
fn known_names(client: &Path) -> Result<HashMap<String, String>> {
    let text = bounded_read(&client.join(LIST), 64 * 1024 * 1024)
        .map_err(|_| "Mods need the game's own file list, and this game folder has none.".to_owned())?;
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|line| line.split(',').next())
        .map(|name| name.strip_suffix(".z").unwrap_or(name))
        .filter(|name| valid_path(name) && !name.contains('/'))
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

/// What a server's mods bring to its players.
#[derive(Clone, Debug, Default)]
pub struct Offer {
    /// Downloads, for whoever says yes.
    pub packs: Vec<Pack>,
    /// The new things in its world: names and words, and which of the game's own to show to whoever
    /// has no files for them. Every player gets them.
    pub things: basics::Things,
}

/// What the server at `broker` offers. Nothing from a server without mods or from an older one.
pub fn offered(broker: &str) -> Result<Offer> {
    let bytes = auth::fetch_look_packs(broker)
        .map_err(|_| "The server did not say which mods it uses.".to_owned())?;
    let sent = auth::fetch_things(broker).unwrap_or_default();
    let things = basics::receive(&sent).unwrap_or_else(|error| {
        log::warn!("mods: the new things of this server cannot be used: {error}");
        basics::Things::default()
    });
    Ok(Offer { packs: parse_offer(&bytes).unwrap_or_default(), things })
}

impl Offer {
    /// Without the packs of ours the player has switched on already, in the same version: nothing to
    /// ask. A host may have changed a pack and kept its version, so the file must be the one we made.
    pub fn without_own(mut self, mods: &Path) -> Self {
        if !self.packs.is_empty() {
            let (found, ours) = (list(mods), ours());
            self.packs.retain(|pack| {
                let made = |o: &Ours| o.id == pack.id && o.version == pack.version && o.sha256.eq_ignore_ascii_case(&pack.sha256);
                !ours.iter().any(made) || !found.iter().any(|own| {
                    let same = own.manifest.as_ref().is_some_and(|m| m.id == pack.id && m.version == pack.version);
                    same && own.on && own.problem.is_none()
                })
            });
        }
        self
    }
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
            return Err(plain(&format!("{name}: {error}"), MAX_NOTE));
        }
        Ok(folder)
    }
}

/// For whoever changes the mod: scripts and drawings. Nothing of it in a zip reaches the disk.
const SOURCE: &str = "source/";

fn unpack(files: &[(String, Vec<u8>)], to: &Path) -> Result<()> {
    let manifest = files.iter().find(|(name, _)| name == MANIFEST).ok_or("there is no mod.json in it.")?;
    let about = Manifest::parse(&manifest.1)?;
    for (name, bytes) in files.iter().filter(|(name, _)| name != MANIFEST && !name.starts_with(SOURCE)) {
        if is_table(name, bytes)? {
            keep(to, name, bytes)?;
            continue;
        }
        // World changes mean nothing here, and nothing else belongs in a pack.
        if !name.starts_with("client/") || !valid_path(name) || name.split('/').count() > MAX_DEPTH + 1 {
            return Err(format!("{} does not belong in a look pack.", plain(name, 100)));
        }
        let kind = Kind::of(Path::new(name)).ok_or_else(|| format!("{} does not belong in a look pack.", plain(name, 100)))?;
        about.check(kind, name, bytes)?;
        keep(to, name, bytes)?;
    }
    fs::write(to.join(MANIFEST), &manifest.1).map_err(io_error)
}

/// Write one checked file of a zip. The caller has looked at its name.
fn keep(folder: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().ok_or("no folder")?).map_err(io_error)?;
    fs::write(path, bytes).map_err(io_error)
}

/// Whether a file of a zip holds new text or rows. An error when it should, and has a mistake.
fn is_table(name: &str, bytes: &[u8]) -> Result<bool> {
    let (most, checked) = match name {
        "tables/models.json" => (basics::MAX_TABLE_FILE, basics::parse_models(bytes).map(drop)),
        "tables/images.json" => (basics::MAX_TABLE_FILE, basics::parse_images(bytes).map(drop)),
        "client/clothing.json" => (basics::MAX_TABLE_FILE, basics::parse_clothing(bytes).map(drop)),
        _ if name.strip_prefix("text/").is_some_and(basics::is_text_file) => {
            (basics::MAX_TEXT_FILE, basics::parse_text(bytes).map(drop))
        }
        _ => return Ok(false),
    };
    if bytes.len() as u64 > most {
        return Err(format!("{name} is too large."));
    }
    checked.map(|()| true).map_err(|error| format!("{name}: {error}"))
}

/// Add a mod from a `.zip` the player chose, as `mods/<id>`. Its files may sit in one folder inside
/// the zip, as when a folder is zipped.
pub fn add_zip(zip: &Path, mods: &Path) -> Result<Manifest> {
    add(&bounded_read(zip, MAX_PACK)?, mods, None).map_err(|error| plain(&error, MAX_NOTE))
}

/// The same, or in the place of `old`, which stays as it is if anything fails.
fn add(zip: &[u8], mods: &Path, old: Option<&Found>) -> Result<Manifest> {
    let mut files = unzip(zip)?;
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
    if old.is_none() && (folder.exists() || mods.join(format!("{}.off", manifest.id)).exists()) {
        return Err(format!("You already have {}. Delete its folder first to put this one in.", manifest.name));
    }
    let half = mods.join(format!(".{}.new", manifest.id));
    let _ = fs::remove_dir_all(&half);
    let written = (|| {
        fs::create_dir_all(&half).map_err(io_error)?;
        for (name, bytes) in files.iter().filter(|(name, _)| !name.starts_with(SOURCE)) {
            let world = name.starts_with("server/") && name.to_ascii_lowercase().ends_with(".json");
            let kind = Kind::of(Path::new(name)).filter(|_| name.starts_with("client/"));
            let look = kind.map(|kind| manifest.check(kind, name, bytes)).transpose().map_err(|error| format!("{error} Nothing was added."))?.is_some();
            let words = !name.contains('/') && matches!(name.rsplit('.').next(), Some("json" | "txt" | "md"));
            if !valid_path(name) || !(world || look || words || is_table(name, bytes)?) {
                return Err(format!("{} does not belong in a mod, so nothing was added.", plain(name, 100)));
            }
            keep(&half, name, bytes)?;
        }
        match old {
            None => fs::rename(&half, &folder).map_err(io_error),
            Some(old) => replace(&half, &old.folder, &mods.join(format!(".{}.old", manifest.id))),
        }
    })();
    if written.is_err() {
        let _ = fs::remove_dir_all(&half);
    }
    written.map(|()| manifest)
}

/// Under the name of the old one, so that the mod stays on or off.
fn replace(new: &Path, old: &Path, aside: &Path) -> Result<()> {
    let _ = fs::remove_dir_all(aside);
    let failed = |error| format!("The old one could not be replaced, and is as it was. Is the game still running? ({error})");
    fs::rename(old, aside).map_err(failed)?;
    if let Err(error) = fs::rename(new, old) {
        let _ = fs::rename(aside, old);
        return Err(failed(error));
    }
    let _ = fs::remove_dir_all(aside);
    Ok(())
}

#[cfg(test)]
mod tests;
