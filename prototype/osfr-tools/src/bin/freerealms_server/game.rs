//! The few files the server needs from its owner's own copy of the game, which we may not ship.
//! They come straight from the game folder, or from the one file that `export-game` makes of them
//! on the home PC, for a rented server that has no game.
//!
//! That file is a mark, then a zlib stream: the login key, then each file of `names` in that order
//! as a length (u32, little endian, one too high; 0 is "not there") and its bytes. Files of the first
//! version end before the card scripts. It holds no names, so it cannot say where anything goes. It
//! may come from anywhere: it is read within a size limit, and nothing is installed before the key's
//! hash and the tables have been checked.
use super::Arguments;
use super::api::hex;
use super::files::{LOCALE, LOGIN_KEY_SHA256, LOOK_TABLES, TABLES, World, find_login_key, swap_in};
use super::setup::{find_game, is_game};
use super::system::write_private;
use miniz_oxide::deflate::compress_to_vec_zlib;
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use osfr_tools::{card_rules::script, identity::Resources};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MARK: &[u8] = b"free-realms-game-files 2\n";
const FIRST_MARK: &[u8] = b"free-realms-game-files 1\n";
/// A 2014 game has 7.5 MB of these.
const LIMIT: usize = 64 * 1024 * 1024;
const UNPREPARED: &str = "This game was not prepared by the launcher, so new characters may pick a few unfinished looks.";

pub struct GameFiles {
    key: [u8; 16],
    /// Beside `names`; only the look tables and the card scripts may be missing.
    files: Vec<Option<Vec<u8>>>,
    pub note: Option<&'static str>,
}

/// Every file, below the game folder and below the server's `client` folder. The order is part of
/// the export format: a change needs a new `MARK`.
fn names() -> impl Iterator<Item = String> {
    TABLES.iter().chain(&LOOK_TABLES).map(|table| format!("Resources/{table}")).chain([format!("locale/{LOCALE}")])
        .chain(script::FILES.iter().map(|file| format!("{}/{file}", script::FOLDER)))
}

/// Without the card scripts players cannot play cards against each other, and all else works.
const FIRST_SCRIPT: usize = TABLES.len() + LOOK_TABLES.len() + 1;

fn look(at: usize) -> bool {
    (TABLES.len()..TABLES.len() + LOOK_TABLES.len()).contains(&at)
}

fn optional(at: usize) -> bool {
    look(at) || at >= FIRST_SCRIPT
}

impl GameFiles {
    /// From a game folder, or from a file that `export-game` made.
    pub fn read(from: &Path) -> Result<Self, String> {
        if from.is_file() { Self::unpack(&read_bounded(from)?, LOGIN_KEY_SHA256) } else { Self::from_folder(from) }
    }

    fn from_folder(game: &Path) -> Result<Self, String> {
        let exe = fs::read(game.join("FreeRealms.exe"))
            .map_err(|_| format!("{} is not a Free Realms folder: it has no FreeRealms.exe.", game.display()))?;
        let key = find_login_key(&exe, LOGIN_KEY_SHA256)
            .ok_or("This FreeRealms.exe does not hold the login key. Choose the folder the launcher installed.")?;
        // A game the launcher has not prepared for hosting holds other versions of the look tables.
        let prepared = Resources::load(&game.join("Resources")).is_ok();
        let mut files = Vec::new();
        for (at, name) in names().enumerate() {
            match fs::read(game.join(&name)) {
                Ok(_) if look(at) && !prepared => files.push(None),
                Ok(bytes) => files.push(Some(bytes)),
                Err(_) if optional(at) => files.push(None),
                Err(_) => return Err(format!("The game folder has no {name}. Repair the game in the launcher, then try again.")),
            }
        }
        Ok(Self { key, files, note: (!prepared).then_some(UNPREPARED) })
    }

    fn pack(&self) -> Vec<u8> {
        let mut plain = self.key.to_vec();
        for file in &self.files {
            let bytes = file.as_deref().unwrap_or_default();
            // `read` and `unpack` keep every file far below 4 GB.
            let length = file.as_ref().map_or(0, |bytes| bytes.len() as u32 + 1);
            plain.extend(length.to_le_bytes());
            plain.extend(bytes);
        }
        [MARK, &compress_to_vec_zlib(&plain, 6)].concat()
    }

    fn unpack(bytes: &[u8], key_sha256: &str) -> Result<Self, String> {
        let damaged = || "This file of game data is damaged. Copy it to the server again.".to_owned();
        let first = bytes.strip_prefix(FIRST_MARK);
        let packed = first.or(bytes.strip_prefix(MARK)).ok_or(
            "This is not a file made by: freerealms-server export-game (or it was made by a version that does not fit this one).",
        )?;
        let plain = decompress_to_vec_zlib_with_limit(packed, LIMIT).map_err(|_| damaged())?;
        let (key, mut left) = plain.split_first_chunk::<16>().ok_or_else(damaged)?;
        if hex(&Sha256::digest(key)) != key_sha256 {
            return Err("This file does not hold the game's login key. Make it again with: freerealms-server export-game".into());
        }
        let mut files = Vec::new();
        let count = if first.is_some() { FIRST_SCRIPT } else { names().count() };
        for at in 0..count {
            let (length, rest) = left.split_first_chunk::<4>().ok_or_else(damaged)?;
            left = rest;
            files.push(match u32::from_le_bytes(*length).checked_sub(1) {
                None if optional(at) => None,
                None => return Err(damaged()),
                Some(length) => {
                    let (file, rest) = left.split_at_checked(length as usize).ok_or_else(damaged)?;
                    left = rest;
                    Some(file.to_vec())
                }
            });
        }
        if !left.is_empty() {
            return Err(damaged());
        }
        Ok(Self { key: *key, files, note: None })
    }

