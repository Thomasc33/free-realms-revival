//! What a format 2 mod adds by number, and the limits both sides hold it to. The server reads its
//! own host's mods with this and the launcher reads what a server sends, so the launcher includes
//! this same file (`launcher/src/mods.rs`): it uses nothing else of this crate.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::RangeInclusive};

/// Numbers for new items, models and pictures, and for new text. The game has none here (its
/// largest are 910,230 and 5,103,267). From 7,900,000 on are the GM tools' labels.
pub const NEW_IDS: RangeInclusive<i32> = 3_500_000..=3_999_999;
pub const NEW_TEXT: RangeInclusive<i32> = 7_000_000..=7_899_999;
/// New quests. A player's running one waits when its mod is gone (`quest_engine.rs`).
pub const NEW_QUESTS: RangeInclusive<u32> = 4_100_000..=4_199_999;
/// The client finds text by a hash of its number, and these have the hash of one of its own texts.
const TAKEN_TEXT: [i32; 19] = [
    7009498, 7063109, 7081077, 7164032, 7204182, 7238629, 7257356, 7285976, 7360431, 7389062, 7398415, 7430430,
    7533989, 7552530, 7617981, 7649613, 7681115, 7791623, 7810730,
];

/// (R) What one mod, and all of them, may add to `quests/`, `npcs/` and `jobs.json`, on top of the
/// limit the game's own content keeps to.
pub const MAX_STORY: u64 = 4 * 1024 * 1024;
pub const MAX_STORIES: u64 = 16 * 1024 * 1024;

/// The folder with a mod's text, and the language every client we start uses.
pub const TEXT: &str = "text";
pub const ENGLISH: &str = "en_us.json";
/// (R) One mod's file, its rows, and one text; the longest of the shipped quests has 534 letters.
pub const MAX_TEXT_FILE: u64 = 1024 * 1024;
pub const MAX_TEXTS: usize = 5_000;
const MAX_LETTERS: usize = 1_000;

pub type Text = BTreeMap<i32, String>;

/// The languages of the client's `locale` folder.
pub fn is_text_file(name: &str) -> bool {
    ["en_us.json", "de_de.json", "es_es.json", "fr_fr.json"].contains(&name)
}

/// `{"7000001": "Lantern Hat"}`, every number and text checked.
pub fn parse_text(bytes: &[u8]) -> Result<Text, String> {
    let text = read_text(bytes)?;
    if text.len() > MAX_TEXTS {
        return Err(format!("a mod adds at most {MAX_TEXTS} texts"));
    }
    Ok(text)
}

fn read_text(bytes: &[u8]) -> Result<Text, String> {
    check_text(serde_json::from_slice(bytes).map_err(|error| error.to_string())?)
}

fn check_text(rows: BTreeMap<String, String>) -> Result<Text, String> {
    rows.into_iter()
        .map(|(number, text)| {
            // Only the plain way to write a number, so that none is there twice.
            let id = number.parse().ok().filter(|id: &i32| id.to_string() == number && NEW_TEXT.contains(id));
            let id = id.ok_or_else(|| format!("{number:?} is not a number from {} to {}", NEW_TEXT.start(), NEW_TEXT.end()))?;
            match text_mistake(&text) {
                _ if TAKEN_TEXT.contains(&id) => Err(format!("the game already uses the number {id}, take another")),
                Some(mistake) => Err(format!("text {id} {mistake}")),
                None => Ok((id, text)),
            }
        })
        .collect()
}

/// The folder with a mod's new rows for the client's own lists, and the files in it.
pub const TABLES: &str = "tables";
pub const MODELS: &str = "models.json";
pub const IMAGES: &str = "images.json";
/// In `client/`: new pictures for clothes the game has.
pub const CLOTHING: &str = "clothing.json";
pub const MAX_TABLE_FILE: u64 = 1024 * 1024;
/// (R) Rows of each kind that one mod adds, and that a whole world adds.
const MAX_ROWS: usize = 2_000;
const MAX_WORLD_ROWS: usize = 8_000;
/// (R) The same for new clothes, of which each row is up to four files that the launcher writes.
const MAX_WEAR: usize = 500;
pub const MAX_WORLD_WEAR: usize = 2_000;
const MAX_TEXTURES: usize = 16;
const MAX_NAME: usize = 64;
const PICTURES: [&str; 3] = [".dds", ".png", ".jpg"];

