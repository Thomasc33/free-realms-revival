//! Small fixes to the player's own copy of the game, applied before every launch.
//!
//! `UI/ScriptsBase.bin` (compiled Lua 5.1): "Add Station Cash" gives free Station Cash instead of
//! opening the credit card pages, the shop's sort menu gets its options, the way to the membership
//! sales page says that everyone is a member, the help buttons say where help is instead of opening
//! a dead web page, and early chat messages keep their text. `locale/en_us_data.dat`: the shop line
//! about credit cards says so.
//! `LoadingScreen.xml`: no loading screen sells membership or Station Cash cards.
//! `custom/marketplace.gfx`: the shop's prices are gold instead of red.
//!
//! Only our own files are shipped (`tools/client-fixes/`); the script edits are described by
//! function and constant names and made on the player's file, which must have the known SHA-256.
//! The result must have a known SHA-256 too, or nothing is written. Any other file is left alone.
//! The same edits in Python, which these are tested against, are `tools/client-fixes/patch.py`.
use crate::{
    LOCALE_LIMIT, Result, bounded_read,
    character_select::pack_entry,
    client_text,
    interface_size::{self, InterfaceSize},
    io_error, no_link, patch, safe_target, write_new,
};
use std::{fs, path::Path};

/// `python tools/client-fixes/patch.py build` prints the `fixed` hash.
const SCRIPTS: Fix = Fix {
    path: "UI/ScriptsBase.bin",
    original: "d301f2c4206db9c2a5714d79b703914763383edd5918dd2087fcb6e1c661956d",
    fixed: "8bf61c8c221716fa03a6c24f6dbae6f9ca686cf5c35316182f2de1ff1dfdba04",
    previous: &[
        "ed88e89c6c90732503d6f1425566db2b256c1c2e8b5c0a06e7f27ff1922d8c35",
        "e99f07b37989efba0d72a85ae4087dc9e983c2cf790739904396aec0c3712708",
        "4413c0b8a6caea97bff9c7bf79d5488ccd01191a9f3b6901cc118fc88798de44",
        "9481c4abc26d3f62f5eb0b9629117d5971c1a23f5c240601a2c30d2ec82bf215",
        "373edb38a274cf4dd73f2d9bf0740a2c50ea3f464858cc01316f142b77552025",
        "ee140d24802a1fde96ea0d9604737d988062a532711220ea3b5a531b4d937909",
        "a070a4c837a9fcbbcd2c007694d1b66f29c71826f8fcb0342c012a1c7258df9e",
        "7139479377c87d878501002ff126e86ebd721d276bad2676d5104cc73994e8c1",
        "2b8e40b36856f5a5669056f250bf5acb7ae35d79ae297db76d20aca0d5ff0a4b",
        "e502f5f9d98b9a7fbdff48fb36191792225ae48dbab719ed9c1bb7cc01d8772f",
        "f9cbc285463167000bb33a2a7fe34738eedf149b7c099dd0f5f11101e5a90976",
    ],
    make: fix,
};
/// The game's own list of loading screens advertises membership and Station Cash cards, which are
/// free here. Ours has the general screens and tips of the server's `splash_screens.json`.
const LOADING_SCREENS: Fix = Fix {
    path: "LoadingScreen.xml",
    original: "2be47b7f10180cb0ed314c7289a2e094324217c40f09cb00ddf7a891fb1f259f",
    fixed: "d65cf47b6e5a76d756a137f527110049d3bbace183ae99c3931e667f11281868",
    previous: &["70cb19f837bffe30c144558e1d2eabdd5499d775e4d9fd70762c70884f429c35"],
    make: |_| Some(include_bytes!("../../tools/client-fixes/LoadingScreen.xml").to_vec()),
};
const REVIVAL: &[u8] = include_bytes!("../../tools/client-fixes/revival.luac");
const COMMAND: &[u8] = b"realm sc 5000";

const SHOP_ROW: u32 = 492_669_437;
/// The original line (with the tab before it), kept beside the locale so it can be put back.
const SHOP_BACKUP: &str = "locale/en_us_data.dat.shop-line";
const SHOP_ORIGINAL: &str = "92703504d1e8d946466b6462527e6a538979144e2159bb7d604a75ce1a7a500f";
const SHOP_TEXT: &[u8] =
    b"\tStation Cash is free here! Press Add Station Cash to get 5,000 more.";

/// The shop's movie, in the client's packs; a copy in `custom/` wins over them.
const SHOP_MOVIE: &str = "marketplace.gfx";
const SHOP_MOVIE_COPY: &str = "custom/marketplace.gfx";
const SHOP_MOVIE_ORIGINAL: &str =
    "1f4fb61a8ee8667530a2d5462618546b0c662e4efc73948de0d1453d038fa328";
/// Of the inflated movie: how well it is compressed does not matter.
const SHOP_MOVIE_FIXED: &str = "a9ad09233663836a1f3d2d87cd65d97953d740b2a9ae8cd1db2aba8bf9784c2a";
const MOVIE_LIMIT: usize = 4 << 20;
/// "Your Price" and "Total Price" are always this red, which reads as "can't afford".
const PRICE_TEXTS: [u16; 2] = [1819, 1821];
const PRICE_RED: [u8; 4] = [0xef, 0x66, 0x16, 0xff];
const PRICE_GOLD: [u8; 4] = [0xff, 0xd2, 0x3f, 0xff];

/// What the player wants of the game's files.
#[derive(Clone, Copy)]
pub struct Choice {
    /// The game's own files, without any fix.
    pub original: bool,
    pub interface: InterfaceSize,
}

impl Choice {
    pub const ORIGINAL: Self = Self { original: true, interface: InterfaceSize::ORIGINAL };
}

