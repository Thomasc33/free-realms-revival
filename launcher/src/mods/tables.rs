//! The few files of the game that a mod's new text, models and icons go into. Unlike a changed
//! picture, a new thing needs its place in the game's own lists. So a list is kept aside first, and
//! put back byte for byte at the next start, before anything else looks at it.
use super::{
    Turn,
    basics::{self, Image, NEW_IDS, Things},
};
use crate::{LOCALE_LIMIT, Result, bounded_read, client_text, io_error, no_link, patch, safe_target};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    ops::Range,
    path::Path,
};

/// Ours alone, inside the client: the game's own copies, and what we made of them.
const KEPT: &str = "osfr-mods-originals";
const LEDGER: &str = "changed.json";
/// The only files this ever writes, with their names in `KEPT`.
const FILES: [(&str, &str); 6] = [
    ("locale/en_us_data.dat", "en_us_data.dat.original"),
    ("locale/en_us_data.dir", "en_us_data.dir.original"),
    (MODELS, "Models.txt.original"),
    (IMAGES, "Images.txt.original"),
    (SETS, "ImageSets.txt.original"),
    (IN_SETS, "ImageSetMappings.txt.original"),
];
/// Rows of values with a `^` behind each, by number. What the server calls an icon is a set: a
/// number with a picture for each size.
const MODELS: &str = "Resources/Models.txt";
const IMAGES: &str = "Resources/Images/Images.txt";
const SETS: &str = "Resources/Images/ImageSets.txt";
const IN_SETS: &str = "Resources/Images/ImageSetMappings.txt";
/// The sizes of a set and their numbers (`ImageSetTypes.txt`: Small, Medium, Large).
const SIZES: [(u32, u32); 3] = [(5, 32), (6, 64), (7, 128)];
/// (R) Numbers of the pictures themselves, far above the game's 47,737.
const FIRST_PICTURE: i32 = 100_000_000;

/// Where [`KEPT`] goes when not all of it could be put back: the first time only, so it cannot grow.
const SET_ASIDE: &str = "osfr-mods-set-aside";

#[derive(Deserialize, Serialize)]
struct Changed {
    file: String,
    /// SHA-256 of what we wrote: a file that is something else by now was changed by somebody else.
    ours: String,
    /// SHA-256 of the game's own file, so that a damaged copy never goes back into the game.
    #[serde(default)]
    original: String,
}

/// Put the game's own files back. Whoever starts the game, or adds to these files, does this before
/// anything else.
pub fn undress(client: &Path, _turn: &Turn) -> Result<()> {
    let kept = client.join(KEPT);
    if fs::symlink_metadata(&kept).is_err() {
        return Ok(());
    }
    no_link(&kept)?;
    let client = &client.canonicalize().map_err(io_error)?;
    if !kept.join(LEDGER).exists() {
        // That start ended before it changed anything.
        return fs::remove_dir_all(&kept).map_err(io_error);
    }
    let Ok(changed) = serde_json::from_slice::<Vec<Changed>>(&bounded_read(&kept.join(LEDGER), 64 * 1024)?) else {
        return set_aside(client, &kept);
    };
    let (mut back, mut lost, mut others) = (Vec::new(), None, false);
    // The two halves of the text go together: one of ours does not fit one of another's.
    let (text, lists) = FILES.split_at(2);
    for group in std::iter::once(text).chain(lists.chunks(1)) {
        let mut now = Vec::new();
        for (file, original) in group {
            if let Some(row) = changed.iter().find(|row| row.file == *file) {
                let target = safe_target(client, file)?;
                let there = if target.exists() { Some(bounded_read(&target, LOCALE_LIMIT)?) } else { None };
                let hash = there.as_deref().map(patch::sha256).transpose()?;
                let foreign = hash.as_ref().is_some_and(|hash| *hash != row.ours && *hash != row.original);
                now.push((*original, row, target, there, foreign, hash.is_some_and(|hash| hash == row.original)));
            }
        }
        // A repair, an older launcher: it stays as it is, with our lines if it still has them. They
        // have numbers of their own, so nothing else shows them.
        if now.iter().all(|(_, _, _, _, foreign, _)| *foreign) {
            others |= !now.is_empty();
            continue;
        }
        let mut whole = Vec::new();
        for (original, row, target, there, foreign, home) in now {
            if home {
                continue;
            }
            if let Some(there) = there.filter(|_| foreign) {
                others = true;
                fs::write(kept.join(original).with_extension("changed"), there).map_err(io_error)?;
            }
            let own = bounded_read(&kept.join(original), LOCALE_LIMIT).unwrap_or_default();
            if own.is_empty() || (!row.original.is_empty() && patch::sha256(&own)? != row.original) {
                lost = Some(row.file.clone());
                whole.clear();
                break;
            }
            whole.push((target, own));
        }
        back.extend(whole);
    }
    client_text::swap(&back).map_err(io_error)?;
    if let Some(file) = lost {
        set_aside(client, &kept)?;
        return Err(format!(
            "The kept copy of the game's own {file} is damaged, so the changed one stays. Repair downloaded client in the settings brings the game's own back."
        ));
    }
    if others { set_aside(client, &kept) } else { fs::remove_dir_all(&kept).map_err(io_error) }
}

