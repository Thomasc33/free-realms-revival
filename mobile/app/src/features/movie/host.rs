//! What the original client did around a minigame's movie (`minigameflash.lua` in its
//! `UI/ScriptsBase.bin`): hand the server's lines in and the movie's lines out, play its sounds, count
//! its score, show its tutorial and its messages. It is the same for every movie, so a game needs no
//! code here; see [`Host::answer`] for the commands.
use super::{arcade, hands, three};
use crate::{
    flash::{Command, Film, Value},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    library::Library,
    sound::{At, Sound},
    ui::{FAINT, GAP, ROW, TEXT, Ui},
};
use fr_sound::Handle;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

const STAR: Icon = Icon::Image(505);
/// The movie that shows the pages of a tutorial, with its place for the title and its buttons.
const TUTORIAL: &str = "minigametutorial.gfx";

/// What the host cannot do alone.
#[derive(Debug, PartialEq)]
pub enum Wish {
    /// A line for the server, in a 39/14.
    Say(String),
    /// The movie's own way out was pressed.
    Leave,
    /// Open the tutorial's screen, or the message's.
    Help,
    Notice,
    /// They are done.
    Close,
}

/// A number that goes up or down by itself.
#[derive(Default)]
struct Clock {
    seconds: f64,
    up: bool,
    running: bool,
}

/// What the client showed beside the movie, once the movie asked for it.
#[derive(Default)]
struct Board {
    score: Option<f64>,
    level: Option<f64>,
    stars: Option<f64>,
    clock: Option<Clock>,
    tasks: Vec<(String, String, bool)>,
}

/// Words of the movie in a window of the client's, and what the movie hears when it is closed.
struct Notice {
    title: String,
    text: String,
    then: &'static [&'static str],
}

struct Help {
    film: Film,
    /// The page to turn to, once it is loaded.
    page: Option<String>,
}

/// The tutorials that the player does not want to see again. (R) Until the app is closed.
pub type Known = HashSet<i32>;

pub struct Host {
    title: String,
    /// The movie's file.
    name: String,
    film: Film,
    help: Option<Help>,
    /// The tutorial that the movie asked for last.
    tutorial: i32,
    notice: Option<Notice>,
    board: Board,
    sounds: HashMap<String, Option<Handle>>,
    /// Seconds until the next look at where the movie's board is.
    look: f32,
}

/// A row of `GameTutorialData.txt`: the movie and its picture.
fn tutorial(library: &Library, id: i32) -> Option<(String, i32)> {
    let table = library.read_loose("Resources/GameTutorialData.txt").ok()?;
    String::from_utf8_lossy(&table).lines().find_map(|line| {
        let cells: Vec<_> = line.split('^').collect();
        (cells.first()?.trim().parse() == Ok(id)).then_some(())?;
        Some((cells.get(1)?.trim().to_owned(), cells.get(2)?.trim().parse().unwrap_or(0)))
    })
}

impl Host {
    pub fn open(library: &Arc<Library>, movie: &str, title: String, player: &str) -> Result<Self, String> {
        let mut film = Film::open(library, movie)?;
        film.ways = hands::carries(movie);
        // What the client told a movie when it showed it.
        film.call("setPlayerName", &[player.to_owned().into()]);
        film.call("setisChina", &[0.0.into()]);
        // It asks `hitTest` with places inside its own root whether a tower may stand there.
        film.whole = arcade::is(movie, arcade::TOWERS);
        Ok(Self {
            title,
            name: movie.into(),
            film,
            help: None,
            tutorial: 0,
            notice: None,
            board: Board::default(),
            sounds: HashMap::new(),
            look: 0.0,
        })
    }

    pub fn film(&mut self) -> &mut Film {
        &mut self.film
    }

    /// A line of the server's.
    pub fn hear(&mut self, line: &str) {
        self.film.call("OnMessage", &[line.to_owned().into()]);
    }

    /// Something lies over the game, or is gone again.
    pub fn pause(&mut self, paused: bool) {
        self.film.call(if paused { "PauseGame" } else { "ResumeGame" }, &[]);
    }

    /// The game is over or left: silence.
    pub fn end(&mut self, sound: &mut Sound) {
        self.film.call("OnEndGame", &[]);
        self.sounds.drain().filter_map(|(_, handle)| handle).for_each(|handle| sound.stop(handle));
    }