/// Apply the fixes to `client`, or with `original` put the game's own files back. Never stops a
/// launch: a file that is not a known one stays as it is, with a line in the log. If that is the
/// program, whose size the player chooses, the answer is what to tell them.
pub fn apply(client: &Path, choice: Choice) -> Option<&'static str> {
    let original = choice.original;
    let interface = if original { InterfaceSize::ORIGINAL } else { choice.interface };
    let done = if original { "restored" } else { "fixed" };
    let size = interface_size::apply(client, interface);
    let trouble = size.as_ref().err().map(|error| size_trouble(error));
    for (what, result) in [
        (
            "interface scripts",
            whole_file(client, &SCRIPTS, original),
        ),
        (
            "loading screens",
            whole_file(client, &LOADING_SCREENS, original),
        ),
        ("shop text", shop_text(client, original)),
        ("shop prices", shop_prices(client, original)),
        ("interface size", size),
    ] {
        match result {
            Ok(true) => log::info!("client fixes: {what} {done}"),
            Ok(false) => (),
            Err(error) => log::warn!("client fixes: {what} left alone: {error}"),
        }
    }
    trouble
}

const UNKNOWN: &str = "this is not a version the fixes know";
const NO_BACKUP: &str = "the backup of the original is missing or damaged; repair the client";

pub const UNKNOWN_PROGRAM: &str =
    "The interface size stays as it is, because this FreeRealms.exe is not the one the launcher knows.";

/// Why the interface has not the size the player chose, for them to read.
fn size_trouble(error: &str) -> &'static str {
    match error {
        UNKNOWN => UNKNOWN_PROGRAM,
        NO_BACKUP => "The interface size stays as it is, because the launcher's copy of the original FreeRealms.exe is missing or damaged. \"Repair downloaded client\" in the advanced settings helps.",
        _ => "The interface size stays as it is, because FreeRealms.exe could not be changed; is another game still running?",
    }
}

/// A file that is replaced as a whole, from exactly one known original.
pub(crate) struct Fix {
    pub path: &'static str,
    pub original: &'static str,
    pub fixed: &'static str,
    /// What earlier versions of these fixes wrote: rebuilt from the backup they left.
    pub previous: &'static [&'static str],
    pub make: fn(&[u8]) -> Option<Vec<u8>>,
}

pub(crate) fn whole_file(client: &Path, file: &Fix, original: bool) -> Result<bool> {
    let root = patch::root(client)?;
    if fs::symlink_metadata(root.join(file.path)).is_err() {
        return Ok(false); // not downloaded yet
    }
    let target = safe_target(&root, file.path)?;
    no_link(target.parent().ok_or("missing folder")?)?;
    let current = bounded_read(&target, LOCALE_LIMIT)?;
    let hash = patch::sha256(&current)?;
    if hash == if original { file.original } else { file.fixed } {
        return Ok(false);
    }
    let kept = format!("{}.original", file.path);
    let stock = if hash == file.original {
        current
    } else if hash == file.fixed || file.previous.contains(&hash.as_str()) {
        let missing = NO_BACKUP;
        let backup = safe_target(&root, &kept)?;
        let stock = bounded_read(&backup, LOCALE_LIMIT).map_err(|_| missing)?;
        if patch::sha256(&stock)? != file.original {
            return Err(missing.into());
        }
        stock
    } else {
        return Err(UNKNOWN.into());
    };
    if original {
        write(&root, file.path, &stock)?;
        return Ok(true);
    }
    let fixed = (file.make)(&stock).ok_or("the file is not laid out as expected")?;
    if patch::sha256(&fixed)? != file.fixed {
        return Err("the fixed file did not come out as expected".into());
    }
    if hash == file.original {
        write(&root, &kept, &stock)?;
    }
    write(&root, file.path, &fixed)?;
    Ok(true)
}

/// The new line has the old one's length, so every offset in the index stays right.
fn shop_text(client: &Path, original: bool) -> Result<bool> {
    let root = patch::root(client)?;
    if fs::symlink_metadata(root.join("locale/en_us_data.dat")).is_err() {
        return Ok(false); // not downloaded yet
    }
    no_link(&root.join("locale"))?;
    for name in crate::LOCALE {
        safe_target(&root, &format!("locale/{name}"))?;
    }
    let is_original = |line: &[u8]| patch::sha256(line).is_ok_and(|hash| hash == SHOP_ORIGINAL);
    let row = client_text::row(&root, SHOP_ROW).map_err(io_error)?;
    let line = row.as_deref().ok_or("the shop line is missing")?;
    let ours = line.trim_ascii_end() == SHOP_TEXT;
    if ours != original {
        return Ok(false);
    }
    let new = if original {
        bounded_read(&safe_target(&root, SHOP_BACKUP)?, 4096)
            .ok()
            .filter(|line| is_original(line))
            .ok_or("the backup of the original line is missing or damaged")?
    } else if is_original(line) {
        write(&root, SHOP_BACKUP, line)?;
        let mut new = SHOP_TEXT.to_vec();
        new.resize(line.len(), b' ');
        new
    } else {
        return Err("the shop line is not the known one".into());
    };
    client_text::set_row(&root, SHOP_ROW, &new).map_err(io_error)?;
    Ok(true)
}