/// A new model number. Without its file, a player sees the game's model `like`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub id: i32,
    pub file: String,
    pub like: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
}

/// A new small picture. Without its files, a player sees the game's icon `like`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub id: i32,
    /// One picture for every size, or
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// one each for some of the sizes 32, 64 and 128.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<u32, String>,
    pub like: i32,
}

/// A new picture for clothes of the game. Without it, a player sees their usual one.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub models: Vec<String>,
    pub texture_alias: String,
    pub picture: String,
    /// Where the clothes take the colour of a dye; nowhere without one.
    #[serde(default)]
    pub tint_mask: Option<String>,
    /// Skin under the clothes that is not drawn, as the hex digits the game's own files have.
    #[serde(default)]
    pub hides: String,
}

/// New clothes with a model of their own (format 3), for whoever has no file of them: they see the
/// game's clothes `like` these. `<race>` and `<gender>` stand for human or fairy and m or f, as in an
/// item.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Wear {
    pub file: String,
    pub like: String,
    /// The "texture" of each item with this model.
    #[serde(default)]
    pub textures: Vec<String>,
}

/// What a mod, or a whole world, adds to the lists of a player's client.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Things {
    pub text: Text,
    pub models: Vec<Model>,
    pub images: Vec<Image>,
    pub looks: Vec<Look>,
    pub wear: Vec<Wear>,
}

pub fn parse_models(bytes: &[u8]) -> Result<Vec<Model>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        models: Vec<Model>,
    }
    let file: File = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    check_models(&file.models, MAX_ROWS)?;
    Ok(file.models)
}

pub fn parse_images(bytes: &[u8]) -> Result<Vec<Image>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        images: Vec<Image>,
    }
    let file: File = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    check_images(&file.images, MAX_ROWS)?;
    Ok(file.images)
}

/// `clothing.json`: new looks for clothes of the game, and new clothes.
pub fn parse_clothing(bytes: &[u8]) -> Result<(Vec<Look>, Vec<Wear>), String> {
    #[derive(Default, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct File {
        looks: Vec<Look>,
        models: Vec<Wear>,
    }
    let file: File = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    check_looks(&file.looks, MAX_ROWS)?;
    check_wear(&file.models, MAX_WEAR)?;
    Ok((file.looks, file.models))
}

