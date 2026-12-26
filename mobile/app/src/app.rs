//! The game itself, without a window: the shells (`window.rs`, `ios.rs`, `--screenshot`) feed it
//! input and give it something to draw on.
use crate::{
    actor::{Player, Wish},
    cast::{Cast, Tables, View},
    creator::Lobby,
    effects::Drawn,
    feature::{self, Desk, Entry, Feature, Follow, Game},
    features,
    fonts::{self, Face, Fonts},
    gpu::Gpu,
    ground,
    hud::{self, Hud, Layer, Rect},
    clock::{self, Running},
    icons::{Icon, Icons},
    input::{Input, Key, Mode, Screen},
    library::{ChunkAt, Library, Region, chunk_at, guarded, nameless},
    limits,
    pace::Pace,
    rescue::{Footing, Next, REQUEST, Rescue, Step},
    scene::{Camera, Environment, Frame, Frustum, Scene, Stats},
    session::{Session, State, client_folder, plain, solo_files},
    sight::Sight,
    sky::{self, Sky, Skies},
    sound::{At, Out, Sound},
    way_out::WayOut,
    ui::{Edge, GAP, Line, Memory, ROW, Ui},
};
use fr_assets::{Packs, terrain};
use freerealms_net::{Event, NOT_IN_YET, NOT_LET_IN, SILENT, SoloConfig, wire};
use glam::{Vec2, Vec3, Vec4};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    f32::consts::FRAC_PI_2,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

/// Where to start and what to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// The client's folder, or the one that has it as `client` next to `server`.
    pub assets: PathBuf,
    /// Play in a solo world, and keep its save here. Without it there is only a place to look at,
    /// and the rest of this says which.
    pub save: Option<PathBuf>,
    /// The shell asks a player who has no world yet, instead of making a new one at once.
    pub asks: bool,
    /// Let the player make and choose their characters. Without it the first one plays, or a new one
    /// that always looks the same: for tests.
    pub creator: bool,
    pub zone: String,
    pub start: Vec3,
    /// Radians from north (x) towards east (z).
    pub yaw: f32,
    /// One sky and one hour everywhere, for pictures and tests.
    pub sky: Option<String>,
    pub hour: Option<f32>,
    pub outfit: String,
    /// Where the game is heard, if at all. The shells turn it on for a player; scripts, pictures and
    /// tests stay silent, because they run on somebody's desk.
    pub sound: Option<Out>,
    /// The phone's own settings ask for less motion or fewer flashes.
    pub calm: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            assets: PathBuf::new(),
            save: None,
            asks: false,
            creator: true,
            zone: "FabledRealms".into(),
            // Cobblestone Village.
            start: Vec3::new(-1904.46, -39.79, 413.3),
            yaw: 0.0,
            sky: None,
            hour: None,
            outfit: "human_m_freestyle_04.agr".into(),
            sound: None,
            calm: false,
        }
    }
}

mod backdrop;
use backdrop::Backdrop;

/// One chunk of the land.
enum Land {
    Loading,
    /// The zone has no chunk here.
    Nothing,
    Broken(String),
    Here(Region),
}

/// The loaded part of a zone. Worker threads read and upload; the frame only collects.
pub struct World {
    zone: String,
    wanted: Sender<ChunkAt>,
    loaded: Receiver<(ChunkAt, Land)>,
    regions: HashMap<ChunkAt, Land>,
    waiting: usize,
    environment: Option<Environment>,
    /// The fog of the environment with nothing taken off.
    fog_range: Vec4,
    skies: Option<Skies>,
}

/// Chunks asked for at once: enough to keep the workers busy, few enough that turning round does
/// not wait for what is now behind.
const IN_FLIGHT: usize = 4;

impl World {
    fn open(library: &Arc<Library>, zone: &str, sky: &str, hour: f32, fixed: bool) -> fr_assets::Result<Self> {
        if !limits::plain(zone) {
            return Err(fr_assets::Error::Invalid("zone name"));
        }
        let layers = terrain::parse_layers(&library.read(&format!("{zone}.gzne"))?)?;
        let light = |sky, what| {
            let light = Sky::load(library, sky).and_then(|sky| Ok((sky.environment(library, hour)?, sky)));
            light.inspect_err(|e| library.failed(&format!("{what} of {zone}"), &nameless(e))).ok()
        };
        // (R) Without any sky a place is white. Some name one that the client does not have, such as the
        // first house; what the original shows there is not known.
        let (environment, sky) = light(sky, "the sky").or_else(|| light(sky::USUAL, "the sky instead")).unzip();
        let skies = sky.map(|sky| Skies::new(library, sky, fixed));
        let (wanted, jobs) = mpsc::channel();
        let (done, loaded) = mpsc::channel();
        let shared = Arc::new((Mutex::new(jobs), zone.to_owned(), layers));
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() - 1).clamp(1, IN_FLIGHT);
        for _ in 0..threads {
            let (shared, done, library) = (shared.clone(), done.clone(), library.clone());
            std::thread::spawn(move || {
                let (jobs, zone, layers) = &*shared;
                // The threads end when the world drops its ends of the channels.
                loop {
                    let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
                    let Ok(at) = job else { return };
                    let land = match guarded(|| library.region(zone, at, layers)) {
                        Ok(region) => region.map_or(Land::Nothing, Land::Here),
                        Err(error) => {
                            library.failed(&format!("{zone} chunk {at:?}"), &error);
                            Land::Broken(error.to_string())
                        }
                    };
                    if done.send((at, land)).is_err() {
                        return;
                    }
                }
            });
        }
        let fog_range = environment.as_ref().map_or(Vec4::ZERO, |e| e.fog_range);
        Ok(Self { zone: zone.into(), wanted, loaded, regions: HashMap::new(), waiting: 0, environment, fog_range, skies })
    }

    /// The light where the player stands. True when they came under another sky.
    fn light(&mut self, library: &Arc<Library>, feet: Vec3, hour: f32, dt: f32) -> bool {
        let (Some(skies), Some(environment)) = (&mut self.skies, &mut self.environment) else { return false };
        let tile = [feet.x, feet.z].map(|v| (v / terrain::TILE_M).floor() as i32);
        let ground = match self.regions.get(&chunk_at(feet)) {
            Some(Land::Here(region)) => region.skies.get(&tile).copied(),
            _ => None,
        };
        let before = skies.name().to_owned();
        skies.update(library, ground, hour, dt, environment);
        self.fog_range = environment.fog_range;
        before != skies.name()
    }

    /// How far `eye` is from a chunk.
    fn gap(eye: Vec3, (x, z): ChunkAt) -> f32 {
        let axis = |c: i32, v: f32| {
            let from = c as f32 * terrain::CHUNK_M;
            (from - v).max(v - from - terrain::CHUNK_M).max(0.0)
        };
        Vec2::new(axis(x, eye.x), axis(z, eye.z)).length()
    }

    /// Show only this share of the way to the end of the land.
    fn see(&mut self, share: f32) {
        /// (R) Nearer than this the fog would be a wall around the player.
        const NEAREST: f32 = 160.0;
        if let Some(e) = &mut self.environment {
            e.fog_range = self.fog_range * share.max(NEAREST / self.fog_range.w).min(1.0);
        }
    }

    /// Drop what is out of sight.
    fn shrink(&mut self, eye: Vec3) {
        let Some(reach) = self.environment.as_ref().map(|e| e.fog_range.w) else { return };
        self.regions.retain(|&at, land| !matches!(land, Land::Here(_)) || Self::gap(eye, at) < reach);
        log::warn!("low memory: the land now ends at {reach:.0} m, {} chunks are left", self.regions().count());
    }

    /// Collect finished chunks, drop far ones and ask for the nearest missing ones. True when
    /// everything in view is there.
    fn stream(&mut self, eye: Vec3) -> bool {
        self.stream_within(eye, self.environment.as_ref().map_or(448.0, |e| e.fog_range.w))
    }

    fn stream_within(&mut self, eye: Vec3, reach: f32) -> bool {
        for (at, land) in self.loaded.try_iter() {
            self.waiting -= 1;
            self.regions.insert(at, land);
        }
        let gap = |at| Self::gap(eye, at);
        self.regions.retain(|&at, land| !matches!(land, Land::Here(_)) || gap(at) < reach + 64.0);
        let (cx, cz) = chunk_at(eye);
        let n = (reach / terrain::CHUNK_M).ceil() as i32;
        let mut missing: Vec<ChunkAt> = (cx - n..=cx + n)
            .flat_map(|x| (cz - n..=cz + n).map(move |z| (x, z)))
            .filter(|&at| gap(at) < reach && !self.regions.contains_key(&at))
            .collect();
        missing.sort_by(|&a, &b| gap(a).total_cmp(&gap(b)));
        let complete = missing.is_empty() && self.waiting == 0;
        for at in missing.into_iter().take(IN_FLIGHT.saturating_sub(self.waiting)) {
            if self.wanted.send(at).is_ok() {
                self.regions.insert(at, Land::Loading);
                self.waiting += 1;
            }
        }
        complete
    }

    pub fn regions(&self) -> impl Iterator<Item = &Region> + Clone {
        self.regions.values().filter_map(|land| if let Land::Here(region) = land { Some(region) } else { None })
    }
}

