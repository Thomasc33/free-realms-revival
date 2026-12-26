//! The card game's own files, in the client's `tcg` folder: Qt resource bundles (`.rcc`) with its
//! pictures, the cards (`data/archetypes/storage.dat`) and the decks of the people who play it
//! (`data/tutorial`). Their numbers are "compact": see [`int`].
use crate::{Error, Reader, Result, reader::inflate};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{Mutex, PoisonError},
};

/// (R) More than any picture or list of the game.
const MOST: usize = 1 << 16;
const MAX_FILE: u32 = 16 << 20;

/// A resource bundle. It stays on the disk; [`Bundle::read`] fetches one file. Any thread may.
pub struct Bundle {
    file: Mutex<File>,
    entries: HashMap<String, Entry>,
}

#[derive(Clone, Copy)]
struct Entry {
    offset: u64,
    packed: bool,
}

impl Bundle {
    /// Version 1 of Qt's format: a tree of 14-byte nodes, the names and the data, all big-endian.
    pub fn open(path: &Path) -> Result<Self> {
        let io = |e: std::io::Error| Error::Io(format!("{}: {e}", path.display()));
        let mut file = File::open(path).map_err(io)?;
        let length = file.metadata().map_err(io)?.len();
        let mut head = [0; 20];
        file.read_exact(&mut head).map_err(|_| Error::Truncated("rcc"))?;
        let mut r = Reader::new(&head, "rcc");
        r.magic(b"qres")?;
        let version = r.u32_be()?;
        if version != 1 {
            return Err(Error::Version("rcc", version));
        }
        let [tree, data, names] = [r.u32_be()?, r.u32_be()?, r.u32_be()?].map(u64::from);
        // The tree and the names are small; whatever lies between them is not read.
        let mut part = |from: u64| -> Result<Vec<u8>> {
            let after = [tree, data, names, length].into_iter().filter(|at| *at > from).min();
            let size = after.ok_or(Error::Invalid("rcc"))? - from;
            if size > u64::from(MAX_FILE) {
                return Err(Error::Limit("rcc"));
            }
            let mut bytes = Vec::new();
            file.seek(SeekFrom::Start(from)).and_then(|_| (&mut file).take(size).read_to_end(&mut bytes)).map_err(io)?;
            Ok(bytes)
        };
        let entries = files(&part(tree)?, &part(names)?, data)?;
        Ok(Self { file: Mutex::new(file), entries })
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// A file by its whole path, such as `images/card/template_cardback.png`.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        /// What the game adds to its files that are not packed.
        const MASK: u8 = 0x73;
        const PNG: u8 = 0x89;
        let entry = *self.entries.get(name).ok_or_else(|| Error::Missing(name.into()))?;
        let mut bytes = Vec::new();
        {
            let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
            let mut length = [0; 4];
            let io = |e: std::io::Error| Error::Io(format!("{name}: {e}"));
            file.seek(SeekFrom::Start(entry.offset)).and_then(|_| file.read_exact(&mut length)).map_err(io)?;
            let length = u32::from_be_bytes(length);
            if length > MAX_FILE {
                return Err(Error::Limit("rcc"));
            }
            (&mut *file).take(length.into()).read_to_end(&mut bytes).map_err(io)?;
            if bytes.len() != length as usize {
                return Err(Error::Truncated("rcc"));
            }
        }
        if entry.packed {
            let mut r = Reader::new(&bytes, "rcc");
            let raw = r.u32_be()? as usize;
            let rest = r.take(r.remaining())?;
            bytes = inflate(rest, raw, "rcc")?;
        }
        if !entry.packed || bytes.first() == Some(&(PNG ^ MASK)) {
            bytes.iter_mut().for_each(|byte| *byte ^= MASK);
        }
        Ok(bytes)
    }
}

