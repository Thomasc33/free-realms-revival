//! One running movie, and the bridge between it and the game.
use crate::{
    files::{Files, HOME, Navigator, Queue, Room, movie as load_movie},
    glue, grids,
    stage::{Canvas, Rect, Stage},
    view::View,
};
use ruffle_core::{
    Player, PlayerBuilder, PlayerEvent, StageScaleMode, TickMode, ViewportDimensions,
    backend::{navigator::NullExecutor, ui::FontDefinition},
    context::{ActionType, UpdateContext},
    events::MouseButton,
    external::{Callback, ExternalInterfaceProvider, FsCommandProvider},
    font::DefaultFont,
    limits::ExecutionLimit,
    string::AvmString,
    swf::{self, Tag},
    tag_utils::SwfMovieData,
};
use ruffle_render_wgpu::{backend::WgpuRenderBackend, slices::Slices};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

pub use ruffle_core::external::Value;

/// What the game does with a movie's commands. The original client answers them in Lua
/// (`MiniGameFlash.commands` and each window's handler).
pub trait Bridge {
    /// The movie called `fscommand(command, argument)`, such as `FR_event` with
    /// `SendMsg( "FRServer_GameClose")`. The movie may be called back from here.
    fn command(&mut self, movie: &mut Movie, command: &str, argument: &str);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Down,
    Move,
    Up,
}

/// Why a movie does nothing any more. It keeps its last picture; the game has to close it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// Ruffle ended its scripts (they ran too long, called each other too deep, or are damaged), or they
    /// would hold up the game again and again.
    Scripts,
    /// The player panicked.
    Panic,
    /// More commands waited than any movie sends.
    Commands,
    /// The game passed on a server's message that no movie can take, such as a board with
    /// 2,000,000,000 columns.
    Message,
}

/// (R) A bridge that answers every command with another one must not hang the game.
const MOST_COMMANDS: usize = 10_000;
/// (R) Rounds of loading; each brings in at least one imported movie. The game's movies need up to 7.
const MOST_IMPORTS: usize = 64;
/// (R) What a movie's imports may bring in before it runs. Ruffle loads an import again wherever it is
/// named. Six windows of the trading card game would bring in 0.6 to 1.7 GB so, and get an error
/// instead; every other movie stays under 0.4 GB, and the arcade games under 50 MB.
const MOST_OPENING: usize = 512 << 20;
/// (R) The same in files, missing ones too. A tooltip of the trading card
/// game reads 1,438, and no other movie more than 352.
const MOST_FILES: usize = 4_000;
/// (R) The original has no limit; a script that runs this long is stopped for good.
const OPENING_LIMIT: Duration = Duration::from_secs(5);
/// (R) The same while the game runs, for each frame and call. The slowest of tower defense took
/// 0.4 s on a busy computer, and stopping it would end the game.
const SCRIPT_LIMIT: Duration = Duration::from_secs(2);
/// (R) A step that reached the limit may be one slow moment of the phone: Ruffle has left that one
/// function, and the movie goes on. A second one so soon after it is a movie that never lets go.
const SOON: Duration = Duration::from_secs(20);
/// (R) Ruffle makes up for lost time with up to 5 frames at once.
const MOST_FRAMES: f64 = 5.0;
/// (R) Our server's boards have up to 32 columns, and its power-ups a power of up to 64.
const MOST_IN_A_MESSAGE: u32 = 100;

/// (R) A frame's share for loading files the scripts ask for while the game runs.
const LOADING: Duration = Duration::from_millis(8);

type Commands = Rc<RefCell<VecDeque<(String, String)>>>;