/// The copy is all ours, so undoing it means deleting it. Anyone else's copy stays.
fn shop_prices(client: &Path, original: bool) -> Result<bool> {
    let root = patch::root(client)?;
    if fs::symlink_metadata(root.join(SHOP_MOVIE_COPY)).is_ok() {
        let copy = safe_target(&root, SHOP_MOVIE_COPY)?;
        no_link(&root.join("custom"))?;
        let ours = inflate(&bounded_read(&copy, MOVIE_LIMIT as u64)?)
            .is_some_and(|movie| patch::sha256(&movie).is_ok_and(|hash| hash == SHOP_MOVIE_FIXED));
        if original && ours {
            fs::remove_file(copy).map_err(io_error)?;
        }
        return if ours || original {
            Ok(ours && original)
        } else {
            Err("custom/marketplace.gfx is someone else's".into())
        };
    }
    if original {
        return Ok(false);
    }
    let stock = pack_entry(&root, SHOP_MOVIE)
        .map_err(io_error)?
        .ok_or("the packs have no marketplace.gfx")?;
    if patch::sha256(&stock)? != SHOP_MOVIE_ORIGINAL {
        return Err("this is not a version the fixes know".into());
    }
    let mut movie = inflate(&stock).ok_or("the movie did not inflate")?;
    gold_prices(&mut movie).ok_or("the movie is not laid out as expected")?;
    if patch::sha256(&movie)? != SHOP_MOVIE_FIXED {
        return Err("the fixed file did not come out as expected".into());
    }
    let mut fixed = stock[..MOVIE_HEADER].to_vec();
    fixed.extend(miniz_oxide::deflate::compress_to_vec_zlib(&movie, 9));
    patch::target(&root, SHOP_MOVIE_COPY)?; // makes the folder when it is missing
    write(&root, SHOP_MOVIE_COPY, &fixed)?;
    Ok(true)
}

/// "CFX", the version and the declared length; the rest of a movie is one zlib stream.
const MOVIE_HEADER: usize = 8;

fn inflate(movie: &[u8]) -> Option<Vec<u8>> {
    let body = movie
        .strip_prefix(b"CFX")?
        .get(MOVIE_HEADER - b"CFX".len()..)?;
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(body, MOVIE_LIMIT).ok()
}

/// Recolour exactly the two price texts; None unless each is there once, in
/// the known red. Two other texts of the shop share that red and keep it.
fn gold_prices(movie: &mut [u8]) -> Option<()> {
    let mut reds = Vec::new();
    // The stage's rectangle, then frame rate and count, then the tags.
    let mut at = rectangle(movie, 0)? + 4;
    loop {
        let head = short(movie, at)?;
        at += 2;
        let mut length = usize::from(head & 63);
        if length == 63 {
            length = u32::from_le_bytes(movie.get(at..at + 4)?.try_into().ok()?) as usize;
            at += 4;
        }
        let end = at.checked_add(length)?;
        let tag = movie.get(at..end)?;
        match head >> 6 {
            0 => break,
            37 if PRICE_TEXTS.contains(&short(tag, 0)?) => {
                let colour = text_colour(tag)??;
                if tag.get(colour..colour + 4)? != PRICE_RED {
                    return None;
                }
                reds.push((short(tag, 0)?, at + colour));
            }
            _ => (),
        }
        at = end;
    }
    let [(first, one), (second, two)] = reds[..] else {
        return None;
    };
    if [first, second] != PRICE_TEXTS {
        return None;
    }
    for at in [one, two] {
        movie[at..at + 4].copy_from_slice(&PRICE_GOLD);
    }
    Some(())
}

fn short(bytes: &[u8], at: usize) -> Option<u16> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([pair[0], pair[1]]))
}

/// Where a bit-packed rectangle ends: five bits of size, then four numbers of that many bits.
fn rectangle(bytes: &[u8], at: usize) -> Option<usize> {
    let bits = usize::from(bytes.get(at)? >> 3);
    Some(at + (5 + 4 * bits).div_ceil(8))
}

/// Where a DefineEditText's colour is, if it has one. The outer None is a damaged tag.
fn text_colour(tag: &[u8]) -> Option<Option<usize>> {
    let mut at = rectangle(tag, 2)?;
    let (first, second) = (*tag.get(at)?, *tag.get(at + 1)?);
    at += 2;
    let (font, class) = (first & 1 != 0, second & 0x80 != 0);
    if font {
        at += 2;
    }
    if class {
        at += tag.get(at..)?.iter().position(|&byte| byte == 0)? + 1;
    }
    if font || class {
        at += 2; // the height
    }
    Some((first & 4 != 0).then_some(at))
}

/// What an interrupted run left beside `target`. One that is still being written is younger.
fn clear_interrupted(target: &Path) {
    let (Some(folder), Some(name)) = (target.parent(), target.file_name().and_then(|name| name.to_str())) else {
        return;
    };
    let old = |entry: &fs::DirEntry| {
        let age = entry.metadata().and_then(|file| file.modified()).ok().and_then(|at| at.elapsed().ok());
        age.is_some_and(|age| age.as_secs() > 600)
    };
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_str().and_then(|file| file.strip_prefix(name)?.strip_suffix(".revival-tmp"))
            .is_some_and(|number| number.is_empty() || number.strip_prefix('.').is_some_and(|number| number.bytes().all(|byte| byte.is_ascii_digit())));
        if ours && old(&entry) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Whole file or nothing: written beside the target, then renamed over it.
pub(crate) fn write(root: &Path, relative: &str, bytes: &[u8]) -> Result<()> {
    let target = safe_target(root, relative)?;
    // Two launchers may write at the same moment, each into a file of its own.
    let staged = root.join(format!("{relative}.{}.revival-tmp", std::process::id()));
    if fs::symlink_metadata(&staged).is_ok() {
        fs::remove_file(&staged).map_err(io_error)?; // left by an interrupted run with this number
    }
    clear_interrupted(&target);
    let result =
        write_new(&staged, bytes).and_then(|()| fs::rename(&staged, target).map_err(io_error));
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result
}

// Lua 5.1 bytecode as the 32-bit game stores it: a 12-byte header, then one function in which
// others nest. Every count and string length is a little-endian u32.
const HEADER: usize = 12;

#[derive(Clone, PartialEq)]
enum Value {
    Nil,
    Bool(u8),
    Number([u8; 8]),
    Text(Vec<u8>),
}

#[derive(Default)]
struct Function {
    source: Vec<u8>,
    /// First and last line, then counts of upvalues, parameters, the vararg flag and registers.
    head: [u8; 12],
    code: Vec<u32>,
    constants: Vec<Value>,
    children: Vec<Function>,
    lines: Vec<u32>,
    locals: Vec<(Vec<u8>, [u8; 8])>,
    upvalues: Vec<Vec<u8>>,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn int(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }
    /// Kept with its closing NUL; empty means no string at all.
    fn text(&mut self) -> Option<Vec<u8>> {
        let length = self.int()? as usize;
        self.take(length).map(<[u8]>::to_vec)
    }
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        (0..self.int()?).map(|_| one(self)).collect()
    }
    fn function(&mut self) -> Option<Function> {
        Some(Function {
            source: self.text()?,
            head: self.bytes()?,
            code: self.list(Self::int)?,
            constants: self.list(|r| {
                Some(match r.bytes()? {
                    [0] => Value::Nil,
                    [1] => Value::Bool(r.bytes::<1>()?[0]),
                    [3] => Value::Number(r.bytes()?),
                    [4] => Value::Text(r.text()?),
                    _ => return None,
                })
            })?,
            children: self.list(Self::function)?,
            lines: self.list(Self::int)?,
            locals: self.list(|r| Some((r.text()?, r.bytes()?)))?,
            upvalues: self.list(Self::text)?,
        })
    }
}

