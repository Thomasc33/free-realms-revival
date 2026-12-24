//! The player's own cloud folder (iCloud Drive, Google Drive, OneDrive, Dropbox ...): one sealed
//! file for each revision, never written twice. Two devices that save at once leave two files, a
//! cloud's "conflicted copy" is the same file again, and a half downloaded one does not open.
//!
//! ```text
//! "FRSEAL1\0"  salt (16)  nonce (24)  XChaCha20-Poly1305 of the snapshot
//! ```
//! The key is Argon2id of the sync code, which the app makes ([`new_sync_code`]) and the player
//! types once on each device. The cloud provider sees sizes and times only.
use crate::{Error, Header, Id, Result, Snapshot, Transport, random, snapshot::MAX_BYTES};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::{Aead, Payload}};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"FRSEAL1\0";
const HEAD: usize = 8 + 16 + 24;
const ENDING: &str = ".frworld";
const MAX_FILE: usize = 2 * MAX_BYTES;
const MAX_FILES: usize = 500;
/// Each salt costs one key derivation; a real folder has one, or two if two devices began at once.
const MAX_SALTS: usize = 8;
/// Older revisions that stay in the folder beside the newest.
const KEEP: usize = 5;

/// The files of one folder. Phones give no paths to a cloud folder, so the apps bring their own.
pub trait Files {
    /// The names of all files in the folder itself.
    fn list(&mut self) -> io::Result<Vec<String>>;
    /// At most `most` bytes; a longer file is an error.
    fn read(&mut self, name: &str, most: usize) -> io::Result<Vec<u8>>;
    /// The whole file or nothing under this name.
    fn write(&mut self, name: &str, bytes: &[u8]) -> io::Result<()>;
    fn remove(&mut self, name: &str) -> io::Result<()>;
}

/// An ordinary folder, as the desktop cloud programs keep it.
pub struct Local(pub PathBuf);

impl Files for Local {
    fn list(&mut self) -> io::Result<Vec<String>> {
        let names = fs::read_dir(&self.0)?.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
        Ok(names.filter_map(|entry| entry.file_name().into_string().ok()).collect())
    }

    fn read(&mut self, name: &str, most: usize) -> io::Result<Vec<u8>> {
        let (path, mut bytes) = (self.0.join(name), Vec::new());
        // Opening a pipe would wait for ever.
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        File::open(path)?.take(most as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > most { Err(io::ErrorKind::FileTooLarge.into()) } else { Ok(bytes) }
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let fresh = self.0.join(format!("{name}.part"));
        let mut file = File::create(&fresh)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(fresh, self.0.join(name))
    }

    fn remove(&mut self, name: &str) -> io::Result<()> {
        fs::remove_file(self.0.join(name))
    }
}

/// A new sync code: 100 random bits as four groups, without letters that look alike.
pub fn new_sync_code() -> Result<Zeroizing<String>> {
    const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let random: Zeroizing<[u8; 20]> = Zeroizing::new(random()?);
    let mut code = Zeroizing::new(String::new());
    for (at, byte) in random.iter().enumerate() {
        if at > 0 && at % 5 == 0 {
            code.push('-');
        }
        code.push(LETTERS[usize::from(byte % 32)] as char);
    }
    Ok(code)
}

/// The code as typed: case, spaces and dashes do not matter, nor O for 0 and I or L for 1.
fn normal(code: &str) -> Zeroizing<String> {
    let mut plain = Zeroizing::new(String::with_capacity(code.len()));
    for c in code.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        plain.push(match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        });
    }
    plain
}

struct Found {
    name: String,
    world: Snapshot,
}

pub struct CloudFolder<F> {
    files: F,
    code: Zeroizing<String>,
    keys: BTreeMap<[u8; 16], Zeroizing<[u8; 32]>>,
    /// The salt of a file that opened: new files use it too.
    salt: Option<[u8; 16]>,
    unreadable: usize,
}

impl<F: Files> CloudFolder<F> {
    /// `code` must be 16 characters or more; [`new_sync_code`] makes one.
    pub fn new(files: F, code: &str) -> Result<Self> {
        let code = normal(code);
        if code.chars().count() < 16 {
            return Err(Error::WrongKey);
        }
        Ok(Self { files, code, keys: BTreeMap::new(), salt: None, unreadable: 0 })
    }

    /// Files that did not open at the last look and may be newer than everything that did: still
    /// downloading, damaged, or sealed with another code. The screen should say so.
    pub fn unreadable(&self) -> usize {
        self.unreadable
    }