    /// Put them in the data folder, replacing the ones that are there only when the new ones work.
    pub fn install(&self, world: &World) -> Result<(), String> {
        let fresh = world.data.join("client.new");
        let _ = fs::remove_dir_all(&fresh);
        for (name, bytes) in names().zip(&self.files) {
            let Some(bytes) = bytes else { continue };
            let path = fresh.join(name);
            path.parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| osfr_tools::character_store::replace_bytes(&path, bytes))
                .map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
        }
        if let Err(error) = Resources::load(&fresh.join("Resources")) {
            let _ = fs::remove_dir_all(&fresh);
            return Err(format!("The game's character tables cannot be used: {error}"));
        }
        swap_in(&fresh, &world.data.join("client"), false)?;
        write_private(&world.login_key(), &self.key)
    }
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    if bytes.len() > LIMIT { Err(format!("{} is far too large.", path.display())) } else { Ok(bytes) }
}

/// `export-game [FILE] [--game DIR]`: on the home PC.
pub fn export(args: &Arguments) -> Result<u8, String> {
    let game = match args.get("--game") {
        Some(dir) if !is_game(Path::new(dir)) => return Err(format!("{dir} has no FreeRealms.exe and locale folder.")),
        Some(dir) => PathBuf::from(dir),
        None => find_game(&mut None)?.ok_or("The launcher's game was not found. Add: --game DIR (the folder with FreeRealms.exe)")?,
    };
    let game = GameFiles::from_folder(&game)?;
    let to = PathBuf::from(args.words.first().map_or("game-files.frgame", String::as_str));
    let to = std::path::absolute(&to).map_err(|error| format!("{}: {error}", to.display()))?;
    File::create_new(&to).and_then(|mut file| file.write_all(&game.pack())).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{} is already there. Delete it first, or choose another name.", to.display()),
        _ => format!("Cannot write {}: {error}", to.display()),
    })?;
    println!("Made {}", to.display());
    if let Some(note) = game.note {
        println!("Note: {note}");
    }
    println!("Copy it to your server, and there run: freerealms-server setup --game FILE");
    println!("It holds parts of your own copy of the game. Use it for your own server only, and do not pass it on.");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (GameFiles, String) {
        let key = [7; 16];
        let files = names().enumerate().map(|(at, name)| (!optional(at)).then(|| name.into_bytes())).collect();
        (GameFiles { key, files, note: None }, hex(&Sha256::digest(key)))
    }

    #[test]
    fn an_export_reads_back_and_a_damaged_one_is_refused() {
        let (game, pin) = sample();
        let packed = game.pack();
        let back = GameFiles::unpack(&packed, &pin).unwrap();
        assert_eq!((back.key, &back.files), (game.key, &game.files));
        let mut before = sample().0;
        before.files.truncate(FIRST_SCRIPT);
        let old = [FIRST_MARK, &before.pack()[MARK.len()..]].concat();
        assert_eq!(GameFiles::unpack(&old, &pin).unwrap().files, before.files, "made before the card scripts");
        assert!(GameFiles::unpack(&packed, LOGIN_KEY_SHA256).is_err(), "another key");
        for end in 0..packed.len() {
            assert!(GameFiles::unpack(&packed[..end], &pin).is_err(), "cut at {end}");
        }
        for at in 0..packed.len() {
            let mut changed = packed.clone();
            changed[at] ^= 0x55;
            // Only that it never panics: some header bits of zlib mean nothing.
            let _ = GameFiles::unpack(&changed, &pin);
        }
    }

    #[test]
    fn lying_lengths_missing_files_and_bombs_are_refused() {
        let (game, pin) = sample();
        let wrap = |plain: &[u8]| [MARK, &compress_to_vec_zlib(plain, 6)].concat();
        let key = game.key.to_vec();
        for tail in [&[0u8; 4][..], &[0xFF; 4], &[0xFF; 80], &[2, 0, 0, 0, b'x']] {
            assert!(GameFiles::unpack(&wrap(&[&key, tail].concat()), &pin).is_err(), "{tail:?}");
        }
        let mut more = GameFiles::unpack(&game.pack(), &pin).unwrap();
        more.files.push(Some(b"extra".to_vec()));
        assert!(GameFiles::unpack(&more.pack(), &pin).is_err(), "something after the last file");
        assert!(GameFiles::unpack(&wrap(&vec![0; LIMIT + 1]), &pin).is_err(), "too large when unpacked");
        assert!(GameFiles::unpack(b"PK\x03\x04", &pin).is_err());
    }

    #[test]
    fn bad_tables_leave_the_old_ones_in_place() {
        let world = World { data: std::env::temp_dir().join(format!("freerealms-game-{}", std::process::id())) };
        let _ = fs::remove_dir_all(&world.data);
        world.make_private().unwrap();
        fs::create_dir_all(world.resources()).unwrap();
        fs::write(world.resources().join("Models.txt"), "old").unwrap();
        assert!(sample().0.install(&world).unwrap_err().contains("tables"));
        assert_eq!(fs::read(world.resources().join("Models.txt")).unwrap(), b"old");
        assert!(!world.login_key().exists() && !world.data.join("client.new").exists());
        fs::remove_dir_all(&world.data).unwrap();
    }
}
