//! The player's world between this device and their PC: `savesync` on a thread, and what the screens
//! show of it. The code that the PC shows is a secret, so nothing here logs it, nor the world.
use crate::backup;
use freerealms_net::{Solo, SoloConfig, StartError, device_key};
use osfr_tools::{account_store::AccountStore, game_store, gameplay::Gameplay};
use savesync::{
    Access, Check, Choice, Device, Done, Error, Header, Id, Plan, Replace, Result, Sheet, Snapshot, Times, Transport, Version, World,
    carry_out,
    nearby::{Joined, join},
    plan,
};
use serde::Serialize;
use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
};

/// The tag of the release whose server is inside this app, set by `build.rs`.
const SERVER_RELEASE: &str = env!("FREEREALMS_SERVER_RELEASE");
/// The server's loaders run on a main thread on a PC; the system's default for others is smaller.
pub(crate) const STACK: usize = 8 << 20;
/// The most characters that one side of a question lists.
const LISTED: usize = 6;

/// Open the world for one task. This also finishes or undoes an import that was cut off, so it
/// comes before every start of the server.
pub(crate) fn open(config: &SoloConfig, device: &str, check: bool) -> Result<World> {
    let device = if device.is_empty() { backup::device_name() } else { device };
    let refused = |why: String| Error::Io(std::io::Error::other(why));
    let root = config.state.parent().ok_or_else(|| refused("the save folder has no parent".into()))?;
    let login_key = device_key(&config.device).map_err(refused)?;
    let device = Device { name: device.into(), server: server_release()?, login_key };
    let check = check.then(|| loads(config.content.clone()));
    Ok(World::open(root, device, check)?.with_content(config.content.clone()))
}

pub(crate) fn server_release() -> Result<Version> {
    SERVER_RELEASE.parse()
}

/// Whether the server's own loaders take a world, with the content that is here.
pub(crate) fn loads(content: std::path::PathBuf) -> Check {
    let load = move |state: &Path| -> std::result::Result<(), Box<dyn std::error::Error>> {
        let store = AccountStore::load(&state.join("identity.accounts.json"))?;
        for character in store.characters() {
            let path = state.join(format!("characters/{}.json", character.guid));
            // Who never entered the world has no save yet.
            let save = if path.exists() { game_store::read_snapshot(&path)?.gameplay } else { None };
            Gameplay::load(&content, save)?.apply_identity(&character.identity)?;
        }
        Ok(())
    };
    Box::new(move |state| load(state).map_err(|error| error.to_string()))
}

/// Start the solo server on a whole world. `sealed` hears whether the phone's backup got it.
pub fn start(config: &SoloConfig, sealed: impl FnOnce(std::result::Result<(), String>)) -> std::result::Result<Solo, String> {
    let finish = || open(config, "", false).map(drop).map_err(|error| error.to_string());
    finish()?;
    backup::before_upgrade(config)?;
    sealed(backup::before_start(config));
    match Solo::start(config) {
        Err(StartError::Unfinished) => {
            finish()?;
            Ok(Solo::start(config)?)
        }
        started => Ok(started?),
    }
}

/// Whether the player has a world here. When that cannot be read there is one: it must not be taken
/// for none.
pub fn has_world(config: &SoloConfig) -> bool {
    match open(config, "", false).and_then(|world| world.account()) {
        Ok(account) => account.is_some(),
        Err(error) => {
            log::warn!("looking for a world: {error}");
            true
        }
    }
}

/// Whether the world here cannot be read, or not be played, while the phone's backup has one.
pub fn broken_but_sealed(config: &SoloConfig) -> bool {
    let Some(sealed) = backup::of(config).filter(savesync::Sealed::any) else { return false };
    let Ok(world) = open(config, "", false) else { return false };
    let Ok(live) = world.look() else { return true };
    let differs = |kept: Snapshot| live.is_none_or(|live| !live.header().same_saves(kept.header()));
    backup::refused(config) && backup::offered(config, &sealed).is_ok_and(|kept| kept.is_some_and(differs))
}

/// What there is to play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Standing {
    Nothing,
    /// A sealed world from the phone's backup, which [`Transfer::from_backup`] brings back.
    Kept,
    World,
}