fn read(file: &[u8]) -> Option<Function> {
    let mut reader = Reader(file.get(HEADER..)?);
    let function = reader.function()?;
    reader.0.is_empty().then_some(function)
}

impl Function {
    fn write(&self, out: &mut Vec<u8>) {
        fn int(out: &mut Vec<u8>, value: usize) {
            out.extend((value as u32).to_le_bytes());
        }
        fn text(out: &mut Vec<u8>, value: &[u8]) {
            int(out, value.len());
            out.extend(value);
        }
        text(out, &self.source);
        out.extend(self.head);
        int(out, self.code.len());
        out.extend(self.code.iter().flat_map(|word| word.to_le_bytes()));
        int(out, self.constants.len());
        for value in &self.constants {
            match value {
                Value::Nil => out.push(0),
                Value::Bool(value) => out.extend([1, *value]),
                Value::Number(value) => {
                    out.push(3);
                    out.extend(value);
                }
                Value::Text(value) => {
                    out.push(4);
                    text(out, value);
                }
            }
        }
        int(out, self.children.len());
        for child in &self.children {
            child.write(out);
        }
        // One line number per instruction; added instructions take the last one.
        let mut lines = self.lines.clone();
        if let Some(&last) = lines.last() {
            lines.resize(lines.len().max(self.code.len()), last);
        }
        int(out, lines.len());
        out.extend(lines.iter().flat_map(|line| line.to_le_bytes()));
        int(out, self.locals.len());
        for (name, range) in &self.locals {
            text(out, name);
            out.extend(range);
        }
        int(out, self.upvalues.len());
        for name in &self.upvalues {
            text(out, name);
        }
    }

    /// The function at `path`: a child, that child's child, and so on.
    fn at(&mut self, path: &[usize]) -> Option<&mut Self> {
        path.iter()
            .try_fold(self, |function, &index| function.children.get_mut(index))
    }
    fn parameters(&self) -> u8 {
        self.head[9]
    }
    fn registers(&mut self) -> &mut u8 {
        &mut self.head[11]
    }

    /// The number of a constant, added when the function lacks it. Operands reach only 256.
    fn constant(&mut self, value: Value) -> Option<u32> {
        let index = self.constants.iter().position(|v| *v == value);
        let index = index.unwrap_or_else(|| {
            self.constants.push(value);
            self.constants.len() - 1
        });
        (index < 256).then_some(index as u32)
    }
    fn name(&mut self, name: &[u8]) -> Option<u32> {
        self.constant(text_value(name))
    }
    /// Whether an operand is the constant `name`.
    fn names(&self, operand: u32, name: &[u8]) -> bool {
        operand >= CONSTANT
            && self.constants.get((operand - CONSTANT) as usize) == Some(&text_value(name))
    }

    /// `Ui.ProcessChatCommand("realm sc 5000")`, using registers `r` and `r + 1`.
    fn free_cash(&mut self, r: u32) -> Option<[u32; 4]> {
        Some([
            abx(GETGLOBAL, r, self.name(b"Ui")?),
            abc(GETTABLE, r, r, CONSTANT + self.name(b"ProcessChatCommand")?),
            abx(LOADK, r + 1, self.name(COMMAND)?),
            abc(CALL, r, 2, 1),
        ])
    }
}

fn text_value(name: &[u8]) -> Value {
    Value::Text([name, b"\0"].concat())
}

const MOVE: u32 = 0;
const LOADK: u32 = 1;
const GETGLOBAL: u32 = 5;
const GETTABLE: u32 = 6;
const SETTABLE: u32 = 9;
const SELF: u32 = 11;
const JMP: u32 = 22;
const EQ: u32 = 23;
const CALL: u32 = 28;
const RETURN: u32 = 30;
const CLOSURE: u32 = 36;
/// An operand from here on is a constant, below it a register.
const CONSTANT: u32 = 256;

fn abc(op: u32, a: u32, b: u32, c: u32) -> u32 {
    op | a << 6 | c << 14 | b << 23
}
fn abx(op: u32, a: u32, bx: u32) -> u32 {
    op | a << 6 | bx << 14
}
fn op(word: u32) -> u32 {
    word & 63
}
fn a(word: u32) -> u32 {
    word >> 6 & 255
}
fn b(word: u32) -> u32 {
    word >> 23
}
fn c(word: u32) -> u32 {
    word >> 14 & 511
}

/// Every edit, in the order `patch.py` makes them (new constants are numbered as they come).
fn fix(stock: &[u8]) -> Option<Vec<u8>> {
    let mut root = read(stock)?;
    // Two copies of the shop's screen handler, then the card window and what listens to them.
    for shop in [83, 175] {
        skip_card_pages(root.at(&[shop, 10])?)?;
    }
    skip_card_window(root.at(&[213, 0])?)?;
    for path in [[83, 173], [175, 173], [213, 36], [81, 15]] {
        block_card_events(root.at(&path)?)?;
    }
    keep_early_chat(root.at(&[41, 9])?)?;
    append(&mut root, read(REVIVAL)?)?;
    let mut out = stock.get(..HEADER)?.to_vec();
    root.write(&mut out);
    Some(out)
}

