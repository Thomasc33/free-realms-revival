//! What is on disk, and the threads that bring the rest.
//!
//! ```text
//! <folder>/<id>/client, server   the game's files; <id> is of the plan and the release together
//! <folder>/<id>/journal          what of them is there, while it is being fetched
//! <folder>/<id>/taken            what of them was moved here from an earlier version, a line "<its id> <path>" each
//! <folder>/<id>/complete         written last, after everything was read back and checked
//! <folder>/<tag>.json, .sig      the release's signed list
//! ```
//!
//! A folder without `complete` is never played, so a half-made update cannot be. An update is a new
//! folder, and takes over from the old one what is the same. On Apple's file system that is a copy which takes no
//! space, so the old version stays whole until [`Fetcher::tidy`]. Elsewhere a copy would take the whole game's space
//! once more, and Android allows apps no hard links: there the files are moved. `taken` is written before the first of
//! them, and a move is there or not, so whenever the app is ended they can all go back ([`Fetcher::go_back`]).
//!
//! A folder that the player brought is played where it is. What it lacks can be fetched into it ([`Fetcher::bring`]),
//! unless its content is of another release ([`Fetcher::foreign`]).
//!
//! Nothing compressed is ever on disk: a chunk is checked and unpacked in memory. A file of the
//! release grows as `<name>.part`. The player's save is elsewhere, and nothing here knows where.
use crate::{
    hex,
    net::{self, Ask, CONNECTIONS, Fault, Sources},
    plan::{File as Listed, Part, Plan},
    release::{self, Entry},
    sha256,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime},
};

/// (R) Space to leave free, for the save and for the phone itself.
const RESERVE: u64 = 300 << 20;
/// (R) How often in a row the host may fail, over all connections: about two minutes.
const HOST_TRIES: u32 = 12;
/// Beside a name while a copy is being made, so half a copy never has the name itself.
const COPY: &str = "copy";
/// (R) How many missing files are named; the others are only counted.
const NAMED: usize = 4;
/// The state of a copied folder's content files, and whether they are another release's.
type Judged = (PathBuf, Vec<Option<(u64, Option<SystemTime>)>>, bool);
/// How often one file may arrive damaged.
const DAMAGED_TRIES: u32 = 3;
const LONGEST_WAIT: Duration = Duration::from_secs(30);

#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Nothing runs: not started, or paused.
    #[default]
    Idle,
    /// Asking what is in the release.
    Listing,
    /// Looking for what is already here.
    Comparing,
    Downloading,
    /// Goes on by itself; [`Status::problem`] says what it waits for.
    Waiting,
    /// Reading everything back before it may be played.
    Checking,
    Ready,
    Failed,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Problem {
    #[default]
    None,
    /// [`Status::need`] more bytes have to be free.
    NoSpace,
    Offline,
    /// Only mobile data is there, and it was not allowed.
    NotAllowed,
    /// The host does not answer, or no longer has the files.
    Host,
    /// A file came damaged each time.
    Damaged,
    /// The release's list is not signed by the release key, or not for this app.
    Release,
    /// The disk cannot be read or written.
    Disk,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    pub problem: Problem,
    /// Bytes of the phase: to download, or to read while comparing and checking.
    pub done: u64,
    pub total: u64,
    /// Bytes too few on the disk after [`Problem::NoSpace`]. While idle, bytes that have to be free.
    pub need: u64,
    /// Bytes the missing files take on disk, as it was known at first.
    pub disk: u64,
}

/// Why the work ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Stopped,
    Failed(Problem),
}

/// What went wrong with one file.
enum Trouble {
    Net(Fault),
    Disk(io::Error),
}

impl From<Fault> for Trouble {
    fn from(fault: Fault) -> Self {
        Self::Net(fault)
    }
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        Self::Disk(error)
    }
}

impl From<io::Error> for End {
    fn from(error: io::Error) -> Self {
        log::error!("download: {error}");
        Self::Failed(if error.kind() == io::ErrorKind::StorageFull { Problem::NoSpace } else { Problem::Disk })
    }
}

/// One version of the game: chunks first, then the release's files, numbered through.
struct Version {
    folder: PathBuf,
    files: Vec<Entry>,
    /// In a player's own folder: the client files that it lacks. No other is touched.
    only: Option<HashSet<usize>>,
}

/// An earlier version, and the lines of [`Shared::contents`] that it has.
struct Donor {
    folder: PathBuf,
    has: HashSet<String>,
}

/// A file of the version to be made, and what it has to contain.
struct Wanted {
    /// Below the version's folder.
    path: String,
    size: u64,
    lines: Vec<String>,
}

impl Donor {
    /// Whether the file here is the wanted one.
    fn has_same(&self, file: &Wanted) -> bool {
        file.lines.iter().all(|line| self.has.contains(line)) && fs::metadata(self.folder.join(&file.path)).is_ok_and(|f| f.len() == file.size)
    }

    /// Whether a copy of the file here saves some of the download.
    fn helps(&self, file: &Wanted) -> bool {
        (self.has.is_empty() || file.lines.iter().any(|line| self.has.contains(line))) && self.folder.join(&file.path).exists()
    }
}

/// What a player's own folder lacks: client files by their number in the plan, and the server's.
#[derive(Default)]
struct Lack {
    client: HashSet<usize>,
    server: HashSet<String>,
}

impl Version {
    /// Where a file of the release grows.
    fn part(&self, entry: &Entry) -> PathBuf {
        self.folder.join("server").join(format!("{}.part", entry.path))
    }

    /// Where a client file is written. In a player's own folder it grows beside its place, and `None` is left alone.
    fn client(&self, plan: &Plan, file: usize) -> Option<PathBuf> {
        let path = &plan.files[file].path;
        match &self.only {
            None => Some(self.folder.join("client").join(path)),
            Some(only) => only.contains(&file).then(|| self.folder.join("client").join(format!("{path}.part"))),
        }
    }
}

struct Shared {
    root: PathBuf,
    sources: Sources,
    status: Mutex<Status>,
    /// The player's wish to pause, and a worker's failure that ends the others.
    stop: AtomicBool,
    halt: AtomicBool,
    mobile_data: AtomicBool,
    /// Bytes of the file each worker is at.
    moving: [AtomicU64; CONNECTIONS],
    /// The furthest byte of that file so far, over all tries.
    furthest: [AtomicU64; CONNECTIONS],
    failures: AtomicU32,
    hold: Mutex<Option<Instant>>,
    judged: Mutex<Option<Judged>>,
}