    pub fn update(&mut self, dt: f32, library: &Arc<Library>, sound: &mut Sound, known: &mut Known) -> Vec<Wish> {
        let mut wishes = Vec::new();
        self.look -= dt;
        for command in self.film.update(dt) {
            self.answer(&command, library, sound, known, &mut wishes);
        }
        if let Some(clock) = self.board.clock.as_mut().filter(|clock| clock.running) {
            clock.seconds = (clock.seconds + f64::from(if clock.up { dt } else { -dt })).max(0.0);
        }
        if let Some(help) = &mut self.help {
            for command in help.film.update(dt) {
                match command.name.as_str() {
                    "Close" => {
                        if command.yes(0) { known.remove(&self.tutorial) } else { known.insert(self.tutorial) };
                        wishes.push(Wish::Close);
                    }
                    "PlaySound" => {
                        sound.play_named(command.text(0), At::Everywhere);
                    }
                    _ => {}
                }
            }
            if help.film.stopped().is_some() {
                wishes.push(Wish::Close);
            }
            if let Some(page) = help.page.take() {
                help.film.call("SetPageByLabel", &[page.into()]);
            }
        }
        wishes
    }

    /// `MiniGameFlash.commands`. What is missing here did nothing for a game: prints, the movie's size, tooltips, the shop and the sharing of a success.
    fn answer(
        &mut self,
        command: &Command,
        library: &Arc<Library>,
        sound: &mut Sound,
        known: &Known,
        wishes: &mut Vec<Wish>,
    ) {
        let key = command.text(0).to_owned();
        match command.name.as_str() {
            "SendMsg" => wishes.push(Wish::Say(key)),
            "Quit" | "endGame" => wishes.push(Wish::Leave),

            // It draws a pointer of its own, which a finger does not need. Some games show it again with each
            // part, so its picture goes; a tool that hangs at the pointer is a picture of its own.
            "HasCursor" => {
                self.film.call("HideCursor", &[]);
                self.film.set("GameClient.oRef.oCursor.mcRef.mcImage._visible", Value::Bool(false));
            }

            "ShowTutorial" | "ShowTutorialPage" if known.contains(&(command.number(0) as i32)) => {
                self.tutorial = command.number(0) as i32;
                self.help_closed();
            }
            "ShowTutorial" => self.show_help(library, command.number(0) as i32, None, wishes),
            "ShowTutorialPage" => {
                self.show_help(library, command.number(0) as i32, Some(command.text(1).into()), wishes);
            }
            // The game may begin, unless the tutorial is open: then its end says so.
            "ReadyToStartGame" if self.help.is_none() => self.film.call("OnTutorialClosed", &[]),
            "ShowErrorMessage" => {
                self.pause(true);
                self.show_notice(command.text(1), &key, &["OnHideErrorMessage", "ResumeGame"], wishes);
            }
            "ShowEndStageScreen" => self.show_notice("", &arcade::rows(&key), &["OnEndStageScreenHidden"], wishes),
            "ShowLevelEndScreen" => self.show_notice("", "", &["OnPlayerClickedNextLevel"], wishes),
            "AddLevelEndScreenData" => {
                if let Some(notice) = &mut self.notice {
                    notice.text += &key;
                    notice.text.push('\n');
                }
            }
            "HideLevelEndScreen" if self.notice.take().is_some() => wishes.push(Wish::Close),

            "PlayMusic" | "PlaySoundEmitter" => {
                let handle = self.start(key.clone(), sound, |sound, key| sound.play(key.parse().ok()?, At::Everywhere));
                if command.name == "PlayMusic" {
                    self.film.call("OnMusic", &[key.into(), handle.into()]);
                }
            }
            "IsSoundEmitterPlaying" => {
                let playing = self.sounds.get(&key).copied().flatten().is_some_and(|handle| sound.is_playing(handle));
                self.film.call("OnIsSoundPlaying", &[key.into(), 1.0.into(), playing.into()]);
            }
            // There is no pause for a sound: it stops, and starts again.
            "ResumeSoundEmitter" if self.sounds.contains_key(&key) => {
                self.start(key, sound, |sound, key| sound.play(key.parse().ok()?, At::Everywhere));
            }
            "StopSoundEmitter" | "PauseSoundEmitter" | "StopSound" | "stopSoundTracked" => {
                if let Some(handle) = self.sounds.get_mut(&key).and_then(Option::take) {
                    sound.stop(handle);
                }
            }
            "playSoundTracked" => {
                let name = key;
                self.start(command.text(1).into(), sound, |sound, _| sound.play_named(&name, At::Everywhere));
            }
            // A number, or a file such as `mining_WinRound.wav`.
            "PlaySound" => {
                self.start(key, sound, |sound, key| match key.parse() {
                    Ok(number) => sound.play(number, At::Everywhere),
                    Err(_) => sound.play_named(key.trim_end_matches(".wav"), At::Everywhere),
                });
            }
            "stopAllSounds" => self.sounds.values_mut().filter_map(Option::take).for_each(|handle| sound.stop(handle)),

            "ScoreShow" => self.board.score = Some(0.0),
            "ScoreSet" => self.board.score = Some(command.number(0)),
            "ScoreIncrement" => *self.board.score.get_or_insert(0.0) += command.number(0),
            "LevelShow" => self.board.level = Some(1.0),
            "LevelSet" => self.board.level = Some(command.number(0)),
            "LevelIncrement" => *self.board.level.get_or_insert(0.0) += command.number(0),
            "StarCounterShow" => self.board.stars = command.yes(0).then_some(0.0),
            "StarCounterIncrement" => *self.board.stars.get_or_insert(0.0) += command.number(0),
            "TimerSet" => self.board.clock = Some(Clock { seconds: command.number(0), up: false, running: false }),
            "StopwatchSet" => self.board.clock = Some(Clock { seconds: command.number(0), up: true, running: false }),
            "TimerStart" | "StopwatchStart" => self.run_clock(true),
            "TimerStop" | "StopwatchStop" => self.run_clock(false),
            "TimerIncrement" => {
                if let Some(clock) = &mut self.board.clock {
                    clock.seconds += command.number(0);
                }
            }
            "SetWindowRequired" if !command.yes(1) => match key.as_str() {
                "FlashScore" => self.board.score = None,
                "GameLevel" => self.board.level = None,
                "FlashTimer" => self.board.clock = None,
                "StarCounter" => self.board.stars = None,
                "TaskWindow" => self.board.tasks.clear(),
                _ => {}
            },
            "TaskInit" => self.board.tasks.clear(),
            "TaskAdd" => self.board.tasks.push((key, command.text(1).into(), false)),
            "TaskUpdate" | "TaskComplete" => {
                if let Some(task) = self.board.tasks.iter_mut().find(|task| task.0 == key) {
                    task.2 |= command.name == "TaskComplete";
                    if !command.text(1).is_empty() && command.name == "TaskUpdate" {
                        task.1 = command.text(1).into();
                    }
                }
            }
            _ => {}
        }
    }