/// Add funds: free cash, then close the shop. Card pages: just close the shop.
fn skip_card_pages(f: &mut Function) -> Option<()> {
    if f.parameters() != 3 || *f.registers() < 6 {
        return None;
    }
    let end = f.code.len();
    let mut added = f.free_cash(3)?.to_vec();
    let close = end + added.len();
    let handler = f.name(b"MarketplaceHandler")?;
    added.extend([
        abx(GETGLOBAL, 3, handler),
        abc(
            SETTABLE,
            3,
            CONSTANT + f.name(b"isPrintScreenLocked")?,
            CONSTANT + f.constant(Value::Bool(0))?,
        ),
        abx(GETGLOBAL, 3, handler),
        abc(SELF, 3, 3, CONSTANT + f.name(b"Hide")?),
        abc(CALL, 3, 2, 1),
        abc(RETURN, 0, 1, 0),
    ]);
    for (event, to) in [
        (&b"OnFundWalletScreenOpen"[..], end),
        (b"OnAddCreditCardScreenOpen", close),
        (b"OnUpdateCreditCardScreenOpen", close),
    ] {
        let hits: Vec<usize> = (0..end)
            .filter(|&i| op(f.code[i]) == GETTABLE && f.names(c(f.code[i]), event))
            .collect();
        let [hit] = hits[..] else { return None };
        // The instruction before it loads the handler: jump away there instead.
        let at = hit.checked_sub(1)?;
        f.code[at] = abx(JMP, 0, (to - at - 1) as u32 + 131_071);
    }
    f.code.extend(added);
    Some(())
}

/// The separate card window never opens; asking for it gives free cash.
fn skip_card_window(f: &mut Function) -> Option<()> {
    if f.parameters() != 2 || *f.registers() < 4 {
        return None;
    }
    let cash = f.free_cash(2)?;
    f.code.get_mut(..4)?.copy_from_slice(&cash);
    *f.code.get_mut(4)? = abc(RETURN, 0, 1, 0);
    Some(())
}

/// Rename the event each card branch waits for, so it can never match.
fn block_card_events(f: &mut Function) -> Option<()> {
    const CARD_EVENTS: [&[u8]; 15] = [
        b"goToPayPal",
        b"goToSMS",
        b"addCreditCard",
        b"EditCard",
        b"previewSCWithExistingCard",
        b"buySCWithExistingCard",
        b"purchaseMembershipWithCard",
        b"purchaseMembershipPreviewWithCC",
        b"addFundsChinaEnv",
        b"SubmitNewCard",
        b"PreviewSCWithExistingCard",
        b"BuySCWithExistingCard",
        b"PreveiwMembershipWithCard", // the client's own spelling
        b"PurchaseMembershipWithCard",
        b"PayWithCreditCard",
    ];
    for i in 0..f.code.len() {
        let word = f.code[i];
        if op(word) != EQ {
            continue;
        }
        let mut sides = [b(word), c(word)];
        for side in &mut sides {
            if let Some(event) = CARD_EVENTS.iter().find(|event| f.names(*side, event)) {
                *side = CONSTANT + f.name(&[b"disabled:", *event].concat())?;
            }
        }
        f.code[i] = abc(EQ, a(word), sides[0], sides[1]);
    }
    Some(())
}

/// Messages that arrive before the chat window opens were queued without their text.
fn keep_early_chat(f: &mut Function) -> Option<()> {
    let word = *f.code.get(7)?;
    if op(word) != GETGLOBAL || !f.names(CONSTANT + (word >> 14), b"htmlSafe") {
        return None;
    }
    f.code[7] = abc(MOVE, a(word), 3, 0);
    Some(())
}

