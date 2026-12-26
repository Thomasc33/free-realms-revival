//! Plays the game by itself, for tests: a list of steps, one per line or between semicolons. Each
//! step waits until it can be done, and one that cannot be done in time ends the script with an
//! error. See `HELP` for the steps. Not in a phone's app; see `scripts` in `Cargo.toml`.
use crate::{
    app::App,
    feature::Open,
    hud::Rect,
    input::{Key, Mode, Phase},
    surface::Watch,
};
use glam::Vec2;
use std::path::{Path, PathBuf};

/// The standard one panics when nobody reads the output any more.
macro_rules! println {
    ($($text:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($text)*);
    }};
}

pub const HELP: &str = "steps of a script (# starts a comment):
  staff <command>       a staff command, such as: staff give 1234 1 / staff battle 7 / staff level 10
  goto <name>|<x y z>   staff goto, then wait for the place
  zone <name>           wait until the player stands in this zone
  select <name>         choose the nearest actor whose name has these words
  act                   the action button
  press <label>         press a button, a tab, a tile or a row by its words, once it is there
  tap <x,y>             tap there, in points
  drag <x,y> <x,y>      drag from here to there
  type <text>           write into the line that has the keyboard, and press return
  keyboard <points>     as if the system's keyboard covered so much of the screen's lower end
  open <feature.screen> open a screen
  back                  close the newest screen
  away                  the app leaves the screen
  wait <seconds>
  wait <feature.screen> wait until this screen is open
  wait \"words\"          wait until the words are on the screen
  gone <feature.screen> wait until this screen is closed
  mode <walk|fight|drive|board|window>   wait until the input is in this mode
  walk <seconds>        hold forward
  key <1-9|jump>        press a key
  turn <degrees>        turn the camera
  look <pitch> <metres> camera pitch in degrees, and its distance
  say <text>            a chat line
  again                 leave the world, which saves it, and enter it again as after a new start of the app
  again connected       lose only the connection, and wait until the player is back
  shot <file.png>       draw a picture
  brake <ms>            a whole picture of the world takes so much longer, as on a slow device; not for `shot`
  within <seconds>      how long the following steps may wait (default 20)
  print                 where the player is, and the buttons and words on the screen
  unclaimed             the packets no feature asked for
  retry                 as the first step: press Try again for as long as the start fails";

#[derive(Debug, Clone, PartialEq)]
struct Step {
    line: String,
    word: String,
    rest: String,
}

/// Longest wait for the world, which has to start first.
const START_S: f32 = 180.0;

pub struct Script {
    steps: Vec<Step>,
    at: usize,
    /// How long this step has been going on, and whether it has begun.
    since: f32,
    begun: bool,
    arrivals: u32,
    within: f32,
    /// Where pictures go.
    folder: PathBuf,
    started: bool,
}

const FINGER: u64 = 1 << 40;

fn pair(text: &str) -> Result<Vec2, String> {
    let bad = || format!("expected x,y and not \"{text}\"");
    let (x, y) = text.split_once(',').ok_or_else(bad)?;
    Ok(Vec2::new(x.trim().parse().map_err(|_| bad())?, y.trim().parse().map_err(|_| bad())?))
}

fn number(text: &str) -> Result<f32, String> {
    text.trim().parse().map_err(|_| format!("expected a number and not \"{text}\""))
}

fn has(text: &str, words: &str) -> bool {
    text.to_lowercase().contains(&words.to_lowercase())
}

impl Script {
    /// Read a script. Pictures with a relative name go to `folder`.
    pub fn new(text: &str, folder: &Path) -> Result<Self, String> {
        const WORDS: [&str; 28] = [
            "staff", "goto", "zone", "select", "act", "press", "tap", "drag", "type", "open", "back", "away", "wait", "gone",
            "mode", "walk", "key", "turn", "look", "say", "shot", "within", "print", "unclaimed",
            "again", "retry", "brake", "keyboard",
        ];
        let mut steps = Vec::new();
        for line in text.lines().map(|line| line.split('#').next().unwrap_or_default()).flat_map(|line| line.split(';')) {
            let line = line.trim();
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            if word.is_empty() {
                continue;
            }
            if !WORDS.contains(&word) {
                return Err(format!("unknown step \"{line}\"\n{HELP}"));
            }
            steps.push(Step { line: line.into(), word: word.into(), rest: rest.trim().into() });
        }
        Ok(Self {
            steps,
            at: 0,
            since: 0.0,
            begun: false,
            arrivals: 0,
            within: 20.0,
            folder: folder.into(),
            started: false,
        })
    }