fn files(tree: &[u8], names: &[u8], data: u64) -> Result<HashMap<String, Entry>> {
    const NODE: usize = 14;
    const PACKED: u16 = 1;
    const FOLDER: u16 = 2;
    /// No language of its own, which is English here. Some pictures are there once for each language.
    const PLAIN: u32 = 1;
    let u16_be = |r: &mut Reader| Ok::<u16, Error>(u16::from_be_bytes([r.u8()?, r.u8()?]));
    let name = |at: u32| -> Result<String> {
        let mut r = Reader::new(names.get(at as usize..).ok_or(Error::Truncated("rcc"))?, "rcc");
        let length = usize::from(u16_be(&mut r)?);
        r.take(4)?;
        let words: Vec<u16> = r.take(length * 2)?.chunks_exact(2).map(|w| u16::from_be_bytes([w[0], w[1]])).collect();
        Ok(String::from_utf16_lossy(&words))
    };
    let mut found = HashMap::new();
    let mut folders = vec![(0usize, String::new())];
    let mut seen = 0;
    while let Some((node, path)) = folders.pop() {
        let read = |node: usize| -> Result<(u32, u16, [u32; 2])> {
            let at = node.checked_mul(NODE).and_then(|at| tree.get(at..at + NODE)).ok_or(Error::Truncated("rcc"))?;
            let mut r = Reader::new(at, "rcc");
            Ok((r.u32_be()?, u16_be(&mut r)?, [r.u32_be()?, r.u32_be()?]))
        };
        let (_, flags, [count, first]) = read(node)?;
        if flags & FOLDER == 0 {
            return Err(Error::Invalid("rcc"));
        }
        for child in 0..count as usize {
            seen += 1;
            if seen > MOST {
                return Err(Error::Limit("rcc"));
            }
            let child = first as usize + child;
            let (at, flags, [language, offset]) = read(child)?;
            let path = format!("{path}{}", name(at)?);
            if flags & FOLDER != 0 {
                folders.push((child, path + "/"));
            } else if language == PLAIN || !found.contains_key(&path) {
                found.insert(path, Entry { offset: data + u64::from(offset), packed: flags & PACKED != 0 });
            }
        }
    }
    Ok(found)
}

/// A number as the game's `10097a40` writes it: four bits, a flag that turns them round, and up to four
/// more bytes.
fn int(r: &mut Reader) -> Result<i32> {
    let first = r.u8()?;
    let mut value = u32::from(first & 0xF);
    let more = first >> 5;
    if more > 4 {
        return Err(Error::Invalid("card number"));
    }
    for i in 0..u32::from(more) {
        value = value.wrapping_add(u32::from(r.u8()?) << (4 + 8 * i));
    }
    Ok(if first & 0x10 != 0 { !value } else { value } as i32)
}

fn count(r: &mut Reader) -> Result<usize> {
    let count = usize::try_from(int(r)?).map_err(|_| Error::Limit("card list"))?;
    if count > r.remaining() { Err(Error::Limit("card list")) } else { Ok(count) }
}

fn string(r: &mut Reader) -> Result<String> {
    let length = count(r)?;
    let text = String::from_utf8_lossy(r.take(length)?).into_owned();
    r.u8()?;
    Ok(text)
}

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Int(i32),
    Text(String),
    Ints(Vec<i32>),
    /// Something that no card is asked for.
    Other,
}

/// The class of a value in these files.
const VALUE: i32 = 22;

