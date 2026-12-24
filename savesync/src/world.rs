//! One device's solo world: the `server/` folder the launcher (or the phone app) runs its local
//! server from. Only `state/` is ever read or replaced; `keys/` is not looked at.
//!
//! ```text
//! state/               the world; savesync.json in it says which revision it is
//! state.incoming/      an import being written     (dropped after a crash)
//! state.ready/         an import, whole and checked (finished after a crash, see `recover`)
//! state.replaced/      the world it replaces, on its way to:
//! state-backups/<time>-<revision>/
//! ```
use crate::{
    Error, Header, Id, Result, Snapshot, Version,
    accounts::{self, Accounts, device_keys},
    hex, now, random, sha256, shown,
    snapshot::{Entry, FORMAT, Kind, LINEAGE, MAX_BYTES, is_json, kind},
    stats::Curves,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

const MAX_LINEAGE: u64 = 1 << 20;

/// This device, as other devices see it and as its own server knows it.
#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    /// The release of the server on this device.
    pub server: Version,
    /// The PUBLIC half of this device's own login key for its local server.
    pub login_key: [u8; 32],
}

/// The app's last word on a staged `state/` folder, with the server's own loaders.
pub type Check = Box<dyn Fn(&Path) -> std::result::Result<(), String> + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replace {
    /// Only when the other world holds everything this one does.
    IfNewer,
    /// The player chose the other world.
    Chosen,
}

#[derive(Debug)]
pub struct Imported {
    /// The player's account in the world, for the launcher's `enrolled` marker.
    pub account: u64,
    /// Where the world that was here is now.
    pub backup: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub name: String,
    pub header: Header,
}

pub struct World {
    root: PathBuf,
    device: Device,
    check: Option<Check>,
}

#[derive(Serialize, Deserialize)]
struct Lineage {
    format: u32,
    tip: Header,
    /// Play time counted since `tip`.
    #[serde(default)]
    since: u64,
}

type Files = BTreeMap<String, Vec<u8>>;