    fn cipher(&mut self, salt: [u8; 16]) -> Result<XChaCha20Poly1305> {
        if !self.keys.contains_key(&salt) {
            if self.keys.len() >= MAX_SALTS {
                return Err(Error::WrongKey);
            }
            // RFC 9106, second recommended option, in one lane.
            let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| Error::WrongKey)?;
            let mut key = Zeroizing::new([0; 32]);
            Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                .hash_password_into(self.code.as_bytes(), &salt, key.as_mut())
                .map_err(|_| Error::WrongKey)?;
            self.keys.insert(salt, key);
        }
        XChaCha20Poly1305::new_from_slice(self.keys[&salt].as_ref()).map_err(|_| Error::WrongKey)
    }

    fn seal(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        let salt = match self.salt {
            Some(salt) => salt,
            None => random()?,
        };
        self.salt = Some(salt);
        let nonce: [u8; 24] = random()?;
        let mut out = MAGIC.to_vec();
        out.extend(salt);
        out.extend(nonce);
        let sealed = self
            .cipher(salt)?
            .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: &out })
            .map_err(|_| Error::Damaged("it is too large"))?;
        out.extend(sealed);
        Ok(out)
    }

    fn open(&mut self, bytes: &[u8]) -> Result<Snapshot> {
        let (head, sealed) = bytes.split_at_checked(HEAD).ok_or(Error::Damaged("cut short"))?;
        if !head.starts_with(MAGIC) {
            return Err(Error::Damaged("not a saved world"));
        }
        let (mut salt, mut nonce) = ([0; 16], [0; 24]);
        salt.copy_from_slice(&head[8..24]);
        nonce.copy_from_slice(&head[24..]);
        let plain = self
            .cipher(salt)?
            .decrypt(&XNonce::from(nonce), Payload { msg: sealed, aad: head })
            .map_err(|_| Error::WrongKey)?;
        self.salt = Some(salt);
        Snapshot::decode(&plain)
    }

    /// Every world in the folder that opens, once each.
    fn look(&mut self) -> Result<Vec<Found>> {
        let mut names = self.files.list()?;
        names.retain(|name| name.to_ascii_lowercase().ends_with(ENDING));
        names.sort();
        // Those past the limit were not looked at: they count as unreadable.
        let mut closed = names.split_off(names.len().min(MAX_FILES));
        let mut found: Vec<Found> = Vec::new();
        for name in names {
            let opened = self.files.read(&name, MAX_FILE).map_err(Error::from).and_then(|bytes| self.open(&bytes));
            match opened {
                Ok(world) if found.iter().any(|known| known.world.header.revision == world.header.revision) => {}
                Ok(world) => found.push(Found { name, world }),
                // It opened, so it is ours, and newer than this app: passing it over would fork the world.
                Err(error @ Error::NewerFormat(_)) => return Err(error),
                Err(_) => closed.push(name),
            }
        }
        if found.is_empty() && !closed.is_empty() {
            return Err(Error::WrongKey);
        }
        // A broken copy of a revision we have, or of one that was replaced, is no loss.
        closed.retain(|name| {
            let revision = name.split('.').next().and_then(|id| id.get(..32)).and_then(|id| id.parse::<Id>().ok());
            !revision.is_some_and(|id| {
                found.iter().any(|known| known.world.header.revision == id || known.world.header.ancestors.contains(&id))
            })
        });
        self.unreadable = closed.len();
        Ok(found)
    }
}

impl<F: Files> Transport for CloudFolder<F> {
    fn heads(&mut self) -> Result<Vec<Header>> {
        let all: Vec<Header> = self.look()?.into_iter().map(|found| found.world.header).collect();
        let newest = |header: &&Header| !all.iter().any(|other| other.replaces(header));
        Ok(all.iter().filter(newest).cloned().collect())
    }

    fn fetch(&mut self, revision: &Id) -> Result<Snapshot> {
        let found = self.look()?.into_iter().find(|found| found.world.header.revision == *revision);
        found.map(|found| found.world).ok_or(Error::Changed)
    }

    /// Adds a file. Whatever is not among the ancestors stays beside it as another head.
    fn store(&mut self, world: &Snapshot) -> Result<()> {
        let mut older = self.look()?;
        let sealed = self.seal(&world.encode()?)?;
        self.files.write(&format!("{}{ENDING}", world.header.revision), &sealed)?;
        older.retain(|found| world.header.replaces(&found.world.header));
        older.sort_by_key(|found| std::cmp::Reverse(found.world.header.saved_at));
        for found in older.iter().skip(KEEP) {
            // Tidying only; the next save tries again.
            let _ = self.files.remove(&found.name);
        }
        Ok(())
    }
}