    fn run_clock(&mut self, running: bool) {
        if let Some(clock) = &mut self.board.clock {
            clock.running = running;
        }
    }

    /// Start a sound under a name of the movie's, in the place of the one before.
    fn start(&mut self, key: String, sound: &mut Sound, play: impl FnOnce(&mut Sound, &str) -> Option<Handle>) -> bool {
        if let Some(handle) = self.sounds.remove(&key).flatten() {
            sound.stop(handle);
        }
        let handle = play(sound, &key);
        self.sounds.insert(key, handle);
        handle.is_some()
    }

    // --- the tutorial ---

    fn show_help(&mut self, library: &Arc<Library>, id: i32, page: Option<String>, wishes: &mut Vec<Wish>) {
        self.pause(true);
        self.tutorial = id;
        let film = tutorial(library, id).ok_or_else(|| format!("no tutorial {id}")).and_then(|(movie, icon)| {
            let mut film = Film::open(library, TUTORIAL)?;
            film.call("Init", &[f64::from(icon).into(), self.title.clone().into(), movie.into(), 1.0.into()]);
            Ok(film)
        });
        match film {
            Ok(film) => {
                self.help = Some(Help { film, page });
                wishes.push(Wish::Help);
            }
            Err(error) => {
                log::warn!("{error}");
                self.help_closed();
            }
        }
    }

    /// The player asks for the tutorial again.
    fn help_again(&mut self, library: &Arc<Library>, wishes: &mut Vec<Wish>) {
        self.show_help(library, self.tutorial, None, wishes);
    }

    pub fn help_closed(&mut self) {
        self.help = None;
        self.film.call("OnTutorialClosed", &[]);
        self.pause(false);
    }

    /// The tutorial over the whole screen. True when it is done.
    pub fn draw_help(&mut self, ui: &mut Ui) -> bool {
        let (mut side, area) = room(ui, &self.title);
        let Some(help) = &mut self.help else { return true };
        let done = ui.button(side.bottom(ROW), "Close help");
        help.film.show(ui, area);
        done
    }

    // --- a message ---