pub struct Fetcher {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    disk: u64,
    /// The player's own folder, if that is what is made whole.
    own: Option<PathBuf>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Fetcher {
    /// Look at what `root` has. It holds the downloads and nothing else.
    pub fn new(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        Self::with(root, Sources::for_folder(root))
    }

    pub fn with(root: &Path, sources: Sources) -> io::Result<Self> {
        let shared = Shared {
            root: root.into(),
            sources,
            status: Mutex::default(),
            stop: AtomicBool::new(false),
            halt: AtomicBool::new(false),
            mobile_data: AtomicBool::new(false),
            moving: Default::default(),
            furthest: Default::default(),
            failures: AtomicU32::new(0),
            hold: Mutex::default(),
            judged: Mutex::default(),
        };
        let ([done, total], disk) = shared.survey();
        let phase = if shared.current().is_some() { Phase::Ready } else { Phase::Idle };
        *lock(&shared.status) = Status { phase, done, total, ..Status::default() };
        Ok(Self { shared: Arc::new(shared), worker: None, disk, own: None })
    }

    /// Whether `own`, a folder that the player copied, has the content of another release than the
    /// server in this app is made for, or damaged content. Single files of this release would only break it: it is
    /// left alone, and the player needs this app's own copy.
    pub fn foreign(&self, own: &Path) -> bool {
        self.shared.foreign(own)
    }

    /// Names what `own` lacks, a folder with the `client` and `server` that the player copied; `None` if that is
    /// nothing, or if it is no such folder. Looks at names and sizes only.
    pub fn lacks(&self, own: &Path) -> Option<String> {
        if !own.join("client").is_dir() || !own.join("server/content").is_dir() {
            return None;
        }
        let (plan, lack) = (&self.shared.sources.plan, self.shared.lack(own));
        let client = plan.files.iter().enumerate().filter(|(n, _)| lack.client.contains(n)).map(|(_, file)| ("client", file));
        let server = plan.server.iter().filter(|file| lack.server.contains(&file.path)).map(|file| ("server", file));
        let mut files: Vec<_> = client.chain(server).collect();
        files.sort_by_key(|(_, file)| std::cmp::Reverse(file.size));
        let names: Vec<_> = files.iter().take(NAMED).map(|(folder, file)| format!("{folder}/{}", file.path)).collect();
        let more = files.len() - names.len();
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        match files.len() {
            0 => None,
            1 => Some(format!("1 file is missing: {}.", names[0])),
            n => Some(format!("{n} files are missing: {}{more}.", names.join(", "))),
        }
    }

    /// From now on [`Self::start`] fetches what `own` lacks, into it, or again this app's own copy of the files; also
    /// if `own` is [`Self::foreign`].
    pub fn bring(&mut self, own: Option<&Path>) {
        let own = own.filter(|own| !self.shared.foreign(own));
        if own.is_none() && self.own.is_none() {
            return;
        }
        self.pause();
        self.wait();
        self.own = own.map(Path::to_owned);
        let shared = &self.shared;
        let (total, phase);
        (total, self.disk, phase) = match own {
            Some(own) => {
                let (plan, lack) = (&shared.sources.plan, shared.lack(own));
                let sizes = |files: &[Listed], there: &dyn Fn(usize, &Listed) -> bool| {
                    files.iter().enumerate().filter(|(n, file)| there(*n, file)).map(|(_, file)| file.size).sum::<u64>()
                };
                let server = sizes(&plan.server, &|_, file| lack.server.contains(&file.path));
                let wire = shared.chunks_of(&lack).iter().map(|&item| shared.wire(None, item)).sum::<u64>();
                ([0, wire + server], sizes(&plan.files, &|n, _| lack.client.contains(&n)) + server, Phase::Idle)
            }
            None => {
                let (counted, disk) = shared.survey();
                (counted, disk, if shared.current().is_some() { Phase::Ready } else { Phase::Idle })
            }
        };
        *lock(&shared.status) = Status { phase, done: total[0], total: total[1], ..Status::default() };
    }

    /// The folder with this app's version of the files, complete and checked.
    pub fn folder(&self) -> Option<PathBuf> {
        self.shared.current()
    }

    /// The folder of an earlier version. Some of its files may be in an unfinished update, see [`Self::go_back`].
    pub fn older(&self) -> Option<PathBuf> {
        let ours = self.shared.version_line();
        let earlier = |folder: &PathBuf| whole(folder).is_some_and(|version| version != ours) || self.shared.gave(folder);
        self.shared.versions().into_iter().find(earlier)
    }

    /// Whether the server in this app can play with the older files: they are of a release that differs in the patch
    /// number only, which changes neither the saves nor what they name (`packaging/RELEASE.md`). With any others it
    /// could spoil the player's world.
    pub fn older_plays(&self) -> bool {
        let text = self.older().and_then(|folder| fs::read_to_string(folder.join("complete")).ok()).unwrap_or_default();
        let old = text.lines().next().and_then(|line| minor(line.split_once(' ')?.1));
        old.is_some() && old == minor(&self.shared.sources.plan.release)
    }

    /// Give up on the update for now, and make the older version whole again. What was fetched stays for another time.
    /// `None` if the server in this app must not play with it.
    pub fn go_back(&mut self) -> Option<PathBuf> {
        if !self.older_plays() {
            return None;
        }
        self.pause();
        self.wait();
        let older = self.older()?;
        if let Err(error) = self.shared.give_back(&older) {
            log::error!("download: {error}");
        }
        let (counted, disk) = self.shared.survey();
        self.disk = disk;
        *lock(&self.shared.status) = Status { done: counted[0], total: counted[1], ..Status::default() };
        whole(&older).map(|_| older)
    }

    /// Fetch what is missing, on a thread of its own. `repair` first reads all that is there.
    pub fn start(&mut self, mobile_data: bool, repair: bool) {
        self.pause();
        self.wait();
        let shared = self.shared.clone();
        shared.stop.store(false, Relaxed);
        shared.mobile_data.store(mobile_data, Relaxed);
        shared.failures.store(0, Relaxed);
        *lock(&shared.hold) = None;
        shared.phase(Phase::Listing);
        let own = self.own.clone();
        self.worker = Some(std::thread::spawn(move || {
            let begun = *lock(&shared.status);
            let end = own.as_ref().map_or_else(|| shared.run(repair), |own| shared.fill(own));
            // A phase that reads counts what it reads, which is not what is still to come.
            let reads = matches!(lock(&shared.status).phase, Phase::Comparing | Phase::Checking);
            let counted = match (&end, reads, &own) {
                (Err(_), true, None) => Some(shared.survey().0),
                (Err(_), true, Some(_)) => Some([begun.done, begun.total]),
                _ => None,
            };
            let mut status = lock(&shared.status);
            if let Some([done, total]) = counted {
                (status.done, status.total) = (done, total);
            }
            log::info!("download: {end:?} at {} of {}", status.done, status.total);
            (status.phase, status.problem) = match end {
                Ok(()) => (Phase::Ready, Problem::None),
                Err(End::Stopped) => (Phase::Idle, Problem::None),
                Err(End::Failed(problem)) => (Phase::Failed, problem),
            };
        }));
    }

    /// Stop soon. Everything fetched stays.
    pub fn pause(&self) {
        self.shared.stop.store(true, Relaxed);
    }

    /// Return when the thread has ended.
    pub fn wait(&mut self) {
        if self.worker.take().is_some_and(|worker| worker.join().is_err()) {
            self.shared.fail(Problem::Disk);
        }
    }

    pub fn status(&self) -> Status {
        let mut status = Status { disk: self.disk, ..*lock(&self.shared.status) };
        if status.phase == Phase::Idle {
            status.need = self.disk + RESERVE;
        }
        if matches!(status.phase, Phase::Downloading | Phase::Waiting) {
            status.done += self.shared.moving.iter().map(|bytes| bytes.load(Relaxed)).sum::<u64>();
        }
        status
    }

    /// Remove earlier versions. Only when this one is complete, and nothing reads the others.
    pub fn tidy(&self) {
        let Some(current) = self.shared.current() else { return };
        for folder in self.shared.versions().into_iter().filter(|folder| *folder != current) {
            discard(&folder);
        }
        for left in ["journal", "taken"] {
            let _ = fs::remove_file(current.join(left));
        }
    }
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        self.pause();
        self.wait();
    }
}