/// Whether the numbers that a movie counts up to are ones it can reach. The original's
/// `GameClientNetwork` reads `OnBuildMapMsg width height tiles` and `OnPowerupInitMsg type duration power`.
fn takes(message: &str) -> bool {
    let mut fields = message.split('\t');
    let counts = match fields.next() {
        Some("OnBuildMapMsg") => [fields.next(), fields.next()],
        Some("OnPowerupInitMsg") => [fields.nth(2), None],
        _ => return true,
    };
    // Plain digits only, which the movie cannot read as another number.
    let small = |count: &str| {
        let plain = count.len() <= 3 && count.bytes().all(|b| b.is_ascii_digit());
        plain && count.parse::<u32>().is_ok_and(|n| n <= MOST_IN_A_MESSAGE)
    };
    counts.into_iter().flatten().all(small)
}

/// The text a script has just asked for, until it reads it.
type Answer = Rc<RefCell<Option<String>>>;

struct Outbox {
    commands: Commands,
    files: Rc<dyn Files>,
    answer: Answer,
}

impl Outbox {
    /// The answer to `StringById(436300)` or `StringByName(FP_Title)`.
    fn text(&self, args: &str) -> Option<String> {
        let (name, rest) = args.trim().split_once('(')?;
        let wanted = rest.trim_end_matches(')').trim().trim_matches('"');
        match name.trim() {
            "StringById" => self.files.text_by_id(wanted.parse().ok()?),
            "StringByName" => self.files.text(wanted),
            _ => None,
        }
    }
}

impl FsCommandProvider for Outbox {
    fn on_fs_command(&self, command: &str, args: &str) -> bool {
        // The host hears of it as well: some movies wait for its `OnString`.
        // One more than allowed is the sign for `Movie::stopped`.
        if self.commands.borrow().len() <= MOST_COMMANDS {
            self.commands.borrow_mut().push_back((command.into(), args.into()));
        }
        *self.answer.borrow_mut() = self.text(args);
        true
    }
}

/// Lets the movie register the functions of `glue`, and answers its one question.
struct Registry {
    answer: Answer,
    cut: Rc<Cell<bool>>,
    alive: Rc<Cell<bool>>,
}

impl ExternalInterfaceProvider for Registry {
    fn call_method(&self, _: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        let last = || args.first().cloned().unwrap_or(Value::Undefined);
        match name {
            glue::TEXT => return self.answer.borrow_mut().take().map_or_else(last, Value::from),
            glue::CUT => self.cut.set(true),
            glue::BEAT => self.alive.set(true),
            _ => {}
        }
        Value::Undefined
    }

    fn on_callback_available(&self, _: &str) {}

    fn get_id(&self) -> Option<String> {
        None
    }
}

pub struct Movie {
    player: Arc<Mutex<Player>>,
    executor: NullExecutor,
    queue: Queue,
    commands: Commands,
    canvas: Canvas,
    size: (u32, u32),
    view: View,
    slices: Arc<Slices>,
    stopped: Option<Stopped>,
    cut: Rc<Cell<bool>>,
    warned: bool,
    alive: Rc<Cell<bool>>,
    room: Rc<Room>,
    /// How long one of its frames is, in seconds.
    frame: f64,
    /// When it last held up the game for `SCRIPT_LIMIT`.
    slow: Option<Instant>,
}

impl Movie {
    /// Load `name`, run it up to its first frame and draw that: the slow part, for a loading
    /// screen. `pixels` is the size it is drawn at.
    pub fn open(stage: &Stage, files: Rc<dyn Files>, name: &str, pixels: (u32, u32)) -> Result<Self, String> {
        catch_unwind(AssertUnwindSafe(|| Self::start(stage, files, name, pixels)))
            .unwrap_or_else(|_| Err(format!("{name}: the player panicked")))
    }