    /// Go on after a frame of `dt` seconds. True when everything is done.
    pub fn tick(&mut self, app: &mut App, dt: f32) -> Result<bool, String> {
        app.desk.testing = true;
        self.since += dt;
        if !self.started {
            let ready = app.ready();
            if let Err(error) = &ready
                && self.steps.first().is_some_and(|step| step.word == "retry")
                && app.clock() < START_S
            {
                if self.since > 3.0 {
                    println!("script: Try again after: {error}");
                    app.input.click(app.retry_button().center());
                    self.since = 0.0;
                }
                return Ok(false);
            }
            if ready? {
                self.started = true;
                self.since = 0.0;
                println!("script: in the world after {:.1} s", app.clock());
            } else if self.since > START_S {
                return Err("the world did not start in time".into());
            }
            return Ok(false);
        }
        while let Some(step) = self.steps.get(self.at).cloned() {
            let begun = std::mem::replace(&mut self.begun, true);
            let done = self.step(app, &step, begun).map_err(|error| format!("{}: {error}", step.line))?;
            if !done {
                // A step that takes a time of its own is not late.
                let own = match step.word.as_str() {
                    "wait" | "walk" => step.rest.parse().unwrap_or(0.0),
                    "again" => START_S,
                    _ => 0.0,
                };
                if self.since > self.within + own {
                    return Err(format!("{}: not within {} s. {}", step.line, self.within, seen(app)));
                }
                return Ok(false);
            }
            println!("script: {}", step.line);
            (self.at, self.since, self.begun) = (self.at + 1, 0.0, false);
            // One step per frame, so that the interface follows.
            return Ok(false);
        }
        Ok(true)
    }

    /// Play it beside a game that is shown; afterwards the game goes on.
    pub fn watch(mut self) -> Watch {
        Box::new(move |app, dt| {
            let end = self.tick(app, dt);
            match &end {
                Err(error) => log::error!("SCRIPT FAILED: {error}"),
                Ok(true) => log::info!("SCRIPT OK"),
                Ok(false) => {}
            }
            !matches!(end, Ok(false))
        })
    }

    /// One step, asked again every frame until it says it is done.
    fn step(&mut self, app: &mut App, step: &Step, begun: bool) -> Result<bool, String> {
        let rest = step.rest.as_str();
        let screen = |app: &App| rest.split_once('.').is_some_and(|(owner, name)| app.desk.screens.is_open(owner, name));
        match step.word.as_str() {
            "staff" => app.chat(&format!("realm {rest}")),
            "say" => app.chat(rest),
            "goto" => {
                if !begun {
                    self.arrivals = app.arrivals;
                    app.chat(&format!("realm goto {rest}"));
                }
                // The land has to load, and the actors to come.
                return Ok(app.arrivals != self.arrivals && self.since > 1.5 && app.ready()?);
            }
            "zone" => {
                let there = app.desk.zone.as_ref().is_some_and(|zone| zone.name.eq_ignore_ascii_case(rest));
                return Ok(there && app.ready()?);
            }
            "select" => {
                app.desk.selected = app.find(rest);
                return Ok(app.desk.selected.is_some());
            }
            "act" => {
                if !app.input.buttons() {
                    return Ok(false);
                }
                app.input.key(Key::Act, true);
                app.input.key(Key::Act, false);
            }
            "press" => {
                let labels = &app.ui.labels;
                let exact = labels.iter().rev().find(|label| label.text.eq_ignore_ascii_case(rest));
                let Some(label) = exact.or_else(|| labels.iter().rev().find(|label| has(&label.text, rest))) else {
                    return Ok(false);
                };
                app.input.click(label.rect.center());
            }
            "tap" => app.input.click(pair(rest)?),
            "drag" => {
                let (from, to) = rest.split_once(' ').ok_or("needs two places")?;
                let (from, to) = (pair(from)?, pair(to)?);
                // A third of a second, as a finger would, and it comes down where it was told to.
                let share = if begun { (self.since / 0.33).min(1.0) } else { 0.0 };
                let screen = app.screen;
                app.input.touch(&screen, FINGER, if begun { Phase::Move } else { Phase::Down }, from.lerp(to, share));
                if share < 1.0 {
                    return Ok(false);
                }
                app.input.touch(&screen, FINGER, Phase::Up, to);
            }
            "type" => {
                // The shell's part: until it has fetched the line's text, nothing is written there.
                app.take_typing();
                app.say(rest);
            }
            "keyboard" => {
                app.keyboard(rest.parse().map_err(|_| "needs a number of points")?);
                app.ui.native = false;
            }
            "open" => {
                let (owner, name) = rest.split_once('.').ok_or("needs feature.screen")?;
                let known = app.feature(owner).ok_or("there is no such feature")?;
                app.desk.screens.open(Open { owner: known, name: String::from(name).leak(), beside: false });
            }
            "back" => app.desk.screens.back(),
            "away" => app.leave(),
            "wait" => {
                if let Ok(seconds) = rest.parse::<f32>() {
                    return Ok(self.since >= seconds);
                }
                if let Some(words) = rest.strip_prefix('"') {
                    let words = words.trim_end_matches('"');
                    let labels = app.ui.labels.iter().map(|label| &label.text);
                    let lines = app.desk.lines.iter().map(|(line, _)| line);
                    return Ok(app.ui.words.iter().chain(labels).chain(lines).any(|text| has(text, words)));
                }
                return Ok(screen(app));
            }
            "gone" => return Ok(!screen(app)),
            "mode" => {
                let mode = match rest {
                    "walk" => Mode::Walk,
                    "fight" => Mode::Fight,
                    "drive" => Mode::Drive,
                    "board" => Mode::Board,
                    "window" => Mode::Window,
                    _ => return Err("there is no such mode".into()),
                };
                return Ok(app.input.mode() == mode);
            }
            "walk" => {
                let done = self.since >= number(rest)?;
                app.input.key(Key::Forward, !done);
                return Ok(done);
            }
            "key" => {
                let key = match rest {
                    "jump" => Key::Jump,
                    _ => Key::Number(rest.parse().map_err(|_| "needs 1 to 9 or jump")?),
                };
                app.input.key(key, true);
                app.input.key(key, false);
            }
            "turn" => app.desk.follow.yaw += number(rest)?.to_radians(),
            "look" => {
                let (pitch, distance) = rest.split_once(' ').ok_or("needs pitch and metres")?;
                (app.desk.follow.pitch, app.desk.follow.distance) = (number(pitch)?.to_radians(), number(distance)?);
            }
            "again" => {
                if !begun {
                    self.arrivals = app.arrivals;
                    match rest {
                        "" => app.again(),
                        "connected" => app.lose_connection(),
                        _ => return Err("needs nothing or \"connected\"".into()),
                    }
                }
                return Ok(app.arrivals != self.arrivals && app.ready()?);
            }
            "shot" => {
                // The interface follows a frame behind what was done.
                if self.since < 0.1 {
                    return Ok(false);
                }
                let path = self.folder.join(rest);
                app.picture(&path)?;
                println!("script: {}", path.display());
            }
            "brake" => app.brake = number(rest)? / 1e3,
            "within" => self.within = number(rest)?,
            "print" => println!("{}\n{}", app.summary(), seen(app)),
            "retry" if self.at == 0 => {}
            "unclaimed" => {
                for ((family, kind), count) in &app.unclaimed {
                    println!("  {family}/{kind}: {count}");
                }
            }
            _ => return Err("unknown step".into()),
        }
        Ok(true)
    }
}