/// Playing in a solo world.
struct Play {
    session: Session,
    /// The server has said where the player is.
    placed: bool,
    /// The features have heard of a place since the connection was made.
    heard: bool,
    /// Everything was there once: from now on a lost connection does not hide the world.
    entered: bool,
    rescue: Rescue,
    /// Where the server last put the player, and how they faced.
    arrival: (Vec3, f32),
    /// Seconds that the player has been let in without being put anywhere.
    waited: f32,
    /// Seconds until another zone may be opened.
    zone_in: f32,
    /// Why this place cannot be shown.
    trouble: Option<String>,
    /// Seconds until the server is asked for the time.
    clock_in: f32,
    /// Seconds to the next save.
    save_in: f32,
    /// How many lines about the backup the player had, the seconds that the last one is still to be read,
    /// and that line.
    unsealed: (u32, f32, String),
    /// Shown before the world, while the player chooses a character.
    lobby: Lobby,
}

/// (R) Long enough to read, and out of the way again: it comes back at every start and return.
const UNSEALED_S: f32 = 20.0;

/// (R) What the camera looks at, above the player's feet.
const HEAD: Vec3 = Vec3::new(0.0, 1.6, 0.0);
/// (R) The first save comes early, to find a full or read-only disk before much is lost.
const FIRST_SAVE_S: f32 = 10.0;
/// (R) How often to save while playing, and while saving fails.
const SAVE_S: f32 = 120.0;
const SAVE_AGAIN_S: f32 = 30.0;

impl Play {
    fn new(session: Session) -> Self {
        Self {
            session,
            placed: false,
            heard: false,
            entered: false,
            rescue: Rescue::default(),
            arrival: Default::default(),
            waited: 0.0,
            zone_in: 0.0,
            trouble: None,
            clock_in: 0.0,
            save_in: FIRST_SAVE_S,
            unsealed: (0, 0.0, String::new()),
            lobby: Lobby::default(),
        }
    }

    fn choosing(&self) -> bool {
        *self.session.state() == State::Choosing
    }
}

/// The letters of what is said, and the height of a row of them and of a warning.
const SAID: f32 = 11.7;
const SAID_ROW: f32 = 14.0;
const WARNING_ROW: f32 = 18.0;
/// (R) Seconds until a server that let the player in and put them nowhere is not waited for any longer. It has started
/// by then, and answers within a second or two.
const ENTRY_S: f32 = 40.0;
const UNSAVED: &str = "Your progress is not being saved.";

/// Why the player cannot play, for a screen of its own.
struct Failure {
    title: &'static str,
    hints: Vec<String>,
    error: String,
}

/// The zone that is no match, dungeon or house; the server's `world.rs` has the same.
pub(crate) const OPEN_WORLD: u32 = 0;

/// The main menu among the open screens.
const MENU: feature::Open = feature::Open { owner: "app", name: "menu", beside: false };
/// The shell's screen for moving the world; see [`App::take_world`].
const WORLD: &str = "world";
/// The game dock's own picture for houses is named in `Images.txt`, but the original does not have it.
const HOUSE: &str = "icon_house_apartment_128.dds";

pub struct App {
    pub gpu: Arc<Gpu>,
    scene: Scene,
    format: wgpu::TextureFormat,
    config: Config,
    /// Before the packs it reads: the world's threads end with it.
    world: Option<World>,
    /// Behind whoever makes or chooses a character.
    backdrop: Option<Backdrop>,
    cast: Result<Cast, String>,
    play: Option<Play>,
    clock: Option<Running>,
    player: Player,
    settled: bool,
    /// The parts of the game, and what they share.
    features: Vec<Box<dyn Feature>>,
    way_out: WayOut,
    pub desk: Desk,
    fonts: Rc<RefCell<Fonts>>,
    icons: Option<Icons>,
    pub ui: Memory,
    /// The features' part of the interface, drawn with the next picture.
    layer: Layer,
    /// The player chose "World" in the menu.
    world_wanted: bool,
    /// Whose the action button is and what it says, and the camera of the last frame.
    action: Option<(&'static str, String)>,
    seen: View,
    /// The names on the screen as last drawn, the front one last.
    names: Vec<(Rect, u64)>,
    /// How often the server has put the player somewhere.
    pub arrivals: u32,
    sight: Sight,
    /// Families of packets that no feature asked for, with how many came.
    pub unclaimed: BTreeMap<(u16, u8), u32>,
    pub input: Input,
    pub screen: Screen,
    /// The device's points in one of the app's, see [`crate::input::zoom`].
    pub zoom: f32,
    /// So long the action button does nothing but attack: a fight has just ended, and the thumb still taps.
    calm_down: f32,
    /// Always show the touch controls, whatever the last input was.
    pub show_controls: bool,
    pub show_hud: bool,
    /// The window cannot be seen.
    hidden: bool,
    time: f32,
    frame_s: f32,
    stats: Stats,
    pace: Pace,
    /// Seconds that a whole picture of the world takes longer, as on a weak device. For tests.
    pub brake: f32,
}

impl App {
    pub fn new(gpu: Arc<Gpu>, format: wgpu::TextureFormat, config: Config) -> Self {
        let scene = Scene::new(gpu.clone(), format);
        let fonts = Rc::new(RefCell::new(Fonts::new(gpu.clone(), &scene.layouts)));
        let mut app = Self {
            player: Player::new(config.start, config.yaw),
            features: Vec::new(),
            way_out: WayOut::default(),
            desk: Desk::new(Follow { yaw: config.yaw, pitch: 0.28, distance: 6.5 }),
            fonts,
            icons: None,
            ui: Memory::default(),
            layer: Layer::default(),
            world_wanted: false,
            action: None,
            seen: View::default(),
            names: Vec::new(),
            arrivals: 0,
            sight: Sight::default(),
            unclaimed: BTreeMap::new(),
            world: None,
            backdrop: None,
            cast: Err(String::new()),
            play: None,
            clock: None,
            settled: false,
            input: Input::default(),
            screen: Screen { size: Vec2::ONE, insets: [0.0; 4], scale: 1.0 },
            zoom: 1.0,
            calm_down: 0.0,
            show_controls: cfg!(any(target_os = "ios", target_os = "android")),
            show_hud: true,
            hidden: false,
            time: 0.0,
            frame_s: 0.0,
            stats: Stats::default(),
            pace: Pace::default(),
            brake: 0.0,
            config,
            format,
            scene,
            gpu,
        };
        app.open(None);
        app
    }

    /// Read the files of the game folder again, or of another one. The old folder stays the player's
    /// when another one does not have the game.
    pub fn open(&mut self, assets: Option<&Path>) {
        // The server that waits for room holds what it could not write, so it must not start again.
        if assets.is_none() && self.play.as_mut().is_some_and(|play| play.session.retry()) {
            return;
        }
        let old = assets.map(|new| std::mem::replace(&mut self.config.assets, new.into()));
        (self.play, self.world, self.backdrop, self.settled) = (None, None, None, false);
        self.desk.leave_place();
        (self.desk.zone, self.layer) = (None, Layer::default());
        (self.features, self.way_out) = (features::all(), WayOut::default());
        for feature in self.features.iter().filter(|_| cfg!(debug_assertions)) {
            for op in feature::in_vain(feature.as_ref()) {
                log::error!("{} asks for {op:?}, which only comes as an event", feature.name());
            }
        }
        self.cast = self.start();
        if let Err(error) = &mut self.cast {
            log::error!("{error}");
            let folder = self.config.assets.to_string_lossy();
            if !folder.is_empty() {
                *error = error.replace(&*folder, "this folder");
            }
            if let Some(old) = old {
                self.config.assets = old;
            }
        }
    }