/// The name of a file as a new one has to be: small letters, digits and `_`, with one of `ends`.
pub fn plain_name(name: &str, ends: &[&str]) -> bool {
    let stem = ends.iter().find_map(|end| name.strip_suffix(end));
    name.len() <= MAX_NAME
        && stem.is_some_and(|stem| {
            !stem.is_empty() && !is_device(stem) && stem.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

/// Whether Windows takes a file of this name for a device, whatever its ending is.
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let numbered = |port| stem.strip_prefix(port).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    ["con", "prn", "aux", "nul"].contains(&stem.as_str()) || numbered("com") || numbered("lpt")
}

/// What the names of all new files of the mod `id` begin with, so that two mods never meet.
pub fn own_start(id: &str) -> String {
    format!("{}_", id.replace('-', "_"))
}

/// The name a picture has for the client: a .png or .jpg is made into a .dds.
pub fn as_dds(name: &str) -> String {
    match name.strip_suffix(".png").or_else(|| name.strip_suffix(".jpg")) {
        Some(stem) => format!("{stem}.dds"),
        None => name.to_owned(),
    }
}

fn check_rows(ids: impl Iterator<Item = (i32, i32)>, most: usize, what: &str) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for (id, like) in ids {
        if !NEW_IDS.contains(&id) {
            return Err(format!("{what} {id}: a new \"id\" is {} to {}", NEW_IDS.start(), NEW_IDS.end()));
        }
        if !(1..*NEW_IDS.start()).contains(&like) {
            return Err(format!("{what} {id}: \"like\" takes the number of one of the game's own"));
        }
        if !seen.insert(id) {
            return Err(format!("{what} {id} is there twice"));
        }
    }
    if seen.len() > most { Err(format!("there are more than {most} rows")) } else { Ok(()) }
}

fn check_models(models: &[Model], most: usize) -> Result<(), String> {
    check_rows(models.iter().map(|m| (m.id, m.like)), most, "model")?;
    for model in models {
        if !plain_name(&model.file, &[".adr"]) {
            return Err(format!("model {}: \"file\" takes an .adr name of small letters, digits and _", model.id));
        }
        if model.scale.is_some_and(|scale| !(0.05..=20.0).contains(&scale)) {
            return Err(format!("model {}: \"scale\" takes 0.05 to 20", model.id));
        }
    }
    Ok(())
}

fn check_images(images: &[Image], most: usize) -> Result<(), String> {
    check_rows(images.iter().map(|i| (i.id, i.like)), most, "image")?;
    let mut seen = std::collections::BTreeSet::new();
    for image in images {
        let wrong = |text: &str| Err(format!("image {}: {text}", image.id));
        if image.file.is_some() != image.files.is_empty() {
            return wrong("give either \"file\" or \"files\"");
        }
        if image.files.keys().any(|size| ![32, 64, 128].contains(size)) {
            return wrong("\"files\" takes the sizes 32, 64 and 128");
        }
        for name in image.file.iter().chain(image.files.values()) {
            if !plain_name(name, &PICTURES) {
                return wrong("a picture is a .dds, .png or .jpg with a name of small letters, digits and _");
            }
            // The client keeps only the first of two numbers for one file.
            if !seen.insert(as_dds(name)) {
                return wrong(&format!("{name} is used twice"));
            }
        }
    }
    Ok(())
}

fn is_alias(alias: &str) -> bool {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (1..=MAX_NAME).contains(&alias.len()) && alias.bytes().all(word)
}

/// The files that a name with `<race>` and `<gender>` stands for, always in the same order.
pub fn bodies(name: &str) -> [String; 4] {
    [("human", "m"), ("human", "f"), ("fairy", "m"), ("fairy", "f")]
        .map(|(race, gender)| name.replace("<race>", race).replace("<gender>", gender))
}

pub fn check_wear(wear: &[Wear], most: usize) -> Result<(), String> {
    if wear.len() > most {
        return Err(format!("there are more than {most} models of clothes"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for new in wear {
        let wrong = |text: &str| Err(format!("model {:?}: {text}", new.file));
        let actor = |name: &str| name.len() <= 2 * MAX_NAME && bodies(name).iter().all(|name| plain_name(name, &[".adr"]));
        if !actor(&new.file) || !actor(&new.like.to_ascii_lowercase()) {
            return wrong("\"file\" and \"like\" take an .adr name of small letters, digits and _, with <race> and <gender>");
        }
        if new.textures.len() > MAX_TEXTURES || !new.textures.iter().all(|alias| is_alias(alias)) {
            return wrong("\"textures\" takes up to 16 names of letters, digits, - and _");
        }
        // Without <race> or <gender> some of the four are one file.
        let own: std::collections::BTreeSet<String> = bodies(&new.file).into();
        if own.into_iter().any(|name| !seen.insert(name)) {
            return wrong("it is there twice");
        }
    }
    Ok(())
}

fn check_looks(looks: &[Look], most: usize) -> Result<(), String> {
    if looks.len() > most {
        return Err(format!("there are more than {most} rows"));
    }
    for look in looks {
        let alias = &look.texture_alias;
        let wrong = |text: &str| Err(format!("look {alias:?}: {text}"));
        if !is_alias(alias) {
            return wrong("\"texture_alias\" takes letters, digits, - and _");
        }
        let actor = |name: &String| plain_name(&name.to_ascii_lowercase(), &[".adr"]);
        if !(1..=16).contains(&look.models.len()) || !look.models.iter().all(actor) {
            return wrong("\"models\" takes 1 to 16 .adr names of the game");
        }
        if ![Some(&look.picture), look.tint_mask.as_ref()].into_iter().flatten().all(|name| plain_name(name, &PICTURES)) {
            return wrong("a picture is a .dds, .png or .jpg with a name of small letters, digits and _");
        }
        if look.hidden().is_none() {
            return wrong("\"hides\" takes up to 8 hex digits, two for each byte");
        }
    }
    Ok(())
}

impl Look {
    /// `hides` as the bytes of the file.
    pub fn hidden(&self) -> Option<Vec<u8>> {
        let digits = self.hides.as_bytes();
        if digits.len() > 8 || digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        digits.chunks(2).map(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()).collect()
    }
}

impl Things {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.models.is_empty() && self.images.is_empty() && self.looks.is_empty() && self.wear.is_empty()
    }
}

/// (R) What a server sends to each player who presses Play: packed, and unpacked.
pub const MAX_SENT: usize = 512 * 1024;
const MAX_SENT_OPEN: usize = 4 * 1024 * 1024;

/// The new things of a world, as the login server sends them (AUTH2 type 9): deflated JSON.
pub fn send(things: &Things) -> Result<Vec<u8>, String> {
    let open = serde_json::to_vec(things).map_err(|error| error.to_string())?;
    let sent = miniz_oxide::deflate::compress_to_vec(&open, 9);
    if open.len() > MAX_SENT_OPEN || sent.len() > MAX_SENT {
        return Err(format!("the new text and rows of all mods together are over {} KB packed", MAX_SENT >> 10));
    }
    Ok(sent)
}

/// The other side: checked like the files of a mod, since the server may be anybody's.
///
/// For later versions: a launcher that is out already refuses everything here when a row has a field
/// it does not know, and passes over a list it does not know. So something new is a list of its own
/// in `Sent`, never a new field of [`Model`], [`Image`], [`Look`] or [`Wear`].
pub fn receive(sent: &[u8]) -> Result<Things, String> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Sent {
        text: BTreeMap<String, String>,
        models: Vec<Model>,
        images: Vec<Image>,
        looks: Vec<Look>,
        wear: Vec<Wear>,
    }
    if sent.is_empty() {
        return Ok(Things::default());
    }
    let open = (sent.len() <= MAX_SENT).then(|| miniz_oxide::inflate::decompress_to_vec_with_limit(sent, MAX_SENT_OPEN).ok());
    let open = open.flatten().ok_or("it is damaged or too large")?;
    let Sent { text, models, images, looks, wear } = serde_json::from_slice(&open).map_err(|error| error.to_string())?;
    check_models(&models, MAX_WORLD_ROWS)?;
    check_images(&images, MAX_WORLD_ROWS)?;
    check_looks(&looks, MAX_WORLD_ROWS)?;
    check_wear(&wear, MAX_WORLD_WEAR)?;
    Ok(Things { text: check_text(text)?, models, images, looks, wear })
}

/// (R) Packs a player names when they log in: the client part of each, by id and version.
pub const MAX_NAMED: usize = 32;

/// How a launcher names a pack it has put into the client. Not a secret and not a proof: a player
/// who lies only gets into an area that their game cannot show.
pub fn pack_mark(id: &str, version: &str) -> u32 {
    jenkins_lookup2(format!("{id}@{version}").as_bytes())
}

/// The client reads `<...>` as HTML, and a `%` may be filled in like printf does (R).
fn text_mistake(text: &str) -> Option<&'static str> {
    if text.trim().is_empty() || text.chars().count() > MAX_LETTERS {
        return Some("is empty, or longer than 1000 letters");
    }
    // Direction marks could make a text read as another one; the client's fonts end at U+FFFF.
    let odd = |c: char| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffe}'..);
    if text.chars().any(odd) {
        return Some("has a line break or another character the game cannot show; <br> starts a new line");
    }
    if text.contains("://") || text.to_ascii_lowercase().contains("www.") {
        return Some("has a web address");
    }
    let mut parts = text.split('<');
    if parts.next().is_some_and(|part| part.contains('>')) || !parts.all(is_tag) {
        return Some("uses < or > for something other than <br>, <b>, <i>, <u> and <font color=\"#RRGGBB\">");
    }
    let printed = |(this, next): (char, char)| this == '%' && (next == '%' || next.is_ascii_alphanumeric());
    if text.chars().zip(text.chars().skip(1)).any(printed) {
        return Some("has a % before a letter, a digit or another %");
    }
    None
}