impl World {
    /// Call this before the local server starts: it finishes an import that was cut off.
    /// `root` is the folder that holds `state/`; it may be new.
    pub fn open(root: &Path, mut device: Device, check: Option<Check>) -> Result<Self> {
        device.name = shown(&device.name, 40);
        if device.name.is_empty() {
            device.name = "My device".into();
        }
        fs::create_dir_all(root)?;
        let world = Self { root: root.into(), device, check };
        world.guard()?;
        Ok(world)
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn backups_dir(&self) -> PathBuf {
        self.root.join("state-backups")
    }

    /// One operation at a time, on a whole world.
    fn guard(&self) -> Result<File> {
        if self.root.join("server.conf").exists() {
            return Err(Error::HostedServer);
        }
        let lock = File::options().write(true).create(true).truncate(false).open(self.root.join("savesync.lock"))?;
        lock.lock()?;
        self.recover()?;
        Ok(lock)
    }

    fn recover(&self) -> Result<()> {
        let [incoming, ready, replaced] = ["incoming", "ready", "replaced"].map(|name| self.root.join(format!("state.{name}")));
        let state = self.state();
        remove(&incoming)?;
        if ready.exists() {
            if replaced.exists() && state.exists() {
                // The old world had already moved aside, so something made this one since.
                self.to_backups(&state)?;
            }
            if state.exists() {
                remove(&ready)?;
            } else {
                rename(&ready, &state)?;
            }
        } else if replaced.exists() && !state.exists() {
            rename(&replaced, &state)?;
        }
        if replaced.exists() {
            self.to_backups(&replaced)?;
        }
        Ok(())
    }

    /// The gateway holds these two while it runs (`save_leases` in osfr-gateway).
    fn stopped(&self) -> Result<Vec<File>> {
        let mut held = Vec::new();
        for name in ["character.json.gateway.lock", "characters/.osfr-gateway.lock"] {
            match File::options().read(true).write(true).open(self.state().join(name)) {
                Ok(file) => {
                    match file.try_lock() {
                        Ok(()) => held.push(file),
                        Err(TryLockError::WouldBlock) => return Err(Error::Running),
                        Err(TryLockError::Error(error)) => return Err(error.into()),
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(held)
    }

    /// The world as it is now, or `None` before the first character. If it was played since the
    /// last time, this makes the next revision.
    pub fn snapshot(&self) -> Result<Option<Snapshot>> {
        let _guard = self.guard()?;
        self.current()
    }

    fn current(&self) -> Result<Option<Snapshot>> {
        self.revise(0)
    }

    /// `first` is the play time of a world that has no revision yet.
    fn revise(&self, first: u64) -> Result<Option<Snapshot>> {
        let _stopped = self.stopped()?;
        let state = self.state();
        if !state.join(accounts::FILE).exists() {
            return Ok(None);
        }
        let (files, last_played) = read_world(&state)?;
        let accounts = Accounts::read(&files[accounts::FILE])?;
        if !accounts.has_characters() {
            return Ok(None);
        }
        let entries = entries(&files);
        let before = lineage(&state)?;
        if let Some(before) = &before
            && before.tip.files == entries
        {
            return Ok(Some(Snapshot { header: before.tip.clone(), files: files.into_values().collect() }));
        }
        let curves = Curves::load(&self.root.join("content"));
        let characters = accounts
            .characters()
            .iter()
            .map(|(guid, name)| curves.character(name, files.get(&format!("characters/{guid}.json")).map(Vec::as_slice)))
            .collect();
        let (world, ancestors, played_seconds) = match before {
            Some(Lineage { tip, since, .. }) => {
                let ancestors = [tip.revision].into_iter().chain(tip.ancestors).collect();
                (tip.world, ancestors, tip.played_seconds.saturating_add(since))
            }
            None => (Id(random()?), Vec::new(), first),
        };
        let header = Header {
            world,
            revision: Id::default(),
            ancestors,
            device: self.device.name.clone(),
            server: self.device.server,
            saved_at: now(),
            last_played,
            played_seconds,
            characters,
            files: entries,
        }
        .seal()?;
        header.check()?;
        self.set_tip(&header)?;
        Ok(Some(Snapshot { header, files: files.into_values().collect() }))
    }

    fn set_tip(&self, tip: &Header) -> Result<()> {
        write_lineage(&self.state(), &Lineage { format: FORMAT, tip: tip.clone(), since: 0 })
    }

    /// Call after each session with the time the game ran.
    pub fn add_play_time(&self, seconds: u64) -> Result<()> {
        let _guard = self.guard()?;
        match lineage(&self.state())? {
            Some(mut known) => {
                known.since = known.since.saturating_add(seconds);
                write_lineage(&self.state(), &known)
            }
            None => self.revise(seconds).map(drop),
        }
    }

    /// Put `theirs` in place of this world, which moves to the backups.
    pub fn import(&self, theirs: &Snapshot, how: Replace) -> Result<Imported> {
        let _guard = self.guard()?;
        self.accepts(&theirs.header)?;
        let mine = match self.current() {
            Ok(mine) => mine,
            // The player chose the other world: a broken one here must not be in the way.
            Err(error) if how == Replace::IfNewer || matches!(error, Error::Running) => return Err(error),
            Err(_) => None,
        };
        let mut tip = theirs.header.clone();
        if let Some(mine) = &mine {
            if tip.revision == mine.header.revision {
                let account = Accounts::read(&fs::read(self.state().join(accounts::FILE))?)?.owner;
                return Ok(Imported { account, backup: None });
            }
            if !tip.replaces(&mine.header) {
                if how == Replace::IfNewer {
                    return Err(Error::NeedsChoice);
                }
                tip = settle(&theirs.header, &[&mine.header])?;
            }
            if tip.files == mine.header.files {
                // The same world after a choice made elsewhere: only its history is new.
                self.set_tip(&tip)?;
                let account = Accounts::read(&fs::read(self.state().join(accounts::FILE))?)?.owner;
                return Ok(Imported { account, backup: None });
            }
        }
        self.install(theirs, tip)
    }

    /// A newer server may keep things an older one would refuse or drop.
    pub(crate) fn accepts(&self, theirs: &Header) -> Result<()> {
        if theirs.server > self.device.server {
            return Err(Error::NewerServer { theirs: theirs.server, mine: self.device.server });
        }
        Ok(())
    }

    /// The player chose this device's world over `theirs`: keep a copy of each of those in the
    /// backups, and make a revision that replaces them, so that no device asks again.
    pub fn keep_mine(&self, theirs: &[Snapshot]) -> Result<Snapshot> {
        let _guard = self.guard()?;
        let mut mine = self.current()?.ok_or(Error::NoWorld)?;
        if theirs.is_empty() {
            return Ok(mine);
        }
        for other in theirs {
            let name = format!("{}-{}", now(), other.header.revision);
            if self.list_backups()?.iter().any(|kept| kept.header.revision == other.header.revision) {
                continue;
            }
            let staging = self.root.join("state.incoming");
            write_world(&staging, other.header.files.iter().map(|file| &file.path).zip(&other.files))?;
            write_lineage(&staging, &Lineage { format: FORMAT, tip: other.header.clone(), since: 0 })?;
            fs::create_dir_all(self.backups_dir())?;
            rename(&staging, &self.backups_dir().join(name))?;
        }
        let others: Vec<&Header> = theirs.iter().map(|other| &other.header).collect();
        mine.header = settle(&mine.header, &others)?;
        self.set_tip(&mine.header)?;
        Ok(mine)
    }

    /// Earlier worlds, the newest first. None is ever deleted by this crate.
    pub fn backups(&self) -> Result<Vec<Backup>> {
        let _guard = self.guard()?;
        self.list_backups()
    }

    fn list_backups(&self) -> Result<Vec<Backup>> {
        let mut found = Vec::new();
        let entries = match fs::read_dir(self.backups_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            if let (Ok(name), Ok(Some(known))) = (entry.file_name().into_string(), lineage(&entry.path())) {
                found.push(Backup { name, header: known.tip });
            }
        }
        found.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(found)
    }

    /// Go back to an earlier world. The present one moves to the backups in turn.
    pub fn restore(&self, name: &str) -> Result<Imported> {
        let _guard = self.guard()?;
        let kept = self.list_backups()?.into_iter().find(|kept| kept.name == name).ok_or(Error::NoWorld)?;
        self.accepts(&kept.header)?;
        let (files, _) = read_world(&self.backups_dir().join(name))?;
        if entries(&files) != kept.header.files {
            return Err(Error::Damaged("its files changed"));
        }
        let mine = match self.current() {
            Err(Error::Running) => return Err(Error::Running),
            mine => mine.ok().flatten(),
        };
        let others: Vec<&Header> = mine.iter().map(|mine| &mine.header).collect();
        let tip = settle(&kept.header, &others)?;
        self.install(&Snapshot { header: kept.header, files: files.into_values().collect() }, tip)
    }

    fn install(&self, world: &Snapshot, tip: Header) -> Result<Imported> {
        let state = self.state();
        let [staging, ready, replaced] = ["incoming", "ready", "replaced"].map(|name| self.root.join(format!("state.{name}")));
        let mut files: Files = tip.files.iter().map(|file| file.path.clone()).zip(world.files.iter().cloned()).collect();
        let accounts = Accounts::read(files.get(accounts::FILE).ok_or(Error::Damaged("it has no accounts"))?)?;
        let account = accounts.owner;
        // Who may log in belongs to the device: keep the keys the player had here.
        let before = fs::read(state.join(accounts::FILE)).ok().and_then(|bytes| Accounts::read(&bytes).ok());
        let keys = device_keys(before.map(|known| known.owner_keys()).unwrap_or_default(), &self.device.login_key);
        files.insert(accounts::FILE.into(), accounts.with_owner_keys(keys)?);

        let staged = (|| {
            write_world(&staging, files.iter())?;
            for (path, what) in walk(&state)? {
                // Above all whitelist.txt: a hosted world without one is open to everyone.
                if what == Kind::Local {
                    write_new(&staging.join(&path), &fs::read(state.join(&path))?)?;
                }
            }
            write_lineage(&staging, &Lineage { format: FORMAT, tip, since: 0 })?;
            match &self.check {
                Some(check) => check(&staging).map_err(|why| Error::Refused(shown(&why, 200))),
                None => Ok(()),
            }
        })();
        if let Err(error) = staged {
            let _ = remove(&staging);
            return Err(error);
        }
        // Windows does not move a folder with open files in it, so this lets go of the locks. A
        // server started in this moment holds its own, and then the move below fails.
        drop(self.stopped()?);
        rename(&staging, &ready)?;
        let had = state.exists();
        if had && let Err(error) = rename(&state, &replaced) {
            let _ = remove(&ready);
            return Err(error.into());
        }
        if let Err(error) = rename(&ready, &state) {
            if had {
                let _ = rename(&replaced, &state);
            }
            let _ = remove(&ready);
            return Err(error.into());
        }
        let backup = if had { Some(self.to_backups(&replaced)?) } else { None };
        Ok(Imported { account, backup })
    }

    fn to_backups(&self, from: &Path) -> Result<PathBuf> {
        let revision = lineage(from).ok().flatten().map_or_else(|| "unknown".into(), |known| known.tip.revision.to_string());
        fs::create_dir_all(self.backups_dir())?;
        let name = format!("{}-{revision}", now());
        let mut to = self.backups_dir().join(&name);
        let mut count = 1;
        while to.exists() {
            count += 1;
            to = self.backups_dir().join(format!("{name}-{count}"));
        }
        rename(from, &to)?;
        Ok(to)
    }
}

/// `chosen` again, as a revision that also replaces `others`.
fn settle(chosen: &Header, others: &[&Header]) -> Result<Header> {
    let all: Vec<&Header> = [chosen].into_iter().chain(others.iter().copied()).collect();
    let mut ancestors: Vec<Id> = all.iter().map(|header| header.revision).collect();
    // In turns, so that a long history of one does not push out all of another.
    for at in 0..all.iter().map(|header| header.ancestors.len()).max().unwrap_or(0) {
        for id in all.iter().filter_map(|header| header.ancestors.get(at)) {
            if !ancestors.contains(id) {
                ancestors.push(*id);
            }
        }
    }
    Header { ancestors, saved_at: now(), ..chosen.clone() }.seal()
}

fn entries(files: &Files) -> Vec<Entry> {
    let entry = |(path, bytes): (&String, &Vec<u8>)| Entry {
        path: path.clone(),
        size: bytes.len() as u32,
        sha256: hex(&sha256(bytes)),
    };
    files.iter().map(entry).collect()
}

/// Every file under `state/`, links refused.
fn walk(state: &Path) -> Result<Vec<(String, Kind)>> {
    let mut found = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(state.join(&folder)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound && folder.is_empty() => return Ok(found),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            let what = entry.file_type()?;
            if what.is_dir() && path.split('/').count() < 8 {
                folders.push(path);
            } else {
                let what = if what.is_file() { kind(&path) } else { Kind::Unknown };
                found.push((path, what));
            }
        }
    }
    Ok(found)
}

/// The progress in a `state/` folder, without login keys of the player's own account, and when
/// it last changed.
fn read_world(state: &Path) -> Result<(Files, u64)> {
    let (mut files, mut total, mut last) = (Files::new(), 0, 0);
    for (path, what) in walk(state)? {
        match what {
            Kind::Progress => {}
            Kind::Local | Kind::Junk => continue,
            Kind::Unfinished => return Err(Error::Unfinished),
            Kind::Unknown => return Err(Error::UnknownFile(shown(&path, 80))),
        }
        let file = File::open(state.join(&path))?;
        let modified = file.metadata()?.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        last = last.max(modified.map_or(0, |age| age.as_secs()));
        let mut bytes = Vec::new();
        file.take((MAX_BYTES - total) as u64 + 1).read_to_end(&mut bytes)?;
        total += bytes.len();
        if total > MAX_BYTES {
            return Err(Error::Damaged("the world is too large"));
        }
        // The server restores such a file from its last good copy, but only at a start.
        is_json(&bytes).map_err(|_| Error::Unfinished)?;
        files.insert(path, bytes);
    }
    let accounts = Accounts::read(files.get(accounts::FILE).ok_or(Error::NoWorld)?)?;
    files.insert(accounts::FILE.into(), accounts.with_owner_keys(Vec::new())?);
    Ok((files, last))
}

fn write_world<'a>(to: &Path, files: impl Iterator<Item = (&'a String, &'a Vec<u8>)>) -> Result<()> {
    remove(to)?;
    fs::create_dir_all(to)?;
    for (path, bytes) in files {
        write_new(&to.join(path), bytes)?;
    }
    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// `None` also for a lineage that cannot be read: the world then counts as unrelated to every
/// other, and the player is asked.
fn lineage(state: &Path) -> Result<Option<Lineage>> {
    #[derive(Deserialize)]
    struct Format {
        format: u32,
    }
    let mut bytes = Vec::new();
    match File::open(state.join(LINEAGE)) {
        Ok(file) => file.take(MAX_LINEAGE).read_to_end(&mut bytes)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if let Ok(Format { format }) = serde_json::from_slice(&bytes)
        && format > FORMAT
    {
        return Err(Error::NewerFormat(format));
    }
    Ok(serde_json::from_slice(&bytes).ok().filter(|known: &Lineage| known.tip.check().is_ok()))
}

fn write_lineage(state: &Path, lineage: &Lineage) -> Result<()> {
    let bytes = serde_json::to_vec(lineage).map_err(|_| Error::Damaged("the lineage"))?;
    let fresh = state.join(format!("{LINEAGE}.tmp"));
    remove(&fresh)?;
    write_new(&fresh, &bytes)?;
    Ok(rename(&fresh, &state.join(LINEAGE))?)
}

fn remove(path: &Path) -> io::Result<()> {
    let gone = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    gone.or_else(|error| if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
}

/// Virus scanners hold new files on Windows for a moment (as in `character_store::replace_bytes`).
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..20 {
        match fs::rename(from, to) {
            Err(error) if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32)) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            done => return done.and_then(|()| settled(to)),
        }
    }
    fs::rename(from, to)
}

/// The new name reaches the disk before the next step relies on it.
fn settled(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        File::open(folder)?.sync_all()?;
    }
    let _ = path;
    Ok(())
}
