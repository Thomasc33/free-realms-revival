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
//! Two files beside these never move. `savesync.lock` lets one operation run at a time, and
//! `state.lock`, which the gateway holds while it runs (`osfr_tools::save_lease`), keeps a server
//! out for all of it, also while there is no `state/`. The order of all locks, the same as the
//! gateway's: `savesync.lock`, `state.lock`, then the two inside `state/` (see [`World::inside`]).
#[path = "../../prototype/osfr-tools/src/save_moves.rs"]
mod save_moves;

use crate::{
    Error, Header, Id, Result, Sheet, Snapshot, Version,
    accounts::{self, Access, Accounts, device_keys, saved},
    hex, now, random, sha256, shown,
    snapshot::{Entry, FORMAT, Kind, LINEAGE, MAX_BYTES, MAX_HEADER, is_json, kind},
    stats::{self, Curves},
};
use save_moves::{ACCOUNTS_LOCK, ACCOUNTS_WAIT, LOCK, PREVIOUS, READY, REPLACED, beside, open_lock};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};

/// (R) No change of the accounts, codes or shop counters takes this long.
const LEFT_LOCK: Duration = Duration::from_secs(60);
/// What the server changes only under its `AccountStoreLock`, a file beside each with `.lock` behind its name.
const LOCKED: [&str; 4] = [accounts::FILE, "shop-stock.json", "marketplace-sales.json", "redeem-codes.json"];
/// The gateway's locks inside a world, in its order.
const INSIDE: [&str; 2] = ["characters/.osfr-gateway.lock", "character.json.gateway.lock"];
/// See [`World::can_keep`].
const PROBE: &str = ".try";
/// See [`World::open_up`]. The ending makes it a leftover for everybody.
const TRIAL: &str = "savesync-try.tmp";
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

/// The app's last word on a staged `state/` folder, with the server's own loaders. It must close
/// every file in there again.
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
    /// The player's account in the world, for the launcher's `enrolled` marker. `None` only after
    /// [`World::restore`] of a world whose accounts cannot be read.
    pub account: Option<u64>,
    /// Where the world that was here is now.
    pub backup: Option<PathBuf>,
    /// Others play in this world and this device had no list of who may join, so it now has an
    /// empty one: nobody new. The app should say so where the player hosts.
    pub closed: bool,
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub name: String,
    /// `None` if it cannot be read, or if nobody had played it.
    pub header: Option<Header>,
    /// Characters who had a save in it once and have none now: they would start anew. Empty when all is
    /// well. Name them before [`World::restore`].
    pub without: Vec<String>,
    /// In bytes, on the disk.
    pub size: u64,
}

pub struct World {
    root: PathBuf,
    device: Device,
    check: Option<Check>,
    content: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Lineage {
    format: u32,
    tip: Header,
    /// Play time counted since `tip`.
    #[serde(default)]
    since: u64,
    /// The characters who had a save in a revision before `tip`.
    #[serde(default)]
    once: BTreeSet<u64>,
}

impl Lineage {
    fn new(tip: Header) -> Self {
        Self { format: FORMAT, tip, since: 0, once: BTreeSet::new() }
    }

    fn had(&self) -> BTreeSet<u64> {
        &self.once | &saved(&self.tip.files)
    }
}

type Files = BTreeMap<String, Vec<u8>>;

/// Locks that end with this value. Closing the files alone would not do: a program that this app
/// starts at that moment still has copies of them, and with them the locks.
#[derive(Default)]
struct Held(Vec<File>);

impl Drop for Held {
    fn drop(&mut self) {
        for file in &self.0 {
            let _ = file.unlock();
        }
    }
}

/// When a world was played and saved, in Unix seconds, as its header says. `None` is unknown, also for a
/// time that has not come yet: say so, and never show another in its place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    /// The last change to a save file.
    pub last_played: Option<u64>,
    /// When its device made this revision of it, at the first look after the last game.
    pub saved_at: Option<u64>,
}

impl Times {
    pub fn of(header: &Header) -> Self {
        // (R) A day for clocks that differ.
        let latest = now().saturating_add(24 * 60 * 60);
        let known = |time: u64| Some(time).filter(|time| (1..=latest).contains(time));
        Self { last_played: known(header.last_played), saved_at: known(header.saved_at) }
    }
}

/// See [`World::incoming`].
pub(crate) struct Change {
    pub present: Option<Vec<Sheet>>,
    pub unreadable: Option<String>,
    pub without: Vec<String>,
    pub times: Times,
    pub present_times: Times,
    pub characters: Vec<Sheet>,
    pub access: Vec<Access>,
    pub only_history: bool,
}

impl World {
    /// Call this before the local server starts: it finishes an import that was cut off.
    /// `root` is the folder that holds `state/`; it may be new.
    pub fn open(root: &Path, mut device: Device, check: Option<Check>) -> Result<Self> {
        device.name = shown(&device.name, 40);
        if device.name.is_empty() {
            device.name = "My device".into();
        }
        fs::create_dir_all(root)?;
        let world = Self { root: root.into(), device, check, content: root.join("content") };
        let _guard = world.guard()?;
        // A first import that was killed could not.
        world.tidy();
        world.drop_left_locks();
        Ok(world)
    }

