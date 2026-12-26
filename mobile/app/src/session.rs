//! The solo world and the player's connection to it, or to somebody else's world while they visit one
//! (`worlds.rs`). Everything slow runs on one thread; the frame only asks for news.
use crate::{
    age::{self, Place},
    backup,
    transfer::{self, Standing},
    worlds::{self, Trip},
};
use freerealms_net::{
    Actor, Character, CharacterRow, Client, Event, NOT_IN_YET, NOT_LET_IN, NativeCreation, OLD_SAVE, Offer, Realm, Solo, SoloConfig, StartingLook, Verdict, new_character,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// Where the files of a solo world are. `game` is the folder the player chose: the client itself,
/// or the folder that has it as `client`, next to the server release's `server`.
pub fn solo_files(game: &Path, save: &Path) -> Result<SoloConfig, String> {
    let client = client_folder(game);
    let beside = client.parent().map(|p| p.join("server"));
    let server = [Some(game.join("server")), beside].into_iter().flatten().find(|p| p.join("content").is_dir());
    let server = server.ok_or("There is no server/content folder with the game files.")?;
    for needed in ["Resources", "locale/en_us_data.dat"] {
        if !client.join(needed).exists() {
            return Err(format!("The client folder has no {needed}."));
        }
    }
    Ok(SoloConfig {
        content: server.join("content"),
        terrain: Some(server.join("terrain")).filter(|t| t.is_dir()),
        client,
        state: save.join("state"),
        device: save.join("device"),
    })
}

pub fn client_folder(game: &Path) -> PathBuf {
    let inner = game.join("client");
    if inner.is_dir() { inner } else { game.into() }
}

pub const NO_SPACE: &str = "There is no space left on this device.";

/// What went wrong in one plain line for the player. An error names the whole path of its file, which hides
/// the rest on a phone; that belongs in the log. True when it is about a file of the player's world.
pub fn plain(error: &str, save: Option<&Path>, game: &Path) -> (String, bool) {
    let file = |folder: &Path| {
        let (_, rest) = error.split_once(&*folder.to_string_lossy())?;
        let path = rest.split_once(": ").map_or(rest, |(path, _)| path);
        Some(path.rsplit('/').next().unwrap_or_default().to_owned())
    };
    match (save.and_then(file), file(game)) {
        _ if backup::is_full(error) => (NO_SPACE.into(), true),
        _ if error.starts_with(OLD_SAVE) || error.starts_with("Your world ") || error == backup::UNREAD => (error.into(), true),
        (Some(name), _) => (format!("A file of your world cannot be used: {name}"), true),
        (None, Some(name)) => (format!("A game file cannot be used: {name}"), false),
        // What the server says of its content names the entry and not the file.
        (None, None) => match error.strip_prefix("solo-gateway: ") {
            Some(why) => (format!("The game's files or your world cannot be used: {why}"), false),
            None => (error.into(), false),
        },
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Starting or coming back.
    Connecting,
    /// The world runs, and the player says who they are: `creator::Lobby` asks them.
    Choosing,
    Playing,
    Failed(String),
    /// Nothing can be saved, so the server let the player go. It still runs and holds what it could not
    /// write; the player is back once saving works. Or, with [`freerealms_net::SILENT`], it does not answer.
    Unsaved(String),
    /// There is no world yet, or only that of a backup. The shell asks the player what to do.
    NoWorld,
    /// The server stops, so that the world can be moved; `Held` once it is saved.
    Stopping,
    Held,
}

/// Who enters the world.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Who {
    /// The first character, or a new one that always looks the same: for tests.
    Anybody,
    This(u64),
    /// The player has not said it yet.
    Ask,
}

const STOPPED: &str = "The solo world has stopped.";

enum Job {
    /// Enter the own world as `who`, or hear who there is; or go on a trip. `lost`: the connection
    /// broke, so the server may have lost its sockets too.
    Connect { who: Who, lost: bool, trip: Option<Trip> },
    Check(String, String),
    /// In the own world, or on this other server.
    Create(Option<Box<Realm>>, Box<NativeCreation>),
    Delete(u64),
    /// The player's body as it is now dressed.
    Worn(Box<Actor>),
    /// The own world put the character somewhere.
    Entered,
    /// `leaves`: the player leaves the app, so its backup gets the world too.
    Save { leaves: bool },
    Stop,
}

/// How saving goes, shared with the thread that does it.
#[derive(Default)]
struct Saves {
    /// Asked for and not done yet.
    pending: usize,
    /// Why the last one failed.
    fault: Option<String>,
    /// How often there was a line for the player about the backup, and the last one.
    unsealed: (u32, String),
}

impl Saves {
    fn sealed(&mut self, done: Result<(), String>) {
        if let Err(line) = done {
            self.unsealed = (self.unsealed.0 + 1, line);
        }
    }
}

type Shared = Arc<Mutex<Saves>>;

fn note(saves: &Shared, change: impl FnOnce(&mut Saves)) {
    change(&mut saves.lock().unwrap_or_else(PoisonError::into_inner));
}

/// What the world says to a player who is choosing a character.
pub enum Answer {
    Characters {
        rows: Vec<CharacterRow>,
        /// Who played last on this device.
        last: Option<u64>,
        offer: Arc<Offer>,
    },
    /// About this first and last name.
    Name(String, String, Verdict),
    Created(Result<u64, Verdict>),
    /// A question could not be answered. The player may ask again.
    Trouble(String),
}

enum News {
    Entered(Result<Client, String>),
    Answer(Answer),
    Unsaved(String),
    Stopped(Result<(), String>),
    /// Asked to stop, the server goes on: it holds what cannot be saved, and why.
    Kept(String),
}

/// Somebody asked for the list of characters while playing.
static LEAVE: AtomicBool = AtomicBool::new(false);
/// The chosen character could not enter: the next start shows the list, even of one.
static REFUSED: AtomicBool = AtomicBool::new(false);
/// The app shows that list.
static LISTED: AtomicBool = AtomicBool::new(false);

/// Leave the world, and choose who to play.
pub fn leave_for_the_list() {
    LEAVE.store(true, Relaxed);
}

pub fn has_list() -> bool {
    LISTED.load(Relaxed)
}

pub struct Session {
    jobs: Option<Sender<Job>>,
    news: Receiver<News>,
    worker: Option<JoinHandle<()>>,
    client: Option<Client>,
    state: State,
    /// When to see again whether saving works; nothing while that is being looked at.
    again: Option<Instant>,
    who: Who,
    /// Whose world this is; `None` for the player's own.
    trip: Option<Trip>,
    /// What to tell the player of a character that was just made there, if they do not get in.
    made: Option<String>,
    /// Who is alone plays at once, but not when the player asked for the list.
    at_once: bool,
    answers: VecDeque<Answer>,
    saves: Shared,
}

impl Session {
    /// Start the solo world and enter it with the first character, or a new one with a fixed look;
    /// [`Session::poll`] tells when it is ready. With `asks` a player without a world is asked first, by
    /// the phone's shell, and it waits for the answer.
    pub fn start(config: SoloConfig, asks: bool) -> Self {
        Self::run(config, asks, Who::Anybody)
    }

    /// Start the solo world and let the player make or choose their character. Who draws the game
    /// must show `creator::Lobby` in [`State::Choosing`].
    pub fn choose(config: SoloConfig, asks: bool) -> Self {
        LISTED.store(true, Relaxed);
        Self::run(config, asks, Who::Ask)
    }

    fn run(config: SoloConfig, asks: bool, who: Who) -> Self {
        worlds::begin(&config);
        let (jobs, queue) = mpsc::channel();
        let (done, news) = mpsc::channel();
        let saves = Shared::default();
        let shared = saves.clone();
        let waits = asks && transfer::standing(&config) != Standing::World;
        // It runs the server's loaders for the backup.
        let worker = std::thread::Builder::new().name("solo".into()).stack_size(transfer::STACK);
        let worker = worker.spawn(move || work(&config, &queue, &done, &shared));
        let worker = worker.inspect_err(|error| log::error!("no thread for the world: {error}"));
        LEAVE.store(false, Relaxed);
        let mut session = Self {
            jobs: Some(jobs),
            news,
            worker: worker.ok(),
            client: None,
            state: State::NoWorld,
            again: None,
            who,
            trip: None,
            made: None,
            at_once: !REFUSED.swap(false, Relaxed),
            answers: VecDeque::new(),
            saves,
        };
        if !waits {
            session.connect(false);
        }
        session
    }

    /// Enter the world, again if need be, or ask who does. `lost`: because the connection broke.
    pub fn connect(&mut self, lost: bool) {
        self.client = None;
        self.state = State::Connecting;
        self.ask(Job::Connect { who: self.who, lost, trip: self.trip.clone() });
    }

    /// Enter the world as this character.
    pub fn enter(&mut self, guid: u64) {
        match &mut self.trip {
            Some(trip) => {
                trip.who = Some(guid);
                // Abroad the lobby only makes characters.
                self.made = Some(worlds::made(trip));
            }
            None => self.who = Who::This(guid),
        }
        self.connect(false);
    }

    /// Whether the player makes a character for somebody else's world. The own one waits.
    pub fn abroad(&self) -> bool {
        self.trip.is_some()
    }

    /// Back to the own world, without a character for the other one.
    pub fn home(&mut self) {
        self.trip = None;
        self.connect(false);
    }

    /// These three are answered by [`Session::answer`].
    pub fn check(&mut self, first: &str, last: &str) {
        self.ask(Job::Check(first.into(), last.into()));
    }

    pub fn create(&mut self, new: NativeCreation) {
        let there = self.trip.as_mut().map(|trip| {
            trip.name = format!("{} {}", new.first_name, new.last_name);
            Box::new(trip.realm.clone())
        });
        self.ask(Job::Create(there, Box::new(new)));
    }

    /// Delete a character for ever; the answer is the list without it.
    pub fn delete(&mut self, guid: u64) {
        self.ask(Job::Delete(guid));
    }

    pub fn answer(&mut self) -> Option<Answer> {
        self.answers.pop_front()
    }

    /// See whether saving works again, and if so go on. False when that is not what it waits for.
    pub fn retry(&mut self) -> bool {
        let waits = matches!(self.state, State::Unsaved(_));
        if waits && self.again.take().is_some() {
            self.ask(Job::Connect { who: self.who, lost: false, trip: self.trip.clone() });
        }
        waits
    }

    /// Leave the world and stop its server, until this session is dropped for a new one. While nothing can
    /// be saved it is `Unsaved` instead: the server has the last of the world.
    pub fn hold(&mut self) {
        self.client = None;
        self.state = State::Stopping;
        self.ask(Job::Stop);
    }

    fn ask(&mut self, job: Job) {
        if self.jobs.as_ref().is_none_or(|jobs| jobs.send(job).is_err()) {
            self.state = State::Failed(STOPPED.into());
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Hear from the worker.
    pub fn listen(&mut self) {
        match self.news.try_recv() {
            // Too late: the player wants out.
            Ok(News::Entered(_) | News::Unsaved(_) | News::Answer(_)) if self.state == State::Stopping => {}
            Ok(News::Unsaved(error) | News::Kept(error)) => {
                (self.state, self.again) = (State::Unsaved(error), Some(Instant::now() + LOOK_AGAIN));
            }
            Ok(News::Entered(Ok(client))) => {
                if let Some(trip) = &mut self.trip {
                    // Coming back after a lost connection makes nobody new.
                    trip.who = Some(client.guid());
                }
                worlds::arrived(self.trip.as_ref());
                (self.client, self.state) = (Some(client), State::Playing);
            }
            Ok(News::Answer(answer)) => self.hear(answer),
            // Another world's trouble is not the own world's: back home.
            Ok(News::Entered(Err(error))) if self.trip.take().is_some() => {
                log::warn!("another world: {error}");
                worlds::failed(&error, self.made.take());
                self.connect(false);
            }
            Ok(News::Entered(Err(error))) => {
                REFUSED.store(self.who != Who::Anybody, Relaxed);
                self.fail(error);
            }
            Ok(News::Stopped(Err(error))) => self.fail(error),
            Ok(News::Stopped(Ok(()))) => self.state = State::Held,
            Err(TryRecvError::Empty) => {}
            // Its thread is gone, and nothing it was asked for will come.
            Err(TryRecvError::Disconnected) => self.state = State::Failed(STOPPED.into()),
        }
    }

    /// The server let the player in and then went silent about them: stop waiting, for this reason. The server still
    /// runs, so whatever it holds can be saved. From another world the player goes home.
    pub fn give_up(&mut self, why: &str) {
        self.client = None;
        if self.trip.take().is_some() {
            worlds::failed(why, self.made.take());
            return self.connect(false);
        }
        REFUSED.store(self.who != Who::Anybody, Relaxed);
        self.fail(why.into());
    }

    /// The server has put the character somewhere.
    pub fn placed(&mut self) {
        self.made = None;
        if self.trip.is_none() {
            self.ask(Job::Entered);
        }
    }

    pub fn client(&self) -> Option<&Client> {
        self.client.as_ref()
    }

    fn fail(&mut self, error: String) {
        log::error!("solo world: {error}");
        self.state = State::Failed(error);
    }

    fn hear(&mut self, answer: Answer) {
        // The first answer after [`Session::connect`] or [`Session::retry`].
        if matches!(self.state, State::Connecting | State::Unsaved(_)) {
            // Somebody is entering already: this is late, about a name perhaps.
            let asks = self.trip.as_ref().map_or(self.who == Who::Ask, |trip| trip.who.is_none());
            if !asks {
                return;
            }
            match &answer {
                Answer::Characters { rows, .. } => {
                    if let ([only], true) = (&rows[..], self.at_once) {
                        return self.enter(only.guid);
                    }
                    self.state = State::Choosing;
                }
                Answer::Trouble(error) => {
                    self.state = State::Failed(error.clone());
                    return;
                }
                _ => {}
            }
        }
        self.answers.push_back(answer);
    }

    /// The next thing that happened, without waiting. A lost connection is made again.
    pub fn poll(&mut self) -> Option<Event> {
        self.listen();
        if self.again.is_some_and(|at| at <= Instant::now()) {
            self.retry();
        }
        // Only from a world that stands: a change in the middle of another would mix up their answers.
        if self.state == State::Playing
            && let Some(wanted) = worlds::take_wanted()
        {
            self.trip = wanted;
            self.connect(false);
        }
        if self.state == State::Playing && LEAVE.swap(false, Relaxed) {
            (self.who, self.at_once) = (Who::Ask, false);
            self.answers.clear();
            self.connect(false);
        }
        match self.client.as_ref()?.next_event(Duration::ZERO)? {
            Event::Expired => {
                log::info!("the server ended the session");
                self.connect(false);
                None
            }
            Event::Disconnected(why) => {
                log::warn!("the connection ended: {why}");
                self.connect(true);
                None
            }
            event => {
                if let (Event::Own(body), None) = (&event, &self.trip) {
                    self.ask(Job::Worn(body.clone()));
                }
                Some(event)
            }
        }
    }

    /// Begin to put everything on disk; [`Session::saving`] tells when that is over.
    pub fn save(&mut self, leaves: bool) {
        note(&self.saves, |saves| saves.pending += 1);
        self.ask(Job::Save { leaves });
    }

    /// Whether a save is still being written.
    pub fn saving(&self) -> bool {
        let alive = self.worker.as_ref().is_some_and(|worker| !worker.is_finished());
        alive && self.saves.lock().unwrap_or_else(PoisonError::into_inner).pending > 0
    }

    /// Why the last save failed.
    pub fn fault(&self) -> Option<String> {
        self.saves.lock().unwrap_or_else(PoisonError::into_inner).fault.clone()
    }

    /// How often there was a line for the player about the phone's backup, and the last one.
    pub fn unsealed(&self) -> (u32, String) {
        self.saves.lock().unwrap_or_else(PoisonError::into_inner).unsealed.clone()
    }
}

impl Drop for Session {
    /// Leave the world and stop the server, which saves.
    fn drop(&mut self) {
        self.client = None;
        self.jobs = None;
        if self.worker.take().is_some_and(|worker| worker.join().is_err()) {
            log::error!("the solo world stopped with a panic");
        }
    }
}

/// How long to wait for the server to say that it stopped.
const NOTICES: Duration = Duration::from_millis(300);

/// How often to see whether saving works again.
const LOOK_AGAIN: Duration = Duration::from_secs(3);

/// Why nothing can be saved, if so: a file is written where the world is, large enough for its largest,
/// and then the server writes what it still holds.
fn unsaved(config: &SoloConfig, solo: &Solo) -> Option<String> {
    // A world that moves to another device leaves files with this ending behind.
    let file = config.state.join("room.tmp");
    let room = std::fs::File::create(&file).and_then(|mut to| {
        to.write_all(&vec![1; 1 << 20])?;
        to.sync_all()
    });
    let _ = std::fs::remove_file(&file);
    match room {
        Err(error) if matches!(error.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => {
            Some(NO_SPACE.into())
        }
        Err(error) => Some(format!("The folder of your world cannot be written to: {error}")),
        Ok(()) => solo.save().err(),
    }
}

fn work(config: &SoloConfig, jobs: &Receiver<Job>, done: &Sender<News>, saves: &Shared) {
    let mut solo: Option<Solo> = None;
    let mut offer = None;
    for job in jobs {
        let news = match job {
            Job::Connect { lost, trip: Some(trip), .. } => match trip.who {
                Some(guid) => News::Entered(visit(config, &mut solo, &trip.realm, guid, lost)),
                // The other server hears of the character only when it is made.
                None => {
                    let ready = stay_or_go(config, solo.as_ref()).and_then(|()| offered(config, &mut offer));
                    ready.map_or_else(
                        |error| News::Entered(Err(error)),
                        |offer| News::Answer(Answer::Characters { rows: Vec::new(), last: None, offer }),
                    )
                }
            },
            Job::Create(Some(realm), new) => News::Answer(
                age::create(&realm, &new, folder(config)).map_or_else(Answer::Trouble, Answer::Created),
            ),
            Job::Connect { who, lost, trip: None } => {
                let started = Instant::now();
                // The server notices lost sockets up to 0.16 s after the client.
                while lost && solo.as_ref().is_some_and(Solo::running) && started.elapsed() < NOTICES {
                    std::thread::sleep(Duration::from_millis(10));
                }
                // A server that is started again forgets what it could not write.
                let fault = solo.as_ref().filter(|solo| solo.running()).map(|solo| unsaved(config, solo));
                if let Some(fault) = &fault {
                    note(saves, |saves| saves.fault = fault.clone());
                }
                if let Some(fault) = fault.flatten() {
                    log::error!("saving: {fault}");
                    News::Unsaved(fault)
                } else if who == Who::Ask {
                    told(config, &mut solo, &mut offer, Job::Connect { who, lost, trip: None }, saves)
                } else {
                    let result = connect(config, &mut solo, who, saves);
                    log::info!("entering the world took {:.1} s", started.elapsed().as_secs_f32());
                    match &result {
                        Ok(client) => remember(config, client.guid()),
                        Err(error) if error == NOT_LET_IN => backup::not_let_in(config),
                        Err(_) => {}
                    }
                    News::Entered(result)
                }
            }
            Job::Worn(body) => {
                keep_clothes(&config.device, &body);
                continue;
            }
            Job::Entered => {
                backup::entered(config);
                continue;
            }
            Job::Stop => {
                if let Some(fault) = solo.as_ref().filter(|solo| solo.running()).and_then(|solo| unsaved(config, solo)) {
                    log::error!("the world goes on, saving: {fault}");
                    note(saves, |saves| saves.fault = Some(fault.clone()));
                    News::Kept(fault)
                } else {
                    let result = solo.take().map_or(Ok(()), |solo| stop(config, solo));
                    if let Err(error) = &result {
                        note(saves, |saves| saves.fault = Some(error.clone()));
                    }
                    News::Stopped(result)
                }
            }
            Job::Save { leaves } => {
                // Without a server there is nothing new, and an older fault stays.
                let result = solo.as_ref().map(Solo::save);
                if let Some(Err(error)) = &result {
                    log::error!("saving: {error}");
                }
                if let (true, Some(solo), Some(Ok(()))) = (leaves, &solo, &result) {
                    let done = backup::while_running(config, solo);
                    note(saves, |saves| saves.sealed(done));
                }
                note(saves, |saves| {
                    saves.pending -= 1;
                    if let Some(result) = result {
                        saves.fault = result.err();
                    }
                });
                continue;
            }
            question => told(config, &mut solo, &mut offer, question, saves),
        };
        if done.send(news).is_err() {
            break;
        }
    }
    if let Some(Err(error)) = solo.map(|solo| stop(config, solo)) {
        log::error!("stopping: {error}");
    }
}

/// What the server saves at the end goes into the phone's backup too.
fn stop(config: &SoloConfig, solo: Solo) -> Result<(), String> {
    solo.stop()?;
    backup::after_stop(config);
    Ok(())
}

/// Whoever's own world cannot be saved stays at home.
fn stay_or_go(config: &SoloConfig, solo: Option<&Solo>) -> Result<(), String> {
    let fault = solo.filter(|solo| solo.running()).and_then(|solo| unsaved(config, solo));
    fault.map_or(Ok(()), |fault| Err(format!("Your own world cannot be saved now, so you did not leave it. {fault}")))
}

/// What a character can be made of, from the player's own game files. The own server has run by then: it
/// gives the text ids their words.
fn offered(config: &SoloConfig, offer: &mut Option<Arc<Offer>>) -> Result<Arc<Offer>, String> {
    Ok(match offer {
        Some(offer) => offer.clone(),
        None => offer.insert(Arc::new(Offer::load(&config.client)?)).clone(),
    })
}

/// Enter somebody else's world. One world at a time, for the phone's memory: the own one waits on disk.
fn visit(config: &SoloConfig, solo: &mut Option<Solo>, realm: &Realm, guid: u64, lost: bool) -> Result<Client, String> {
    stay_or_go(config, solo.as_ref())?;
    // A lost connection gets a few tries.
    let mut result = Err(String::new());
    for attempt in 0..if lost { 3 } else { 1 } {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(2));
        }
        result = age::enter(Place::Other(realm), Character::Guid(guid), folder(config));
        if result.is_ok() {
            break;
        }
    }
    if result.is_ok()
        && let Some(Err(error)) = solo.take().map(|solo| stop(config, solo))
    {
        log::error!("stopping the own world: {error}");
    }
    result
}

/// The save folder, where the settings are; `state` is in it.
pub fn folder(config: &SoloConfig) -> &Path {
    config.state.parent().unwrap_or(&config.state)
}

/// Stop the server so that a new one starts.
fn give_up(config: &SoloConfig, solo: &mut Option<Solo>, saves: &Shared) {
    if let Some(Err(error)) = solo.take().map(|solo| stop(config, solo)) {
        log::warn!("the old server: {error}");
        // Until a save works again.
        note(saves, |saves| saves.fault = Some(error));
    }
}

/// The running server, started if there is none.
fn running<'a>(config: &SoloConfig, solo: &'a mut Option<Solo>, saves: &Shared) -> Result<&'a Solo, String> {
    if solo.as_ref().is_some_and(|solo| !solo.running()) {
        give_up(config, solo, saves);
    }
    Ok(match solo {
        Some(solo) => solo,
        None => solo.insert(transfer::start(config, |done| note(saves, |saves| saves.sealed(done)))?),
    })
}