    fn start(&mut self) -> Result<Cast, String> {
        let packs = Packs::open(&client_folder(&self.config.assets)).map_err(|e| e.to_string())?;
        let library = Arc::new(Library::new(packs, self.gpu.clone(), self.scene.layouts.clone()));
        self.fonts.borrow_mut().load(&library);
        self.icons = Some(Icons::new(library.clone(), self.scene.layouts.clone()));
        self.desk.stage.open(library.clone());
        let tables = Tables::load(&library);
        let tables = if self.config.save.is_some() {
            tables.map_err(|e| e.to_string())?
        } else {
            tables.inspect_err(|error| library.failed("the client's tables", error)).unwrap_or_default()
        };
        let mut cast = Cast::new(library.clone(), tables);
        let Config { assets, save, sound, .. } = &self.config;
        cast.sound = Sound::start(&client_folder(assets), sound, save.as_deref());
        if let Some(save) = save {
            cast.effects.keep(save);
        }
        cast.effects.wishes.system = self.config.calm;
        cast.sound.hide(self.hidden);
        if let Some(save) = &self.config.save {
            let files = solo_files(&self.config.assets, save)?;
            let begin = if self.config.creator { Session::choose } else { Session::start };
            self.play = Some(Play::new(begin(files, self.config.asks)));
        } else {
            let config = &self.config;
            let sky = config.sky.as_deref().unwrap_or(sky::USUAL);
            let world = World::open(&library, &config.zone, sky, self.hour(), config.sky.is_some());
            self.world = Some(world.map_err(|e| e.to_string())?);
            cast.wear(&self.config.outfit);
        }
        Ok(cast)
    }

    /// How it stands with the player's own world, also while no frames are drawn.
    pub fn world_state(&mut self) -> Option<&State> {
        let play = self.play.as_mut()?;
        play.session.listen();
        Some(play.session.state())
    }

    /// The files and folders of the player's world.
    pub fn solo(&self) -> Result<SoloConfig, String> {
        solo_files(&self.config.assets, self.config.save.as_deref().ok_or("There is no save folder.")?)
    }

    /// Stop the world, to move it. [`App::open`] goes on.
    pub fn hold(&mut self) {
        self.input.release();
        if let Ok(cast) = &mut self.cast {
            cast.sound.leave();
        }
        if let Some(play) = &mut self.play {
            play.session.hold();
        }
    }

    /// The app is about to end by a panic: have the world saved, which its server does on a thread of its
    /// own, and wait for that. The phone's backup gets it too, as whenever the player leaves.
    pub fn last_save(&mut self) {
        if let Some(play) = &mut self.play {
            play.session.save(true);
        }
        self.play = None;
    }

    /// Make a new world for a player who has none.
    pub fn new_world(&mut self) {
        if let Some(play) = &mut self.play {
            play.session.connect(false);
        }
    }

    /// Whether the game files were found.
    pub fn has_world(&self) -> bool {
        self.cast.is_ok()
    }

    /// Whether there is a game to play, or one on its way.
    pub fn playable(&self) -> bool {
        self.failure().is_none()
    }

    /// Whether the player is making or choosing a character.
    fn choosing(&self) -> bool {
        self.play.as_ref().is_some_and(Play::choosing)
    }

    /// The system's back: what Escape does on a computer. False when there is nothing to close.
    pub fn back(&mut self) -> bool {
        if self.choosing() {
            return self.failure().is_none() && self.play.as_mut().is_some_and(|play| play.lobby.back());
        }
        // A game that took the controls, such as a race, has its own way out.
        let open = !self.desk.screens.shown().is_empty() || self.input.mode() != Mode::Walk;
        if open {
            self.input.key(Key::Close, true);
            self.input.key(Key::Close, false);
        }
        open
    }

    fn failure(&self) -> Option<Failure> {
        let cast = match &self.cast {
            Ok(cast) => cast,
            Err(error) => {
                let folder = if cfg!(target_os = "ios") {
                    "the Files app, On My iPhone or iPad, Free Realms".into()
                } else {
                    self.config.assets.display().to_string()
                };
                let hint = "Copy the client and server folders of your own installed game here:".into();
                return Some(Failure {
                    title: "Free Realms files not found",
                    hints: vec![hint, folder],
                    error: error.clone(),
                });
            }
        };
        let play = self.play.as_ref()?;
        if matches!(play.session.state(), State::Unsaved(error) if error == SILENT) {
            return Some(Failure {
                title: "Your world does not answer",
                hints: vec![
                    "It may only be slow. The game goes on by itself as soon as it answers.".into(),
                    "If it takes longer than a minute, close Free Realms completely and open it again.".into(),
                ],
                error: "You may lose the last two minutes.".into(),
            });
        }
        if let State::Unsaved(error) = play.session.state() {
            return Some(Failure {
                title: "Your game cannot be saved",
                hints: vec![
                    "It stands still so that you do not lose more than your last step.".into(),
                    "Make room on this device. It goes on by itself once it can be saved.".into(),
                ],
                error: plain(error, self.config.save.as_deref(), &self.config.assets).0,
            });
        }
        let (title, error) = if let State::Failed(error) = play.session.state() {
            ("Your world could not be started", error)
        } else {
            ("This place could not be loaded", play.trouble.as_ref().or(cast.fault.as_ref())?)
        };
        let (error, own) = plain(error, self.config.save.as_deref(), &self.config.assets);
        let mut hints = Vec::new();
        if !own && ![NOT_LET_IN, NOT_IN_YET].contains(&error.as_str()) {
            hints.push("Check that the client and server folders were copied completely.".into());
        }
        if cfg!(any(target_os = "ios", target_os = "android")) && matches!(play.session.state(), State::Failed(_)) {
            hints.push("\"Your world\" leads to your earlier ones, the backup's among them, and to the one on your PC.".into());
            hints.push("The button beside it puts the game's files right. Your world is not touched by that.".into());
        }
        Some(Failure { title, hints, error })
    }

    /// Tell the app its drawable: size in pixels, pixels per point, safe-area insets in points.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32, insets: [f32; 4]) {
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let size = Vec2::new(width as f32, height as f32) / scale;
        self.zoom = crate::input::zoom(size);
        let insets = insets.map(|inset| inset / self.zoom);
        self.screen = Screen { size: size / self.zoom, insets, scale: scale * self.zoom };
    }

    pub fn look(&mut self, yaw: f32, pitch: f32, distance: f32) {
        self.desk.follow = Follow { yaw, pitch, distance };
    }

    /// The app leaves the screen: begin to put the save on disk, because it may never come back.
    /// The shell keeps the app alive while [`App::saving`].
    pub fn leave(&mut self) {
        self.input.release();
        self.each(|feature, game| feature.hidden(game));
        if let Ok(cast) = &mut self.cast {
            cast.sound.leave();
        }
        if let Some(play) = &mut self.play {
            play.session.save(true);
        }
    }

    pub fn saving(&self) -> bool {
        self.play.as_ref().is_some_and(|play| play.session.saving())
    }

    /// Do not wait for ever for a world that let the player in and then ended the visit.
    fn wait_for_entry(&mut self, dt: f32) {
        let Some(play) = &mut self.play else { return };
        match play.session.state() {
            // A new zone is loaded within one long frame.
            State::Playing if !play.placed => play.waited += dt.min(1.0),
            // On its way again after a lost connection, perhaps for the same reason.
            State::Connecting if !play.placed => {}
            _ => play.waited = 0.0,
        }
        if play.waited > ENTRY_S {
            play.waited = 0.0;
            play.session.give_up(NOT_IN_YET);
        }
    }

    /// Save now and then while playing, so that a disk that takes no more is noticed while the
    /// player can still do something about it.
    fn save_sometimes(&mut self, dt: f32) {
        let Some(play) = self.play.as_mut().filter(|play| play.placed) else { return };
        let every = if play.session.fault().is_some() { SAVE_AGAIN_S } else { SAVE_S };
        play.save_in = play.save_in.min(every) - dt;
        if play.save_in <= 0.0 && !play.session.saving() {
            play.save_in = SAVE_S;
            play.session.save(false);
        }
    }