/// The marker goes first, so what is left after a crash is not taken for a game.
fn discard(folder: &Path) {
    let _ = fs::remove_file(folder.join("complete"));
    if let Err(error) = fs::remove_dir_all(folder) {
        log::warn!("download: {}: {error}", folder.display());
    }
}

/// The first line of `complete`, if every file it lists has its size.
fn whole(folder: &Path) -> Option<String> {
    let text = fs::read_to_string(folder.join("complete")).ok()?;
    let mut lines = text.lines();
    let version = lines.next()?.to_owned();
    lines
        .all(|line| {
            line.split_once(' ').is_some_and(|(size, path)| {
                fs::metadata(folder.join(path)).is_ok_and(|file| file.len().to_string() == size)
            })
        })
        .then_some(version)
}

/// What a version was made of, see [`Shared::contents`].
fn listed(folder: &Path) -> HashSet<String> {
    fs::read_to_string(folder.join("list")).unwrap_or_default().lines().map(str::to_owned).collect()
}

/// The major and minor number of a release's tag.
fn minor(tag: &str) -> Option<(u32, u32)> {
    let mut numbers = tag.strip_prefix('v')?.split('.').map(|n| n.parse().ok());
    Some((numbers.next()??, numbers.next()??))
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(ending);
    name.into()
}

/// What a file has on disk already. Its holes take nothing.
fn taken_up(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).map_or(0, |file| (file.blocks() * 512).min(file.len()))
}

/// Replace a small file at once or not at all.
fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(new, path)
}

/// Write or read at a place, on a handle of its own.
fn at(file: &mut File, place: u64) -> io::Result<&mut File> {
    file.seek(SeekFrom::Start(place))?;
    Ok(file)
}