pub fn standing(config: &SoloConfig) -> Standing {
    let kept = backup::of(config).is_some_and(|sealed| sealed.any());
    match has_world(config) {
        true if kept && backup::undecided(config) => Standing::Kept,
        true => Standing::World,
        false if kept => Standing::Kept,
        false => Standing::Nothing,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    Connecting,
    Comparing,
    /// Which way the world goes, or which world to keep: `plan` says which question it is.
    Ask,
    /// People could do more or less in the other world: `people`.
    AskPeople,
    Copying,
    /// The player at the PC is asked.
    Waiting,
    Done,
    /// The list of earlier worlds is there.
    Worlds,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Way {
    #[default]
    Nothing,
    Same,
    Send,
    Receive,
    Choose,
    Restored,
    /// The world of the phone's backup: `theirs`, and `mine` if there is another one here.
    Kept,
}

/// What a screen shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    pub phase: Phase,
    /// What there is to do, or in the end what was done.
    pub way: Way,
    /// The PC's word for itself.
    pub pc: String,
    /// The characters on this device; empty with `older` false when there is no world.
    pub mine: Vec<String>,
    pub theirs: Vec<String>,
    /// This device has an older copy, which is kept.
    pub older: bool,
    /// The PC has an older version of the game.
    pub update: bool,
    /// Above `people`, and always in sight: how many there are, and what to do.
    pub warning: String,
    /// A line for each, those who matter most first.
    pub people: Vec<String>,
    /// Characters who have no save in the other world are among `people`, the first of them.
    pub anew: bool,
    pub worlds: Vec<Earlier>,
    /// When the world of the backup was sealed, in Unix seconds.
    pub saved: u64,
    /// When the worlds `mine` and `theirs` were last played, as far as their files know.
    pub played: [Option<u64>; 2],
    /// Both worlds know their history, so the later date is the newer world.
    pub dated: bool,
    /// The newest file of the backup could not be read, and this is the one before it.
    pub lost: bool,
    /// It failed because the earlier worlds take too much space.
    pub full: bool,
    /// Why it failed, why the PC does not know yet what was chosen here, or why the world here cannot be read.
    pub why: String,
    /// The network did not lead to the PC.
    pub unreached: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Earlier {
    pub name: String,
    /// None when it cannot be read.
    pub characters: Vec<String>,
    /// Where it was last played, by that device's own word.
    pub device: String,
    /// Unix seconds, from this device's own clock.
    pub kept: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    /// Yes to the one thing that is offered.
    Yes,
    Mine,
    Theirs,
    /// Yes to what others, or this player, could do in the other world.
    People,
}

/// One task on the world. The solo server must be stopped. Dropping it cancels the task.
pub struct Transfer {
    shared: Arc<Shared>,
    answers: Sender<Answer>,
}

#[derive(Default)]
struct Shared(Mutex<State>);

#[derive(Default)]
struct State {
    status: Status,
    cancelled: bool,
    /// The world here is about to change: too late to cancel.
    committed: bool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Show the next step, unless the player has left.
    fn show(&self, change: impl FnOnce(&mut Status)) -> Result<()> {
        let mut state = self.lock();
        if state.cancelled {
            return Err(Error::Stopped);
        }
        change(&mut state.status);
        Ok(())
    }

    fn commit(&self) -> Result<()> {
        let mut state = self.lock();
        if state.cancelled {
            return Err(Error::Stopped);
        }
        state.committed = true;
        state.status.phase = Phase::Copying;
        Ok(())
    }
}

impl Transfer {
    fn run(task: impl FnOnce(&Arc<Shared>, Receiver<Answer>) -> Result<()> + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        let (answers, receiver) = mpsc::channel();
        let there = shared.clone();
        let run = move || {
            let Err(error) = task(&there, receiver) else { return };
            // The kind only: the words may name characters.
            log::info!("the transfer ended early");
            let _ = there.show(|status| {
                let network = matches!(error, Error::Io(_) | Error::TimedOut);
                status.unreached = status.phase == Phase::Connecting && network;
                status.full = matches!(error, Error::BackupsFull(_));
                (status.phase, status.why) = (Phase::Failed, error.to_string());
            });
        };
        if let Err(error) = std::thread::Builder::new().name("transfer".into()).stack_size(STACK).spawn(run) {
            let status = &mut shared.lock().status;
            (status.phase, status.why) = (Phase::Failed, error.to_string());
        }
        Self { shared, answers }
    }

    /// Meet the PC that shows `code`, compare, ask and copy. `device` is this device's name.
    pub fn with_pc(config: SoloConfig, device: String, code: String) -> Self {
        Self::run(move |shared, answers| {
            shared.show(|status| status.phase = Phase::Connecting)?;
            let world = open(&config, &device, true)?;
            bring_back(&config, &world)?;
            let there = join(&code, &device)?;
            let pc = there.device().to_owned();
            shared.show(|status| (status.phase, status.pc) = (Phase::Comparing, pc))?;
            exchange(&world, &mut Pc { there, world: &world, shared, answers, keeps_mine: false, has_one: false, chose: false })?;
            // The player may have gone past a sealed world that could not be used.
            if backup::undecided(&config) && matches!(world.account(), Ok(Some(_)))
                && let Err(error) = backup::give_way(&config, &world)
            {
                log::warn!("the sealed world waits for the next start: {error}");
            }
            Ok(())
        })
    }

    /// Go on with the world of the phone's backup. If there is one here too, the player says which, and
    /// the other is kept.
    pub fn from_backup(config: SoloConfig, device: String) -> Self {
        Self::run(move |shared, answers| {
            shared.show(|status| (status.phase, status.way) = (Phase::Comparing, Way::Kept))?;
            let world = open(&config, &device, true)?;
            let place = backup::of(&config).ok_or(Error::NoWorld)?;
            let usable = backup::offered(&config, &place).and_then(|sealed| {
                sealed.as_ref().map_or(Ok(()), |sealed| world.accepts(sealed.header()))?;
                Ok(sealed)
            });
            let sealed = match usable {
                // Then there is nothing to choose from: the world that is here goes on.
                Err(error) if is_no_use(&error) && world.look().is_ok_and(|live| live.is_some()) => {
                    if let Err(error) = backup::give_way(&config, &world) {
                        log::warn!("the sealed world waits for the next start: {error}");
                    }
                    backup::decided(&config);
                    return shared.show(|status| (status.phase, status.why) = (Phase::Done, error.to_string()));
                }
                sealed => sealed?.ok_or(Error::NoWorld)?,
            };
            let (kept, lost) = (sealed.header(), place.newest_is_damaged());
            // One that cannot be read is no choice, but it is kept as well.
            let (live, broken) = match world.look() {
                Ok(mine) => (mine, false),
                Err(_) => (None, true),
            };
            let same = live.as_ref().is_some_and(|live| live.header().same_saves(kept));
            let mine = live.filter(|_| !same);
            let all = |header| lines(&world, header);
            let (here, there) = (mine.as_ref().map(|mine| all(mine.header())).unwrap_or_default(), all(kept));
            let played = [mine.as_ref().map(|mine| mine.header()), Some(kept)].map(played);
            let dated = mine.is_some() && world.has_history()?;
            shared.show(|status| {
                status.phase = if same { Phase::Comparing } else { Phase::Ask };
                (status.mine, status.theirs) = (here, there);
                (status.saved, status.older) = (kept.saved_at, broken);
                (status.played, status.dated, status.lost) = (played, dated, lost);
            })?;
            let answer = if same { Answer::Theirs } else { answers.recv().map_err(|_| Error::Stopped)? };
            let anew = match &mine {
                Some(mine) if answer == Answer::Mine => mine.without_by_name(&sealed)?,
                _ => world.without_by_name(&sealed)?,
            };
            agree(shared, &answers, People::default().without(anew))?;
            shared.commit()?;
            if answer == Answer::Mine && mine.is_some() {
                world.keep_mine(std::slice::from_ref(&sealed))?;
                // Which of the two is newer nobody knows, nor how this one compares with the PC's.
                world.forget_history()?;
            } else {
                world.import(&sealed, Replace::Chosen).inspect_err(|error| {
                    // On a new phone the next try offers the last one that was entered.
                    if mine.is_none() && matches!(error, Error::Damaged(_) | Error::Refused(_) | Error::SaveMissing(_)) {
                        backup::note_refused(&config);
                    }
                })?;
            }
            backup::decided(&config);
            shared.lock().status.phase = Phase::Done;
            Ok(())
        })
    }

    /// List the earlier worlds, after deleting or going back to one of them.
    pub fn earlier(config: SoloConfig, device: String, change: Option<(String, Change)>) -> Self {
        Self::run(move |shared, answers| {
            shared.show(|status| status.phase = Phase::Comparing)?;
            let world = open(&config, &device, true)?;
            backup::hand_over(&config, &world);
            match change {
                Some((name, Change::Restore)) => {
                    // It may be a world of the PC's that was never played here.
                    let has_one = matches!(world.snapshot(), Ok(Some(_)));
                    let asked = match world.access_to(&name)? {
                        Some(changes) => People::new(changes, has_one),
                        None => People { warning: "Who can join that world cannot be read.".into(), ..People::default() },
                    };
                    agree(shared, &answers, asked.without(world.without_in(&name)?))?;
                    shared.commit()?;
                    world.restore(&name)?;
                    let status = &mut shared.lock().status;
                    (status.phase, status.way) = (Phase::Done, Way::Restored);
                    return Ok(());
                }
                Some((name, Change::Forget)) => world.forget(&name)?,
                None => {}
            }
            let worlds = world.backups()?.into_iter().map(|kept| Earlier {
                characters: kept.header.as_ref().map(|header| lines(&world, header)).unwrap_or_default(),
                device: kept.header.map(|header| header.device).unwrap_or_default(),
                kept: kept.name.split('-').next().and_then(|at| at.parse().ok()).unwrap_or(0),
                name: kept.name,
                size: kept.size,
            });
            let worlds = worlds.collect();
            shared.show(|status| (status.phase, status.worlds) = (Phase::Worlds, worlds))
        })
    }

    pub fn status(&self) -> Status {
        self.shared.lock().status.clone()
    }

    /// Only to the question that is there: a second tap must not agree to one nobody has read yet.
    pub fn answer(&self, answer: Answer) {
        let asked = if answer == Answer::People { Phase::AskPeople } else { Phase::Ask };
        if self.shared.lock().status.phase == asked {
            let _ = self.answers.send(answer);
        }
    }

    /// Stop, unless the world here is just being replaced, which takes a moment: then false. The
    /// thread may still wait for the PC, but it changes nothing any more.
    pub fn cancel(&mut self) -> bool {
        let mut state = self.shared.lock();
        if state.committed && state.status.phase == Phase::Copying {
            return false;
        }
        state.cancelled = true;
        // A thread that waits for an answer ends here, and tells the PC.
        self.answers = mpsc::channel().0;
        true
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Restore,
    Forget,
}

/// Whether a sealed world cannot be played here, whatever the player does: damaged, or of a newer app.
fn is_no_use(error: &Error) -> bool {
    matches!(error, Error::Damaged(_) | Error::Refused(_) | Error::SaveMissing(_) | Error::NewerFormat(_) | Error::NewerServer { .. })
}

/// On a phone with nothing but the world of its backup, that one is compared with the PC's.
fn bring_back(config: &SoloConfig, world: &World) -> Result<()> {
    let Some(sealed) = backup::of(config) else { return Ok(()) };
    // One that cannot be read is no reason to stop: the exchange asks about it.
    if !matches!(world.account(), Ok(None)) {
        return Ok(());
    }
    let bring = |kept: &Snapshot| world.import(kept, Replace::IfNewer).map(|_| backup::decided(config));
    match sealed.newest() {
        Ok(Some(kept)) => match (bring(&kept), sealed.entered()) {
            (Err(error), Some(entered)) if is_no_use(&error) => bring(&entered).or_else(|error| if is_no_use(&error) { Ok(()) } else { Err(error) }),
            (Err(error), None) if is_no_use(&error) => Ok(()),
            (done, _) => done,
        },
        Ok(None) => Ok(()),
        // The player has read that it cannot be used. It stays until there is another world here.
        Err(error) if is_no_use(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

fn played(header: Option<&Header>) -> Option<u64> {
    header.and_then(|header| Times::of(header).last_played)
}

fn exchange(world: &World, pc: &mut Pc) -> Result<()> {
    let seen = plan(world, pc)?;
    let ours: savesync::Version = world.device().server;
    let (way, mine, theirs) = match &seen {
        Plan::Nothing => (Way::Nothing, None, None),
        Plan::UpToDate => (Way::Same, None, None),
        Plan::Send(mine) => (Way::Send, Some(mine), None),
        Plan::Receive { mine, theirs } => (Way::Receive, mine.as_ref(), Some(theirs)),
        Plan::Choose { mine, theirs } => (Way::Choose, mine.as_ref(), theirs.first()),
    };
    let all = |header: Option<&Header>| header.map(|header| lines(world, header)).unwrap_or_default();
    let other = theirs.map(|theirs| theirs.revision);
    let finished = matches!(way, Way::Nothing | Way::Same);
    let (mine_lines, their_lines) = (all(mine), all(theirs));
    // There is a choice without a world of ours only when that cannot be read.
    let unread = if way == Way::Choose && mine.is_none() {
        world.snapshot().err().map(|error| error.to_string()).unwrap_or_default()
    } else {
        String::new()
    };
    pc.shared.show(|status| {
        status.way = way;
        (status.mine, status.theirs, status.why) = (mine_lines, their_lines, unread);
        status.played = [mine, theirs].map(played);
        status.older = way == Way::Receive && mine.is_some();
        status.update = theirs.is_some_and(|theirs| !theirs.server.plays(ours));
        status.phase = if finished { Phase::Done } else { Phase::Ask };
    })?;
    if finished {
        return Ok(());
    }
    let choice = match (pc.wait()?, other) {
        (Answer::Mine, _) => Some(Choice::Mine),
        (Answer::Theirs, Some(id)) => Some(Choice::Theirs(id)),
        _ => None,
    };
    pc.keeps_mine = choice == Some(Choice::Mine);
    pc.has_one = mine.is_some();
    pc.chose = matches!(choice, Some(Choice::Theirs(_)));
    pc.shared.show(|status| status.phase = Phase::Copying)?;
    let (way, untold) = match carry_out(world, pc, &seen, choice)? {
        Done::Nothing => (Way::Same, None),
        Done::Sent => (Way::Send, None),
        Done::Received { untold, .. } => (Way::Receive, untold),
    };
    pc.shared.show(|status| {
        (status.phase, status.way) = (Phase::Done, way);
        status.why = untold.map(|error| error.to_string()).unwrap_or_default();
    })
}

/// The PC, with the player's way out before anything here changes.
struct Pc<'a> {
    there: Joined,
    world: &'a World,
    shared: &'a Shared,
    answers: Receiver<Answer>,
    keeps_mine: bool,
    /// There is a world here that can be read.
    has_one: bool,
    /// The PC's world was chosen over one with progress of its own.
    chose: bool,
}

impl Pc<'_> {
    fn wait(&self) -> Result<Answer> {
        self.answers.recv().map_err(|_| Error::Stopped)
    }
}

impl Transport for Pc<'_> {
    fn heads(&mut self) -> Result<Vec<Header>> {
        self.there.heads()
    }

    fn fetch(&mut self, revision: &Id) -> Result<Snapshot> {
        let theirs = self.there.fetch(revision)?;
        let asked = if self.keeps_mine {
            let anew = self.world.look()?.map_or(Ok(Vec::new()), |mine| mine.without_by_name(&theirs))?;
            People::default().without(anew)
        } else {
            People::new(self.world.access(&theirs)?, self.has_one).without(self.world.without(&theirs)?)
        };
        agree(self.shared, &self.answers, asked)?;
        self.shared.commit()?;
        Ok(theirs)
    }

    fn store(&mut self, world: &Snapshot) -> Result<()> {
        // With the PC's world chosen it is here already, and only the PC does not know yet.
        let way = if self.chose { Way::Receive } else { Way::Send };
        self.shared.show(|status| (status.phase, status.way) = (Phase::Waiting, way))?;
        self.there.store(world)
    }
}

/// Ask about a change of who may do what and about lost saves, if there are any.
fn agree(shared: &Shared, answers: &Receiver<Answer>, people: People) -> Result<()> {
    if people.warning.is_empty() && people.lines.is_empty() {
        return Ok(());
    }
    shared.show(|status| {
        (status.phase, status.warning, status.people) = (Phase::AskPeople, people.warning, people.lines);
        status.anew = people.anew;
    })?;
    // What was tapped twice before is still on its way.
    while answers.recv().map_err(|_| Error::Stopped)? != Answer::People {}
    Ok(())
}

fn lines(world: &World, header: &Header) -> Vec<String> {
    let all = world.characters(header);
    let mut lines: Vec<String> = all.iter().take(LISTED).map(line).collect();
    match all.len() {
        0 => lines.push("Saves without a player.".into()),
        count if count > LISTED => lines.push(format!("and {} more", count - LISTED)),
        _ => {}
    }
    lines
}

fn line(sheet: &Sheet) -> String {
    format!("{}, level {} {}", sheet.name, sheet.level, sheet.job)
}

/// Everyone who could do more or less in another world, for the question about them.
#[derive(Default)]
struct People {
    warning: String,
    lines: Vec<String>,
    anew: bool,
}

impl People {
    /// That world may come from anyone and hold hundreds, so nobody with power over it may be hidden by
    /// the others: admins first, also those of here who are let in by another key, for that may be
    /// somebody else's. Those not known here come before the rest. `has_one`: there is a world to keep.
    fn new(mut changes: Vec<Access>, has_one: bool) -> Self {
        let role = |one: &Access| one.after.clone().unwrap_or_default();
        let admin = |one: &Access| !one.you && role(one) == "admin";
        changes.sort_by_key(|one| match one {
            one if admin(one) => u8::from(one.before.is_some()),
            one if one.you => 2,
            one if !["player", ""].contains(&role(one).as_str()) => 3,
            _ => 4,
        });
        let admins = changes.iter().filter(|one| admin(one)).count();
        let others = changes.iter().filter(|one| !one.you).count();
        let mut warning = match admins {
            0 => String::new(),
            1 => "1 other person would be an admin there, who can change everything. ".into(),
            many => format!("{many} other people would be admins there, who can change everything. "),
        };
        if others > 1 {
            warning += &format!("For {others} people something changes. ");
        }
        if others > 0 {
            warning += if has_one { "If you do not know them, keep yours." } else { "If you do not know them, cancel." };
        }
        Self { warning, lines: changes.iter().map(person).collect(), anew: false }
    }

    /// And those who have no save there. They come first: thousands may follow, and the admins among
    /// those are in the warning.
    fn without(mut self, names: Vec<String>) -> Self {
        self.anew = !names.is_empty();
        self.lines.splice(..0, names.iter().map(|who| format!("{who} has no save in it and would start anew.")));
        self
    }
}

/// What a change of access means, in the words the PC uses too.
fn person(access: &Access) -> String {
    let who = if access.characters.is_empty() { "a player without a character".into() } else { access.characters.join(", ") };
    let admin = if access.after.as_deref() == Some("admin") { ", an admin," } else { "" };
    let keys = |text: String| if access.keys { format!("{text} {who}{admin} can log in with another key.") } else { text };
    let text = match (&access.before, &access.after) {
        (Some(before), Some(after)) if access.you && before != after => format!("You would be {after}, not {before}."),
        (Some(before), Some(after)) if before != after => keys(format!("{who}: {after}, was {before}.")),
        (None, Some(after)) => format!("New player who can join: {who} ({after})."),
        (Some(_), None) => format!("No longer in this world: {who}."),
        _ => keys(String::new()),
    };
    let text = match (access.sanctions && access.before.is_some() && access.after.is_some(), access.you) {
        (false, _) => text,
        (true, true) => format!("{text} A mute or ban of yours changes."),
        (true, false) => format!("{text} A mute or ban of {who} changes."),
    };
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_admin_is_never_hidden_by_the_others() {
        let one = |name: String, before: Option<&str>, after: &str| Access {
            you: false,
            characters: vec![name],
            before: before.map(Into::into),
            after: Some(after.into()),
            keys: false,
            sanctions: false,
        };
        let mut all: Vec<Access> = (0..3000).map(|n| one(format!("Extra {n}"), None, "builder")).collect();
        all.insert(0, Access { you: true, ..one(String::new(), Some("admin"), "player") });
        all.insert(1500, one("Friend".into(), Some("player"), "admin"));
        all.push(Access { keys: true, ..one("Swapped".into(), Some("admin"), "admin") });
        all.push(one("Stranger".into(), None, "admin"));
        let people = People::new(all, true);
        assert_eq!(people.lines.len(), 3004);
        assert_eq!(people.lines[..4], [
            "New player who can join: Stranger (admin).",
            "Friend: admin, was player.",
            "Swapped, an admin, can log in with another key.",
            "You would be player, not admin.",
        ]);
        assert!(people.warning.starts_with("3 other people would be admins"), "{}", people.warning);
        assert!(people.warning.ends_with("keep yours."));
        let new = People::new(vec![one("Stranger".into(), None, "admin")], false).warning;
        assert!(new.ends_with("cancel."), "without a world there is none to keep: {new}");

        let own = Access { you: true, ..one(String::new(), Some("admin"), "player") };
        assert_eq!(People::new(vec![own], true).warning, "");
        assert!(People::new(Vec::new(), false).lines.is_empty());
    }
}