    /// The warning that nothing is saved, for as long as that is so. Another warning stays without it.
    fn warn_unsaved(&mut self) {
        let warning = &mut self.desk.warning;
        if let Some(fault) = self.play.as_ref().and_then(|play| play.session.fault()) {
            let room = if fault == SILENT { "" } else { " Is there free space on this device?" };
            *warning = Some(format!("{UNSAVED}{room} ({})", fault.chars().take(90).collect::<String>()));
        } else if warning.as_ref().is_some_and(|words| words.starts_with(UNSAVED)) {
            *warning = None;
        }
    }

    /// For a while, that the phone's backup has only an older world, or that a save is missing. Any other
    /// warning goes first.
    fn warn_unsealed(&mut self, dt: f32) {
        let Some(play) = self.play.as_mut().filter(|play| play.placed) else { return };
        let (count, line) = play.session.unsealed();
        let warning = &mut self.desk.warning;
        let ours = !play.unsealed.2.is_empty() && warning.as_ref() == Some(&play.unsealed.2);
        if count != play.unsealed.0 {
            play.unsealed = (count, UNSEALED_S, line);
        }
        if play.unsealed.1 <= 0.0 {
            if ours {
                *warning = None;
            }
        } else if ours || warning.is_none() {
            play.unsealed.1 -= dt;
            *warning = Some(play.unsealed.2.clone());
        }
    }

    /// The window cannot be seen, or can again.
    pub fn hide(&mut self, hidden: bool) {
        self.hidden = hidden;
        if hidden {
            self.each(|feature, game| feature.hidden(game));
        }
        if let Ok(cast) = &mut self.cast {
            cast.sound.hide(hidden);
        }
    }

    /// The system runs out of memory and may end the app: let go of what can be loaded again.
    pub fn free_memory(&mut self) {
        self.sight.warn();
        if let Some(world) = &mut self.world {
            world.see(self.sight.share());
            world.shrink(self.player.feet);
        }
        if let Ok(cast) = &mut self.cast {
            cast.rest(self.player.feet);
            cast.effects.free_memory();
            cast.library.tidy();
        }
    }

    /// While the system stays short of memory the view does not grow.
    pub fn set_short_of_memory(&mut self, on: bool) {
        self.sight.short = on;
    }

    /// The phone's settings changed, see [`Config::calm`].
    pub fn set_calm(&mut self, on: bool) {
        self.config.calm = on;
        if let Ok(cast) = &mut self.cast {
            cast.effects.wishes.system = on;
        }
    }

    /// Whether the player asked to write since the last call; the shell brings the keyboard.
    pub fn take_typing(&mut self) -> bool {
        self.ui.take_asking()
    }

    /// Where the player writes now, in the device's own points; `None` when the keyboard is to go away.
    pub fn line(&self) -> Option<Line> {
        let line = self.ui.line()?;
        let Rect { min, max } = line.rect;
        Some(Line { rect: Rect { min: min * self.zoom, max: max * self.zoom }, em: line.em * self.zoom, ..line })
    }

    /// The shell lays a line of its own over [`App::line`], and its keyboard covers so many of the device's
    /// points at the bottom.
    pub fn keyboard(&mut self, covered: f32) {
        self.ui.native = true;
        self.ui.covered = if covered.is_finite() { (covered / self.zoom).max(0.0) } else { 0.0 };
    }

    /// The file of the letters in that line.
    pub fn letters(&self) -> PathBuf {
        client_folder(&self.config.assets).join(fonts::FILES[Face::Body as usize])
    }

    /// Whether the player asked for the screen that moves their world since the last call.
    pub fn take_world(&mut self) -> bool {
        std::mem::take(&mut self.world_wanted)
    }

    /// The line the player wrote with the system's keyboard.
    pub fn say(&mut self, text: &str) {
        self.ui.write(text, true);
    }

    /// Let every feature do something with the game.
    fn each(&mut self, mut run: impl FnMut(&mut dyn Feature, &mut Game)) {
        self.each_pressed(&[], 0.0, &mut run);
    }

    fn each_pressed(&mut self, pressed: &[Key], dt: f32, run: &mut dyn FnMut(&mut dyn Feature, &mut Game)) {
        let Ok(cast) = &mut self.cast else { return };
        let mut game = Game {
            owner: "",
            cast,
            player: &mut self.player,
            input: &mut self.input,
            desk: &mut self.desk,
            client: self.play.as_ref().and_then(|play| play.session.client()),
            world: self.world.as_ref(),
            pressed,
            view: self.seen,
            dt,
            time: self.time,
        };
        self.features.retain_mut(|feature| {
            game.owner = feature.name();
            // Half done as it is, a feature that failed is not asked again; the rest of the game goes on.
            let whole = catch_unwind(AssertUnwindSafe(|| run(feature.as_mut(), &mut game))).is_ok();
            if !whole {
                log::error!("{} stopped with a panic and is left out", game.owner);
                game.forget();
                self.way_out.lost(game.owner);
                game.say("Something went wrong, and a part of the game is missing now. It is back when you start the game again.");
            }
            whole
        });
    }

    /// Take in what the server sent: the world first, then the features.
    fn listen(&mut self) {
        for _ in 0..limits::EVENTS {
            let Some(mut event) = self.play.as_mut().and_then(|play| play.session.poll()) else { break };
            limits::bound(&mut event);
            self.hear(&event);
            self.way_out.hear(&event);
            if let Event::Packet(packet) = &event {
                let mut claimed = false;
                self.each(|feature, game| {
                    if feature::wants(feature, packet) {
                        claimed = true;
                        feature.packet(game, packet);
                    }
                });
                if let ([a, b, rest @ ..], false) = (&packet[..], claimed) {
                    let kind = rest.first().copied().unwrap_or(0);
                    *self.unclaimed.entry((u16::from_le_bytes([*a, *b]), kind)).or_default() += 1;
                }
            } else {
                self.each(|feature, game| feature.event(game, &event));
            }
        }
        let failed = self.failure().is_some();
        if let Some(play) = &mut self.play
            && (failed || *play.session.state() != State::Playing)
            && std::mem::take(&mut play.heard)
        {
            play.placed = false;
            // A feature may have held a key, as on the way to an enemy.
            self.input.release();
            self.desk.leave_place();
            if let Ok(cast) = &mut self.cast {
                cast.sound.leave_place();
                cast.effects.stop_all();
            }
            self.each(|feature, _| feature.reset());
            self.way_out.reset();
        }
    }

    /// The time of day in the game.
    fn hour(&self) -> f32 {
        self.config.hour.or(self.clock.as_ref().map(Running::hour)).unwrap_or(clock::USUAL)
    }

    fn ask_time(&mut self, dt: f32) {
        let Some(play) = &mut self.play else { return };
        play.clock_in -= dt;
        if play.clock_in <= 0.0
            && let Some(client) = play.session.client()
        {
            client.send(&wire::clock::ask());
            play.clock_in = clock::ASK_S;
        }
    }

    /// Load the zone the server named last, unless it is there.
    fn enter_zone(&mut self, dt: f32) {
        let hour = self.hour();
        let (Some(play), Ok(cast), Some(zone)) = (&mut self.play, &self.cast, &self.desk.zone) else { return };
        play.zone_in -= dt;
        if self.world.is_some() || play.trouble.is_some() || play.zone_in > 0.0 {
            return;
        }
        play.zone_in = limits::ZONE_S;
        // The world's sky comes as a bare name, an instance's as a file.
        let sky = zone.sky.strip_suffix(".xml").unwrap_or(&zone.sky);
        let sky = if sky.is_empty() { sky::USUAL } else { sky };
        let sky = self.config.sky.as_deref().unwrap_or(sky);
        match World::open(&cast.library, &zone.name, sky, hour, self.config.sky.is_some()) {
            Ok(new) => self.world = Some(new),
            Err(error) => {
                log::error!("zone {}: {}", zone.id, nameless(&error));
                play.trouble = Some(error.to_string());
            }
        }
    }