    fn start(stage: &Stage, files: Rc<dyn Files>, name: &str, pixels: (u32, u32)) -> Result<Self, String> {
        let swf = load_movie(&*files, name, true).map_err(|e| format!("{name}: {e}"))?;
        let executor = NullExecutor::new();
        let commands = Commands::default();
        let answer = Answer::default();
        let (cut, alive) = (Rc::<Cell<bool>>::default(), Rc::<Cell<bool>>::default());
        let queue = Queue::default();
        let room = Room::new(MOST_OPENING, MOST_FILES);
        let canvas = Canvas::new(stage, pixels);
        let renderer = WgpuRenderBackend::new(stage.descriptors.clone(), canvas.target())
            .map_err(|e| format!("{name}: {e}"))?;
        let slices = renderer.slices();
        let outbox = Outbox { commands: commands.clone(), files: files.clone(), answer: answer.clone() };
        // Both copy the movie, so one after the other, and then the first copy goes.
        grids::find(&swf, &slices);
        let data = SwfMovieData::from_data(&swf, format!("{HOME}{name}"), None, None)
            .map_err(|e| format!("{name}: {e}"))?;
        drop(swf);
        let size = (data.width().to_pixels() as u32, data.height().to_pixels() as u32);
        let frame = 1.0 / data.frame_rate().to_f64().max(1.0);
        let view = View::whole(size, pixels);
        slices.show_at(view.scale() as f32);
        let player = PlayerBuilder::new()
            .with_renderer(renderer)
            .with_navigator(Navigator::new(files.clone(), slices.clone(), queue.clone(), room.clone(), &executor))
            .with_fs_commands(Box::new(outbox))
            .with_external_interface(Box::new(Registry { answer, cut: cut.clone(), alive: alive.clone() }))
            .with_max_execution_duration(OPENING_LIMIT)
            .with_viewport_dimensions(pixels.0, pixels.1, 1.0)
            .with_scale_mode(StageScaleMode::ShowAll, true)
            .with_tick_mode(TickMode::ConstantRate)
            .with_autoplay(true)
            .with_movie(data)
            .build();
        let (stopped, warned, slow) = (None, false, None);
        let mut movie = Self {
            player, executor, queue, commands, canvas, size, view, slices, stopped, cut, warned, alive, room, frame, slow,
        };
        {
            let mut player = movie.lock();
            player.set_window_mode("transparent");
            fonts(&mut player, &*files);
        }
        // Imported movies (fonts, shared buttons) arrive through the executor.
        let too_much = Err(format!("{name}: it loads too much"));
        let mut rounds = 0;
        while !movie.lock().preload(&mut ExecutionLimit::none()) {
            movie.load(Duration::MAX);
            rounds += 1;
            if movie.room.is_full() {
                return too_much;
            }
            if rounds > MOST_IMPORTS {
                return Err(format!("{name}: its imports never arrive"));
            }
        }
        movie.load(Duration::MAX);
        let begun = Instant::now();
        movie.lock().run_frame();
        if begun.elapsed() >= OPENING_LIMIT {
            return Err(format!("{name}: its first frame does not end"));
        }
        movie.load(Duration::MAX);
        if movie.room.is_full() {
            return too_much;
        }
        movie.room.open_up();
        movie.render();
        movie.check();
        if let Some(why) = movie.stopped {
            return Err(format!("{name}: stopped, {why:?}"));
        }
        movie.lock().set_max_execution_duration(SCRIPT_LIMIT);
        Ok(movie)
    }

    /// Set once the movie has stopped for good; look after every `advance`. From then on it takes no
    /// calls and no touches, and runs nothing; what it said before still reaches the bridge.
    pub fn stopped(&self) -> Option<Stopped> {
        self.stopped
    }

    /// Do something with the player, unless it has stopped.
    fn guard<T>(&mut self, otherwise: T, work: impl FnOnce(&mut Self) -> T) -> T {
        if self.stopped.is_some() {
            return otherwise;
        }
        catch_unwind(AssertUnwindSafe(|| work(self))).unwrap_or_else(|_| {
            self.stopped = Some(Stopped::Panic);
            otherwise
        })
    }