/// What follows a `<`, up to the next one.
fn is_tag(part: &str) -> bool {
    let Some((tag, rest)) = part.split_once('>') else {
        return false;
    };
    let color = || {
        let color = tag.strip_prefix("font color=\"#")?.strip_suffix('"')?;
        (color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())
    };
    let known = ["br", "b", "/b", "i", "/i", "u", "/u", "/font"].contains(&tag) || color().is_some();
    known && !rest.contains('>')
}

fn mix(mut a: u32, mut b: u32, mut c: u32) -> (u32, u32, u32) {
    a = a.wrapping_sub(b).wrapping_sub(c) ^ (c >> 13);
    b = b.wrapping_sub(c).wrapping_sub(a) ^ (a << 8);
    c = c.wrapping_sub(a).wrapping_sub(b) ^ (b >> 13);
    a = a.wrapping_sub(b).wrapping_sub(c) ^ (c >> 12);
    b = b.wrapping_sub(c).wrapping_sub(a) ^ (a << 16);
    c = c.wrapping_sub(a).wrapping_sub(b) ^ (b >> 5);
    a = a.wrapping_sub(b).wrapping_sub(c) ^ (c >> 3);
    b = b.wrapping_sub(c).wrapping_sub(a) ^ (a << 10);
    c = c.wrapping_sub(a).wrapping_sub(b) ^ (b >> 15);
    (a, b, c)
}