    /// What an event means for the world itself.
    fn hear(&mut self, event: &Event) {
        let (Some(play), Ok(cast)) = (&mut self.play, &mut self.cast) else { return };
        let own = play.session.client().map_or(0, |c| c.guid());
        match event {
            Event::Zone(zone) => {
                log::info!("entering zone {}, which looks like {}", zone.id, zone.geometry);
                cast.clear();
                (play.placed, play.heard, self.settled) = (false, true, false);
                (play.rescue, play.trouble) = Default::default();
                play.clock_in = 0.0;
                self.desk.leave_place();
                self.desk.zone = Some(zone.clone());
                // Before the features hear of it: what they start for the new place is to stay.
                cast.sound.enter_zone(&zone.name, if zone.sky.is_empty() { sky::USUAL } else { &zone.sky });
                // The old zone goes before the new one comes, or both would be in memory.
                if self.world.as_ref().is_some_and(|world| world.zone != zone.name) {
                    self.world = None;
                }
                play.entered &= self.world.is_some();
            }
            Event::SelfMoved { position, heading } => {
                let (feet, yaw) = (Vec3::from(*position), FRAC_PI_2 - heading);
                if !feet.is_finite() || !yaw.is_finite() {
                    return;
                }
                log::info!("the server puts the player at {feet}");
                if !std::mem::replace(&mut play.placed, true) {
                    self.desk.follow.yaw = yaw;
                    play.session.placed();
                }
                play.arrival = (feet, yaw);
                self.player.put(feet, yaw);
                cast.sound.arrive();
                if let Some(skies) = self.world.as_mut().and_then(|world| world.skies.as_mut()) {
                    skies.arrive();
                }
                self.arrivals += 1;
                self.settled = false;
            }
            Event::Own(actor) => cast.dress_own(actor),
            Event::Added(actor) if actor.guid != own => cast.add((**actor).clone()),
            Event::Moved { guid, position, heading } => cast.moved(*guid, *position, *heading),
            Event::Animated { guid, animation, base } if *guid == own => cast.animated_own(*animation, *base),
            Event::Animated { guid, animation, base } => cast.animated(*guid, *animation, *base),
            Event::Removed { guid } => cast.remove(*guid),
            Event::Packet(message) => {
                if let Some(clock) = wire::clock::read(message).map(Running::new) {
                    if self.clock.is_none() {
                        log::info!("the game's day is at {:.2} h", clock.hour());
                    }
                    self.clock = Some(clock);
                }
            }
            _ => {}
        }
    }

    /// Whether the player can act: in the world, on loaded ground, in their own body.
    fn in_world(&mut self) -> bool {
        let dressed = self.cast.as_mut().is_ok_and(|cast| cast.own().is_some());
        self.settled && self.play.as_ref().is_none_or(|play| play.placed && dressed)
    }

    /// After a frame on the screen that took so long: draw less if the device is too slow, or more again.
    pub fn paced(&mut self, dt: f32) {
        let loading = self.world.as_ref().is_none_or(|world| world.waiting > 0);
        if loading || self.hidden || !self.in_world() { self.pace.pause() } else { self.pace.frame(dt) }
    }

    pub fn braked(&self) -> Duration {
        Duration::from_secs_f32((self.brake * self.pace.detail().size.powi(2)).clamp(0.0, 1.0))
    }

    fn view(&self) -> View {
        let aspect = self.screen.size.x / self.screen.size.y.max(1.0);
        let camera = self.camera();
        View { view_proj: camera.view_proj(aspect), eye: camera.eye, size: self.screen.size }
    }

    pub(crate) fn retry_button(&self) -> Rect {
        let middle = self.screen.size * 0.5 + Vec2::new(0.0, 80.0);
        Rect { min: middle - Vec2::new(80.0, 20.0), max: middle + Vec2::new(80.0, 20.0) }
    }

    /// A tap that no button of the interface took.
    fn tap(&mut self, at: Vec2) {
        if self.failure().is_some() {
            if self.retry_button().holds(at) {
                self.open(None);
            }
            return;
        }
        if self.choosing() {
            return;
        }
        let Ok(cast) = &self.cast else { return };
        // A name under the stick is not what a thumb there means.
        let name = self.names.iter().rev().find(|(room, _)| room.holds(at) && !self.screen.stick_rest().holds(at));
        let named = name.map(|(_, guid)| *guid).filter(|guid| cast.get(*guid).is_some());
        let actor = named.or_else(|| cast.pick(&self.seen, at));
        let mut taken = false;
        self.each(|feature, game| taken = taken || feature.tap(game, at, actor));
        if !taken {
            (self.desk.selected, self.desk.offered) = (actor, None);
        }
    }

    /// Whether the action button rests after a fight.
    fn calming(&self) -> bool {
        self.calm_down > 0.0 && self.action.as_ref().is_none_or(|(owner, _)| *owner != "combat")
    }

    /// The action button, for the feature whose words it shows. False when none has a use for it.
    fn interact(&mut self) -> bool {
        let Some(owner) = self.action.as_ref().map(|(owner, _)| *owner) else { return false };
        let mut taken = false;
        self.each(|feature, game| {
            if feature.name() == owner {
                taken = feature.act(game);
            }
        });
        taken
    }

    /// The way the player faces.
    pub fn heading(&self) -> f32 {
        self.player.yaw
    }

    /// Whether the player stands in the world or chooses who does, or why it will not come to that.
    pub fn ready(&mut self) -> Result<bool, String> {
        match self.failure() {
            Some(failure) => Err(format!("{}: {}", failure.title, failure.error)),
            None => Ok(self.choosing() || self.in_world()),
        }
    }

    /// Advance the game by `dt` seconds. True when all chunks in view are loaded.
    pub fn update(&mut self, dt: f32) -> bool {
        self.time += dt;
        self.frame_s += (dt - self.frame_s) * 0.05;
        self.desk.stage.begin();
        self.listen();
        self.enter_zone(dt);
        self.wait_for_entry(dt);
        self.save_sometimes(dt);
        self.warn_unsaved();
        self.warn_unsealed(dt);
        if self.said_room().is_some() {
            self.desk.lines.retain_mut(|(_, left)| {
                *left -= dt;
                *left > 0.0
            });
        }
        if let Ok(cast) = &mut self.cast {
            cast.update(dt);
            self.desk.selected = self.desk.selected.filter(|guid| cast.get(*guid).is_some());
        }
        if let (Some(play), Ok(cast)) = (&mut self.play, &mut self.cast) {
            if play.lobby.update(&mut play.session, cast, dt, self.config.calm) {
                play.entered = false;
                play.lobby.shade(&backdrop::SPOT);
                let letters = self.fonts.borrow().group.clone();
                play.lobby.paint_portrait(&mut self.scene, &self.gpu, &letters);
                if self.backdrop.is_none() {
                    // The world that was left goes first, or both would be in memory. The next one is named anew.
                    (self.world, self.desk.zone) = (None, None);
                }
                self.backdrop.get_or_insert_with(|| Backdrop::open(&cast.library)).update(dt);
            } else {
                // Sitters that came too late.
                drop(cast.posed());
                if self.backdrop.take().is_some() {
                    self.scene.put_easel_away();
                }
            }
        }
        let pressed = self.input.take_pressed();
        self.each_pressed(&pressed, dt, &mut |feature, game| feature.update(game));
        if pressed.contains(&Key::Close) && !self.choosing() {
            self.desk.screens.back();
        }
        // The failure screen stands above whatever a feature opens, and its button takes the touch.
        let failed = self.failure().is_some();
        self.input.set_mode(match () {
            () if failed => Mode::Walk,
            () if self.choosing() => Mode::Window,
            () => self.desk.mode(),
        });
        self.input.panel = !failed && self.desk.screens.beside();
        let complete = self.play_on(dt);
        self.seen = self.view();
        self.interface(dt);
        if let Ok(cast) = &mut self.cast {
            self.desk.stage.place(cast, self.player.feet);
            let near = self.world.iter().flat_map(World::regions).flat_map(|region| &region.effects);
            let me = self.play.as_ref().and_then(|play| play.session.client()).map_or(0, |client| client.guid());
            let place = cast.own_ride().map_or_else(|| self.desk.stage.me(&self.player), |(_, effects)| effects);
            cast.play_effects(dt, (me, place), near);
        }
        complete
    }