fn told(config: &SoloConfig, solo: &mut Option<Solo>, offer: &mut Option<Arc<Offer>>, question: Job, saves: &Shared) -> News {
    News::Answer(answer(config, solo, offer, question, saves).unwrap_or_else(|error| {
        log::error!("solo world: {error}");
        Answer::Trouble(error)
    }))
}

fn answer(
    config: &SoloConfig,
    solo: &mut Option<Solo>,
    offer: &mut Option<Arc<Offer>>,
    job: Job,
    saves: &Shared,
) -> Result<Answer, String> {
    let solo = running(config, solo, saves)?;
    let realm = solo.realm();
    if let Job::Delete(guid) = job
        && !freerealms_net::delete(realm, guid)?
    {
        log::warn!("there was no character {guid} to delete");
    }
    Ok(match job {
        Job::Check(first, last) => {
            let verdict = freerealms_net::check_name(realm, &first, &last)?;
            Answer::Name(first, last, verdict)
        }
        Job::Create(_, new) => Answer::Created(freerealms_net::create(realm, &new)?),
        _ => {
            let offer = offered(config, offer)?;
            let mut rows = freerealms_net::characters(realm)?;
            dress_as_last_seen(&config.device, &mut rows);
            if rows.is_empty() && solo.has_characters()? {
                // Nobody may think that their characters are gone, and make new ones.
                return Err("This world has characters, but they belong to another player's account.".into());
            }
            let last = std::fs::read_to_string(config.device.join(LAST)).ok();
            Answer::Characters {
                rows,
                last: last.and_then(|last| last.trim().parse().ok()),
                offer,
            }
        }
    })
}