/// What is on the screen, for an error that says why.
fn seen(app: &App) -> String {
    let labels: Vec<String> = app
        .ui
        .labels
        .iter()
        .map(|label| {
            let Rect { min, max } = label.rect;
            format!("[{} {:.0},{:.0}]", label.text, (min.x + max.x) * 0.5, (min.y + max.y) * 0.5)
        })
        .collect();
    let screens: Vec<String> =
        app.desk.screens.shown().iter().map(|open| format!("{}.{}", open.owner, open.name)).collect();
    let lines: Vec<&str> = app.desk.lines.iter().map(|(line, _)| line.as_str()).collect();
    format!("Open: {screens:?}. Buttons: {}. Words: {:?}. Said: {lines:?}", labels.join(" "), app.ui.words)
}

/// A world of its own for a test, with staff commands: new, or a copy of the save in `from`. Never the
/// save itself.
pub fn world(from: Option<&Path>) -> Result<PathBuf, String> {
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy(&entry.path(), &target)?;
            } else if entry.path().extension().is_none_or(|kind| kind != "lock") {
                std::fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }
    // A new folder that only this user can open; one that is there already is somebody else's.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_nanos());
    let folder = std::env::temp_dir().join(format!("free-realms-test-{}-{now}", std::process::id()));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if let Some(state) = from.map(|save| save.join("state")).filter(|state| state.is_dir()) {
        copy(&state, &folder.join("state")).map_err(|e| format!("{}: {e}", state.display()))?;
    }
    freerealms_net::staff_for_tests();
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_is_read_before_it_plays() {
        let script = Script::new("goto Majorie; act # talk\n\n wait \"Hello there\"\n", Path::new("")).unwrap();
        let words: Vec<_> = script.steps.iter().map(|step| (step.word.as_str(), step.rest.as_str())).collect();
        assert_eq!(words, [("goto", "Majorie"), ("act", ""), ("wait", "\"Hello there\"")]);
        assert!(Script::new("jump about", Path::new("")).is_err());
    }
}