    /// The player's own part of a frame: the camera, taps and walking.
    fn play_on(&mut self, dt: f32) -> bool {
        /// (R) Turning speed, in radians per point.
        const TURN: f32 = 0.0065;
        let look = self.input.take_look() * TURN;
        let zoom = self.input.take_zoom();
        let (jump, mut act) = self.input.take_buttons();
        if let Some(at) = self.input.take_tap() {
            self.tap(at);
        }
        let follow = &mut self.desk.follow;
        follow.yaw = (follow.yaw + look.x).rem_euclid(std::f32::consts::TAU);
        follow.pitch = (follow.pitch + look.y).clamp(-0.6, 1.4);
        follow.distance = (follow.distance * zoom).clamp(1.5, 25.0);

        let hour = self.hour();
        self.ask_time(dt);
        let playing = self.play.as_ref().is_none_or(|play| play.placed);
        let Some(world) = self.world.as_mut().filter(|_| playing) else { return true };
        // The time in the background is not one of quiet.
        self.sight.rest(dt.min(0.25));
        let complete = world.stream(self.player.feet);
        if let Ok(cast) = &mut self.cast {
            cast.sound.hour = hour;
            if world.light(&cast.library, self.player.feet, hour, dt)
                && let Some(skies) = &world.skies
            {
                cast.sound.under(skies.name());
            }
        }
        world.see(self.sight.share());
        // The ground under the player must be there before they can stand on it.
        let land = match world.regions.get(&chunk_at(self.player.feet)) {
            None | Some(Land::Loading) => return complete,
            Some(Land::Broken(error)) => {
                if let Some(play) = &mut self.play {
                    play.trouble = Some(error.clone());
                }
                return complete;
            }
            Some(Land::Nothing) => false,
            Some(Land::Here(_)) => true,
        };
        if land && !self.settled {
            let grounds: Vec<_> = world.regions().map(|r| &r.ground).collect();
            self.settled = self.player.settle(&grounds);
        }
        let drives = self.input.mode() == Mode::Drive;
        let footing = Footing {
            land,
            settled: self.settled,
            complete,
            fell: self.player.lost() && !drives,
            entered: self.play.as_ref().is_some_and(|play| play.entered),
            guided: drives || self.desk.zone.as_ref().is_some_and(|zone| zone.id != OPEN_WORLD),
        };
        match footing.next() {
            Next::Go => {}
            Next::Hover => {
                self.player.hover();
                self.settled = true;
            }
            Next::Return => {
                if let Some(play) = &self.play {
                    self.player.put(play.arrival.0, play.arrival.1);
                }
                self.settled = false;
                return complete;
            }
            Next::Help => {
                self.rescue(dt, !footing.guided);
                return complete;
            }
        }
        if let Some(play) = self.play.as_mut().filter(|_| self.settled) {
            play.rescue = Rescue::default();
        }
        if !self.in_world() {
            return complete;
        }
        act &= self.input.buttons() && !self.calming();
        if act && self.interact() {
            act = false;
        }
        let eye = self.camera().eye;
        let (Some(world), Ok(cast)) = (&self.world, &mut self.cast) else { return complete };
        let grounds: Vec<_> = world.regions().map(|r| &r.ground).collect();
        // A long stall, such as coming back from the background, is not walked through.
        let dt = dt.min(0.25);
        // Who drives moves the player, and tells the server where to; also while a window is open.
        let walking = !self.desk.modes.driving();
        if walking {
            let walk = self.input.walk();
            let (sin, cos) = self.desk.follow.yaw.sin_cos();
            let (forward, right) = (Vec2::new(cos, sin), Vec2::new(-sin, cos));
            self.player.step(Wish { walk: forward * walk.y + right * walk.x, jump, act }, &grounds, dt);
        }
        cast.look(dt, eye, grounds.iter().copied());
        let riding = cast.own_ride().is_some();
        if let Some((body, motion)) = cast.own_motion().filter(|_| !riding) {
            self.player.animate(body, motion, dt);
        }
        if let Some(play) = &mut self.play {
            play.entered = true;
            if let Some(client) = play.session.client().filter(|_| walking) {
                client.walk(self.player.feet.to_array(), FRAC_PI_2 - self.player.yaw);
            }
        }
        complete
    }

    /// There is no ground for the player: in the open world the server knows a safe place.
    fn rescue(&mut self, dt: f32, ask: bool) {
        let Some(play) = &mut self.play else { return };
        let Some(client) = play.session.client() else { return };
        match play.rescue.tick(dt.min(0.25)) {
            Step::Ask if ask => {
                log::warn!("no ground at {}: asking for a safe place", self.player.feet);
                client.send(&REQUEST);
            }
            Step::GiveUp => play.trouble = Some("There is no ground where you are.".into()),
            Step::Ask | Step::Wait => {}
        }
    }

    /// Build the features' interface, and do what the player pressed in it.
    fn interface(&mut self, dt: f32) {
        self.fonts.borrow_mut().tidy();
        if let Some(icons) = &mut self.icons {
            icons.collect();
        }
        self.ui.begin(self.input.take_touches());
        let entered = self.play.as_ref().is_none_or(|play| play.entered) && self.failure().is_none();
        let mut memory = std::mem::take(&mut self.ui);
        let hud = Hud::new(self.screen.scale, self.fonts.clone());
        let icons = self.icons.take();
        let mut ui = Ui::new(self.screen, hud, icons.as_ref(), &mut memory, dt);
        if entered {
            let shown = self.desk.screens.shown();
            if shown.iter().all(|screen| screen.beside) {
                self.menu_button(&mut ui);
                self.leave_button(&mut ui, dt);
                self.each_pressed(&[], dt, &mut |feature, game| {
                    // One that failed in a list leaves its clip behind.
                    ui.hud.clip = None;
                    feature.hud(game, &mut ui);
                });
            }
            for (screen, layer) in shown.into_iter().zip(1..) {
                (ui.layer, ui.hud.clip) = (layer, None);
                if screen == MENU {
                    self.menu(&mut ui);
                } else {
                    self.each_pressed(&[], dt, &mut |feature, game| {
                        if feature.name() == screen.owner {
                            feature.screen(game, screen.name, &mut ui);
                        }
                    });
                }
                // The way back of this screen, whatever lies over it.
                if ui.take_back() {
                    self.desk.screens.close(screen.owner, screen.name);
                }
            }
        }
        if let Some(play) = self.play.as_mut().filter(|play| play.choosing()) {
            self.world_wanted |= play.lobby.screen(&mut ui, &mut play.session, self.config.asks);
        }
        (self.layer, self.icons) = (ui.finish(), icons);
        for gone in self.desk.screens.take_closed() {
            self.each(|feature, game| {
                if feature.name() == gone.owner {
                    feature.closed(game, gone.name);
                }
            });
        }
        let mut action = None;
        self.each(|feature, game| {
            action = action.take().or_else(|| Some((feature.name(), feature.action(game)?)));
        });
        self.action = action;
        /// (R) Long enough for a thumb that was attacking to stop.
        const CALM_DOWN_S: f32 = 1.5;
        if self.desk.modes.now().1 == Mode::Fight {
            self.calm_down = CALM_DOWN_S;
        } else if self.input.buttons() && self.in_world() {
            self.calm_down = (self.calm_down - dt).max(0.0);
        }
        self.input.zones = memory.take_zones();
        if memory.clicked && let Ok(cast) = &mut self.cast {
            cast.sound.play_named("UI_ButtonPress", At::Everywhere);
        }
        self.ui = memory;
    }

    /// What the features and the shell put into the main menu. Test screens show only in a test.
    fn entries(&self) -> Vec<(&'static str, Entry)> {
        let testing = self.desk.testing;
        let shown = self.features.iter().filter(|feature| testing || feature.name() != "gallery");
        let world = Entry { label: "World", icon: Icon::file(HOUSE), screen: WORLD };
        let shell = self.config.asks.then_some((MENU.owner, world));
        shown.filter_map(|feature| Some((feature.name(), feature.menu()?))).chain(shell).collect()
    }

    fn menu_button(&mut self, ui: &mut Ui) {
        if !self.entries().is_empty() {
            let place = ui.slot(Edge::TopRight, Vec2::new(72.0, ROW));
            if ui.button(place, "Menu") {
                self.desk.screens.open(MENU);
            }
        }
    }