    /// The same for what runs the movie's scripts, with an eye on the clock.
    fn timed<T>(&mut self, otherwise: T, work: impl FnOnce(&mut Self) -> T) -> T {
        let begun = Instant::now();
        let done = self.guard(otherwise, work);
        if begun.elapsed() >= SCRIPT_LIMIT {
            let before = self.slow.replace(Instant::now());
            if before.is_some_and(|before| begun.duration_since(before) < SOON) {
                self.stopped.get_or_insert(Stopped::Scripts);
            }
        }
        done
    }

    /// Whether the scripts still run. A player that has ended them still takes calls from the host,
    /// but runs no event of a clip any more, so this is sent as one.
    fn beats(&mut self) -> bool {
        self.alive.set(false);
        self.guard((), |movie| {
            movie.lock().update(|context| {
                let beat = context.external_interface.get_callback(glue::BEAT);
                if let (Some(Callback::Avm1 { method, .. }), Some(root)) = (beat, context.stage.root_clip()) {
                    let name = AvmString::new_utf8(context.gc(), "call");
                    let event = ActionType::Method { object: method, name, args: Vec::new() };
                    context.action_queue.queue_action(root, event, true);
                }
            });
        });
        self.alive.get()
    }

    fn check(&mut self) {
        // Once more, in case other events took the time of the first.
        if self.stopped.is_none() && !self.beats() && !self.beats() {
            self.stopped.get_or_insert(Stopped::Scripts);
        }
        if self.stopped.is_none() && self.commands.borrow().len() > MOST_COMMANDS {
            self.stopped = Some(Stopped::Commands);
            self.commands.borrow_mut().clear();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Player> {
        self.player.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Load what scripts asked for, at least one file, until `limit` has passed.
    fn load(&mut self, limit: Duration) {
        let begun = Instant::now();
        self.executor.run();
        while self.queue.next() {
            self.executor.run();
            if begun.elapsed() > limit || self.room.is_full() {
                return;
            }
        }
    }

    /// The size the movie was made for.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Let `seconds` pass, then hand what the movie said to the bridge.
    pub fn advance(&mut self, seconds: f64, bridge: &mut dyn Bridge) {
        self.timed((), |movie| {
            // One frame at a time: five that never end would take five times the limit.
            let begun = Instant::now();
            let frames = (seconds / movie.frame - 0.01).ceil().clamp(1.0, MOST_FRAMES);
            for _ in 0..frames as u32 {
                movie.lock().tick(ruffle_core::FloatDuration::from_secs(seconds / frames));
                if begun.elapsed() >= SCRIPT_LIMIT {
                    return;
                }
            }
            movie.load(LOADING);
        });
        self.check();
        self.deliver(bridge);
    }

    /// Hand waiting commands to the bridge, including those its answers cause.
    pub fn deliver(&mut self, bridge: &mut dyn Bridge) {
        for _ in 0..MOST_COMMANDS {
            let next = self.commands.borrow_mut().pop_front();
            let Some((command, argument)) = next else { return };
            bridge.command(self, &command, &argument);
        }
    }

    fn host(&mut self, function: &str, path: &str, arguments: &[Value]) -> Value {
        let (object, name) = path.rsplit_once('.').unwrap_or(("_root", path));
        let arguments = [object.to_string().into(), name.to_string().into(), Value::List(arguments.to_vec())];
        let begun = Instant::now();
        let value = self.guard(Value::Undefined, |movie| movie.lock().call_internal_interface(function, arguments));
        if self.cut.take() && !self.warned {
            self.warned = true;
            log::warn!("{path}: too deep or too large, the rest is left out");
        }
        // Ruffle leaves a call that runs too long, half done, and answers null. The scripts would go on.
        if value == Value::Null && begun.elapsed() >= SCRIPT_LIMIT {
            self.stopped.get_or_insert(Stopped::Scripts);
        }
        value
    }

    /// Call a function by its path, such as `_root.OnMessage`. Unknown ones do nothing.
    pub fn call(&mut self, path: &str, arguments: &[Value]) -> Value {
        if let ("_root.OnMessage", [Value::String(message), ..]) = (path, arguments)
            && !takes(message)
        {
            self.stopped.get_or_insert(Stopped::Message);
        }
        self.host(glue::CALL, path, arguments)
    }

    pub fn set(&mut self, path: &str, value: Value) {
        self.host(glue::SET, path, &[value]);
    }

    /// A copy of a value, up to 8 deep and 10,000 values large (a list's places count too); what lies beyond is `Undefined`.
    pub fn get(&mut self, path: &str) -> Value {
        self.host(glue::GET, path, &[])
    }

    /// A finger at (x, y) in pixels of the drawn size. False when no part of the movie took it, so
    /// that the game behind may. A finger has no hover, so each touch also moves and leaves.
    pub fn touch(&mut self, touch: Touch, x: f64, y: f64) -> bool {
        self.timed(false, |movie| {
            let mut player = movie.lock();
            let button = MouseButton::Left;
            let moved = player.handle_event(PlayerEvent::MouseMove { x, y });
            match touch {
                Touch::Down => player.handle_event(PlayerEvent::MouseDown { x, y, button, index: None }),
                Touch::Move => moved,
                Touch::Up => {
                    let taken = player.handle_event(PlayerEvent::MouseUp { x, y, button });
                    player.handle_event(PlayerEvent::MouseLeave);
                    taken
                }
            }
        })
    }

    /// One event of a mouse, for a [`Hand`](crate::Hand) that plays one.
    pub(crate) fn event(&mut self, event: PlayerEvent) {
        self.timed((), |movie| {
            movie.lock().handle_event(event);
        });
    }

    /// What part of the movie the picture shows.
    pub fn view(&self) -> View {
        self.view
    }

    /// Show another part: a board alone, or where a pinch leads. Touches need no change.
    pub fn show(&mut self, view: View) {
        self.view = view;
        self.slices.show_at(view.scale() as f32);
        let (scale, x, y) = view.root();
        for (name, value) in [("_xscale", scale), ("_yscale", scale), ("_x", x), ("_y", y)] {
            self.set(name, value.into());
        }
    }

    /// Draw at another size from now on, with the whole movie in view.
    pub fn resize(&mut self, stage: &Stage, pixels: (u32, u32)) {
        self.guard((), |movie| {
            movie.canvas.resize(stage, pixels);
            movie.lock().set_viewport_dimensions(ViewportDimensions {
                width: pixels.0,
                height: pixels.1,
                scale_factor: 1.0,
            });
        });
        self.show(View::whole(self.size, pixels));
    }

    /// Redraw the movie's own texture if anything in it changed. Says whether it did.
    pub fn render(&mut self) -> bool {
        self.guard(false, |movie| {
            let mut player = movie.lock();
            let needed = player.needs_render();
            if needed {
                player.render();
            }
            needed
        })
    }

    /// Lay the last picture over the game, in a pass on a target of the format `stage` was made for.
    pub fn draw(&self, stage: &Stage, pass: &mut wgpu::RenderPass, at: Rect) {
        self.canvas.draw(stage, pass, at);
    }

    /// The movie's texture, with premultiplied alpha.
    pub fn texture(&self) -> wgpu::Texture {
        self.canvas.texture()
    }
}

/// Text without its own letters uses the font library, as in the original client.
fn fonts(player: &mut Player, files: &dyn Files) {
    let Ok(library) = load_movie(files, "gfxfontlib.gfx", false) else { return };
    let Ok(library) = swf::decompress_swf(&library[..]) else { return };
    let Ok(library) = swf::parse_swf(&library) else { return };
    let mut names = Vec::new();
    for tag in library.tags {
        if let Tag::DefineFont2(font) = tag {
            names.push(font.name.to_str_lossy(swf::UTF_8).trim_end_matches('\0').to_string());
            player.register_device_font(FontDefinition::SwfTag(*font, swf::UTF_8));
        }
    }
    for default in [DefaultFont::Sans, DefaultFont::Serif, DefaultFont::Typewriter] {
        player.set_default_font(default, names.clone());
    }
}