fn set_aside(client: &Path, kept: &Path) -> Result<()> {
    let to = client.join(SET_ASIDE);
    if fs::symlink_metadata(&to).is_ok() {
        return fs::remove_dir_all(kept).map_err(io_error);
    }
    log::warn!("mods: something else changed the game's lists, so the copies kept of them are in {SET_ASIDE}");
    fs::rename(kept, to).map_err(io_error)
}

/// Write `files` over the game's, which are kept aside: all of them or none. Once per start, after
/// [`undress`].
fn put(client: &Path, turn: &Turn, files: &[(&'static str, Vec<u8>)]) -> Result<()> {
    let client = &client.canonicalize().map_err(io_error)?;
    let kept = client.join(KEPT);
    fs::create_dir(&kept).map_err(io_error)?;
    let (mut changed, mut ours) = (Vec::new(), Vec::new());
    for (file, bytes) in files {
        let (_, original) = FILES.iter().find(|(name, _)| name == file).ok_or("not a file for new things")?;
        let target = safe_target(client, file)?;
        let own = bounded_read(&target, LOCALE_LIMIT)?;
        client_text::replace(&kept.join(original), &own).map_err(io_error)?;
        changed.push(Changed { file: (*file).to_owned(), ours: patch::sha256(bytes)?, original: patch::sha256(&own)? });
        ours.push((target, bytes));
    }
    // The ledger comes before the first change, so a start that is cut off can be undone.
    let ledger = serde_json::to_vec(&changed).map_err(|e| e.to_string())?;
    client_text::replace(&kept.join(LEDGER), &ledger).map_err(io_error)?;
    client_text::swap(&ours).map_err(|error| match undress(client, turn) {
        Ok(()) => io_error(error),
        Err(back) => format!("{error}. The next start tries again to put the game's own files back: {back}"),
    })
}

/// What the mod in `folder` adds to the lists. `own` is how the names of its new files begin.
pub(super) fn things(folder: &Path, own: &str) -> Result<Things> {
    fn part<T: Default>(folder: &Path, name: &str, most: u64, parse: fn(&[u8]) -> std::result::Result<T, String>) -> Result<T> {
        let file = folder.join(name);
        if !file.exists() {
            return Ok(T::default());
        }
        no_link(file.parent().ok_or("no folder")?)?;
        no_link(&file)?;
        parse(&bounded_read(&file, most)?).map_err(|error| format!("{name}: {error}"))
    }
    let (looks, wear) = part(folder, "client/clothing.json", basics::MAX_TABLE_FILE, basics::parse_clothing)?;
    let things = Things {
        text: part(folder, "text/en_us.json", basics::MAX_TEXT_FILE, basics::parse_text)?,
        models: part(folder, "tables/models.json", basics::MAX_TABLE_FILE, basics::parse_models)?,
        images: part(folder, "tables/images.json", basics::MAX_TABLE_FILE, basics::parse_images)?,
        looks,
        wear,
    };
    let pictures = things.images.iter().flat_map(|image| image.file.iter().chain(image.files.values()));
    let worn = things.looks.iter().flat_map(|look| [&look.picture].into_iter().chain(&look.tint_mask));
    let actors = things.models.iter().map(|model| &model.file).chain(things.wear.iter().map(|new| &new.file));
    let mut names = actors.chain(pictures).chain(worn);
    let foreign = names.find(|name| !name.starts_with(own)).cloned();
    drop(names);
    match foreign {
        Some(name) => Err(format!("{name}: the name of a new file begins with {own}")),
        None => Ok(things),
    }
}

/// The things of all `mods` (what each is called, and its things) in one. The first one to use a
/// number has it: a server's come before the player's own.
pub(super) fn join(mods: Vec<(String, Things)>, notes: &mut Vec<String>) -> Things {
    let mut all = Things::default();
    let mut worn = BTreeSet::new();
    for (title, more) in mods {
        let (mut lost, mut over) = (0, 0);
        for (number, words) in more.text {
            match all.text.get(&number) {
                None => drop(all.text.insert(number, words)),
                Some(other) => lost += usize::from(*other != words),
            }
        }
        for model in more.models {
            match all.models.iter().find(|other| other.id == model.id) {
                None => all.models.push(model),
                Some(other) => lost += usize::from(*other != model),
            }
        }
        for image in more.images {
            match all.images.iter().find(|other| other.id == image.id) {
                None => all.images.push(image),
                Some(other) => lost += usize::from(*other != image),
            }
        }
        for look in more.looks {
            match all.looks.iter().find(|other| other.texture_alias == look.texture_alias) {
                None => all.looks.push(look),
                Some(other) => lost += usize::from(*other != look),
            }
        }
        // By the files, since two rows may stand for one. A pack and its server say the same.
        for new in more.wear.into_iter().filter(|new| !all.wear.contains(new)).collect::<Vec<_>>() {
            let files: BTreeSet<String> = basics::bodies(&new.file).into();
            if all.wear.len() == basics::MAX_WORLD_WEAR {
                over += 1;
            } else if files.is_disjoint(&worn) {
                worn.extend(files);
                all.wear.push(new);
            } else {
                lost += 1;
            }
        }
        if over > 0 {
            notes.push(format!("{title}: {over} of its new clothes are left out, all mods together have at most {}.", basics::MAX_WORLD_WEAR));
        }
        if lost > 0 {
            notes.push(format!("{title}: {lost} of its new things have a number that another mod uses, so they are left out."));
        }
    }
    all
}

/// A list of the game, without rows that somebody left there with a number of ours.
struct List {
    rows: String,
    /// Where the rows with a number are in `rows`, since a server may name thousands.
    at: HashMap<i32, Vec<Range<usize>>>,
    added: usize,
}

impl List {
    fn read(client: &Path, name: &str) -> Result<Self> {
        let bytes = bounded_read(&client.join(name), LOCALE_LIMIT).map_err(|error| format!("{name}: {error}"))?;
        // Bytes above 127 are in some descriptions; `latin` keeps each as it is.
        let text: String = bytes.iter().map(|byte| char::from(*byte)).collect();
        let ours = |line: &str| first(line).is_some_and(|id| NEW_IDS.contains(&id) || id >= FIRST_PICTURE);
        let mut rows: String = text.split_inclusive('\n').filter(|line| !ours(line)).collect();
        if !rows.is_empty() && !rows.ends_with('\n') {
            rows.push_str("\r\n");
        }
        let (mut at, mut start) = (HashMap::<_, Vec<_>>::new(), 0);
        for line in rows.split_inclusive('\n') {
            if let Some(id) = first(line) {
                at.entry(id).or_default().push(start..start + line.trim_end_matches(['\r', '\n']).len());
            }
            start += line.len();
        }
        Ok(Self { rows, at, added: 0 })
    }

    fn of(&self, id: i32) -> impl Iterator<Item = &str> {
        self.at.get(&id).into_iter().flatten().filter_map(|at| self.rows.get(at.clone()))
    }

    fn add(&mut self, row: &str) {
        self.rows.push_str(row);
        self.rows.push_str("\r\n");
        self.added += 1;
    }

    fn bytes(self) -> Vec<u8> {
        self.rows.chars().map(|c| c as u8).collect()
    }
}

/// The number a row begins with.
fn first(line: &str) -> Option<i32> {
    line.split('^').next()?.parse().ok()
}

/// Add `things` to the game's lists. `have` holds the names of the files the mods put in: what
/// lacks its file gets the look of the game's own thing it is `like`.
pub(super) fn add(
    client: &Path,
    turn: &Turn,
    things: &Things,
    have: &BTreeSet<String>,
    notes: &mut Vec<String>,
) -> Result<usize> {
    let mut files: Vec<(&'static str, Vec<u8>)> = Vec::new();
    let mut words = 0;
    if !things.text.is_empty() {
        let rows: Vec<client_text::Row> = things
            .text
            .iter()
            .map(|(number, text)| client_text::Row { hash: basics::locale_hash(*number), tag: "ucdt".into(), text: text.clone() })
            .collect();
        let (made, added) = client_text::with_rows(client, &rows).map_err(io_error)?;
        if added < rows.len() {
            notes.push(format!("{} texts have a number the game already uses, so they are left out.", rows.len() - added));
        }
        if added > 0 {
            files.extend(made);
        }
        words = added;
    }
    let mut lost = Vec::new();
    if !things.models.is_empty() {
        let mut models = List::read(client, MODELS)?;
        for model in &things.models {
            let Some(row) = models.of(model.like).next().map(str::to_owned) else {
                lost.push(format!("model {}", model.id));
                continue;
            };
            let mut row: Vec<String> = row.split('^').map(str::to_owned).collect();
            row[0] = model.id.to_string();
            if row.len() > 3 && have.contains(&model.file) {
                row[1].clone_from(&model.file);
                if let Some(scale) = model.scale {
                    row[3] = format!("{scale:.6}");
                }
            }
            models.add(&row.join("^"));
        }
        if models.added > 0 {
            files.push((MODELS, models.bytes()));
        }
    }
    if !things.images.is_empty() {
        let (mut pictures, mut sets) = (List::read(client, IMAGES)?, List::read(client, SETS)?);
        let mut in_sets = List::read(client, IN_SETS)?;
        for image in &things.images {
            let rows = picture_rows(image, have);
            let like: Vec<String> = in_sets.of(image.like).map(str::to_owned).collect();
            if rows.is_empty() && like.is_empty() {
                lost.push(format!("image {}", image.id));
                continue;
            }
            sets.add(&format!("{}^mod^", image.id));
            if rows.is_empty() {
                for row in like {
                    let rest = row.split_once('^').map_or("", |(_, rest)| rest);
                    in_sets.add(&format!("{}^{rest}", image.id));
                }
            }
            let mut seen = BTreeSet::new();
            for (size, picture, name) in rows {
                if seen.insert(picture) {
                    pictures.add(&format!("{picture}^{name}^0^"));
                }
                in_sets.add(&format!("{}^{size}^{picture}^", image.id));
            }
        }
        if pictures.added > 0 {
            files.push((IMAGES, pictures.bytes()));
        }
        if sets.added > 0 {
            files.push((SETS, sets.bytes()));
            files.push((IN_SETS, in_sets.bytes()));
        }
    }
    if let Some(one) = lost.first() {
        notes.push(format!("{} new things are \"like\" one the game does not have ({one}), so they are left out.", lost.len()));
    }
    if !files.is_empty() {
        put(client, turn, &files)?;
    }
    Ok(words)
}

/// For each size: its number, the number of the picture and its file. A size without a picture of its
/// own gets the next larger one, or the largest. Nothing when a file is missing.
fn picture_rows(image: &Image, have: &BTreeSet<String>) -> Vec<(u32, i32, String)> {
    let by_size: BTreeMap<u32, String> = match &image.file {
        Some(file) => [(128, basics::as_dds(file))].into(),
        None => image.files.iter().map(|(size, file)| (*size, basics::as_dds(file))).collect(),
    };
    if !by_size.values().all(|file| have.contains(file)) {
        return Vec::new();
    }
    SIZES
        .iter()
        .filter_map(|(size, pixels)| {
            let (of, file) = by_size.range(pixels..).next().or_else(|| by_size.last_key_value())?;
            let place = SIZES.iter().position(|(_, pixels)| pixels == of)? as i32;
            Some((*size, FIRST_PICTURE + (image.id - NEW_IDS.start()) * 4 + place, file.clone()))
        })
        .collect()
}