/// Bob Jenkins' public-domain lookup2 with an initial value of 0, as FreeRealmsLocaleTools (MIT) uses it.
pub fn jenkins_lookup2(key: &[u8]) -> u32 {
    let (mut a, mut b, mut c) = (0x9e37_79b9_u32, 0x9e37_79b9_u32, 0_u32);
    let mut rest = key;
    while let Some((block, tail)) = rest.split_first_chunk::<12>() {
        let [a0, a1, a2, a3, b0, b1, b2, b3, c0, c1, c2, c3] = *block;
        a = a.wrapping_add(u32::from_le_bytes([a0, a1, a2, a3]));
        b = b.wrapping_add(u32::from_le_bytes([b0, b1, b2, b3]));
        c = c.wrapping_add(u32::from_le_bytes([c0, c1, c2, c3]));
        (a, b, c) = mix(a, b, c);
        rest = tail;
    }
    c = c.wrapping_add(key.len() as u32);
    for (i, shift) in [(10, 24), (9, 16), (8, 8)] {
        if rest.len() > i {
            c = c.wrapping_add(u32::from(rest[i]) << shift);
        }
    }
    for (i, shift) in [(7, 24), (6, 16), (5, 8), (4, 0)] {
        if rest.len() > i {
            b = b.wrapping_add(u32::from(rest[i]) << shift);
        }
    }
    for (i, shift) in [(3, 24), (2, 16), (1, 8), (0, 0)] {
        if rest.len() > i {
            a = a.wrapping_add(u32::from(rest[i]) << shift);
        }
    }
    mix(a, b, c).2
}

/// The locale row key of a text id.
pub fn locale_hash(id: i32) -> u32 {
    jenkins_lookup2(format!("Global.Text.{id}").as_bytes())
}