fn hash_file(path: &Path) -> io::Result<String> {
    let (mut file, mut hash) = (File::open(path)?, Sha256::new());
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(&hash.finalize())),
            n => hash.update(&buffer[..n]),
        }
    }
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Relaxed) || self.halt.load(Relaxed)
    }

    fn phase(&self, phase: Phase) {
        let mut status = lock(&self.status);
        (status.phase, status.problem) = (phase, Problem::None);
    }

    fn fail(&self, problem: Problem) {
        let mut status = lock(&self.status);
        (status.phase, status.problem) = (Phase::Failed, problem);
    }

    /// Start counting again, for a phase that reads.
    fn count(&self, phase: Phase, total: u64) {
        *lock(&self.status) = Status { phase, total, ..Status::default() };
    }

    fn version_line(&self) -> String {
        format!("{} {}", self.sources.plan.id, self.sources.plan.release)
    }

    /// Every version's folder, complete or not. Their names are 16 hex digits.
    fn versions(&self) -> Vec<PathBuf> {
        let ours = |name: &str| name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit());
        let entries = fs::read_dir(&self.root).into_iter().flatten().flatten();
        entries.filter(|e| e.file_name().to_str().is_some_and(ours)).map(|e| e.path()).collect()
    }

    fn current(&self) -> Option<PathBuf> {
        let line = self.version_line();
        self.versions().into_iter().find(|folder| whole(folder).is_some_and(|version| version == line))
    }

    fn list_paths(&self) -> [PathBuf; 2] {
        let tag = &self.sources.plan.release;
        [self.root.join(format!("{tag}.json")), self.root.join(format!("{tag}.sig"))]
    }

    /// The release's list as it was fetched before. The signature is checked every time.
    fn kept_version(&self) -> Option<Version> {
        let [list, signature] = self.list_paths();
        let (list, signature) = (fs::read(list).ok()?, fs::read(signature).ok()?);
        self.version(&list, &signature).ok()
    }

    fn version(&self, list: &[u8], signature: &[u8]) -> Result<Version, &'static str> {
        let Sources { plan, key, .. } = &self.sources;
        let files = release::read(key, &plan.release, list, signature)?;
        let id = sha256(format!("{} {}", plan.id, sha256(list)).as_bytes());
        Ok(Version { folder: self.root.join(&id[..16]), files, only: None })
    }

    /// Bytes fetched and to fetch, and what the rest takes on disk, as far as that is known without
    /// reading the files.
    fn survey(&self) -> ([u64; 2], u64) {
        let plan = &self.sources.plan;
        let version = self.kept_version();
        let version = version.as_ref();
        let count = plan.chunks.len() + version.map_or(0, |v| v.files.len());
        let disk = |items: &[usize]| items.iter().map(|&item| self.size(version, item)).sum::<u64>();
        if let Some((version, journal)) = version.and_then(|v| Some((v, Journal::read(self, v)?))) {
            let (done, total) = journal.progress(self, version);
            return ([done, total], disk(&journal.missing()));
        }
        let kept = self.versions().into_iter().filter(|f| whole(f).is_some() || self.gave(f) || version.is_some_and(|v| v.folder == *f));
        let here: HashSet<String> = kept.flat_map(|folder| listed(&folder)).collect();
        let missing = |item: &usize| !self.contents(version, *item).iter().all(|line| here.contains(line));
        let missing: Vec<usize> = (0..count).filter(missing).collect();
        // Until the release's list is here, the plan's own copy of it says what an earlier version has of it.
        let new = |file: &&Listed| !file.sha256.as_ref().is_some_and(|hash| here.contains(&format!("{hash} {}", file.path)));
        let unlisted = match version {
            Some(_) => 0,
            None if plan.server.is_empty() => plan.release_bytes,
            None => plan.server.iter().filter(new).map(|file| file.size).sum(),
        };
        let total = missing.iter().map(|&item| self.wire(version, item)).sum::<u64>() + unlisted;
        let disk = if self.sources.clones { disk(&missing) } else { self.takes(version, &self.donors(version)) };
        ([0, total], disk + unlisted)
    }

    /// The earlier versions that are whole, or can be again, and what they have.
    fn donors(&self, version: Option<&Version>) -> Vec<Donor> {
        let others = self.versions().into_iter().filter(|folder| version.is_none_or(|v| v.folder != *folder));
        let others = others.filter(|folder| whole(folder).is_some() || self.gave(folder));
        others.map(|folder| Donor { has: listed(&folder), folder }).collect()
    }

    /// Where the contents of an item go on disk, by the item's files.
    fn wanted(&self, version: Option<&Version>) -> Vec<Wanted> {
        let plan = &self.sources.plan;
        let client = plan.files.iter().map(|file| Wanted { path: format!("client/{}", file.path), size: file.size, lines: vec![] });
        let mut wanted: Vec<Wanted> = client.collect();
        for (item, chunk) in plan.chunks.iter().enumerate() {
            for (part, line) in chunk.parts.iter().zip(self.contents(version, item)) {
                wanted[part.file].lines.push(line);
            }
        }
        for (n, file) in version.iter().flat_map(|v| v.files.iter().enumerate()) {
            let lines = self.contents(version, plan.chunks.len() + n);
            wanted.push(Wanted { path: format!("server/{}", file.path), size: file.size, lines });
        }
        wanted
    }

    /// Bytes that a version not laid out yet will take where a copy costs its size. What an earlier one has just the
    /// same is moved. Everything else is made anew while the earlier one stays, so it can come back.
    fn takes(&self, version: Option<&Version>, donors: &[Donor]) -> u64 {
        let folders = self.versions().into_iter().filter(|folder| !donors.iter().any(|donor| donor.folder == *folder));
        let unfinished: Vec<_> = folders.collect();
        let new = self.wanted(version).into_iter().filter(|file| !donors.iter().any(|donor| donor.has_same(file)));
        new.map(|file| {
            let there = unfinished.iter().map(|folder| taken_up(&folder.join(&file.path))).max().unwrap_or(0);
            file.size.saturating_sub(there)
        })
        .sum()
    }

    /// The unfinished updates with files from `folder`, and which those are.
    fn takers(&self, folder: &Path) -> Vec<(PathBuf, Vec<String>)> {
        let Some(id) = folder.file_name().and_then(|name| name.to_str()).filter(|_| folder.join("complete").exists()) else { return vec![] };
        let unfinished = self.versions().into_iter().filter(|taker| taker != folder && !taker.join("complete").exists());
        let taken = unfinished.filter_map(|taker| {
            let text = fs::read_to_string(taker.join("taken")).ok()?;
            let ours = text.lines().filter_map(|line| line.split_once(' ')).filter(|(from, _)| *from == id);
            Some((taker, ours.map(|(_, path)| path.to_owned()).collect()))
        });
        taken.collect()
    }

    /// Whether an earlier version is whole but for what an unfinished update took from it.
    fn gave(&self, folder: &Path) -> bool {
        let takers = self.takers(folder);
        let text = fs::read_to_string(folder.join("complete")).unwrap_or_default();
        let there = |size: &str, path: &str, folder: &Path| fs::metadata(folder.join(path)).is_ok_and(|file| file.len().to_string() == size);
        !takers.is_empty()
            && text.lines().skip(1).filter_map(|line| line.split_once(' ')).all(|(size, path)| {
                there(size, path, folder)
                    || takers.iter().any(|(taker, paths)| paths.iter().any(|taken| taken == path) && there(size, path, taker))
            })
    }

    /// Move back what updates took from `folder`. They have to be laid out again afterwards.
    fn give_back(&self, folder: &Path) -> io::Result<()> {
        for (taker, paths) in self.takers(folder) {
            fs::remove_file(taker.join("journal")).or_else(absent)?;
            for path in paths {
                let (from, to) = (taker.join(&path), folder.join(&path));
                if !to.exists() && from.exists() {
                    fs::rename(from, to)?;
                }
            }
            fs::remove_file(taker.join("taken")).or_else(absent)?;
        }
        Ok(())
    }

    /// What an item leaves on disk, one line each: two versions with the same line share it.
    fn contents(&self, version: Option<&Version>, item: usize) -> Vec<String> {
        let plan = &self.sources.plan;
        match (plan.chunks.get(item), version) {
            (Some(chunk), _) => {
                let line = |part: &Part| format!("{} {} {}", part.sha256, part.to, plan.files[part.file].path);
                chunk.parts.iter().map(line).collect()
            }
            (None, Some(version)) => {
                let file = &version.files[item - plan.chunks.len()];
                vec![format!("{} {}", file.sha256, file.path)]
            }
            (None, None) => vec![],
        }
    }

    fn wire(&self, version: Option<&Version>, item: usize) -> u64 {
        let chunks = &self.sources.plan.chunks;
        match chunks.get(item) {
            Some(chunk) => chunk.wire,
            None => version.map_or(0, |v| v.files[item - chunks.len()].size),
        }
    }

    /// What an item takes on disk.
    fn size(&self, version: Option<&Version>, item: usize) -> u64 {
        match self.sources.plan.chunks.get(item) {
            Some(chunk) => chunk.parts.iter().map(|part| part.length as u64).sum(),
            None => self.wire(version, item),
        }
    }

    // MARK: The work

    fn run(&self, repair: bool) -> Result<(), End> {
        self.halt.store(false, Relaxed);
        let version = match self.kept_version() {
            Some(version) => version,
            None => self.fetch_list()?,
        };
        let count = self.sources.plan.chunks.len() + version.files.len();
        // A complete folder that lost something is repaired in place, and not played meanwhile.
        if version.folder.join("complete").exists() {
            if !repair && whole(&version.folder).is_some() {
                return Ok(());
            }
            fs::remove_file(version.folder.join("complete"))?;
            fs::remove_file(version.folder.join("journal")).or_else(absent)?;
        } else if repair {
            fs::remove_file(version.folder.join("journal")).or_else(absent)?;
        }
        let mut journal = match Journal::read(self, &version) {
            Some(journal) => journal,
            None => self.lay_out(&version)?,
        };
        for round in 0.. {
            let missing = journal.missing();
            if !missing.is_empty() {
                self.room_for(&version, &missing)?;
                let (done, total) = journal.progress(self, &version);
                *lock(&self.status) = Status { phase: Phase::Downloading, done, total, ..Status::default() };
                let shared = Mutex::new(&mut journal);
                self.pool(&missing, |lane, item| {
                    // Other apps use the space too. Say what all the rest needs, not just this file.
                    if self.room_for(&version, &[item]).is_err() {
                        self.room_for(&version, &lock(&shared).missing())?;
                    }
                    self.furthest[lane].store(0, Relaxed);
                    self.insist(lane, || self.fetch(&version, lane, item))?;
                    lock(&shared).set(item, State::Fetched)?;
                    lock(&self.status).done += self.wire(Some(&version), item);
                    self.moving[lane].store(0, Relaxed);
                    Ok(())
                })?;
            }
            // The check reads what belongs into a client file, and does not see what stands behind that.
            for (file, listed) in self.sources.plan.files.iter().enumerate() {
                let Some(path) = version.client(&self.sources.plan, file) else { continue };
                if fs::metadata(&path).is_ok_and(|there| there.len() > listed.size) {
                    log::warn!("download: {} is longer than it should be", listed.path);
                    OpenOptions::new().write(true).open(path)?.set_len(listed.size)?;
                }
            }
            let bad = self.unlike(&version, Phase::Checking, (0..count).collect())?;
            if bad.is_empty() {
                break;
            }
            log::warn!("download: {} pieces are not on disk as they were written", bad.len());
            if round == 1 {
                return Err(End::Failed(Problem::Disk));
            }
            for item in bad {
                journal.set(item, State::Missing)?;
            }
        }
        let sizes = self.sources.plan.files.iter().map(|file| format!("{} client/{}\n", file.size, file.path));
        let sizes = sizes.chain(version.files.iter().map(|file| format!("{} server/{}\n", file.size, file.path)));
        let text = format!("{}\n{}", self.version_line(), sizes.collect::<String>());
        put(&version.folder.join("complete"), text.as_bytes())?;
        // Never "ready" for what the next look would send here again.
        whole(&version.folder).map(drop).ok_or(End::Failed(Problem::Disk))
    }

    /// What is not in the player's own folder. The launcher changes some files, so another size says something only
    /// about those that nobody changes: there it is a copy that was cut off.
    fn lack(&self, own: &Path) -> Lack {
        let plan = &self.sources.plan;
        let lacks = |path: PathBuf, file: &Listed, fixed: bool| {
            fs::metadata(path).map_or(true, |there| !there.is_file() || fixed && there.len() < file.size)
        };
        let client = plan.files.iter().enumerate();
        let client = client.filter(|(_, file)| lacks(own.join("client").join(&file.path), file, file.path.ends_with(".pack")));
        let server = plan.server.iter();
        let server = server.filter(|file| lacks(own.join("server").join(&file.path), file, file.path.starts_with("terrain/")));
        Lack { client: client.map(|(n, _)| n).collect(), server: server.map(|file| file.path.clone()).collect() }
    }

    /// Whether the content in the player's own folder is not that of this app's release. What is missing there says
    /// nothing. Most differ in the size of some file; else all are read, and that once.
    fn foreign(&self, own: &Path) -> bool {
        let content = self.sources.plan.server.iter().filter(|file| file.path.starts_with("content/"));
        let content: Vec<_> = content.map(|file| (own.join("server").join(&file.path), file)).collect();
        let state = |path: &PathBuf| fs::metadata(path).ok().map(|there| (there.len(), there.modified().ok()));
        let states: Vec<_> = content.iter().map(|(path, _)| state(path)).collect();
        let there = || content.iter().zip(&states).filter_map(|((path, file), state)| state.map(|(size, _)| (path, file, size)));
        if there().any(|(_, file, size)| size != file.size) {
            return true;
        }
        let mut judged = lock(&self.judged);
        if let Some((folder, before, foreign)) = &*judged
            && (folder.as_path(), before) == (own, &states)
        {
            return *foreign;
        }
        let same = |path: &Path, file: &Listed| hash_file(path).is_ok_and(|hash| Some(hash) == file.sha256);
        let foreign = there().any(|(path, file, _)| !same(path, file));
        *judged = Some((own.into(), states, foreign));
        foreign
    }

    fn chunks_of(&self, lack: &Lack) -> Vec<usize> {
        let chunks = self.sources.plan.chunks.iter().enumerate();
        chunks.filter(|(_, chunk)| chunk.parts.iter().any(|part| lack.client.contains(&part.file))).map(|(n, _)| n).collect()
    }

    /// Bring what the player's own folder lacks. Each file gets its name when it is whole, and no other is touched.
    fn fill(&self, own: &Path) -> Result<(), End> {
        self.halt.store(false, Relaxed);
        let plan = &self.sources.plan;
        let lack = self.lack(own);
        let mut files = Vec::new();
        if !lack.server.is_empty() {
            files = self.kept_version().map_or_else(|| self.fetch_list(), Ok)?.files;
            files.retain(|file| lack.server.contains(&file.path));
        }
        let mut items = self.chunks_of(&lack);
        items.extend((0..files.len()).map(|n| plan.chunks.len() + n));
        let version = Version { folder: own.into(), files, only: Some(lack.client.clone()) };
        for &file in &lack.client {
            let part = version.client(plan, file).expect("it is lacking");
            fs::create_dir_all(part.parent().expect("inside the folder"))?;
            OpenOptions::new().write(true).create(true).truncate(false).open(part)?.set_len(plan.files[file].size)?;
        }
        // What an earlier try brought.
        let missing = self.unlike(&version, Phase::Comparing, items.clone())?;
        self.room_for(&version, &missing)?;
        self.count(Phase::Downloading, missing.iter().map(|&item| self.wire(Some(&version), item)).sum());
        self.pool(&missing, |lane, item| {
            self.furthest[lane].store(0, Relaxed);
            self.insist(lane, || self.fetch(&version, lane, item))?;
            lock(&self.status).done += self.wire(Some(&version), item);
            self.moving[lane].store(0, Relaxed);
            Ok(())
        })?;
        if !self.unlike(&version, Phase::Checking, items)?.is_empty() {
            return Err(End::Failed(Problem::Disk));
        }
        for &file in &lack.client {
            let part = version.client(plan, file).expect("it is lacking");
            fs::rename(part, own.join("client").join(&plan.files[file].path))?;
        }
        Ok(())
    }

    fn fetch_list(&self) -> Result<Version, End> {
        let Sources { plan, releases, .. } = &self.sources;
        let small = |name: &str, limit: u64| {
            self.insist(0, || {
                let url = format!("{releases}/{}/{name}", plan.release);
                let mut bytes = Vec::new();
                net::get(&self.ask(&url, 0, None, limit), |at, new| {
                    bytes.truncate(at as usize);
                    bytes.extend_from_slice(new);
                    Ok::<(), Trouble>(())
                })?;
                Ok(bytes)
            })
        };
        let list = small(release::MANIFEST, release::MANIFEST_LIMIT)?;
        let signature = small(release::SIGNATURE, 64)?;
        let version = self.version(&list, &signature).map_err(|error| {
            log::error!("download: release {}: {error}", plan.release);
            End::Failed(Problem::Release)
        })?;
        let paths = self.list_paths();
        put(&paths[0], &list)?;
        put(&paths[1], &signature)?;
        Ok(version)
    }

    fn ask<'a>(&'a self, url: &'a str, from: u64, size: Option<u64>, limit: u64) -> Ask<'a> {
        let mobile_data = self.mobile_data.load(Relaxed);
        Ask { url, from, size, limit, mobile_data, stop: [&self.stop, &self.halt] }
    }

    /// Make the version's folder, with everything the others have of it. If that cannot be done, they stay as they were.
    fn lay_out(&self, version: &Version) -> Result<Journal, End> {
        self.count(Phase::Comparing, 0);
        for folder in self.versions().into_iter().filter(|folder| *folder != version.folder) {
            self.give_back(&folder)?;
        }
        let donors = self.donors(Some(version));
        if !self.sources.clones {
            self.need(&self.root, self.takes(Some(version), &donors))?;
        }
        let new = !version.folder.exists();
        let mut copies = Vec::new();
        let there = self.take_over(version, &donors, &mut copies).inspect_err(|end| {
            // The next try goes on from a pause. Otherwise there is no use in what this one made.
            if *end == End::Stopped {
                return;
            }
            for donor in &donors {
                if let Err(error) = self.give_back(&donor.folder) {
                    log::error!("download: {error}");
                }
            }
            if new && donors.iter().all(|donor| whole(&donor.folder).is_some()) {
                discard(&version.folder);
            } else {
                copies.iter().for_each(|copy| drop(fs::remove_file(copy)));
            }
        })?;
        let plan = &self.sources.plan;
        let old = |item: &usize| match plan.chunks.get(*item) {
            Some(chunk) => chunk.parts.iter().any(|part| there[part.file]),
            None => there[plan.files.len() + item - plan.chunks.len()],
        };
        let count = plan.chunks.len() + version.files.len();
        let compare: Vec<usize> = (0..count).filter(old).collect();
        let bad: HashSet<usize> = self.unlike(version, Phase::Comparing, compare.clone())?.into_iter().collect();
        let lines: Vec<String> = (0..count).flat_map(|item| self.contents(Some(version), item)).collect();
        put(&version.folder.join("list"), lines.join("\n").as_bytes())?;
        let kept: Vec<usize> = compare.into_iter().filter(|item| !bad.contains(item)).collect();
        let journal = Journal::begin(version, count, &kept)?;
        // An update that was never finished has given what it had.
        let given = |folder: &PathBuf| *folder != version.folder && !donors.iter().any(|donor| donor.folder == *folder);
        self.versions().iter().filter(|folder| given(folder)).for_each(|folder| discard(folder));
        Ok(journal)
    }

    /// Bring what the others have into the version's folder, and tell for each file whether there is something at its
    /// place to compare. `copies` gets what this made that was not there before.
    fn take_over(&self, version: &Version, donors: &[Donor], copies: &mut Vec<PathBuf>) -> Result<Vec<bool>, End> {
        let others = self.versions().into_iter().filter(|folder| *folder != version.folder);
        let unfinished: Vec<PathBuf> = others.filter(|folder| !donors.iter().any(|donor| donor.folder == *folder)).collect();
        let files = self.wanted(Some(version));
        fs::create_dir_all(&version.folder)?;
        let moves = |file: &Wanted| donors.iter().find(|donor| !self.sources.clones && donor.has_same(file));
        let taken = files.iter().filter_map(|file| {
            let id = moves(file)?.folder.file_name()?.to_str()?;
            Some(format!("{id} {}\n", file.path))
        });
        let taken: String = taken.collect();
        if !taken.is_empty() {
            put(&version.folder.join("taken"), taken.as_bytes())?;
        }
        let mut there = Vec::new();
        for file in &files {
            if self.stopped() {
                return Err(End::Stopped);
            }
            let target = version.folder.join(&file.path);
            fs::create_dir_all(target.parent().expect("inside the version's folder"))?;
            if let Some(donor) = moves(file) {
                fs::rename(donor.folder.join(&file.path), &target)?;
            } else if !target.exists() {
                if let Some(donor) = donors.iter().find(|donor| donor.helps(file)) {
                    copies.push(target.clone());
                    let half = beside(&target, COPY);
                    let copied = fs::copy(donor.folder.join(&file.path), &half).and_then(|_| fs::rename(&half, &target));
                    copied.inspect_err(|_| drop(fs::remove_file(&half)))?;
                } else if let Some(other) = unfinished.iter().find(|folder| folder.join(&file.path).exists()) {
                    fs::rename(other.join(&file.path), &target)?;
                }
            }
            there.push(target.exists());
            // Chunks fill their places in any order. What is left out stays a hole.
            if file.path.starts_with("client/") {
                OpenOptions::new().write(true).create(true).truncate(false).open(target)?.set_len(file.size)?;
            }
        }
        Ok(there)
    }

    /// Those of `items` that are not on disk as they should be.
    fn unlike(&self, version: &Version, phase: Phase, items: Vec<usize>) -> Result<Vec<usize>, End> {
        self.count(phase, items.iter().map(|&item| self.size(Some(version), item)).sum());
        let bad = Mutex::new(Vec::new());
        self.pool(&items, |_, item| {
            if !self.matches(version, item).unwrap_or(false) {
                lock(&bad).push(item);
            }
            lock(&self.status).done += self.size(Some(version), item);
            Ok(())
        })?;
        Ok(bad.into_inner().unwrap_or_else(PoisonError::into_inner))
    }

    fn matches(&self, version: &Version, item: usize) -> io::Result<bool> {
        let plan = &self.sources.plan;
        let Some(chunk) = plan.chunks.get(item) else {
            let file = &version.files[item - plan.chunks.len()];
            let path = version.folder.join("server").join(&file.path);
            return Ok(fs::metadata(&path)?.len() == file.size && hash_file(&path)? == file.sha256);
        };
        for part in &chunk.parts {
            let Some(path) = version.client(plan, part.file) else { continue };
            let mut file = File::open(path)?;
            let mut bytes = vec![0; part.length];
            at(&mut file, part.to)?.read_exact(&mut bytes)?;
            if sha256(&bytes) != part.sha256 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// What an item still takes on disk: the start of a large file may be there already.
    fn rest(&self, version: &Version, item: usize) -> u64 {
        let size = self.size(Some(version), item);
        let Some(n) = item.checked_sub(self.sources.plan.chunks.len()) else { return size };
        size.saturating_sub(fs::metadata(version.part(&version.files[n])).map_or(0, |part| part.len()))
    }

    fn room_for(&self, version: &Version, missing: &[usize]) -> Result<(), End> {
        let mut need = missing.iter().map(|&item| self.rest(version, item)).sum::<u64>();
        if !self.sources.clones {
            // Where a copy has taken its space, writing over it takes none.
            let (plan, mut files) = (&self.sources.plan, HashMap::<usize, u64>::new());
            for part in missing.iter().filter_map(|&item| plan.chunks.get(item)).flat_map(|chunk| &chunk.parts) {
                *files.entry(part.file).or_default() += part.length as u64;
            }
            for (file, parts) in files {
                let holes = version.client(plan, file).map_or(0, |path| plan.files[file].size.saturating_sub(taken_up(&path)));
                need -= parts.saturating_sub(holes);
            }
        }
        self.need(&version.folder, need)
    }

    /// Whether so much more fits on the disk beside the reserve.
    fn need(&self, folder: &Path, bytes: u64) -> Result<(), End> {
        let need = bytes + RESERVE;
        match self.sources.free.or_else(|| net::free_space(folder)) {
            Some(free) if free < need => {
                lock(&self.status).need = need - free;
                Err(End::Failed(Problem::NoSpace))
            }
            _ => Ok(()),
        }
    }

    /// Work through `items` on a few threads. The first failure ends all of them.
    fn pool(&self, items: &[usize], work: impl Fn(usize, usize) -> Result<(), End> + Sync) -> Result<(), End> {
        let (next, end) = (AtomicUsize::new(0), Mutex::new(None));
        std::thread::scope(|scope| {
            for lane in 0..CONNECTIONS {
                let (next, end, work) = (&next, &end, &work);
                scope.spawn(move || {
                    while let Some(&item) = items.get(next.fetch_add(1, Relaxed)) {
                        let result = if self.stopped() { Err(End::Stopped) } else { work(lane, item) };
                        if let Err(error) = result {
                            lock(end).get_or_insert(error);
                            self.halt.store(true, Relaxed);
                            break;
                        }
                    }
                    self.moving[lane].store(0, Relaxed);
                });
            }
        });
        end.into_inner().unwrap_or_else(PoisonError::into_inner).map_or(Ok(()), Err)
    }

    /// Do it until it works, the player pauses, or it is hopeless. A failure holds back all
    /// connections, so a host in trouble is not pressed.
    fn insist<T>(&self, lane: usize, mut run: impl FnMut() -> Result<T, Trouble>) -> Result<T, End> {
        let mut damaged = 0;
        loop {
            while lock(&self.hold).is_some_and(|until| Instant::now() < until) {
                if self.stopped() {
                    return Err(End::Stopped);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let fault = match run() {
                Ok(value) => {
                    self.flows();
                    return Ok(value);
                }
                Err(Trouble::Disk(error)) => return Err(error.into()),
                Err(Trouble::Net(fault)) => fault,
            };
            self.moving[lane].store(0, Relaxed);
            let (problem, wait) = match fault {
                Fault::Stopped => return Err(End::Stopped),
                Fault::Offline => (Problem::Offline, Duration::from_secs(2)),
                Fault::NotAllowed => (Problem::NotAllowed, Duration::from_secs(2)),
                Fault::Damaged => {
                    damaged += 1;
                    log::warn!("download: a damaged file, time {damaged}");
                    if damaged == DAMAGED_TRIES {
                        return Err(End::Failed(Problem::Damaged));
                    }
                    (Problem::None, Duration::from_secs(damaged.into()))
                }
                Fault::Host(after) => {
                    let failures = self.failures.fetch_add(1, Relaxed) + 1;
                    if failures >= HOST_TRIES {
                        return Err(End::Failed(Problem::Host));
                    }
                    let wait = Duration::from_secs(1 << (failures / 2).min(5)).min(LONGEST_WAIT);
                    // A host that names a time gets it, within reason.
                    let wait = wait.max(Duration::from_secs(after.unwrap_or(0).min(120)));
                    (if failures > 2 { Problem::Host } else { Problem::None }, wait)
                }
            };
            if problem != Problem::None {
                let mut status = lock(&self.status);
                (status.phase, status.problem) = (Phase::Waiting, problem);
            }
            let until = Instant::now() + wait;
            let mut hold = lock(&self.hold);
            *hold = Some(hold.map_or(until, |before| before.max(until)));
        }
    }

    /// New bytes arrive, so the host works.
    fn flows(&self) {
        self.failures.store(0, Relaxed);
        let mut status = lock(&self.status);
        if status.phase == Phase::Waiting {
            (status.phase, status.problem) = (Phase::Downloading, Problem::None);
        }
    }

    fn fetch(&self, version: &Version, lane: usize, item: usize) -> Result<(), Trouble> {
        let plan = &self.sources.plan;
        let Some(chunk) = plan.chunks.get(item) else {
            return self.fetch_file(version, lane, &version.files[item - plan.chunks.len()]);
        };
        let mobile_data = self.mobile_data.load(Relaxed);
        let body = net::chunk(&self.sources, chunk, mobile_data, [&self.stop, &self.halt], |bytes| {
            self.moving[lane].store(bytes, Relaxed);
        })?;
        for part in &chunk.parts {
            let bytes = &body[part.from..part.from + part.length];
            if sha256(bytes) != part.sha256 {
                return Err(Fault::Damaged.into());
            }
            let Some(path) = version.client(plan, part.file) else { continue };
            let mut file = OpenOptions::new().write(true).open(path)?;
            at(&mut file, part.to)?.write_all(bytes)?;
            file.sync_data()?;
        }
        Ok(())
    }

    /// Release files are whole, and one has 255 MB: they grow on disk and go on where they were.
    fn fetch_file(&self, version: &Version, lane: usize, entry: &Entry) -> Result<(), Trouble> {
        let target = version.folder.join("server").join(&entry.path);
        let part = version.part(entry);
        fs::create_dir_all(target.parent().expect("inside the version's folder"))?;
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&part)?;
        let mut have = file.metadata()?.len();
        if have > entry.size {
            file.set_len(0)?;
            have = 0;
        }
        if have < entry.size {
            let (base, tag) = match &entry.upstream {
                Some(tag) => (&self.sources.upstream, tag),
                None => (&self.sources.releases, &self.sources.plan.release),
            };
            let url = format!("{base}/{tag}/{}", entry.asset);
            let mut end = u64::MAX;
            net::get(&self.ask(&url, have, Some(entry.size), entry.size), |place, new| {
                if place != end {
                    file.set_len(place)?;
                    at(&mut file, place)?;
                }
                file.write_all(new)?;
                end = place + new.len() as u64;
                // A host that starts over and breaks off again brings nothing new.
                if self.furthest[lane].fetch_max(end, Relaxed) < end {
                    self.flows();
                }
                self.moving[lane].store(end, Relaxed);
                Ok::<(), Trouble>(())
            })?;
        }
        file.sync_all()?;
        if hash_file(&part)? != entry.sha256 {
            fs::remove_file(&part)?;
            return Err(Fault::Damaged.into());
        }
        fs::rename(&part, &target)?;
        Ok(())
    }
}

fn absent(error: io::Error) -> io::Result<()> {
    if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Missing,
    /// It was here before, so it does not count as downloaded.
    Kept,
    Fetched,
}

/// One line for each item that is on disk. A line is added after the item's bytes are, and what
/// the lines say is checked once more before the version counts as complete.
struct Journal {
    file: File,
    state: Vec<State>,
}

impl Journal {
    fn begin(version: &Version, count: usize, kept: &[usize]) -> io::Result<Self> {
        let path = version.folder.join("journal");
        let text: String = kept.iter().map(|item| format!("kept {item} .\n")).collect();
        put(&path, text.as_bytes())?;
        let mut state = vec![State::Missing; count];
        kept.iter().for_each(|&item| state[item] = State::Kept);
        Ok(Self { file: OpenOptions::new().append(true).open(path)?, state })
    }

    /// `None` when the version was not laid out yet.
    fn read(shared: &Shared, version: &Version) -> Option<Self> {
        let path = version.folder.join("journal");
        let text = fs::read_to_string(&path).ok()?;
        let mut state = vec![State::Missing; shared.sources.plan.chunks.len() + version.files.len()];
        for line in text.lines() {
            // The app may have been ended in the middle of a line, which then lacks its full stop.
            let [kind, item, "."] = line.split(' ').collect::<Vec<_>>()[..] else { continue };
            if let Some(state) = item.parse().ok().and_then(|n: usize| state.get_mut(n)) {
                *state = match kind {
                    "kept" => State::Kept,
                    "got" => State::Fetched,
                    _ => State::Missing,
                };
            }
        }
        let mut file = OpenOptions::new().append(true).open(path).ok()?;
        if !text.is_empty() && !text.ends_with('\n') {
            file.write_all(b"\n").ok()?;
        }
        Some(Self { file, state })
    }

    fn set(&mut self, item: usize, state: State) -> io::Result<()> {
        self.state[item] = state;
        let kind = if state == State::Missing { "bad" } else { "got" };
        self.file.write_all(format!("{kind} {item} .\n").as_bytes())
    }

    fn missing(&self) -> Vec<usize> {
        (0..self.state.len()).filter(|&item| self.state[item] == State::Missing).collect()
    }

    /// Bytes fetched, and bytes this version needs from the hosts.
    fn progress(&self, shared: &Shared, version: &Version) -> (u64, u64) {
        let sum = |fetched: bool| {
            let items = self.state.iter().enumerate();
            let ours = items.filter(|(_, s)| **s == State::Fetched || (!fetched && **s == State::Missing));
            ours.map(|(item, _)| shared.wire(Some(version), item)).sum()
        };
        (sum(true), sum(false))
    }
}