    /// Out of a game whose own Quit button is gone, see [`WayOut`].
    fn leave_button(&mut self, ui: &mut Ui, dt: f32) {
        if !self.way_out.needed(dt) {
            return;
        }
        let place = ui.slot(Edge::TopRight, Vec2::new(72.0, ROW));
        if ui.button(place, "Leave")
            && let Some(client) = self.play.as_ref().and_then(|play| play.session.client())
        {
            self.way_out.leave().iter().for_each(|request| client.send(request));
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        let entries = self.entries();
        // All of it where there is room; a phone scrolls.
        let rows = entries.len().div_ceil(5) as f32;
        let body = ui.window("Menu", Vec2::new(560.0, 80.0 + rows * 104.0));
        ui.grid("menu", body, entries.len(), Vec2::new(104.0, 104.0), |ui, i, cell| {
            let (owner, entry) = &entries[i];
            if ui.named_tile(cell.shrink(GAP * 0.5), &entry.icon, entry.label, 20.0, 12.0) {
                self.desk.screens.close(MENU.owner, MENU.name);
                if (*owner, entry.screen) == (MENU.owner, WORLD) {
                    self.world_wanted = true;
                    return;
                }
                self.desk.screens.open(feature::Open { owner, name: entry.screen, beside: false });
            }
        });
    }

    fn camera(&self) -> Camera {
        if let Some(play) = self.play.as_ref().filter(|play| play.choosing()) {
            return play.lobby.camera(&backdrop::SPOT);
        }
        if let Some(camera) = self.desk.stage.shot.and_then(|(_, shot)| shot.camera()) {
            return camera;
        }
        let Follow { yaw, pitch, distance } = self.desk.follow;
        let (sin, cos) = yaw.sin_cos();
        let (up, flat) = pitch.sin_cos();
        let forward = Vec3::new(cos * flat, -up, sin * flat);
        let head = self.player.feet + HEAD;
        let grounds = self.world.iter().flat_map(World::regions).map(|r| &r.ground);
        let free = ground::clear(grounds, head, -forward, distance + 0.3);
        Camera { eye: head - forward * (free - 0.3).max(0.2), forward, fov_y: 1.0 }
    }

    /// Send a chat line, or a staff command of a test world.
    pub fn chat(&self, line: &str) {
        if let Some(client) = self.play.as_ref().and_then(|play| play.session.client()) {
            client.chat(line);
        }
    }

    /// The nearest actor whose name has these words.
    pub fn find(&self, name: &str) -> Option<u64> {
        self.cast.as_ref().ok()?.find(name, self.player.feet)
    }

    /// The registered name of a feature.
    pub fn feature(&self, name: &str) -> Option<&'static str> {
        self.features.iter().map(|feature| feature.name()).find(|one| *one == name)
    }

    /// Seconds since the start.
    pub fn clock(&self) -> f32 {
        self.time
    }

    /// Draw the present frame into a file.
    pub fn picture(&mut self, path: &Path) -> Result<(), String> {
        let limit = self.gpu.device.limits().max_texture_dimension_2d as f32;
        let size = (self.screen.size * self.screen.scale).round().clamp(Vec2::ONE, Vec2::splat(limit)).as_uvec2();
        let target = self.gpu.target(self.format, (size.x, size.y), 1);
        self.draw(&target.create_view(&Default::default()), (size.x, size.y));
        self.gpu.save_png(&target, path)
    }

    pub fn draw(&mut self, target: &wgpu::TextureView, size: (u32, u32)) {
        let mut hud = Hud::new(self.screen.scale, self.fonts.clone());
        let fonts = self.fonts.clone();
        let letters = fonts.borrow().group.clone();
        let mut frame = Frame {
            camera: self.camera(),
            player: None,
            environment: None,
            terrain: Vec::new(),
            lamps: Vec::new(),
            instances: Vec::new(),
            characters: Vec::new(),
            paint: None,
            effects: Drawn::default(),
            hud: Layer::default(),
            scale: self.screen.scale,
            letters: &letters,
            time: self.time,
            detail: self.pace.detail(),
        };
        let shown = self.play.as_ref().is_none_or(|play| play.entered);
        if let (Some(world), Ok(cast), true) = (&self.world, &self.cast, shown) {
            frame.environment = world.environment.as_ref();
            frame.terrain = world.regions().map(|r| &r.terrain).collect();
            frame.lamps = world.regions().flat_map(|r| &r.lamps).collect();
            frame.instances = world.regions().flat_map(|r| &r.instances).collect();
            let aspect = size.0 as f32 / size.1.max(1) as f32;
            let frustum = Frustum::new(frame.camera.view_proj(aspect));
            let alone = self.desk.stage.shot.is_some_and(|(_, shot)| shot.alone.is_some());
            if !alone {
                frame.characters = cast.draw(&self.gpu, frame.camera.eye, &frustum);
                frame.instances.extend(&self.desk.stage.instances);
                frame.paint = Some(&self.desk.stage.paint);
            }
            frame.effects = cast.effects.draw(&frame.camera, aspect, &frustum, alone);
            // With a wall behind the player the camera is in their head: then it looks out of it.
            let inside = self.desk.stage.shot.is_none() && frame.camera.eye.distance(self.player.feet + HEAD) < 0.9;
            let apart = self.input.mode() == Mode::Fight || self.desk.zone.as_ref().is_some_and(|zone| zone.id != OPEN_WORLD);
            if apart && self.desk.stage.shot.is_none() && self.desk.show_me && !inside {
                frame.player = Some(self.player.feet + HEAD * 0.6);
            }
            if let Some(body) = cast.own_body().filter(|_| self.desk.show_me && !inside) {
                let place = cast.own_ride().map_or_else(|| self.desk.stage.me(&self.player), |(seat, _)| seat);
                body.place(&self.gpu, place);
                frame.characters.extend(body.pieces());
            }
        }
        if let (Some(play), Ok(cast)) = (self.play.as_ref().filter(|play| play.choosing()), &self.cast) {
            let (light, paint) = play.lobby.backdrop();
            (frame.environment, frame.paint) = (light, Some(paint));
            if let Some(backdrop) = &self.backdrop {
                if let Some(world) = &backdrop.world {
                    frame.environment = world.environment.as_ref().or(light);
                    frame.terrain = world.regions().map(|r| &r.terrain).collect();
                    frame.instances = world.regions().flat_map(|r| &r.instances).collect();
                }
                frame.lamps = backdrop.lamps.iter().collect();
                play.lobby.veil(&mut hud, self.screen.size, backdrop.veil);
            }
            if let Some(body) = cast.own_body() {
                body.place(&self.gpu, play.lobby.stand(&backdrop::SPOT));
                frame.characters.extend(body.pieces());
            }
        }
        let failure = self.failure();
        let mut names = Vec::new();
        if let Some(failure) = &failure {
            /// Rows for the error, which the button would cover.
            const ROWS: usize = 3;
            hud.rect(Rect { min: Vec2::ZERO, max: self.screen.size }, [0.05, 0.08, 0.14, 0.85]);
            let mut lines = vec![failure.title.into()];
            lines.extend(hud::wrap(&failure.error, 60).into_iter().take(ROWS));
            lines.extend(failure.hints.iter().cloned());
            hud.message(&self.screen, &lines);
            hud.push_button(self.retry_button(), "Try again");
        } else if let Ok(cast) = &self.cast {
            self.over_world(&mut hud, cast, shown, &mut names);
            hud.layer.append(&self.layer);
        }
        if self.show_hud || failure.is_some() {
            frame.hud = hud.layer;
        } else {
            names.clear();
        }
        self.stats = self.scene.draw(&frame, target, size);
        self.names = names;
    }

    /// Where a warning stands: at the top, as near to the middle as what is there leaves room for.
    fn warning(&self, hud: &Hud) -> Option<(Rect, Vec<String>)> {
        const MARGIN: f32 = 24.0;
        let words = crate::ui::head(self.desk.warning.as_deref()?, 300);
        let [left, top, right, _] = self.screen.insets;
        let room = Rect {
            min: Vec2::new(left, top) + MARGIN,
            max: Vec2::new(self.screen.size.x - right - MARGIN, self.screen.size.y * 0.5),
        };
        let least = Vec2::new(220.0, WARNING_ROW * 3.0);
        let room = crate::ui::clear_room(room, &self.ui.taken(), least).unwrap_or(room);
        let wide = (room.size().x - 16.0).min(420.0);
        let lines = hud.wrap(Face::Bold, crate::ui::TEXT, words, wide);
        let size = Vec2::new(wide + 16.0, lines.len() as f32 * WARNING_ROW + 12.0);
        let x = ((self.screen.size.x - size.x) * 0.5).min(room.max.x - size.x).max(room.min.x);
        Some((Rect::new(Vec2::new(x, room.min.y), size), lines))
    }