/// In the device's folder: what each character wore when it was last played here. The server's list
/// only knows the clothes it was made with.
const WORN: &str = "last-clothes.json";

fn clothes(device: &Path) -> Value {
    let text = std::fs::read(device.join(WORN)).unwrap_or_default();
    serde_json::from_slice(&text).ok().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn keep_clothes(device: &Path, body: &Actor) {
    let mut all = clothes(device);
    let worn = json!({ "name": body.name, "model": body.model, "pieces": body.attachments });
    let kept = &mut all[body.guid.to_string()];
    if *kept != worn {
        *kept = worn;
        if let Err(error) = std::fs::write(device.join(WORN), all.to_string()) {
            log::warn!("{WORN}: {error}");
        }
    }
}

/// Another world may have the same numbers for others, so the name must fit too.
fn dress_as_last_seen(device: &Path, rows: &mut [CharacterRow]) {
    let all = clothes(device);
    for row in rows {
        let worn = &all[row.guid.to_string()];
        if worn["name"] == *row.name
            && worn["model"] == row.model
            && let Ok(pieces) = serde_json::from_value(worn["pieces"].clone())
        {
            row.look.attachments = pieces;
        }
    }
}

/// In the device's folder: the guid of who played last here.
const LAST: &str = "last-character";

fn remember(config: &SoloConfig, guid: u64) {
    if let Err(error) = std::fs::write(config.device.join(LAST), guid.to_string()) {
        log::warn!("{LAST}: {error}");
    }
}

/// Start the server unless it runs, and log in. The system may have taken the sockets, or the old
/// session may still be ending, so it tries for a while.
fn connect(config: &SoloConfig, solo: &mut Option<Solo>, who: Who, saves: &Shared) -> Result<Client, String> {
    const TRIES: u32 = 5;
    let mut problem = String::new();
    for attempt in 0..TRIES {
        if attempt > 0 {
            log::warn!("trying again: {problem}");
            std::thread::sleep(Duration::from_secs(1));
        }
        // The last tries start the server again, whatever it says about itself.
        if attempt >= TRIES - 2 {
            give_up(config, solo, saves);
        }
        let result = enter(config, solo, who, saves);
        match result {
            Ok(client) => return Ok(client),
            // It would be the same again, half a minute each time.
            Err(error) if [NOT_LET_IN, NOT_IN_YET].contains(&error.as_str()) => return Err(error),
            Err(error) => problem = error,
        }
    }
    Err(problem)
}

fn enter(config: &SoloConfig, solo: &mut Option<Solo>, who: Who, saves: &Shared) -> Result<Client, String> {
    let solo = running(config, solo, saves)?;
    let who = match who {
        Who::This(guid) => Character::Guid(guid),
        Who::Ask => Character::First,
        Who::Anybody => {
            Character::FirstOrNew(new_character(&config.client, StartingLook::HumanFemale, "Willow", "Fern")?)
        }
    };
    age::enter(Place::Own(solo), who, folder(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_reads_the_reason_and_not_the_path() {
        let (save, game) = (Path::new("/var/mobile/Application Support/solo"), Path::new("/var/mobile/Documents"));
        let plain = |error: &str| plain(error, Some(save), game);
        // As the system says it: the same folder by its other name.
        let damaged = "/private/var/mobile/Application Support/solo/state/identity.accounts.json: EOF at line 1";
        assert_eq!(plain(damaged), ("A file of your world cannot be used: identity.accounts.json".into(), true));
        let missing = "solo-gateway: /var/mobile/Documents/client/locale/en_us_data.dat: No such file";
        assert_eq!(plain(missing), ("A game file cannot be used: en_us_data.dat".into(), false));
        let content = "solo-gateway: Grave Elemental (5): unknown attack 'smash'";
        let said = "The game's files or your world cannot be used: Grave Elemental (5): unknown attack 'smash'";
        assert_eq!(plain(content), (said.into(), false));
        assert_eq!(plain("The solo world has stopped."), ("The solo world has stopped.".into(), false));
        assert_eq!(plain("copying: No space left on device (os error 28)").0, "There is no space left on this device.");
    }

    #[test]
    fn a_panic_in_the_solo_thread_is_a_failure() {
        let (jobs, _) = mpsc::channel();
        let (done, news) = mpsc::channel::<News>();
        let worker = std::thread::spawn(move || {
            let _done = done;
            panic!("as a server might");
        });
        let mut session = Session {
            jobs: Some(jobs),
            news,
            worker: Some(worker),
            client: None,
            state: State::Connecting,
            again: None,
            who: Who::Ask,
            trip: None,
            made: None,
            at_once: true,
            answers: VecDeque::new(),
            saves: Shared::default(),
        };
        while !session.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(session.poll().is_none());
        assert!(matches!(session.state(), State::Failed(_)), "{:?}", session.state());
        session.save(true);
        assert!(!session.saving(), "nobody will finish it");
    }

    #[test]
    fn a_late_answer_about_a_name_does_not_stop_who_enters() {
        let (jobs, _queue) = mpsc::channel();
        let (done, news) = mpsc::channel::<News>();
        let mut session = Session {
            jobs: Some(jobs),
            news,
            worker: None,
            client: None,
            state: State::Choosing,
            again: None,
            who: Who::Ask,
            trip: None,
            made: None,
            at_once: false,
            answers: VecDeque::new(),
            saves: Shared::default(),
        };
        session.check("Luna", "Moonbee");
        session.enter(7);
        done.send(News::Answer(Answer::Trouble("late".into()))).unwrap();
        session.listen();
        assert_eq!(*session.state(), State::Connecting);
        // Who asks who there is still hears why nobody can say.
        session.who = Who::Ask;
        done.send(News::Answer(Answer::Trouble("damaged".into()))).unwrap();
        session.listen();
        assert_eq!(*session.state(), State::Failed("damaged".into()));
    }

    #[test]
    fn a_character_for_another_world_is_made_before_going_there_and_nobody_at_home_is_mixed_up_with_it() {
        let (jobs, queue) = mpsc::channel();
        let (done, news) = mpsc::channel::<News>();
        let place = "203.0.113.7:20042".parse().unwrap();
        let folder = std::env::temp_dir().join(format!("fr-app-abroad-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let none = PathBuf::new;
        let config = SoloConfig { content: none(), terrain: None, client: none(), state: folder.join("state"), device: folder };
        worlds::begin(&config);
        let realm = Realm { login: place, broker: place, server_id: [1; 32], handle: "somebody".into(), key: [2; 32], login_key: [3; 16] };
        let listed = |who| {
            worlds::go(Some(Trip { realm: realm.clone(), who, name: "Willow Fern".into() }));
            worlds::take_wanted();
            worlds::Book::open(&config.device).unwrap().worlds.iter().map(|world| world.character).collect::<Vec<_>>()
        };
        assert!(listed(None).is_empty(), "nobody is there yet");
        assert_eq!(listed(Some(4)), [4], "before the server lets them in");
        let mut session = Session {
            jobs: Some(jobs),
            news,
            worker: None,
            client: None,
            state: State::Playing,
            again: None,
            who: Who::This(7),
            trip: Some(Trip { realm, who: None, name: String::new() }),
            made: None,
            at_once: true,
            answers: VecDeque::new(),
            saves: Shared::default(),
        };
        let hears = |session: &mut Session| {
            done.send(News::Answer(Answer::Created(Err(Verdict::Taken)))).unwrap();
            session.listen();
            session.answer().is_some()
        };
        session.connect(false);
        assert!(hears(&mut session) && session.abroad(), "the player is asked, whoever plays at home");
        let [first_name, last_name] = ["Rowan", "Fernhill"].map(String::from);
        let new = NativeCreation { first_name, last_name, temporary_first_name: String::new(), temporary_last_name: String::new(), choices: [0; 21] };
        session.create(new);
        session.enter(9);
        assert!(!hears(&mut session), "somebody enters already");
        done.send(News::Entered(Err("broker refused".into()))).unwrap();
        session.listen();
        assert!(!session.abroad(), "back home");
        let known = worlds::Book::open(&config.device).unwrap().worlds;
        assert_eq!((known.len(), known[0].login, known[0].character, &*known[0].name), (1, place, 9, "Rowan Fernhill"));
        let told = worlds::take_problem().unwrap();
        assert!(told.starts_with("Rowan Fernhill was made") && told.contains("Wait a minute"), "{told}");
        std::fs::remove_dir_all(config.device).unwrap();
        let mut asked = queue.try_iter();
        assert!(matches!(asked.next(), Some(Job::Connect { trip: Some(Trip { who: None, .. }), .. })));
        assert!(matches!(asked.next(), Some(Job::Create(Some(realm), _)) if realm.login == place));
        assert!(matches!(asked.next(), Some(Job::Connect { trip: Some(Trip { who: Some(9), name, .. }), .. }) if name == "Rowan Fernhill"));
        assert!(matches!(asked.next(), Some(Job::Connect { who: Who::This(7), trip: None, .. })));
    }

    /// Needs `FREEREALMS_GAME`, the folder of an installed game, which is only read.
    #[cfg(unix)]
    #[test]
    fn a_world_that_cannot_be_saved_waits_and_goes_on_from_there() {
        use std::os::unix::fs::PermissionsExt;
        let Some(game) = std::env::var_os("FREEREALMS_GAME").map(PathBuf::from) else {
            return eprintln!("skipped: FREEREALMS_GAME is not set");
        };
        freerealms_net::staff_for_tests();
        let save = crate::script::world(None).unwrap();
        let mut session = Session::start(solo_files(&game, &save).unwrap(), false);
        let until = |session: &mut Session, wanted: fn(&State) -> bool, seconds| {
            let end = Instant::now() + Duration::from_secs(seconds);
            let mut place = None;
            while !wanted(session.state()) || wanted(&State::Playing) && place.is_none() {
                match session.poll() {
                    Some(Event::SelfMoved { position, .. }) => place = Some(position),
                    Some(_) => {}
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
                assert!(Instant::now() < end, "{:?}", session.state());
            }
            place
        };
        let playing: fn(&State) -> bool = |state| *state == State::Playing;
        let start = until(&mut session, playing, 60).unwrap();
        let writable = |yes| {
            let mode = std::fs::Permissions::from_mode(if yes { 0o700 } else { 0o500 });
            let mut folders = vec![save.join("state")];
            while let Some(folder) = folders.pop() {
                std::fs::set_permissions(&folder, mode.clone()).unwrap();
                let inside = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path());
                folders.extend(inside.filter(|path| path.is_dir()));
            }
        };
        // The server writes the first steps at once, with what they changed, and keeps the next for some seconds.
        let there = [start[0] + 6.0, start[1], start[2]];
        for step in [2.0, 4.0] {
            session.client().unwrap().walk([start[0] + step, start[1], start[2]], 0.0);
            std::thread::sleep(Duration::from_millis(500));
        }
        writable(false);
        session.client().unwrap().walk(there, 0.0);
        std::thread::sleep(Duration::from_millis(500));
        session.client().unwrap().chat("realm level 5");
        until(&mut session, |state| matches!(state, State::Unsaved(_)), 5);
        // Whatever is asked for meanwhile, the server that holds the last place stays.
        assert!(session.retry());
        session.save(true);
        std::thread::sleep(LOOK_AGAIN);
        until(&mut session, |state| matches!(state, State::Unsaved(_)), 5);
        // As "Your world" does.
        session.hold();
        assert_eq!(*session.state(), State::Stopping);
        until(&mut session, |state| matches!(state, State::Unsaved(_)), 5);
        writable(true);
        let back = until(&mut session, playing, 20).unwrap();
        assert!((back[0] - there[0]).abs() < 0.5, "{start:?} {back:?}");
        assert_eq!(session.fault(), None);
        drop(session);
        std::fs::remove_dir_all(save).unwrap();
    }

    #[test]
    fn the_list_shows_the_clothes_of_the_last_visit_but_not_those_of_another_world() {
        let device = std::env::temp_dir().join(format!("fr-app-clothes-{}", std::process::id()));
        std::fs::create_dir_all(&device).unwrap();
        let dressed = |guid: u64, name: &str, hat: &str| Actor {
            guid,
            kind: freerealms_net::ActorKind::Player,
            name: name.into(),
            name_id: 0,
            model: 1,
            scale: 1.0,
            position: [0.0; 3],
            heading: 0.0,
            texture: String::new(),
            tint: String::new(),
            tint_id: 0,
            attachments: vec![freerealms_net::Attachment { model_name: hat.into(), ..Default::default() }],
            head: String::new(),
            hair: String::new(),
            hair_color: 0,
            eye_color: 0,
            skin_tone: String::new(),
            face_paint: String::new(),
            customization: String::new(),
            interactable: false,
            profile: 0,
        };
        keep_clothes(&device, &dressed(1, "Ada Lake", "crown"));
        keep_clothes(&device, &dressed(2, "Bea Lake", "helmet"));
        let mut rows = [(1, "Ada Lake"), (2, "Somebody Else"), (3, "Cora Lake")].map(|(guid, name)| CharacterRow {
            guid,
            name: name.into(),
            model: 1,
            look: dressed(guid, name, "plain"),
        });
        dress_as_last_seen(&device, &mut rows);
        let hats = rows.map(|row| row.look.attachments[0].model_name.clone());
        assert_eq!(hats, ["crown", "plain", "plain"]);
        std::fs::remove_dir_all(device).unwrap();
    }
}