/// Run `chunk` once, after everything else in the file.
fn append(root: &mut Function, chunk: Function) -> Option<()> {
    let end = root.code.pop().filter(|&word| op(word) == RETURN)?;
    root.children.push(chunk);
    *root.registers() = (*root.registers()).max(2);
    let index = root.children.len() as u32 - 1;
    root.code
        .extend([abx(CLOSURE, 0, index), abc(CALL, 0, 1, 1), end]);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const FILE: &str = SCRIPTS.path;
    const BACKUP: &str = "UI/ScriptsBase.bin.original";

    fn scripts(client: &Path, original: bool) -> Result<bool> {
        whole_file(client, &SCRIPTS, original)
    }

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("client-fixes-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            for dir in ["UI", "locale", "out"] {
                fs::create_dir_all(path.join(dir)).unwrap();
            }
            Self(path)
        }
        fn read(&self, name: &str) -> Vec<u8> {
            fs::read(self.0.join(name)).unwrap()
        }
        fn write(&self, name: &str, bytes: &[u8]) {
            fs::write(self.0.join(name), bytes).unwrap();
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn function(parameters: u8, names: &[&[u8]], code: &[u32]) -> Function {
        let mut f = Function {
            code: code.to_vec(),
            lines: vec![9; code.len()],
            constants: names.iter().map(|name| text_value(name)).collect(),
            ..Default::default()
        };
        (f.head[9], f.head[11]) = (parameters, 6);
        f
    }

    #[test]
    fn bytecode_survives_a_round_trip_and_damage_is_refused() {
        let mut again = REVIVAL[..HEADER].to_vec();
        read(REVIVAL).unwrap().write(&mut again);
        assert!(again == REVIVAL);
        assert!(read(&REVIVAL[..REVIVAL.len() - 1]).is_none());
        assert!(read(&[REVIVAL, b"x"].concat()).is_none());
        assert!(fix(REVIVAL).is_none());
        let mut f = function(0, &[b"x"], &[abc(RETURN, 0, 1, 0)]);
        f.constants
            .extend([Value::Nil, Value::Bool(1), Value::Number([7; 8])]);
        f.code.push(f.code[0]);
        let mut file = vec![0; HEADER];
        f.write(&mut file);
        let f = read(&file).unwrap();
        assert_eq!(f.constants.len(), 4);
        assert_eq!(f.lines, [9, 9]);
    }

    /// An earlier version polled a file for commands; nothing of that is left.
    #[test]
    fn the_added_script_reads_no_files() {
        // `io` and `os` hold every function for files and programs; the last four load more code.
        for word in [
            "\u{3}\0\0\0io\0",
            "\u{3}\0\0\0os\0",
            "hub",
            "open\0",
            "remove\0",
            "loadfile\0",
            "dofile\0",
            "loadstring\0",
            "require\0",
        ] {
            assert!(
                !REVIVAL.windows(word.len()).any(|w| w == word.as_bytes()),
                "{word:?}"
            );
        }
    }

    /// 0.7.1 went out saying "Version 0.7.0": what the welcome window says must fit every version.
    #[test]
    fn the_welcome_text_names_no_version() {
        let script = include_str!("../../tools/client-fixes/revival.lua");
        let (_, text) = script.split_once("local LINE, NOTES, BODY = ").unwrap();
        let (text, _) = text.split_once("local welcome").unwrap();
        let parts: Vec<&str> = text.split('"').skip(1).step_by(2).collect();
        assert!(parts.len() >= 3);
        assert!(parts[0].len() <= 13, "the welcome window would shrink it");
        for part in parts {
            assert!(!part.contains(|c: char| c.is_ascii_digit()), "{part}");
            assert!(!part.to_lowercase().contains("version"), "{part}");
        }
        // The compiled copy, which is what the game gets, says the same.
        for text in [&b"Welcome!\0"[..], b"Free Realms Revival\0"] {
            assert!(REVIVAL.windows(text.len()).any(|w| w == text));
        }
        assert!(!REVIVAL.windows(8).any(|w| w == b"Version "));
    }

    #[test]
    fn card_pages_jump_to_the_added_code() {
        let events: [&[u8]; 3] = [
            b"OnFundWalletScreenOpen",
            b"OnAddCreditCardScreenOpen",
            b"OnUpdateCreditCardScreenOpen",
        ];
        let code: Vec<u32> = (0..3)
            .flat_map(|i| [abx(GETGLOBAL, 3, 9), abc(GETTABLE, 3, 3, CONSTANT + i)])
            .collect();
        let mut f = function(3, &events, &code);
        skip_card_pages(&mut f).unwrap();
        assert_eq!(f.code.len(), 6 + 10);
        let target = |at: usize| at + 1 + (f.code[at] >> 14) as usize - 131_071;
        assert_eq!([target(0), target(2), target(4)], [6, 10, 10]);
        assert!(f.constants.contains(&text_value(COMMAND)));
        assert!(skip_card_pages(&mut function(3, &events, &code[..4])).is_none());
        assert!(skip_card_pages(&mut function(2, &events, &code)).is_none());
    }

    #[test]
    fn card_events_can_never_match_again() {
        let mut f = function(
            1,
            &[b"goToSMS", b"close"],
            &[abc(EQ, 1, 0, CONSTANT), abc(EQ, 0, CONSTANT + 1, 2)],
        );
        block_card_events(&mut f).unwrap();
        assert!(f.names(c(f.code[0]), b"disabled:goToSMS"));
        assert_eq!((a(f.code[0]), b(f.code[0])), (1, 0));
        assert_eq!(f.code[1], abc(EQ, 0, CONSTANT + 1, 2));
    }

    #[test]
    fn an_unknown_or_missing_file_is_left_alone() {
        let folder = Folder::new("unknown");
        assert_eq!(scripts(&folder.0, false), Ok(false));
        assert_eq!(shop_text(&folder.0, false), Ok(false));
        folder.write(FILE, b"someone's own scripts");
        folder.write(BACKUP, b"not ours");
        for original in [false, true] {
            assert!(scripts(&folder.0, original).is_err());
        }
        let dat = "\u{feff}492669437\tucdt\tTheir own line\r\n";
        folder.write("locale/en_us_data.dat", dat.as_bytes());
        folder.write("locale/en_us_data.dir", b"492669437\t3\t29\td\r\n");
        let error = shop_text(&folder.0, false).unwrap_err();
        assert!(error.contains("not the known one"), "{error}");
        assert_eq!(shop_text(&folder.0, true), Ok(false));
        folder.write("LoadingScreen.xml", b"<LoadingScreens/>");
        assert!(whole_file(&folder.0, &LOADING_SCREENS, false).is_err());
        apply(&folder.0, Choice { original: false, ..Choice::ORIGINAL });
        assert_eq!(folder.read("LoadingScreen.xml"), b"<LoadingScreens/>");
        assert_eq!(folder.read(FILE), b"someone's own scripts");
        assert_eq!(folder.read(BACKUP), b"not ours");
        assert_eq!(folder.read("locale/en_us_data.dat"), dat.as_bytes());
        assert!(!folder.0.join(SHOP_BACKUP).exists());
    }

    #[test]
    fn the_loading_screens_sell_nothing() {
        let list = (LOADING_SCREENS.make)(b"").unwrap();
        assert_eq!(patch::sha256(&list).unwrap(), LOADING_SCREENS.fixed);
        let list = String::from_utf8(list).unwrap().to_lowercase();
        assert_eq!(list.matches("<loadingscreen id=").count(), 5);
        for advert in ["membershipupsell", "loadingscreen4", "tcg5", "vendor", "409128", "409132", "409146"] {
            assert!(!list.contains(advert), "{advert}");
        }
    }

    /// A movie of the given edit texts between two other tags, with all the optional fields.
    fn movie(texts: &[(u16, [u8; 4])]) -> Vec<u8> {
        let mut movie = vec![0x08, 0, 0, 24, 1, 0]; // one-bit rectangle, frame rate, frame count
        movie.extend([0x43, 0x02, 0xef, 0x66, 0x16]); // SetBackgroundColor, the same red
        for (index, (id, colour)) in texts.iter().enumerate() {
            let mut tag = id.to_le_bytes().to_vec();
            tag.extend([0x08, 0]);
            if index % 2 == 0 {
                tag.extend([5, 0, 7, 0, 0x40, 1]); // font 7, its height
            } else {
                tag.extend([4, 0x80, b'F', b'x', 0, 0x40, 1]); // a font class
            }
            tag.extend(colour);
            tag.extend(b"name\0");
            movie.extend((37u16 << 6 | 63).to_le_bytes());
            movie.extend((tag.len() as u32).to_le_bytes());
            movie.extend(tag);
        }
        movie.extend([0, 0]);
        movie
    }

    #[test]
    fn only_the_two_price_texts_turn_gold() {
        let mut found = movie(&[(1508, PRICE_RED), (1819, PRICE_RED), (1821, PRICE_RED)]);
        gold_prices(&mut found).unwrap();
        assert!(found == movie(&[(1508, PRICE_RED), (1819, PRICE_GOLD), (1821, PRICE_GOLD)]));
        for other in [
            movie(&[(1819, PRICE_RED)]),
            movie(&[(1819, PRICE_RED), (1822, PRICE_RED)]),
            movie(&[(1819, PRICE_RED), (1819, PRICE_RED), (1821, PRICE_RED)]),
            movie(&[(1819, PRICE_RED), (1821, [255; 4])]),
            found,
        ] {
            let mut same = other.clone();
            assert!(gold_prices(&mut same).is_none());
            assert!(same == other);
        }
        let whole = movie(&[(1819, PRICE_RED), (1821, PRICE_RED)]);
        for length in 0..whole.len() {
            assert!(gold_prices(&mut whole[..length].to_vec()).is_none(), "{length}");
        }
    }

    /// `marketplace.gfx` alone in a pack, as the client stores it.
    fn pack(body: &[u8]) -> Vec<u8> {
        let name = SHOP_MOVIE.as_bytes();
        let mut pack = Vec::new();
        let offset = 8 + 4 + name.len() as u32 + 12;
        for number in [0, 1, name.len() as u32] {
            pack.extend(number.to_be_bytes());
        }
        pack.extend(name);
        for number in [offset, body.len() as u32, 0] {
            pack.extend(number.to_be_bytes());
        }
        pack.extend(body);
        pack
    }

    #[test]
    fn unknown_shop_movies_are_left_alone() {
        let folder = Folder::new("movie");
        assert!(shop_prices(&folder.0, false).unwrap_err().contains("no marketplace"));
        let mut unknown = b"CFX\x09\0\0\0\0".to_vec();
        unknown.extend(miniz_oxide::deflate::compress_to_vec_zlib(
            &movie(&[(1819, PRICE_RED), (1821, PRICE_RED)]),
            6,
        ));
        folder.write("Assets_000.pack", &pack(&unknown));
        assert!(shop_prices(&folder.0, false).unwrap_err().contains("not a version"));
        assert!(!folder.0.join("custom").exists());
        assert_eq!(shop_prices(&folder.0, true), Ok(false));
        fs::create_dir(folder.0.join("custom")).unwrap();
        for theirs in [&unknown[..], b"not a movie"] {
            folder.write(SHOP_MOVIE_COPY, theirs);
            assert!(shop_prices(&folder.0, false).unwrap_err().contains("someone else"));
            assert_eq!(shop_prices(&folder.0, true), Ok(false));
            apply(&folder.0, Choice { original: false, ..Choice::ORIGINAL });
            apply(&folder.0, Choice::ORIGINAL);
            assert_eq!(folder.read(SHOP_MOVIE_COPY), theirs);
        }
    }

    /// By hand: `OSFR_TEST_CLIENT=<client> cargo test --lib -- --ignored real_packs`, and
    /// `OSFR_TEST_MOVIE=<marketplace.gfx>` to compare with a copy proven in the game.
    #[test]
    #[ignore = "needs a game client's packs"]
    fn the_shop_movie_comes_from_the_real_packs() {
        let client = PathBuf::from(std::env::var_os("OSFR_TEST_CLIENT").unwrap());
        let folder = Folder::new("packs");
        let stock = pack_entry(&client, SHOP_MOVIE).unwrap().unwrap();
        folder.write("Assets_000.pack", &pack(&stock));
        assert_eq!(shop_prices(&folder.0, false), Ok(true));
        let first = folder.read(SHOP_MOVIE_COPY);
        assert_eq!(shop_prices(&folder.0, false), Ok(false));
        assert_eq!(first[..MOVIE_HEADER], stock[..MOVIE_HEADER]);
        assert_eq!(shop_prices(&folder.0, true), Ok(true));
        assert!(!folder.0.join(SHOP_MOVIE_COPY).exists());
        assert_eq!(shop_prices(&folder.0, true), Ok(false));
        assert_eq!(shop_prices(&folder.0, false), Ok(true));
        assert!(folder.read(SHOP_MOVIE_COPY) == first);
        if let Some(proven) = std::env::var_os("OSFR_TEST_MOVIE") {
            let proven = fs::read(proven).unwrap();
            assert!(inflate(&proven).unwrap() == inflate(&first).unwrap());
            assert_eq!(proven[..MOVIE_HEADER], first[..MOVIE_HEADER]);
            folder.write(SHOP_MOVIE_COPY, &proven);
            assert_eq!(shop_prices(&folder.0, false), Ok(false));
        }
    }

    #[test]
    fn a_hard_linked_file_is_refused_and_a_stale_temporary_file_is_not_in_the_way() {
        let folder = Folder::new("links");
        folder.write("UI/other", b"kept");
        fs::hard_link(folder.0.join("UI/other"), folder.0.join(FILE)).unwrap();
        assert!(
            scripts(&folder.0, false)
                .unwrap_err()
                .contains("hard-linked")
        );
        let root = folder.0.canonicalize().unwrap();
        // Of an older launcher, of an interrupted one, and of one that is writing at this moment.
        let left = ["UI/new.revival-tmp", "UI/new.7.revival-tmp", "UI/new.8.revival-tmp"];
        for (name, minutes) in left.into_iter().zip([60, 60, 0]) {
            folder.write(name, b"half");
            let at = std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60);
            fs::File::options().write(true).open(folder.0.join(name)).unwrap().set_modified(at).unwrap();
        }
        write(&root, "UI/new", b"whole").unwrap();
        assert_eq!(folder.read("UI/new"), b"whole");
        assert_eq!(left.map(|name| folder.0.join(name).exists()), [false, false, true]);
    }

    /// The installed game's files, copied at test time. Skipped on a PC without the game.
    /// `OSFR_TEST_CLIENT` names another client folder.
    #[test]
    fn the_real_files_match_the_python_tool_and_can_be_put_back() {
        let client = std::env::var_os("OSFR_TEST_CLIENT")
            .map(PathBuf::from)
            .or_else(|| {
                let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
                Some(local.join("FreeRealmsExpanded/client"))
            });
        let Some(client) = client.filter(|client| client.join(FILE).is_file()) else {
            eprintln!("skipped: no game installed");
            return;
        };
        let folder = Folder::new("real");
        let (dat, dir) = ("locale/en_us_data.dat", "locale/en_us_data.dir");
        let (screens, kept) = ("LoadingScreen.xml", "LoadingScreen.xml.original");
        for name in [FILE, BACKUP, screens, kept, dat, dir, SHOP_BACKUP] {
            if client.join(name).is_file() {
                fs::copy(client.join(name), folder.0.join(name)).unwrap();
            }
        }
        // Whatever state the install is in, start from the original.
        if let Err(error) = scripts(&folder.0, true).and(shop_text(&folder.0, true)) {
            eprintln!("skipped: the installed game is one the fixes leave alone: {error}");
            return;
        }
        // Our list without its backup (put there by hand) cannot be undone; the rest still counts.
        let has_screens = whole_file(&folder.0, &LOADING_SCREENS, true).is_ok();
        if !has_screens {
            eprintln!("loading screens not compared: no original of them here");
        }
        let stock = [FILE, dat, dir, screens].map(|name| folder.read(name));
        assert_eq!(patch::sha256(&stock[0]).unwrap(), SCRIPTS.original);
        folder.write("out/stock.bin", &stock[0]);

        let tool = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tools/client-fixes/patch.py"
        );
        let python = std::process::Command::new("python")
            .args(["-c", "import hashlib"])
            .output()
            .is_ok_and(|run| run.status.success());
        if python {
            for (what, from, to) in [
                ("build", "out/stock.bin", "out/python.bin"),
                ("text", "locale", "out"),
            ] {
                let run = std::process::Command::new("python")
                    .args(["-B", tool, what])
                    .args([folder.0.join(from), folder.0.join(to)])
                    .output()
                    .unwrap();
                assert!(
                    run.status.success(),
                    "{}",
                    String::from_utf8_lossy(&run.stderr)
                );
            }
        } else {
            eprintln!("no python: compared with the pinned SHA-256 only");
        }

        for _ in 0..2 {
            assert_eq!(scripts(&folder.0, false), Ok(true));
            assert_eq!(shop_text(&folder.0, false), Ok(true));
            assert_eq!(whole_file(&folder.0, &LOADING_SCREENS, false), Ok(has_screens));
            assert_eq!(whole_file(&folder.0, &LOADING_SCREENS, false), Ok(false));
            assert!(!has_screens || folder.read(kept) == stock[3]);
            let list = String::from_utf8(folder.read(screens)).unwrap().to_lowercase();
            assert!(list.contains("loadscreen_seaside.swf"));
            assert!(!list.contains("membershipupsell") && !list.contains("loadingscreen4"));
            assert_eq!(scripts(&folder.0, false), Ok(false));
            assert_eq!(shop_text(&folder.0, false), Ok(false));
            if python {
                assert!(folder.read(FILE) == folder.read("out/python.bin"));
                assert!(folder.read(dat) == folder.read("out/en_us_data.dat"));
                assert!(folder.read(dir) == folder.read("out/en_us_data.dir"));
            }
            apply(&folder.0, Choice::ORIGINAL);
            for (name, stock) in [FILE, dat, dir, screens].iter().zip(&stock) {
                assert!(&folder.read(name) == stock, "{name}");
            }
        }
        // A repair puts the original back while our backup is there; the next launch fixes it again.
        apply(&folder.0, Choice { original: false, ..Choice::ORIGINAL });
        folder.write(FILE, &stock[0]);
        assert_eq!(scripts(&folder.0, false), Ok(true));
        assert_eq!(patch::sha256(&folder.read(FILE)).unwrap(), SCRIPTS.fixed);
        // Without its backup a fixed file still plays, but cannot be put back.
        fs::remove_file(folder.0.join(BACKUP)).unwrap();
        assert_eq!(scripts(&folder.0, false), Ok(false));
        assert!(scripts(&folder.0, true).is_err());
        assert_eq!(patch::sha256(&folder.read(FILE)).unwrap(), SCRIPTS.fixed);

        // An earlier version of the fixes, when that is what this PC has.
        let installed = fs::read(client.join(FILE)).unwrap();
        if SCRIPTS.previous.contains(&patch::sha256(&installed).unwrap().as_str()) {
            folder.write(FILE, &installed);
            assert!(scripts(&folder.0, false).is_err());
            folder.write(BACKUP, &stock[0]);
            assert_eq!(scripts(&folder.0, false), Ok(true));
            assert_eq!(patch::sha256(&folder.read(FILE)).unwrap(), SCRIPTS.fixed);
        }
    }
}