    /// Leave the world and enter it again from its save, as when the app was closed and opened. For tests.
    pub fn again(&mut self) {
        self.leave();
        self.open(None);
    }

    /// Lose the connection, which is made again at once. For tests.
    pub fn lose_connection(&mut self) {
        if let Some(play) = &mut self.play {
            play.session.connect(true);
        }
    }

    /// Where the lines stand that were said: at the left over the stick, beside everything else. `None`
    /// while a window is open or panels leave no room.
    fn said_room(&self) -> Option<Rect> {
        if self.desk.screens.window().is_some() {
            return None;
        }
        let [left, top, ..] = self.screen.insets;
        let stick = self.screen.stick_rest();
        let min = Vec2::new(left + 12.0, top + 28.0);
        let max = Vec2::new(min.x + (self.screen.size.x - left) * 0.6, stick.center.y - stick.radius - GAP);
        let mut taken = self.ui.taken();
        let hud = Hud::new(self.screen.scale, self.fonts.clone());
        taken.extend(self.warning(&hud).map(|(place, _)| place));
        crate::ui::clear_room(Rect { min, max }, &taken, Vec2::new(160.0, SAID_ROW))
    }

    /// Where the rows start that were said, and the rows with how clearly they still show. Where not all
    /// fit, the newest.
    fn said(&self, hud: &Hud) -> Option<(Vec2, Vec<(String, f32)>)> {
        /// Rows for one line: some of the server's fill the screen.
        const ROWS: usize = 3;
        let room = self.said_room()?;
        let parts = |(line, seconds): &(String, f32)| {
            let parts = hud.wrap(Face::Body, SAID, line, room.size().x).into_iter().take(ROWS);
            parts.map(|part| (part, seconds.min(1.0))).collect::<Vec<_>>()
        };
        let mut rows: Vec<_> = self.desk.lines.iter().flat_map(parts).collect();
        rows.drain(..rows.len().saturating_sub((room.size().y / SAID_ROW) as usize));
        Some((room.min, rows))
    }

    /// Names, the walking controls and what was said; the features' interface comes on top.
    fn over_world(&self, hud: &mut Hud, cast: &Cast, shown: bool, drawn: &mut Vec<(Rect, u64)>) {
        const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
        let screen = &self.screen;
        let [left, top, ..] = screen.insets;
        if let Some(play) = &self.play {
            if play.choosing() {
                return;
            }
            if !shown {
                let doing = if play.placed { "Loading the land around you" } else { "Starting your world" };
                return hud.message(screen, &["Free Realms".into(), doing.into(), ".".repeat(self.time as usize % 4)]);
            }
        }
        let selected = self.desk.selected;
        let mode = self.input.mode();
        let controls = (self.show_controls || self.input.touched) && !matches!(mode, Mode::Window | Mode::Board);
        // Nothing shines through a panel or a button.
        let mut covered = self.ui.taken();
        if controls && self.input.buttons() {
            covered.extend([screen.jump(), screen.act()].map(|disc| Rect::around(disc.center, Vec2::splat(2.0 * disc.radius))));
        }
        let (said_at, said) = self.said(hud).unwrap_or_default();
        covered.extend((0u8..).zip(&said).map(|(i, (part, _))| {
            let size = Vec2::new(hud.width(Face::Body, SAID, part), SAID_ROW);
            Rect::new(said_at + Vec2::new(0.0, f32::from(i) * SAID_ROW), size)
        }));
        // Where two names would overlap, the nearer one shows.
        let named = !self.input.panel && matches!(mode, Mode::Walk | Mode::Fight);
        let names = if named { cast.names(&self.seen, selected) } else { Vec::new() };
        for (at, distance, person) in names {
            let chosen = selected == Some(person.actor.guid);
            let color = match (chosen, person.actor.interactable) {
                (true, _) => [1.0, 0.86, 0.35, 1.0],
                (_, true) => [0.75, 1.0, 0.75, 0.95],
                _ => WHITE,
            };
            let size = (13.0 - distance * 0.25).clamp(6.0, 11.0) + if chosen { 2.0 } else { 0.0 };
            let name = person.actor.shown();
            let room = hud.around(at, size, &name);
            let covered = covered.iter().any(|other| other.meets(&room));
            if !covered && (chosen || !drawn.iter().any(|(other, _)| other.meets(&room))) {
                hud.centered(at, size, color, &name);
                drawn.push((room, person.actor.guid));
            }
        }
        if mode != Mode::Window {
            self.desk.stage.label(hud, &self.seen, self.icons.as_ref(), cast, self.player.feet, &covered);
        }
        if controls {
            let act = self.action.as_ref().map_or("DANCE", |(_, words)| words.as_str());
            hud.controls(screen, &self.input, if self.calming() { "" } else { act });
        }
        if self.desk.testing {
            let p = self.player.feet;
            let line = format!(
                "{:3.0} fps  {:.0} {:.0} {:.0}  {} others  {} draws {}k tris{}",
                1.0 / self.frame_s.max(1e-3),
                p.x,
                p.y,
                p.z,
                cast.len(),
                self.stats.draws,
                self.stats.triangles / 1000,
                if self.world.as_ref().is_some_and(|w| w.waiting > 0) { "  loading" } else { "" },
            );
            hud.text(Vec2::new(left + 12.0, top + 10.0), 7.0, [1.0, 1.0, 1.0, 0.7], &line);
        }
        let Some(play) = &self.play else { return };
        if let Some((place, lines)) = self.warning(hud) {
            hud.rounded(place, 8.0, [0.45, 0.08, 0.05, 0.9]);
            for (line, i) in lines.iter().zip(0u8..) {
                let at = Vec2::new(place.center().x, place.min.y + 6.0 + WARNING_ROW * (f32::from(i) + 0.5));
                hud.label(at, Face::Bold, crate::ui::TEXT, WHITE, line);
            }
        }
        for (i, (part, alpha)) in (0u8..).zip(&said) {
            hud.write(said_at + Vec2::new(0.0, f32::from(i) * SAID_ROW), Face::Body, SAID, [1.0, 1.0, 1.0, *alpha], part);
        }
        if !play.placed {
            hud.centered(Vec2::new(screen.size.x * 0.5, screen.size.y * 0.3), 12.0, WHITE, "Returning to your world...");
        }
    }

    /// One line about what is loaded and drawn.
    pub fn summary(&self) -> String {
        let world = self.world.as_ref().or_else(|| self.backdrop.as_ref()?.world.as_ref());
        let (Some(world), Ok(cast)) = (world, &self.cast) else { return "no world".into() };
        let objects: usize = world.regions().map(|r| r.instances.len()).sum();
        format!(
            "{} chunks, {objects} objects, {} actors, {} draws, {} triangles, {} MB uploaded, player at {}{}",
            world.regions().count(),
            cast.len(),
            self.stats.draws,
            self.stats.triangles,
            self.gpu.uploaded.load(std::sync::atomic::Ordering::Relaxed) >> 20,
            self.player.feet,
            if self.player.standing() { "" } else { " in the air" },
        )
    }

    /// Write every file read so far into one pack that a phone can use instead of the whole
    /// client.
    pub fn export(&self, path: &Path) -> Result<(), String> {
        let library = &self.cast.as_ref().map_err(Clone::clone)?.library;
        let mut files = Vec::new();
        for name in library.used() {
            files.push((name.clone(), library.read(&name).map_err(|e| e.to_string())?));
        }
        let world = self.world.as_ref().and_then(|world| world.skies.as_ref());
        let sky = world.map(|skies| format!("SKY/{}.xml", skies.name()));
        for file in sky.into_iter().chain(["ObjectTerrainData.xml".into(), "spec_func.dds".into()]) {
            if let Ok(bytes) = library.read_loose(&format!("Resources/{file}")) {
                files.push((file.rsplit('/').next().unwrap_or(&file).into(), bytes));
            }
        }
        fr_assets::write_pack(path, &files).map_err(|e| e.to_string())
    }
}
