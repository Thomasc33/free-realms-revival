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
//! The gateway's own locks are held from the first look at the world until the new one is in place.
use crate::{
    Error, Header, Id, Result, Snapshot, Version,
    accounts::{self, Access, Accounts, device_keys},
    hex, now, random, sha256, shown,
    snapshot::{Entry, FORMAT, Kind, LINEAGE, MAX_BYTES, MAX_HEADER, is_json, kind},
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

const MAX_LINEAGE: u64 = 2 * MAX_HEADER as u64;
/// (R) A played world is well under 1 MB, so this holds hundreds.
const MAX_BACKUPS: u64 = 256 << 20;
/// Who may join a hosted world, and the same list turned off (`launcher/src/local.rs` `approve`).
const LISTS: [&str; 2] = ["whitelist.txt", "whitelist-off.txt"];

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
    /// Others play in this world and this device had no list of who may join, so it now has an
    /// empty one: nobody new. The app should say so where the player hosts.
    pub closed: bool,
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub name: String,
    /// `None` if it cannot be read. The folder is still there.
    pub header: Option<Header>,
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

/// The gateway's own locks: while this lives, no server can start on the world.
struct Stopped(#[allow(dead_code)] Vec<File>);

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
        if ready.exists() && !whole(&ready)? {
            // The power went before all of it was on the disk. The other device still has it.
            if replaced.exists() && state.exists() {
                let _stopped = self.stopped()?;
                self.to_backups(&state)?;
            }
            if replaced.exists() {
                rename(&replaced, &state)?;
            }
            remove(&ready)?;
        }
        if ready.exists() {
            if replaced.exists() && state.exists() {
                // The old world had already moved aside, so a server made this one since. It may
                // still run.
                let _stopped = self.stopped()?;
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
    fn stopped(&self) -> Result<Stopped> {
        let mut held = Vec::new();
        for name in ["character.json.gateway.lock", "characters/.osfr-gateway.lock"] {
            // Made if missing, so that a first start is kept out too.
            match File::options().read(true).write(true).create(true).truncate(false).open(self.state().join(name)) {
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
        Ok(Stopped(held))
    }

    /// The world as it is now, or `None` before the first character. If it was played since the
    /// last time, this makes the next revision.
    pub fn snapshot(&self) -> Result<Option<Snapshot>> {
        let _guard = self.guard()?;
        self.current(&self.stopped()?)
    }

    fn current(&self, stopped: &Stopped) -> Result<Option<Snapshot>> {
        self.revise(0, stopped)
    }

    /// `first` is the play time of a world that has no revision yet.
    fn revise(&self, first: u64, _: &Stopped) -> Result<Option<Snapshot>> {
        let Some((world, new)) = self.describe(&self.state(), first)? else { return Ok(None) };
        if new {
            self.set_tip(&world.header)?;
        }
        Ok(Some(world))
    }

    /// The world in a `state/` folder, and whether it needs a new revision, which this does not write.
    fn describe(&self, state: &Path, first: u64) -> Result<Option<(Snapshot, bool)>> {
        if !state.join(accounts::FILE).exists() {
            // Never take a world for none: it would be replaced without a question.
            let saves = walk(state)?.iter().any(|(path, what)| *what == Kind::Progress && path.starts_with("characters/"));
            return if saves { Err(Error::Damaged("its accounts file is missing")) } else { Ok(None) };
        }
        let (files, last_played) = read_world(state)?;
        let accounts = Accounts::read(&files[accounts::FILE])?;
        if !accounts.has_characters() {
            return Ok(None);
        }
        let entries = entries(&files);
        let before = lineage(state)?;
        if let Some(before) = &before
            && before.tip.files == entries
        {
            return Ok(Some((Snapshot { header: before.tip.clone(), files: files.into_values().collect() }, false)));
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
        Ok(Some((Snapshot { header, files: files.into_values().collect() }, true)))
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
            None => self.revise(seconds, &self.stopped()?).map(drop),
        }
    }

    /// Put `theirs` in place of this world, which moves to the backups.
    pub fn import(&self, theirs: &Snapshot, how: Replace) -> Result<Imported> {
        let _guard = self.guard()?;
        self.accepts(&theirs.header)?;
        let stopped = self.stopped()?;
        let mine = match self.current(&stopped) {
            Ok(mine) => mine,
            Err(error) if how == Replace::IfNewer => return Err(error),
            // The player chose the other world: a broken one here must not be in the way.
            Err(_) => None,
        };
        let mut tip = theirs.header.clone();
        if let Some(mine) = &mine {
            if tip.revision == mine.header.revision {
                let account = Accounts::read(&fs::read(self.state().join(accounts::FILE))?)?.owner;
                return Ok(Imported { account, backup: None, closed: false });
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
                return Ok(Imported { account, backup: None, closed: false });
            }
        }
        let first = mine.is_none_or(|mine| mine.header.world != theirs.header.world);
        self.install(theirs, tip, first, stopped)
    }

    /// What `theirs` would change about who may come in, for the player to see before a world
    /// that another device sends takes this one's place. `None`: it changes no file.
    pub(crate) fn incoming(&self, theirs: &Snapshot) -> Result<Option<Vec<Access>>> {
        let _guard = self.guard()?;
        self.accepts(&theirs.header)?;
        let mine = self.current(&self.stopped()?)?;
        if let Some(mine) = &mine {
            if mine.header.files == theirs.header.files {
                return Ok(None);
            }
            if !theirs.header.replaces(&mine.header) {
                return Err(Error::NeedsChoice);
            }
        }
        let accounts = |world: &Snapshot| {
            let at = world.header.files.iter().position(|file| file.path == accounts::FILE);
            Accounts::read(at.map(|at| world.files[at].as_slice()).ok_or(Error::Damaged("it has no accounts"))?)
        };
        let before = mine.as_ref().map(accounts).transpose()?;
        Ok(Some(accounts(theirs)?.access_since(before.as_ref())))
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
        let stopped = self.stopped()?;
        let mut mine = self.current(&stopped)?.ok_or(Error::NoWorld)?;
        if theirs.is_empty() {
            return Ok(mine);
        }
        for other in theirs {
            let name = format!("{}-{}", now(), other.header.revision);
            if self.list_backups()?.iter().filter_map(|kept| kept.header.as_ref()).any(|kept| kept.revision == other.header.revision) {
                continue;
            }
            self.room()?;
            let staging = self.root.join("state.incoming");
            write_world(&staging, other.header.files.iter().map(|file| &file.path).zip(&other.files))?;
            write_lineage(&staging, &Lineage { format: FORMAT, tip: other.header.clone(), since: 0 })?;
            sync_folders(&staging)?;
            fs::create_dir_all(self.backups_dir())?;
            rename(&staging, &self.backups_dir().join(name))?;
        }
        let others: Vec<&Header> = theirs.iter().map(|other| &other.header).collect();
        mine.header = settle(&mine.header, &others)?;
        self.set_tip(&mine.header)?;
        Ok(mine)
    }

    /// Earlier worlds, the newest first, those that cannot be read included. Only [`Self::forget`]
    /// deletes one.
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
            let Ok(name) = entry.file_name().into_string() else { continue };
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let known = lineage(&entry.path()).ok().flatten().map(|known| known.tip);
            let header = match known {
                Some(tip) => Some(tip),
                None => match self.describe(&entry.path(), 0) {
                    Ok(Some((world, _))) => Some(world.header),
                    // What a server makes before the first character: no world.
                    Ok(None) => continue,
                    Err(_) => None,
                },
            };
            found.push(Backup { name, header });
        }
        found.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(found)
    }

    /// Delete one earlier world, because the player asked for it. Nothing else ever does.
    pub fn forget(&self, name: &str) -> Result<()> {
        let _guard = self.guard()?;
        Ok(remove(&self.backup(name)?)?)
    }

    /// The folder of one backup: only a name that is really in there.
    fn backup(&self, name: &str) -> Result<PathBuf> {
        let mut entries = fs::read_dir(self.backups_dir()).map_err(|_| Error::NoWorld)?.flatten();
        let found = entries.find(|entry| entry.file_name() == name && entry.file_type().is_ok_and(|kind| kind.is_dir()));
        found.map(|entry| entry.path()).ok_or(Error::NoWorld)
    }

    /// Go back to an earlier world. The present one moves to the backups in turn.
    pub fn restore(&self, name: &str) -> Result<Imported> {
        let _guard = self.guard()?;
        let from = self.backup(name)?;
        let stopped = self.stopped()?;
        // As it is now: it may have been played after its last revision, or never have had one.
        let kept = match self.describe(&from, 0) {
            Ok(kept) => kept.ok_or(Error::NoWorld)?.0,
            Err(Error::Unfinished) => return self.restore_unfinished(&from, stopped),
            Err(error) => return Err(error),
        };
        self.accepts(&kept.header)?;
        let mine = self.current(&stopped).ok().flatten();
        let others: Vec<&Header> = mine.iter().map(|mine| &mine.header).collect();
        let tip = settle(&kept.header, &others)?;
        let first = mine.as_ref().is_none_or(|mine| mine.header.world != kept.header.world);
        self.install(&kept, tip, first, stopped)
    }

    /// A world whose last game was cut off while saving goes back file by file, since only the
    /// server can repair it, at its next start.
    fn restore_unfinished(&self, from: &Path, stopped: Stopped) -> Result<Imported> {
        let known = lineage(from)?;
        if let Some(known) = &known {
            self.accepts(&known.tip)?;
        }
        let accounts = Accounts::read(&fs::read(from.join(accounts::FILE))?)?;
        let staging = self.root.join("state.incoming");
        for (path, what) in walk(from)? {
            match what {
                Kind::Progress | Kind::Unfinished => write_new(&staging.join(&path), &fs::read(from.join(&path))?)?,
                Kind::Local | Kind::Junk => {}
                Kind::Unknown => return Err(Error::UnknownFile(shown(&path, 80))),
            }
        }
        let closed = self.keep_local_files(&staging, &accounts, true)?;
        if let Some(known) = known {
            write_lineage(&staging, &known)?;
        }
        Ok(Imported { account: accounts.owner, backup: self.swap(stopped)?, closed })
    }

    /// Whitelist, staff logs and the like stay with the device, whichever world is on it.
    ///
    /// The other device's list of who may join stayed there, and hosting without one lets anyone
    /// in. So where others play in a world for the first time on this device, and it has no list,
    /// it gets an empty one: nobody new. True if so. `first`: the world here was another, or none.
    fn keep_local_files(&self, staging: &Path, accounts: &Accounts, first: bool) -> Result<bool> {
        let state = self.state();
        for (path, what) in walk(&state)? {
            if what == Kind::Local {
                write_new(&staging.join(&path), &fs::read(state.join(&path))?)?;
            }
        }
        let listed = LISTS.iter().any(|name| state.join(name).exists());
        let closed = !listed && accounts.has_others() && (first || !self.accounts_here().is_some_and(|here| here.has_others()));
        if closed {
            write_new(&staging.join(LISTS[0]), b"# Names that may make an account here, one on each line.\n")?;
        }
        Ok(closed)
    }

    fn accounts_here(&self) -> Option<Accounts> {
        Accounts::read(&fs::read(self.state().join(accounts::FILE)).ok()?).ok()
    }

    /// `first`: this device had no world, or an unrelated one.
    fn install(&self, world: &Snapshot, tip: Header, first: bool, stopped: Stopped) -> Result<Imported> {
        let staging = self.root.join("state.incoming");
        let mut files: Files = tip.files.iter().map(|file| file.path.clone()).zip(world.files.iter().cloned()).collect();
        let accounts = Accounts::read(files.get(accounts::FILE).ok_or(Error::Damaged("it has no accounts"))?)?;
        let account = accounts.owner;
        // Who may log in belongs to the device: keep the keys the player had here.
        let keys = self.accounts_here().map(|here| here.owner_keys()).unwrap_or_default();
        let ours = accounts.with_owner_keys(device_keys(keys, &self.device.login_key))?;
        let accounts = Accounts::read(&ours)?;
        files.insert(accounts::FILE.into(), ours);

        let staged = (|| {
            write_world(&staging, files.iter())?;
            let closed = self.keep_local_files(&staging, &accounts, first)?;
            write_lineage(&staging, &Lineage { format: FORMAT, tip, since: 0 })?;
            match &self.check {
                Some(check) => check(&staging).map_err(|why| Error::Refused(shown(&why, 200)))?,
                None => {}
            }
            Ok(closed)
        })();
        let closed = staged.inspect_err(|_: &Error| drop(remove(&staging)))?;
        Ok(Imported { account, backup: self.swap(stopped)?, closed })
    }

    /// Put `state.incoming` in place of `state`, and that one into the backups.
    fn swap(&self, stopped: Stopped) -> Result<Option<PathBuf>> {
        let state = self.state();
        let [staging, ready, replaced] = ["incoming", "ready", "replaced"].map(|name| self.root.join(format!("state.{name}")));
        let had = state.exists();
        if had {
            self.room().inspect_err(|_| drop(remove(&staging)))?;
        }
        sync_folders(&staging)?;
        rename(&staging, &ready)?;
        // Windows does not move a folder with open files in it, so there the locks must go now. A
        // server started in this moment holds its own, and then the move below fails. Elsewhere
        // nothing would stop the move: keep the locks, so that no server starts on the old world.
        let _stopped = (!cfg!(windows)).then_some(stopped);
        let undo = |error: io::Error| {
            // If the old world cannot go back now, `recover` still finds both.
            if state.exists() || !replaced.exists() || rename(&replaced, &state).is_ok() {
                let _ = remove(&ready);
            }
            Err(error.into())
        };
        // No flush between the two moves: in that gap there is no world, and a server that
        // started then would make an empty one.
        if had && let Err(error) = move_now(&state, &replaced) {
            return undo(error);
        }
        if let Err(error) = rename(&ready, &state) {
            if ready.exists() && state.exists() {
                // One did. Once it has stopped, `recover` puts the new world in place of its empty one.
                if !had {
                    remove(&ready)?;
                }
                return Err(Error::Running);
            }
            return undo(error);
        }
        if had { self.to_backups(&replaced).map(Some) } else { Ok(None) }
    }

    /// Old worlds are never deleted to make room: the player must.
    fn room(&self) -> Result<()> {
        let kept = size(&self.backups_dir())?;
        if kept >= MAX_BACKUPS { Err(Error::BackupsFull(kept >> 20)) } else { Ok(()) }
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

/// An import as it was written, by the checksums in its own lineage.
fn whole(state: &Path) -> Result<bool> {
    match (read_world(state), lineage(state)?) {
        (Err(Error::Io(error)), _) => Err(error.into()),
        (Ok((files, _)), Some(known)) => Ok(entries(&files) == known.tip.files),
        _ => Ok(false),
    }
}

/// Bytes in a folder; none if it is missing.
fn size(folder: &Path) -> io::Result<u64> {
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        entries => entries?,
    };
    let mut total = 0;
    for entry in entries {
        let entry = entry?;
        total += if entry.file_type()?.is_dir() { size(&entry.path())? } else { entry.metadata()?.len() };
    }
    Ok(total)
}

/// The names of the files reach the disk, not only their bytes.
fn sync_folders(folder: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                sync_folders(&entry.path())?;
            }
        }
        File::open(folder)?.sync_all()?;
    }
    let _ = folder;
    Ok(())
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

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    move_now(from, to)?;
    settled(to)
}

/// Virus scanners hold new files on Windows for a moment (as in `character_store::replace_bytes`).
fn move_now(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..20 {
        match fs::rename(from, to) {
            Err(error) if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32)) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            done => return done,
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