    /// A server that was killed while it changed one of [`LOCKED`] leaves the lock. Then no login server starts
    /// again, or limited shop items and codes stay busy. Only under [`Self::guard`], which holds
    /// `state.accounts.lock` alone: whoever has such a lock holds that too, since 0.6.0. Older programs only make
    /// the file, for milliseconds, and an old login server can outlive its gateway. So it must be a minute old as well.
    fn drop_left_locks(&self) {
        for name in LOCKED {
            let lock = self.state().join(format!("{name}.lock"));
            let made = fs::metadata(&lock).and_then(|found| found.modified());
            if made.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFT_LOCK)) {
                drop(fs::remove_file(lock)); // or the server says that it is there
            }
        }
    }

    /// Where the names of jobs come from, if this device keeps its content elsewhere than the launcher.
    pub fn with_content(self, content: PathBuf) -> Self {
        Self { content, ..self }
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// What another device may hear of an error here.
    pub(crate) fn for_others(&self, error: &Error) -> String {
        error.for_others(&self.root)
    }

    fn state(&self) -> PathBuf {
        self.root.join("state")
    }

    fn backups_dir(&self) -> PathBuf {
        self.root.join("state-backups")
    }

    /// One operation at a time, on a whole world and with the server stopped.
    fn guard(&self) -> Result<[Held; 3]> {
        self.guard_for(false)
    }

    /// `import`: there will be a world, so a server must be kept out of a folder that is not there yet.
    fn guard_for(&self, import: bool) -> Result<[Held; 3]> {
        if self.root.join("server.conf").exists() {
            return Err(Error::HostedServer);
        }
        // As the gateway opens them: one of another user counts, if it can be read.
        let open = |path: PathBuf| {
            let missing = || io::Error::new(io::ErrorKind::PermissionDenied, format!("{} cannot be made", path.display()));
            open_lock(&path)?.ok_or_else(missing)
        };
        let turn = open(self.root.join("savesync.lock"))?;
        turn.lock()?;
        let turn = Held(vec![turn]);
        let world = open(beside(&self.state(), LOCK))?;
        free(&world)?;
        let mut world = Held(vec![world]);
        let accounts = open(beside(&self.state(), ACCOUNTS_LOCK))?;
        let until = Instant::now() + ACCOUNTS_WAIT;
        while let Err(error) = free(&accounts) {
            if !matches!(error, Error::Running) || Instant::now() >= until {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        world.0.push(accounts);
        let before = self.inside(&self.state())?;
        self.recover()?;
        // It may be another folder now.
        drop(before);
        if import {
            fs::create_dir_all(self.state().join("characters"))?;
        }
        // The next operation waits for the last of these.
        Ok([self.inside(&self.state())?, world, turn])
    }

    /// An operation that puts a world here.
    fn bring_in(&self, work: impl FnOnce() -> Result<Imported>) -> Result<Imported> {
        let _guard = self.guard_for(true)?;
        work().inspect_err(|_| self.tidy())
    }

    /// The folder that [`Self::guard_for`] made for the locks goes again if no world came: the apps would
    /// take it for one. Only while they are held, and never more than these and what a trial left.
    fn tidy(&self) {
        let state = self.state();
        let waits = [READY, REPLACED].iter().any(|name| beside(&state, name).exists());
        let Ok(files) = walk(&state) else { return };
        let ours = |path: &str| INSIDE.contains(&path) || path.rsplit('/').next() == Some(TRIAL);
        if !waits && files.iter().all(|(path, _)| ours(path)) {
            files.iter().for_each(|(path, _)| drop(fs::remove_file(state.join(path))));
            // Each only if nothing is in it.
            [state.join("characters"), state].iter().for_each(|folder| drop(fs::remove_dir(folder)));
        }
    }

    fn recover(&self) -> Result<()> {
        let [incoming, ready, replaced] = ["incoming", READY, REPLACED].map(|name| self.root.join(format!("state.{name}")));
        let state = self.state();
        self.discard(&incoming)?;
        if ready.exists() && !whole(&ready)? {
            // The power went before all of it was on the disk. The other device still has it.
            if replaced.exists() && state.exists() {
                self.to_backups(&state)?;
            }
            if replaced.exists() {
                rename(&replaced, &state)?;
            }
            remove(&ready)?;
        }
        // A restore by `freerealms-server` that was cut off. Only its own folders have `server.conf`.
        let previous = beside(&state, PREVIOUS);
        if previous.exists() && ![&state, &ready, &replaced].iter().any(|folder| folder.exists()) {
            rename(&previous, &state)?;
        }
        let Err(error) = self.finish() else { return Ok(()) };
        // The old world cannot be put away. The new one may only go if it is just as it came: the
        // other device or the backups have it too.
        if ready.exists() || !replaced.exists() || !whole(&state)? {
            return Err(error);
        }
        self.undo()
    }

    /// An import that cannot be finished: the old world comes back, with what had moved on from it.
    /// Cut off, this too is finished by [`Self::recover`].
    fn undo(&self) -> Result<()> {
        let [incoming, ready, replaced] = ["incoming", READY, REPLACED].map(|name| self.root.join(format!("state.{name}")));
        let state = self.state();
        if replaced.exists() && state.exists() {
            // An import brings no such files but the lists, and those are copies.
            for (path, what) in walk(&state)? {
                if what == Kind::Local && !LISTS.contains(&path.as_str()) && !replaced.join(&path).exists() {
                    move_now(&state.join(&path), &replaced.join(&path))?;
                }
            }
            rename(&state, &incoming)?;
        }
        // Before the old world is back: beside that one, a copy that waits is kept.
        if ready.exists() {
            rename(&ready, &incoming)?;
            remove(&incoming)?;
        }
        if replaced.exists() {
            rename(&replaced, &state)?;
        }
        Ok(remove(&incoming)?)
    }

    /// Something that cannot be deleted must not keep the game from starting: it goes to the backups.
    fn discard(&self, leftover: &Path) -> Result<()> {
        if remove(leftover).is_err() && leftover.exists() { self.to_backups(leftover).map(drop) } else { Ok(()) }
    }

    /// The last steps of an import, from wherever they stopped: the new world in, the replaced one
    /// to the backups. Without a new world the replaced one comes back.
    fn finish(&self) -> Result<Option<PathBuf>> {
        let [ready, replaced] = [READY, REPLACED].map(|name| self.root.join(format!("state.{name}")));
        let state = self.state();
        if ready.exists() {
            if replaced.exists() && state.exists() {
                // The old world had already moved aside, so a server made this one since.
                self.to_backups(&state)?;
            }
            // Without saves it is hardly the world that this import was to replace, but one that a tool
            // or an older server began since. Neither of the two may be lost.
            if state.exists() && !saves(&walk(&state)?) {
                rename(&state, &replaced)?;
            }
            if state.exists() {
                // Cut off before the old world moved aside. It may have been played since, so it stays, and
                // the other one can be had from the earlier worlds.
                self.to_backups(&ready)?;
            } else {
                rename(&ready, &state)?;
            }
        } else if replaced.exists() && !state.exists() {
            rename(&replaced, &state)?;
        }
        if replaced.exists() { self.put_away(&replaced) } else { Ok(None) }
    }

    /// The gateway's locks inside a world, in its order. Servers that do not know `state.lock` hold
    /// only these: releases before it. Held for the whole operation, except on Windows, which
    /// moves no folder with an open file in it: there they are looked at and let go.
    fn inside(&self, state: &Path) -> Result<Held> {
        let mut held = Held::default();
        for name in INSIDE {
            // Made if missing, so that a first start is kept out too. Reading is enough to lock one.
            match open_lock(&state.join(name)) {
                Ok(Some(file)) => {
                    free(&file)?;
                    held.0.push(file);
                }
                Ok(None) => return Err(io::Error::from(io::ErrorKind::PermissionDenied).into()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(if cfg!(windows) { Held::default() } else { held })
    }

    /// The world as it is now, or `None` before the first character. If it was played since the
    /// last time, this makes the next revision.
    pub fn snapshot(&self) -> Result<Option<Snapshot>> {
        let _guard = self.guard()?;
        self.revise(0)
    }

    /// The same without writing anything: what [`Self::snapshot`] would make a revision of stays as it
    /// is, so that looking often does not use up the history.
    pub fn look(&self) -> Result<Option<Snapshot>> {
        let _guard = self.guard()?;
        Ok(self.describe(&self.state(), 0)?.map(|(world, ..)| world))
    }

    /// The same, except that a world without a history begins one, which is written: its next states are
    /// then known to be later ones.
    pub fn known(&self) -> Result<Option<Snapshot>> {
        let _guard = self.guard()?;
        match lineage(&self.state())? {
            Some(_) => Ok(self.describe(&self.state(), 0)?.map(|(world, ..)| world)),
            None => self.revise(0),
        }
    }

    /// Whether the world here knows its earlier revisions. Without that, only the dates of its files say
    /// when it was played, and a restored backup may have changed those.
    pub fn has_history(&self) -> Result<bool> {
        let _guard = self.guard()?;
        Ok(lineage(&self.state())?.is_some())
    }

    /// The files here may not be the ones that their history was written for, as after a restored
    /// backup. Without it no other world counts as older, and the player is asked.
    pub fn forget_history(&self) -> Result<()> {
        let _guard = self.guard()?;
        Ok(remove(&self.state().join(LINEAGE))?)
    }

    /// The player's account in the world that is here, for the launcher's `enrolled` marker; `None`
    /// without one. Ask after every [`Self::open`]: it may just have finished an import whose own
    /// answer was lost with the app.
    pub fn account(&self) -> Result<Option<u64>> {
        let _guard = self.guard()?;
        let bytes = match fs::read(self.state().join(accounts::FILE)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            bytes => bytes?,
        };
        match Accounts::read(&bytes) {
            Ok(accounts) => Ok(Some(accounts.owner)),
            Err(Error::NoLocalPlayer) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The characters of a header, with the job names and levels of this device's content.
    pub fn characters(&self, header: &Header) -> Vec<Sheet> {
        let curves = Curves::load(&self.content);
        header.characters.iter().map(|character| curves.sheet(character)).collect()
    }

    /// `first` is the play time of a world that has no revision yet.
    fn revise(&self, first: u64) -> Result<Option<Snapshot>> {
        let Some((world, new, _)) = self.describe(&self.state(), first)? else { return Ok(None) };
        if new {
            self.set_tip(&world.header)?;
        }
        Ok(Some(world))
    }

    /// The world in a `state/` folder, whether it needs a new revision, which this does not write, and
    /// who lost their save in it.
    fn describe(&self, state: &Path, first: u64) -> Result<Option<(Snapshot, bool, Vec<String>)>> {
        // First: one of a newer app may have files that this one does not know.
        let before = lineage(state)?;
        if !state.join(accounts::FILE).exists() {
            return if saves(&walk(state)?) { Err(Error::Damaged("its accounts file is missing")) } else { Ok(None) };
        }
        let (files, last_played) = read_world(state)?;
        let accounts = Accounts::read(&files[accounts::FILE])?;
        let characters = stats::characters(&accounts, |path| files.get(path).map(Vec::as_slice));
        // Saves without a character: the accounts file was lost and made again.
        if characters.is_empty() && !saves(&walk(state)?) {
            return Ok(None);
        }
        let entries = entries(&files);
        // With none of its characters left it is no later state of that world but another one, so
        // the player is asked before either replaces the other.
        let same = |tip: &Header| tip.characters.is_empty() || tip.characters.iter().any(|old| characters.iter().any(|new| new.name == old.name));
        let before = before.filter(|before| same(&before.tip));
        let without = before.as_ref().map(|before| accounts.without(&entries, &before.had())).unwrap_or_default();
        accounts.check_left(&entries, &without)?;
        if let Some(before) = &before
            && before.tip.files == entries
        {
            return Ok(Some((Snapshot { header: before.tip.clone(), files: files.into_values().collect() }, false, without)));
        }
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
        Ok(Some((Snapshot { header, files: files.into_values().collect() }, true, without)))
    }

    fn set_tip(&self, tip: &Header) -> Result<()> {
        let before = lineage(&self.state())?.filter(|before| before.tip.world == tip.world);
        let once = before.map(|before| before.had()).unwrap_or_default();
        write_lineage(&self.state(), &Lineage { once, ..Lineage::new(tip.clone()) })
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
        self.bring_in(|| self.import_held(theirs, how))
    }

    fn import_held(&self, theirs: &Snapshot, how: Replace) -> Result<Imported> {
        self.accepts(&theirs.header)?;
        let mine = match self.revise(0) {
            Ok(mine) => mine,
            Err(error) if how == Replace::IfNewer => return Err(error),
            // The player chose the other world: a broken one here must not be in the way.
            Err(_) => None,
        };
        let mut tip = theirs.header.clone();
        if let Some(mine) = &mine {
            if tip.revision == mine.header.revision {
                return Ok(Imported { account: Some(theirs.accounts()?.owner), backup: None, closed: false });
            }
            if !tip.replaces(&mine.header) {
                if how == Replace::IfNewer {
                    return Err(Error::NeedsChoice);
                }
                tip = settle(&theirs.header, &[&mine.header])?;
            }
            lacks(theirs, mine)?;
            if tip.files == mine.header.files {
                // The same world after a choice made elsewhere: only its history is new.
                self.set_tip(&tip)?;
                return Ok(Imported { account: Some(theirs.accounts()?.owner), backup: None, closed: false });
            }
        }
        let first = mine.is_none_or(|mine| mine.header.world != theirs.header.world);
        self.install(theirs, tip, first)
    }

    /// The player of this device gave up a world that cannot be read. If it can be by now, they did not
    /// see what they would lose.
    pub(crate) fn import_over_unreadable(&self, theirs: &Snapshot) -> Result<Imported> {
        self.bring_in(|| match self.revise(0) {
            Err(error) if error.unreadable() => self.import_held(theirs, Replace::Chosen),
            Err(error) => Err(error),
            Ok(_) => Err(Error::Changed),
        })
    }

    /// What `theirs` would change, for the player to see before a world that another device sends
    /// takes this one's place. `None`: it is the world that is here.
    pub(crate) fn incoming(&self, theirs: &Snapshot) -> Result<Option<Change>> {
        let _guard = self.guard()?;
        self.accepts(&theirs.header)?;
        let (mine, unreadable) = match self.revise(0) {
            Err(error) if error.unreadable() => (None, Some(error.to_string())),
            mine => (mine?, None),
        };
        if let Some(mine) = &mine {
            if mine.header.revision == theirs.header.revision {
                return Ok(None);
            }
            if !theirs.header.replaces(&mine.header) {
                return Err(Error::NeedsChoice);
            }
        }
        let without = mine.as_ref().map_or_else(|| unsaved(theirs), |mine| lacks(theirs, mine))?;
        let before = mine.as_ref().map(Snapshot::accounts).transpose()?;
        Ok(Some(Change {
            present: mine.as_ref().map(|mine| self.characters(&mine.header)).or(unreadable.as_ref().map(|_| Vec::new())),
            unreadable,
            without,
            times: Times::of(&theirs.header),
            present_times: mine.as_ref().map(|mine| Times::of(&mine.header)).unwrap_or_default(),
            characters: self.characters(&theirs.header),
            access: theirs.accounts()?.access_since(before.as_ref()),
            only_history: mine.is_some_and(|mine| mine.header.files == theirs.header.files),
        }))
    }

    /// Characters who have a save here but none in `theirs`: they would start anew. Empty when
    /// all is well. If the two are not revisions of one world, a character is the same one by number and
    /// name. Name them before taking it: the save may be lost there, or they never entered the world on that
    /// device. With no readable world here nothing tells who had one, so everyone without a save is named.
    pub fn without(&self, theirs: &Snapshot) -> Result<Vec<String>> {
        let _guard = self.guard()?;
        match self.revise(0) {
            Ok(Some(mine)) => lacks(theirs, &mine),
            // A broken world here can still be replaced.
            _ => unsaved(theirs),
        }
    }

    /// The same for the world of the phone's backup, when the one here has lost its history and nothing
    /// says any more that both are one world: a character is the same one by number and name. Writes nothing.
    pub fn without_by_name(&self, sealed: &Snapshot) -> Result<Vec<String>> {
        let _guard = self.guard()?;
        self.lacks_by_name(sealed)
    }

    fn lacks_by_name(&self, theirs: &Snapshot) -> Result<Vec<String>> {
        match self.describe(&self.state(), 0) {
            Ok(Some((mine, ..))) => theirs.without_by_name(&mine),
            _ => unsaved(theirs),
        }
    }

    /// The same for an earlier world, before [`World::restore`]: those of [`Backup::without`], and whoever has a
    /// save in the world that is here now. One that came from elsewhere does not know what it once had.
    pub fn without_in(&self, backup: &str) -> Result<Vec<String>> {
        let _guard = self.guard()?;
        let (kept, mut without) = match self.describe(&self.backup(backup)?, 0) {
            Ok(Some((kept, _, without))) => (kept, without),
            Err(Error::SaveMissing(name)) => return Ok(vec![name]),
            _ => return Ok(Vec::new()),
        };
        let more = self.lacks_by_name(&kept)?;
        without.extend(more.into_iter().filter(|name| !without.contains(name)).collect::<Vec<_>>());
        Ok(without)
    }

    /// Everyone who could do more or less in `theirs` than in the world that is here, also when the
    /// two are not related. Without a world here that can be read, everyone else in
    /// it, and the player if not admin there.
    pub fn access(&self, theirs: &Snapshot) -> Result<Vec<Access>> {
        let _guard = self.guard()?;
        self.access_guarded(theirs)
    }

    /// The same for an earlier world, before [`World::restore`]. It may be another device's that was
    /// never played here. None when it cannot be read.
    pub fn access_to(&self, backup: &str) -> Result<Option<Vec<Access>>> {
        let _guard = self.guard()?;
        let Ok(Some((kept, ..))) = self.describe(&self.backup(backup)?, 0) else { return Ok(None) };
        Ok(self.access_guarded(&kept).ok())
    }

    fn access_guarded(&self, theirs: &Snapshot) -> Result<Vec<Access>> {
        // A broken world here can still be replaced.
        let mine = self.revise(0).ok().flatten().and_then(|mine| mine.accounts().ok());
        Ok(theirs.accounts()?.access_since(mine.as_ref()))
    }

    /// A newer server may keep things an older one would refuse or drop.
    pub fn accepts(&self, theirs: &Header) -> Result<()> {
        if theirs.server > self.device.server {
            return Err(Error::NewerServer { theirs: theirs.server, mine: self.device.server });
        }
        Ok(())
    }

    /// The player chose this device's world over `theirs`: keep a copy of each of those in the
    /// backups, and make a revision that replaces them, so that no device asks again.
    pub fn keep_mine(&self, theirs: &[Snapshot]) -> Result<Snapshot> {
        let _guard = self.guard()?;
        let mut mine = self.revise(0)?.ok_or(Error::NoWorld)?;
        if theirs.is_empty() {
            return Ok(mine);
        }
        self.keep_held(theirs)?;
        let others: Vec<&Header> = theirs.iter().map(|other| &other.header).collect();
        mine.header = settle(&mine.header, &others)?;
        self.set_tip(&mine.header)?;
        Ok(mine)
    }

    /// Put this with the earlier worlds, also if only a newer app can play it. Not if one there has the
    /// same saves.
    pub fn keep(&self, other: &Snapshot) -> Result<()> {
        let _guard = self.guard()?;
        let there = self.list_backups()?.into_iter().filter_map(|kept| kept.header).any(|kept| kept.same_saves(&other.header));
        if there { Ok(()) } else { self.keep_held(std::slice::from_ref(other)) }
    }

    fn keep_held(&self, others: &[Snapshot]) -> Result<()> {
        let kept: Vec<Id> = self.list_backups()?.into_iter().filter_map(|kept| kept.header).map(|kept| kept.revision).collect();
        for other in others.iter().filter(|other| !kept.contains(&other.header.revision)) {
            let name = format!("{}-{}", now(), other.header.revision);
            self.room()?;
            let staging = self.root.join("state.incoming");
            write_world(&staging, other.header.files.iter().map(|file| &file.path).zip(&other.files))?;
            write_lineage(&staging, &Lineage::new(other.header.clone()))?;
            sync_folders(&staging)?;
            fs::create_dir_all(self.backups_dir())?;
            rename(&staging, &self.backups_dir().join(name))?;
        }
        Ok(())
    }

    /// Every earlier world, the newest first, also those that cannot be read. Each can be restored,
    /// and only [`Self::forget`] deletes one. What is left of a world with nobody in it stays unlisted.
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
            if !entry.file_type()?.is_dir() || name == PROBE || remainder(&entry.path()) {
                continue;
            }
            // As it is now. One that a cut off save keeps from being read still says what it was.
            let known = || lineage(&entry.path()).ok().flatten().map(|known| known.tip);
            let (header, without) = match self.describe(&entry.path(), 0) {
                Ok(world) => world.map(|(world, _, without)| (Some(world.header), without)).unwrap_or_default(),
                Err(Error::SaveMissing(name)) => (known(), vec![name]),
                Err(_) => (known(), Vec::new()),
            };
            found.push(Backup { name, header, without, size: size(&entry.path())? });
        }
        found.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(found)
    }

    /// Delete one earlier world, because the player asked for it. Nothing else ever does.
    pub fn forget(&self, name: &str) -> Result<()> {
        let _guard = self.guard()?;
        let kept = self.backup(name)?;
        #[cfg(unix)]
        writable(&kept);
        Ok(remove(&kept).map_err(|error| named(&kept, error))?)
    }

    /// The folder of one backup: only a name that is really in there.
    fn backup(&self, name: &str) -> Result<PathBuf> {
        let mut entries = fs::read_dir(self.backups_dir()).map_err(|_| Error::NoWorld)?.flatten();
        let found = entries.find(|entry| entry.file_name() == name && entry.file_type().is_ok_and(|kind| kind.is_dir()));
        found.map(|entry| entry.path()).ok_or(Error::NoWorld)
    }

    /// Go back to an earlier world, also one that this crate cannot read: the server may be able to
    /// repair it, and the player gets back what they had. The present one moves to the backups in turn.
    pub fn restore(&self, name: &str) -> Result<Imported> {
        self.bring_in(|| self.restore_held(name))
    }

    fn restore_held(&self, name: &str) -> Result<Imported> {
        let from = self.backup(name)?;
        if remainder(&from) {
            return Err(Error::NoWorld);
        }
        // As it is now: it may have been played after its last revision, or never have had one.
        let kept = match self.describe(&from, 0) {
            Ok(Some((kept, ..))) => kept,
            // No server can repair this, and it would look like a world with a new character.
            Err(error @ Error::SaveMissing(_)) => return Err(error),
            _ => return self.restore_as_it_is(&from),
        };
        self.accepts(&kept.header)?;
        let mine = self.revise(0).ok().flatten();
        let others: Vec<&Header> = mine.iter().map(|mine| &mine.header).collect();
        let tip = settle(&kept.header, &others)?;
        let first = mine.as_ref().is_none_or(|mine| mine.header.world != kept.header.world);
        self.install(&kept, tip, first)
    }

    /// File by file, since only the server can read or repair it. The app's own check is left out:
    /// it may refuse what the server repairs at its next start. The world comes back without its
    /// revision, because its files need not be those of it: the next sync then asks the player.
    fn restore_as_it_is(&self, from: &Path) -> Result<Imported> {
        if let Some(known) = lineage(from)? {
            self.accepts(&known.tip)?;
        }
        let staging = self.root.join("state.incoming");
        let accounts = fs::read(from.join(accounts::FILE)).ok().and_then(|bytes| Accounts::read(&bytes).ok());
        let account = accounts.as_ref().map(|accounts| accounts.owner);
        let staged = (|| {
            write_world(&staging, [].into_iter())?;
            for (path, what) in walk(from)? {
                let file = from.join(&path);
                if !matches!(what, Kind::Local | Kind::Junk) && fs::symlink_metadata(&file)?.is_file() {
                    write_new(&staging.join(&path), &fs::read(file)?)?;
                    never_played(&staging.join(&path))?;
                }
            }
            let closed = self.keep_lists(&staging, accounts.as_ref().is_none_or(Accounts::has_others), true)?;
            if let Some(accounts) = accounts {
                remove(&staging.join(accounts::FILE))?;
                write_new(&staging.join(accounts::FILE), &self.with_our_keys(accounts)?)?;
                never_played(&staging.join(accounts::FILE))?;
            }
            Ok(closed)
        })();
        let closed = staged.inspect_err(|_: &Error| drop(remove(&staging)))?;
        Ok(Imported { account, backup: self.swap()?, closed })
    }

    /// Who may join is this device's business, whichever world is on it, from the first moment.
    ///
    /// The other device's list stayed there, and hosting without one lets anyone in. So where
    /// others play in a world for the first time on this device, and it has no list, it gets an
    /// empty one: nobody new. True if so. `first`: the world here was another, or none.
    fn keep_lists(&self, staging: &Path, others: bool, first: bool) -> Result<bool> {
        let lists: Vec<&str> = LISTS.into_iter().filter(|name| self.state().join(name).exists()).collect();
        for name in &lists {
            write_new(&staging.join(name), &fs::read(self.state().join(name))?)?;
        }
        let closed = lists.is_empty() && others && (first || !self.accounts_here().is_some_and(|here| here.has_others()));
        if closed {
            write_new(&staging.join(LISTS[0]), b"# Names that may make an account here, one on each line.\n")?;
        }
        Ok(closed)
    }

    /// Who may log in as the player belongs to the device: the keys they had here, and its own.
    fn with_our_keys(&self, accounts: Accounts) -> Result<Vec<u8>> {
        let keys = self.accounts_here().map(|here| here.owner_keys()).unwrap_or_default();
        accounts.with_owner_keys(device_keys(keys, &self.device.login_key))
    }

    fn accounts_here(&self) -> Option<Accounts> {
        Accounts::read(&fs::read(self.state().join(accounts::FILE)).ok()?).ok()
    }

    /// `first`: this device had no world, or an unrelated one.
    fn install(&self, world: &Snapshot, tip: Header, first: bool) -> Result<Imported> {
        let staging = self.root.join("state.incoming");
        let mut files: Files = tip.files.iter().map(|file| file.path.clone()).zip(world.files.iter().cloned()).collect();
        let accounts = world.accounts()?;
        let (account, others) = (Some(accounts.owner), accounts.has_others());
        files.insert(accounts::FILE.into(), self.with_our_keys(accounts)?);

        let staged = (|| {
            write_world(&staging, files.iter())?;
            let closed = self.keep_lists(&staging, others, first)?;
            write_lineage(&staging, &Lineage::new(tip))?;
            match &self.check {
                Some(check) => check(&staging).map_err(|why| Error::Refused(shown(&why, 200)))?,
                None => {}
            }
            Ok(closed)
        })();
        let closed = staged.inspect_err(|_: &Error| drop(remove(&staging)))?;
        Ok(Imported { account, backup: self.swap()?, closed })
    }

    /// Put `state.incoming` in place of `state`, and that one into the backups.
    fn swap(&self) -> Result<Option<PathBuf>> {
        let state = self.state();
        let [staging, ready, replaced] = ["incoming", READY, REPLACED].map(|name| self.root.join(format!("state.{name}")));
        let had = state.exists();
        let prepared = (|| {
            if cfg!(windows) {
                // An older server may have started since the first look.
                self.inside(&state)?;
            }
            self.open_up(&state)?;
            if walk(&state)?.iter().any(|(path, what)| !needless(path, *what)) {
                self.can_keep()?;
                self.room()?;
            }
            fs::create_dir_all(staging.join("characters"))?;
            // The new world comes with its locks held, until all is done.
            self.inside(&staging)
        })();
        let _new = prepared.inspect_err(|_| drop(remove(&staging)))?;
        sync_folders(&staging)?;
        rename(&staging, &ready)?;
        // No flush between the two moves, so that the time without a world is short.
        if had && let Err(error) = move_now(&state, &replaced) {
            // In one step: half deleted, it could still be taken for a world.
            rename(&ready, &staging)?;
            remove(&staging)?;
            return Err(error.into());
        }
        let done = rename(&ready, &state).map_err(Error::from).and_then(|()| self.finish());
        if done.is_err() && ready.exists() && state.exists() {
            // Only an older server gets in between: it made a world, and holds it. The next operation
            // goes on from here.
            return Err(Error::Running);
        }
        done.or_else(|error| self.undo().and(Err(error)))
    }

    /// Everything that [`Self::put_away`] takes files out of must be writable, and so must the world's
    /// own folder: macOS moves no other to a new place. The player's own folders are made so.
    fn open_up(&self, world: &Path) -> Result<()> {
        let files = walk(world)?;
        let moves = |(path, what): &&(String, Kind)| *what == Kind::Local || needless(path, *what);
        // With nothing else in it, the whole folder is deleted.
        let all = files.iter().all(|file| moves(&file));
        let from = files.iter().filter(|(_, what)| all || *what == Kind::Local);
        let mut folders: BTreeSet<&Path> = from.flat_map(|(path, _)| Path::new(path).ancestors().skip(1)).collect();
        folders.insert(Path::new(""));
        for folder in folders.into_iter().map(|folder| world.join(folder)).filter(|folder| folder.exists()) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut may = fs::metadata(&folder)?.permissions();
                if may.mode() & 0o700 != 0o700 {
                    may.set_mode(may.mode() | 0o700);
                    fs::set_permissions(&folder, may).map_err(|error| named(&folder, error))?;
                }
            }
            // It may be another user's: only trying tells.
            let trial = folder.join(TRIAL);
            remove(&trial).and_then(|()| File::create_new(&trial)).and_then(|_| remove(&trial)).map_err(|error| named(&folder, error))?;
        }
        Ok(())
    }

    /// The replaced world goes to the backups. Staff logs, savestates and the like stay with the
    /// device: they move on to the present world, so that no backup holds another copy. If nothing
    /// is left then, there was no world.
    fn put_away(&self, replaced: &Path) -> Result<Option<PathBuf>> {
        self.open_up(replaced)?;
        for (path, what) in walk(replaced)? {
            let to = self.state().join(&path);
            if what == Kind::Local && !to.exists() {
                if let Some(folder) = to.parent() {
                    fs::create_dir_all(folder)?;
                }
                move_now(&replaced.join(&path), &to)?;
            }
        }
        if walk(replaced)?.iter().all(|(path, what)| needless(path, *what)) {
            // In one step, so that a failure leaves all of it or nothing.
            let gone = self.root.join("state.incoming");
            rename(replaced, &gone)?;
            self.discard(&gone)?;
            return Ok(None);
        }
        self.to_backups(replaced).map(Some)
    }

    /// Old worlds are never deleted to make room: the player must.
    fn room(&self) -> Result<()> {
        let kept = size(&self.backups_dir())?;
        if kept >= MAX_BACKUPS { Err(Error::BackupsFull(kept >> 20)) } else { Ok(()) }
    }

    /// The replaced world is put away last. Try it with an empty folder while nothing has moved.
    fn can_keep(&self) -> Result<()> {
        let (backups, probe) = (self.backups_dir(), self.backups_dir().join(PROBE));
        let trial = self.root.join("state.incoming").join(PROBE);
        let tried = (|| {
            fs::create_dir_all(&backups)?;
            remove(&probe)?;
            fs::create_dir_all(&trial)?;
            rename(&trial, &probe)?;
            fs::remove_dir(&probe)
        })();
        Ok(tried.map_err(|error| named(&backups, error))?)
    }

    fn to_backups(&self, from: &Path) -> Result<PathBuf> {
        let revision = lineage(from).ok().flatten().map_or_else(|| "unknown".into(), |known| known.tip.revision.to_string());
        fs::create_dir_all(self.backups_dir()).map_err(|error| named(&self.backups_dir(), error))?;
        let name = format!("{}-{revision}", now());
        let mut to = self.backups_dir().join(&name);
        let mut count = 1;
        while to.exists() {
            count += 1;
            to = self.backups_dir().join(format!("{name}-{count}"));
        }
        rename(from, &to).map_err(|error| named(&to, error))?;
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

/// See [`World::without`]. The receiver cannot tell a lost save from a choice made on the other device, so
/// the player is asked. Refused is only a later revision that would leave nobody's progress.
fn lacks(theirs: &Snapshot, mine: &Snapshot) -> Result<Vec<String>> {
    let accounts = theirs.accounts()?;
    // Of two world numbers, one may have lost its history. A number alone may be anybody's then.
    let without = match theirs.header.world == mine.header.world {
        true => accounts.without(&theirs.header.files, &saved(&mine.header.files)),
        false => theirs.without_by_name(mine)?,
    };
    if theirs.header.replaces(&mine.header) {
        accounts.check_left(&theirs.header.files, &without)?;
    }
    Ok(without)
}

/// The same with no world to compare with.
fn unsaved(theirs: &Snapshot) -> Result<Vec<String>> {
    let accounts = theirs.accounts()?;
    let all = accounts.listed().map(|(guid, _)| guid).collect();
    Ok(accounts.without(&theirs.header.files, &all))
}

fn entries(files: &Files) -> Vec<Entry> {
    let entry = |(path, bytes): (&String, &Vec<u8>)| Entry {
        path: path.clone(),
        size: bytes.len() as u32,
        sha256: hex(&sha256(bytes)),
    };
    files.iter().map(entry).collect()
}

fn named(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// No file can be deleted from a folder that is not. What fails here, the deletion reports. Links are
/// not followed.
#[cfg(unix)]
fn writable(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            writable(&entry.path());
        }
    }
}

fn free(lock: &File) -> Result<()> {
    match lock.try_lock() {
        Ok(()) => Ok(()),
        Err(TryLockError::WouldBlock) => Err(Error::Running),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Locks, leftovers and the lists that an import copies: a folder with nothing else was no world.
fn needless(path: &str, what: Kind) -> bool {
    what == Kind::Junk || LISTS.contains(&path)
}

/// Never take a world for none: it would be replaced without a question.
fn saves(files: &[(String, Kind)]) -> bool {
    files.iter().any(|(path, what)| *what == Kind::Progress && path.starts_with("characters/"))
}

/// Neither accounts nor a save, nor anything that the player or the server may still make use of: what
/// was left when most of a refused world could be deleted. As a world it would be an empty one.
fn remainder(state: &Path) -> bool {
    let nobody = |(path, what): &(String, Kind)| needless(path, *what) || *what == Kind::Progress && !path.starts_with("characters/");
    !state.join(accounts::FILE).exists() && walk(state).is_ok_and(|files| files.iter().all(nobody))
}

/// Every file under `state/`, links refused.
fn walk(state: &Path) -> Result<Vec<(String, Kind)>> {
    let mut found = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(state.join(&folder)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound && folder.is_empty() => return Ok(found),
            Err(error) => return Err(named(&state.join(&folder), error).into()),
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

pub(crate) fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut file = File::create_new(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// A copy says nothing about when its world was played. The server's next save does.
fn never_played(file: &Path) -> io::Result<()> {
    File::options().write(true).open(file)?.set_modified(UNIX_EPOCH)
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
        Err(error) => return Err(named(state, error).into()),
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
    let written = remove(&fresh).and_then(|()| write_new(&fresh, &bytes)).and_then(|()| rename(&fresh, &state.join(LINEAGE)));
    Ok(written.map_err(|error| named(state, error))?)
}

pub(crate) fn remove(path: &Path) -> io::Result<()> {
    let gone = patiently(|| if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) });
    gone.or_else(|error| if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) })
}

pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    move_now(from, to)?;
    settled(to)
}

fn move_now(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// Virus scanners hold new files on Windows for a moment (as in `character_store::replace_bytes`).
fn patiently(act: impl Fn() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..20 {
        match act() {
            Err(error) if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32)) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            done => return done,
        }
    }
    act()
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