fn value(r: &mut Reader, deep: u32) -> Result<Value> {
    if int(r)? != VALUE || deep > 8 {
        return Err(Error::Invalid("card value"));
    }
    int(r)?;
    let kind = int(r)?;
    int(r)?;
    Ok(match kind {
        1 | 2 => Value::Int(int(r)?),
        3 => Value::Text(string(r)?),
        6 => Value::Ints((0..count(r)?).map(|_| int(r)).collect::<Result<_>>()?),
        7 => {
            for _ in 0..count(r)? {
                string(r)?;
            }
            Value::Other
        }
        8 => {
            for _ in 0..count(r)? {
                value(r, deep + 1)?;
            }
            Value::Other
        }
        13 | 14 => {
            for _ in 0..count(r)? {
                int(r)?;
                if kind == 13 { int(r).map(drop) } else { value(r, deep + 1).map(drop) }?;
            }
            Value::Other
        }
        _ => return Err(Error::Unsupported("card value")),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Creature,
    Resource,
    Trick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sphere {
    Nature,
    Chaos,
    Machine,
    Order,
}

/// One card as it is printed.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub id: i32,
    pub title: String,
    pub text: String,
    pub lore: String,
    pub kind: Kind,
    /// None for the heroes.
    pub sphere: Option<Sphere>,
    pub hero: bool,
    pub cost: i32,
    pub attack: i32,
    pub defense: i32,
    /// Yellow, red, green and blue.
    pub gems: [i32; 4],
    /// What sort of creature it is, by the game's own numbers.
    pub sorts: Vec<i32>,
    pub set: i32,
    pub number: i32,
}

/// Every card of `storage.dat`: six bytes, then one zlib stream after the other. What is no card for
/// playing (boosters, avatars, the rules' own objects) is left out.
pub fn cards(storage: &[u8]) -> Result<Vec<Card>> {
    use miniz_oxide::inflate::{TINFLStatus, core};
    const HEAD: usize = 6;
    const LARGEST: usize = 1 << 20;
    let mut rest = storage.get(HEAD..).ok_or(Error::Truncated("cards"))?;
    let mut cards = Vec::new();
    let mut unpacked = vec![0; LARGEST];
    while !rest.is_empty() {
        let mut state = core::DecompressorOxide::new();
        let flags = core::inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
            | core::inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
        let (status, used, size) = core::decompress(&mut state, rest, &mut unpacked, 0, flags);
        if status != TINFLStatus::Done || used == 0 || cards.len() > MOST {
            return Err(Error::Invalid("cards"));
        }
        rest = &rest[used..];
        cards.extend(card(&unpacked[..size])?);
    }
    Ok(cards)
}

fn card(bytes: &[u8]) -> Result<Option<Card>> {
    /// The game's names for these are `eAttributeID`s.
    mod key {
        pub const TITLE: i32 = 1;
        pub const MARKS: i32 = 2;
        pub const KIND: i32 = 28;
        pub const SET: i32 = 73;
        pub const NUMBER: i32 = 74;
        pub const COST: i32 = 576;
        pub const TEXT: i32 = 630;
        pub const LORE: i32 = 643;
        pub const SPHERE: i32 = 91309;
        /// And the three after it.
        pub const YELLOW: i32 = 91311;
        pub const ATTACK: i32 = 91316;
        pub const DEFENSE: i32 = 91317;
        pub const SORTS: i32 = 91318;
    }
    const HERO: i32 = 90540;
    let mut r = Reader::new(bytes, "card");
    for _ in 0..4 {
        int(&mut r)?;
    }
    let id = int(&mut r)?;
    for _ in 0..7 {
        int(&mut r)?;
    }
    let mut all = HashMap::new();
    for _ in 0..count(&mut r)? {
        let key = int(&mut r)?;
        all.insert(key, value(&mut r, 0)?);
    }
    let number = |key: i32| match all.get(&key) {
        Some(Value::Int(value)) => Some(*value),
        _ => None,
    };
    let text = |key: i32| match all.get(&key) {
        Some(Value::Text(text)) => text.replace('\r', "").trim().to_owned(),
        _ => String::new(),
    };
    let list = |key: i32| match all.get(&key) {
        Some(Value::Ints(list)) => list.clone(),
        Some(Value::Int(one)) => vec![*one],
        _ => Vec::new(),
    };
    let kind = match number(key::KIND) {
        Some(90074) => Kind::Creature,
        Some(90075) => Kind::Resource,
        Some(90076) => Kind::Trick,
        _ => return Ok(None),
    };
    let sphere = match number(key::SPHERE) {
        Some(90002) => Some(Sphere::Nature),
        Some(90006) => Some(Sphere::Chaos),
        Some(90007) => Some(Sphere::Machine),
        Some(90008) => Some(Sphere::Order),
        _ => None,
    };
    // Small numbers; whatever else a file says, sums of them never overflow.
    let small = |key: i32| number(key).unwrap_or(0).clamp(0, 99);
    Ok(Some(Card {
        id,
        title: text(key::TITLE),
        text: text(key::TEXT),
        lore: text(key::LORE),
        kind,
        sphere,
        hero: list(key::MARKS).contains(&HERO),
        cost: small(key::COST),
        attack: small(key::ATTACK),
        defense: small(key::DEFENSE),
        gems: [0, 1, 2, 3].map(|i| small(key::YELLOW + i)),
        sorts: list(key::SORTS),
        set: number(key::SET).unwrap_or(0),
        number: number(key::NUMBER).unwrap_or(0),
    }))
}

/// Somebody the game plays for: `MMOScenario_N` of the tutorial files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opponent {
    pub name: String,
    /// Their picture is `images/chat/chat_bubble_avatar_<this>.png` of `resources.rcc`; two have none.
    pub avatar: String,
    /// Their cards, one entry for each.
    pub deck: Vec<i32>,
}

/// By the number of the scenario. `index` names the parts and says where they are in `objects`.
pub fn opponents(index: &[u8], objects: &[u8]) -> Result<BTreeMap<i32, Opponent>> {
    const MASK: u8 = 0x46;
    let mut r = Reader::new(index, "duels");
    let mut places = HashMap::new();
    for _ in 0..count(&mut r)? {
        let (id, length, at) = (int(&mut r)?, int(&mut r)?, int(&mut r)?);
        places.insert(id, (at as u32 as usize, length as u32 as usize));
    }
    let mut parts = HashMap::new();
    for _ in 0..count(&mut r)? {
        let name = string(&mut r)?;
        parts.insert(name, int(&mut r)?);
    }
    let part = |name: String| -> Option<Vec<u8>> {
        let (at, length) = *places.get(parts.get(&name)?)?;
        Some(objects.get(at..at.checked_add(length)?)?.iter().map(|byte| byte ^ MASK).collect())
    };
    let mut found = BTreeMap::new();
    for name in parts.keys() {
        let Some(number) = name.strip_prefix("MMOScenario_").and_then(|rest| rest.strip_suffix("__deck__2")) else {
            continue;
        };
        let Ok(number) = number.parse::<i32>() else { continue };
        let Some(cards) = part(name.clone()) else { continue };
        let person = part(format!("MMOScenario_{number}__initial_values"));
        let (name, avatar) = person.map_or(Ok(Default::default()), |bytes| person_of(&bytes))?;
        found.insert(number, Opponent { name, avatar, deck: deck(&cards)? });
    }
    Ok(found)
}

fn person_of(bytes: &[u8]) -> Result<(String, String)> {
    let mut r = Reader::new(bytes, "duel");
    for _ in 0..3 {
        int(&mut r)?;
    }
    let mut texts = Vec::new();
    // The name, the picture, then the rules of the match, which nobody reads here.
    for _ in 0..count(&mut r)?.min(2) {
        int(&mut r)?;
        match value(&mut r, 0)? {
            Value::Text(text) => texts.push(text.trim().to_owned()),
            _ => return Err(Error::Invalid("duel")),
        }
    }
    let mut texts = texts.into_iter();
    let name = texts.next().unwrap_or_default();
    let avatar = texts.next().unwrap_or_default();
    let avatar = avatar.trim_matches('"').trim_start_matches("avatar_");
    // The pictures of the first three sets are named without it.
    let short = ["set01_", "set02_", "set03_"].iter().find_map(|set| avatar.strip_prefix(set));
    Ok((name, short.unwrap_or(avatar).to_owned()))
}

/// Present (0), the class header twice, nine numbers, then the cards as pairs of card and series.
fn deck(bytes: &[u8]) -> Result<Vec<i32>> {
    let mut r = Reader::new(bytes, "deck");
    for _ in 0..14 {
        int(&mut r)?;
    }
    (0..count(&mut r)?)
        .map(|_| {
            let card = int(&mut r)?;
            int(&mut r)?;
            Ok(card)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(value: i32) -> Vec<u8> {
        let (value, flag) = if value < 0 { (!value as u32, 0x10) } else { (value as u32, 0) };
        let more: Vec<u8> = (0..4).map(|i| (value >> (4 + 8 * i)) as u8).collect();
        [&[(value & 0xF) as u8 | flag | 4 << 5][..], &more].concat()
    }

    fn ints(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|value| put(*value)).collect()
    }

    #[test]
    fn a_card_is_read_and_a_cut_one_is_refused() {
        let title = [ints(&[1, 22, 4, 3, 1, 4]), b"Bear\0".to_vec()].concat();
        let number = |key, value| ints(&[key, 22, 4, 2, 1, value]);
        let object = [
            ints(&[1, 1, 1, 1, 77, 0, 1, 0, 19, 2, 23, 1, 5]),
            title,
            number(28, 90074),
            number(91316, 4),
            number(91309, 90006),
            number(91312, -1),
        ]
        .concat();
        let found = card(&object).unwrap().unwrap();
        assert_eq!((found.id, found.title.as_str(), found.attack, found.gems), (77, "Bear", 4, [0; 4]));
        assert_eq!((found.kind, found.sphere, found.hero), (Kind::Creature, Some(Sphere::Chaos), false));
        let file = [&[0; 6][..], &miniz_oxide::deflate::compress_to_vec_zlib(&object, 6)].concat();
        assert_eq!(cards(&[&file[..], &file[6..]].concat()).unwrap().len(), 2);
        for end in 0..object.len() {
            assert!(card(&object[..end]).is_err(), "{end}");
        }
        assert!(cards(&file[..file.len() - 5]).is_err());
    }

    /// The player's own files, when `FREEREALMS_GAME` names them.
    #[test]
    fn the_games_own_cards_and_duels() {
        let Some(game) = std::env::var_os("FREEREALMS_GAME") else { return };
        let tcg = Path::new(&game).join("client/tcg");
        let read = |name: &str| std::fs::read(tcg.join("data").join(name)).unwrap();
        let cards = cards(&read("archetypes/storage.dat")).unwrap();
        let known: HashMap<i32, &Card> = cards.iter().map(|card| (card.id, card)).collect();
        let sentry = cards.iter().find(|card| card.title == "Chugawug Sentry").unwrap();
        assert_eq!((sentry.cost, sentry.attack, sentry.defense, sentry.gems), (2, 2, 3, [0, 1, 0, 0]));
        let duels = opponents(&read("tutorial/index"), &read("tutorial/objects")).unwrap();
        assert_eq!((duels.len(), duels[&9].name.as_str()), (122, "Bry"));
        for (number, duel) in &duels {
            assert_eq!(duel.deck.len(), 40, "{number}");
            assert!(duel.deck.iter().all(|card| known.contains_key(card)), "{number}");
        }
        let pictures = Bundle::open(&tcg.join("cards.rcc")).unwrap();
        for name in pictures.names().filter(|name| name.ends_with(".png")) {
            assert_eq!(pictures.read(name).unwrap()[1..4], *b"PNG", "{name}");
        }
        // The English one of five.
        assert_eq!(pictures.read("images/card/template_cardback.png").unwrap().len(), 281_311);
        let faces = Bundle::open(&tcg.join("resources.rcc")).unwrap();
        for (number, duel) in &duels {
            let there = faces.contains(&format!("images/chat/chat_bubble_avatar_{}.png", duel.avatar));
            assert!(there || ["garrison_gold", "rose"].contains(&duel.avatar.as_str()), "{number} {}", duel.avatar);
        }
    }
}