    fn show_notice(&mut self, title: &str, text: &str, then: &'static [&'static str], wishes: &mut Vec<Wish>) {
        let title = if title.is_empty() { &self.title } else { title };
        self.notice = Some(Notice { title: title.into(), text: text.into(), then });
        wishes.push(Wish::Notice);
    }

    /// True when the player has read it.
    pub fn draw_notice(&mut self, ui: &mut Ui) -> bool {
        let Some(notice) = &self.notice else { return true };
        let mut body = ui.window(&notice.title, glam::Vec2::new(440.0, 280.0));
        let foot = body.bottom(ROW);
        let high = ui.measure(body.size().x - 8.0, &notice.text);
        ui.scroll("movie.notice", body, high, |ui, content| {
            ui.paragraph(content, WHITE, &notice.text);
        });
        ui.button(foot, "Continue")
    }

    pub fn notice_closed(&mut self) {
        if let Some(notice) = self.notice.take() {
            notice.then.iter().for_each(|function| self.film.call(function, &[]));
        }
    }

    // --- the game ---

    /// The game over the whole screen. True when the player wants to leave.
    pub fn draw(&mut self, ui: &mut Ui, library: &Arc<Library>, goals: impl FnOnce(&mut Ui, &mut Rect)) -> (bool, Vec<Wish>) {
        let (mut side, area) = room(ui, &self.title);
        // Two in a row where the game has more of them.
        let (many, half) = (arcade::buttons(&self.name).count() > 2, (side.size().x - GAP) * 0.5);
        let mut foot = side.bottom(ROW);
        side.bottom(GAP);
        let leave = ui.button(if many { foot.right(half) } else { foot }, "Quit");
        let mut wishes = Vec::new();
        if self.tutorial > 0 {
            if !many {
                foot = side.bottom(ROW);
                side.bottom(GAP);
            }
            if ui.button(if many { foot.left(half) } else { foot }, "Help") {
                self.help_again(library, &mut wishes);
            }
        }
        let mut row = Rect { min: side.min, max: side.min };
        for (i, (label, at)) in arcade::buttons(&self.name).enumerate() {
            if i % 2 == 0 {
                row = side.bottom(ROW);
                side.bottom(GAP);
            }
            if ui.button(row.left(half), label) {
                self.film.press(at);
            }
            row.left(GAP);
        }
        self.board.draw(ui, &mut side);
        goals(ui, &mut side);
        // Drawn smaller than this, the 40 units of a tile are too small for a finger: show the board as
        // large as fits. Two fingers make it larger still.
        const FINGER: f32 = 1.1;
        if (area.size() / self.film.size()).min_element() < FINGER && self.look <= 0.0 {
            self.look = 0.5;
            if let Some(board) = three::board(&mut self.film) {
                self.film.part(Some(board));
            }
        }
        self.film.show(ui, area);
        (leave, wishes)
    }
}

/// A column at the left for the title, words and buttons, and the rest for the movie.
fn room(ui: &mut Ui, title: &str) -> (Rect, Rect) {
    let all = Rect { min: glam::Vec2::ZERO, max: ui.screen.size };
    ui.hud.rect(all, [0.05, 0.09, 0.15, 1.0]);
    ui.cover(all);
    let mut area = ui.safe();
    let mut side = area.left((area.size().x * 0.26).min(240.0));
    area.left(GAP);
    for line in ui.hud.wrap(Face::Title, 20.0, title, side.size().x).iter().take(3) {
        ui.line(side.top(26.0), Face::Title, 20.0, GOLD, line, 0.0);
    }
    (side, area)
}

impl Board {
    fn draw(&self, ui: &mut Ui, side: &mut Rect) {
        let mut row = |ui: &mut Ui, name: &str, value: String| {
            let mut row = side.top(22.0);
            ui.line(row.left(64.0), Face::Body, TEXT, FAINT, name, 0.0);
            ui.line(row, Face::Bold, TEXT + 2.0, WHITE, &value, 0.0);
        };
        if let Some(score) = self.score {
            row(ui, "Score", format!("{score:.0}"));
        }
        if let Some(level) = self.level {
            row(ui, "Level", format!("{level:.0}"));
        }
        if let Some(clock) = &self.clock {
            let seconds = clock.seconds as u64;
            row(ui, "Time", format!("{}:{:02}", seconds / 60, seconds % 60));
        }
        if let Some(stars) = self.stars {
            let mut row = side.top(26.0);
            for _ in 0..stars.clamp(0.0, 5.0) as u32 {
                let place = row.left(26.0);
                ui.icon(place, &STAR);
            }
        }
        for (_, task, done) in self.tasks.iter().take(6) {
            ui.line(side.top(20.0), Face::Body, 12.0, if *done { GOLD } else { WHITE }, task, 0.0);
        }
    }
}

/// A value of the movie as a number.
pub fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}
