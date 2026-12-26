//! An original movie of the client on the screen: its pictures, the player's finger on it, its texts,
//! and what it says. The player is `fr-flash`; whoever opens a [`Film`] acts on its [`Command`]s.
//!
//! ```ignore
//! let mut film = Film::open(&game.cast.library, "target.gfx")?;
//! film.call("setTarget", &["Robgoblin".into()]);
//! for command in film.update(game.dt) { /* what the client's Lua did */ }   // once per frame
//! film.show(ui, rect);                                                      // while it is seen
//! ```
//! A minigame needs none of this: `features/movie` plays the movies of all of them.
use crate::{
    hud::Rect,
    icons::{Icon, Picture, Tables},
    library::Library,
    surface,
    taps::{Piece, Taps, Way},
    ui::Ui,
};
use fr_flash::{Bridge, Files, Hand, Movie, Stage, Stopped, Touch};
use glam::Vec2;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

pub use fr_flash::Value;

/// (R) After a pause a movie goes on where it was instead of catching up.
const LONGEST_S: f32 = 0.1;
/// (R) No movie is drawn larger, whatever the screen.
const MOST_PIXELS: f32 = 2048.0;

/// What a movie wants of the client, such as `ScoreSet(5)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub name: String,
    pub values: Vec<String>,
}

impl Command {
    /// The movies write a call in Lua's manner, not always a whole one: texts without quotes, a quote
    /// that is never closed.
    fn parse(text: &str) -> Self {
        let (name, rest) = text.split_once('(').unwrap_or((text, ""));
        let name = name.trim().trim_end_matches(';').to_owned();
        let rest = rest.rsplit_once(')').map_or(rest, |(inside, _)| inside).trim();
        let plain = |text: &str| {
            let text = text.trim();
            let text = text.strip_prefix('"').unwrap_or(text);
            text.strip_suffix('"').unwrap_or(text).to_owned()
        };
        // A message to the server is one text, with whatever it has in it.
        if name == "SendMsg" {
            return Self { name, values: vec![plain(rest)] };
        }
        let mut quoted = false;
        let parts = rest.split(|c| {
            quoted ^= c == '"';
            c == ',' && !quoted
        });
        let values = if rest.is_empty() { Vec::new() } else { parts.map(plain).collect() };
        Self { name, values }
    }

    pub fn text(&self, at: usize) -> &str {
        self.values.get(at).map_or("", String::as_str)
    }

    /// A number, 0 when there is none.
    pub fn number(&self, at: usize) -> f64 {
        self.text(at).parse().ok().filter(|n: &f64| n.is_finite()).unwrap_or(0.0)
    }

    pub fn yes(&self, at: usize) -> bool {
        !matches!(self.text(at), "" | "0" | "false" | "nil")
    }
}

/// The client's files, by the names that movies use.
struct Shelf {
    library: Arc<Library>,
    tables: Tables,
    /// `CodeStringMappings.txt`: the texts that have names, by name in small letters. The original
    /// takes capitals for the same (its own warning at 018268d0).
    texts: HashMap<String, (String, i32)>,
}

/// The words in a text's name, for a name without a text: `td_livesBonus` is `Lives bonus`. The original
/// writes `##td_livesBonus` there (`Ui.GetString` 00c1e090), and tower defense has eight such names.
fn plain(name: &str) -> String {
    let mut words = String::new();
    for letter in name.split_once('_').map_or(name, |(_, rest)| rest).chars() {
        let begins = letter == '_' || letter.is_uppercase();
        if begins && !words.is_empty() && !words.ends_with(' ') {
            words.push(' ');
        }
        match letter {
            '_' => {}
            _ if words.is_empty() => words.extend(letter.to_uppercase()),
            _ => words.extend(letter.to_lowercase()),
        }
    }
    words
}

impl Shelf {
    fn new(library: Arc<Library>) -> Self {
        let table = library.read_loose("Resources/CodeStringMappings.txt").unwrap_or_default();
        let row = |line: &str| {
            let (name, rest) = line.split_once('^')?;
            let name = name.trim();
            Some((name.to_lowercase(), (name.to_owned(), rest.split('^').next()?.trim().parse().ok()?)))
        };
        let texts = String::from_utf8_lossy(&table).lines().filter_map(row).collect();
        Self { tables: Tables::load(&library), texts, library }
    }
}

impl Files for Shelf {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.library.read(name).ok()
    }

    fn text(&self, name: &str) -> Option<String> {
        let known = self.texts.get(&name.to_lowercase()).and_then(|(_, id)| freerealms_net::text(*id));
        known.or_else(|| Some(plain(name)).filter(|words| !words.is_empty()))
    }

    fn text_by_id(&self, id: i32) -> Option<String> {
        freerealms_net::text(id)
    }

    fn image(&self, address: &str) -> Option<Vec<u8>> {
        let (scheme, rest) = address.split_once("://")?;
        let id = rest.split([',', '/', '?']).next()?.trim().parse().ok()?;
        let icon = match scheme {
            "ii" | "img" => Icon::Image(id),
            "si" => Icon::Set(id),
            _ => return None,
        };
        self.read(self.tables.file(&icon)?)
    }
}

/// What all movies share. It is made for the first one and lives as long as the client's files.
struct Shared {
    stage: Rc<Stage>,
    shelf: Rc<Shelf>,
}

thread_local! {
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn shared(library: &Arc<Library>) -> (Rc<Stage>, Rc<Shelf>) {
    SHARED.with_borrow_mut(|shared| {
        if shared.as_ref().is_none_or(|one| !Arc::ptr_eq(&one.shelf.library, library)) {
            let gpu = &library.gpu;
            // The format is for drawing without `Hud`, which nobody does. The instance is only kept.
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let stage = Stage::new(&surface::instance(), &gpu.adapter, &gpu.device, &gpu.queue, format, 1, None);
            *shared = Some(Shared { stage: Rc::new(stage), shelf: Rc::new(Shelf::new(library.clone())) });
        }
        let one = shared.as_ref().expect("it was just made");
        (one.stage.clone(), one.shelf.clone())
    })
}

/// Collects the commands, and answers at once what the movie cannot wait for.
struct Desk<'a> {
    shelf: &'a Shelf,
    said: &'a mut Vec<Command>,
}

impl Bridge for Desk<'_> {
    fn command(&mut self, movie: &mut Movie, _: &str, argument: &str) {
        let command = Command::parse(argument);
        let mut tell = |name: &str, text: String| movie.call("_root.OnString", &[name.to_owned().into(), text.into()]);
        match command.name.as_str() {
            // A movie reads a text in the moment it asks for it, before this is heard. So it gets all
            // that have names as soon as it is ready for any.
            "StringBatch" => {
                for (name, id) in self.shelf.texts.values() {
                    if let Some(text) = freerealms_net::text(*id) {
                        tell(name, text);
                    }
                }
                let first = command.number(0) as i32;
                // (R) The original has no limit.
                for id in first..=first.saturating_add((command.number(1) as i32).min(1000)) {
                    if let Some(text) = freerealms_net::text(id) {
                        tell(&id.to_string(), text);
                    }
                }
            }
            "StringByName" | "Translate" => {
                let name = command.text(0);
                tell(name, self.shelf.text(name).unwrap_or_else(|| name.into()));
            }
            "StringById" => {
                tell(command.text(0), freerealms_net::text(command.number(0) as i32).unwrap_or_default());
            }
            "LoadData" => {
                let name = command.text(0).rsplit(['/', '\\']).next().unwrap_or_default();
                let bytes = self.shelf.read(name).unwrap_or_default();
                movie.call("_root.OnLoadData", &[String::from_utf8_lossy(&bytes).into_owned().into()]);
            }
            "DebugMsg" | "ASPrint" | "Version" => log::debug!("{argument}"),
            _ => {
                log::debug!("{argument}");
                self.said.push(command);
            }
        }
    }
}

pub struct Film {
    movie: Movie,
    hand: Hand,
    stage: Rc<Stage>,
    shelf: Rc<Shelf>,
    said: Vec<Command>,
    pixels: (u32, u32),
    picture: Option<Arc<Picture>>,
    /// Where it was drawn last.
    place: Rect,
    /// The finger on it, in the movie's pixels, and whether it has yet to be lifted.
    finger: Option<(Vec2, bool)>,
    /// Two fingers were on it, and one of them still is.
    zoomed: bool,
    /// What it shows when nobody zooms.
    part: Option<Rect>,
    /// No zoom, for a movie that reckons in places of the whole screen.
    pub whole: bool,
    /// For a board whose pieces are carried: asks the movie where to, in its own units. Then two taps do it too.
    pub ways: Option<Ways>,
    taps: Taps,
    /// The last finger that was lifted had not moved.
    tapped: bool,
}

/// What asks it, how far from the finger a piece may stand that a tap picks up, and what asks for the pieces
/// whose heads may be touched.
pub type Ways = (fn(&mut Film) -> Vec<Way>, Vec2, fn(&mut Film) -> Vec<Piece>);

/// (R) About half a square of the two boards, in the movie's units.
pub const REACH: Vec2 = Vec2::new(35.0, 28.0);

impl Film {
    /// Load a movie by its file's name; a folder in front of it does not matter.
    pub fn open(library: &Arc<Library>, name: &str) -> Result<Self, String> {
        let (stage, shelf) = shared(library);
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
        let pixels = (64, 64);
        let movie = Movie::open(&stage, shelf.clone(), name, pixels)?;
        let place = Rect { min: Vec2::ZERO, max: Vec2::ZERO };
        let (said, picture, finger) = (Vec::new(), None, None);
        let (hand, whole, tapped) = (Hand::new(name), false, false);
        let (zoomed, part, ways, taps) = (false, None, None, Taps::default());
        let mut film =
            Self { movie, hand, stage, shelf, said, pixels, picture, place, finger, zoomed, part, whole, ways, taps, tapped };
        film.hear();
        Ok(film)
    }

    fn hear(&mut self) {
        self.movie.deliver(&mut Desk { shelf: &self.shelf, said: &mut self.said });
    }

    /// Call a function of the movie's root, such as `OnMessage`. One it does not have does nothing.
    pub fn call(&mut self, function: &str, values: &[Value]) {
        self.movie.call(&format!("_root.{function}"), values);
        self.hear();
    }

    pub fn get(&mut self, path: &str) -> Value {
        self.movie.get(&format!("_root.{path}"))
    }

    /// Press a button of the movie's, at a point in its own units.
    pub fn press(&mut self, at: Vec2) {
        self.hand.press(&mut self.movie, at.as_dvec2().into());
    }

    /// Whether it has seen all that the finger did.
    pub fn caught_up(&self) -> bool {
        self.hand.is_idle()
    }

    /// The same for a path that does not start at the root, such as one of the movie's classes.
    pub fn look_up(&mut self, path: &str) -> Value {
        self.movie.get(path)
    }

    /// Call a function by such a path, and hear its answer.
    pub fn ask(&mut self, path: &str, values: &[Value]) -> Value {
        let answer = self.movie.call(path, values);
        self.hear();
        answer
    }

    /// Change a value by such a path.
    pub fn set(&mut self, path: &str, value: Value) {
        self.movie.set(path, value);
    }

    /// The size it was made for, in its own units.
    pub fn size(&self) -> Vec2 {
        let (wide, high) = self.movie.size();
        Vec2::new(wide.max(1) as f32, high.max(1) as f32)
    }

    /// Let time pass. Gives what the movie has said since the last time.
    pub fn update(&mut self, dt: f32) -> Vec<Command> {
        let mut desk = Desk { shelf: &self.shelf, said: &mut self.said };
        self.hand.advance(&mut self.movie, f64::from(dt.clamp(0.0, LONGEST_S)), &mut desk);
        std::mem::take(&mut self.said)
    }

    /// Set once the movie stopped for good: its scripts took too long, or it is damaged. It keeps its last
    /// picture and hears nothing more, so whoever shows it closes it.
    pub fn stopped(&self) -> Option<Stopped> {
        self.movie.stopped()
    }

    /// Where a point of the movie is on the screen.
    pub fn point(&self, at: Vec2) -> Vec2 {
        let (x, y) = self.movie.view().to_picture((f64::from(at.x), f64::from(at.y)));
        self.place.min + Vec2::new(x as f32, y as f32) / self.sharp()
    }

    /// Show this part of the movie, in its own units, as large as fits: a board without its frame.
    /// `None` is the whole movie. Two fingers change it from there.
    pub fn part(&mut self, part: Option<Rect>) {
        if self.part != part {
            self.part = part;
            self.look();
        }
    }

    fn look(&mut self) {
        let part = self.part.unwrap_or(Rect { min: Vec2::ZERO, max: self.size() });
        let (at, size) = (part.min.as_dvec2(), part.size().as_dvec2());
        let mut view = self.movie.view();
        view.part((at.x, at.y, size.x, size.y));
        self.movie.show(view);
    }

    /// Pixels of the movie's picture to a point of the screen.
    fn sharp(&self) -> Vec2 {
        Vec2::new(self.pixels.0 as f32, self.pixels.1 as f32) / self.place.size().max(Vec2::ONE)
    }

    /// Draw it as large as fits, and give it the finger that is on it.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect) {
        self.place = rect;
        let wanted = rect.size().max(Vec2::ONE) * ui.screen.scale;
        let wanted = wanted * (MOST_PIXELS / wanted.max_element()).min(1.0);
        let pixels = (wanted.x.round().max(1.0) as u32, wanted.y.round().max(1.0) as u32);
        if self.pixels != pixels || self.picture.is_none() {
            self.pixels = pixels;
            self.movie.resize(&self.stage, pixels);
            self.look();
            let view = self.movie.texture().create_view(&Default::default());
            self.picture = Some(Arc::new(self.shelf.library.picture(&view, wanted.x / wanted.y)));
        }
        self.touch(ui);
        if self.taps.waits() && let Some((ways, reach, _)) = self.ways {
            let (now, scale) = (ways(self), self.scale());
            self.taps.holds(&now, reach * scale);
        }
        if let Some((touch, at)) = self.taps.step() {
            self.send(touch, at);
        }
        self.movie.render();
        if let Some(picture) = &self.picture {
            // The original's window had the size of the movie's stage (each movie asks for it, `Resize`), and
            // what the movies keep beside their stage was never seen: labels of the makers, waiting parts.
            let stage = Rect { min: self.point(Vec2::ZERO), max: self.point(self.size()) };
            let before = ui.hud.clip;
            ui.hud.clip = Some(before.map_or(stage, |clip| clip.overlap(&stage)));
            ui.hud.film(self.place, picture);
            ui.hud.clip = before;
        }
        self.hear();
    }

    /// One finger plays, one step per frame, so that a movie that looks where the pointer is misses
    /// none. Two fingers zoom and move the view, and what the first had begun is dropped.
    fn touch(&mut self, ui: &mut Ui) {
        let (sharp, corner) = (self.sharp(), self.place.min);
        let inside = |at: Vec2| (at - corner) * sharp;
        let fingers = ui.fingers(self.place);
        if let [a, b, ..] = fingers[..]
            && !self.whole
        {
            let point = |at: Vec2| inside(at).as_dvec2().into();
            let mut view = self.movie.view();
            view.pinch([point(a.0), point(b.0)], [point(a.1), point(b.1)]);
            self.movie.show(view);
            if self.finger.take().is_some() | self.taps.cancel() {
                self.hand.cancel(&mut self.movie);
            }
            self.zoomed = true;
        } else if fingers.is_empty() {
            self.zoomed = false;
        }
        let drag = ui.drag(self.place).filter(|_| !self.zoomed);
        if let Some(drag) = &drag {
            self.tapped = drag.tap;
        }
        let (touch, at) = match (self.finger, drag) {
            (Some((at, true)), _) | (Some((at, _)), None) => {
                self.finger = None;
                (Touch::Up, at)
            }
            (Some(_), Some(drag)) => {
                self.finger = Some((inside(drag.at), drag.dropped));
                (Touch::Move, inside(drag.at))
            }
            (None, Some(drag)) => {
                self.finger = Some((inside(drag.at), drag.dropped));
                (Touch::Down, inside(drag.from))
            }
            (None, None) => return,
        };
        self.finger(touch, at);
    }

    fn finger(&mut self, touch: Touch, at: Vec2) {
        let Some((ways, _, pieces)) = self.ways else { return self.send(touch, at) };
        if touch == Touch::Down && self.taps.asks() {
            let (ways, pieces, scale) = (ways(self), pieces(self), self.scale().y);
            let view = self.movie.view();
            let place = |at: Vec2| {
                let (x, y) = view.to_picture(at.as_dvec2().into());
                Vec2::new(x as f32, y as f32)
            };
            let ways = ways.into_iter().map(|way| Way { from: place(way.from), to: place(way.to), ..way }).collect();
            let pieces = pieces.into_iter().map(|piece| Piece { at: place(piece.at), tall: piece.tall * scale }).collect();
            self.taps.may(ways, pieces);
        }
        let reach = REACH * self.scale();
        self.taps.finger(touch, at, self.tapped, reach);
    }

    /// Pixels of the picture for one unit of the movie.
    fn scale(&self) -> Vec2 {
        (self.point(Vec2::ONE) - self.point(Vec2::ZERO)) * self.sharp()
    }

    fn send(&mut self, touch: Touch, at: Vec2) {
        self.hand.touch(&mut self.movie, touch, f64::from(at.x), f64::from(at.y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_as_loosely_as_the_movies_write_them() {
        let parse = |text| {
            let Command { name, values } = Command::parse(text);
            (name, values)
        };
        let is = |name: &str, values: &[&str]| (name.to_owned(), values.iter().map(|v| (*v).to_owned()).collect());
        assert_eq!(parse("SendMsg( \"FRServer_Chain\t[1,2],\"3)\t4\")"), is("SendMsg", &["FRServer_Chain\t[1,2],\"3)\t4"]));
        assert_eq!(parse("SendMsg( \"FRServer_StatUpdate\t1)"), is("SendMsg", &["FRServer_StatUpdate\t1"]));
        assert_eq!(parse("LoadSound(MINIGAME,mining_WinRound.wav);"), is("LoadSound", &["MINIGAME", "mining_WinRound.wav"]));
        assert_eq!(parse("ShowErrorMessage(\"One, two\", \"\",0)"), is("ShowErrorMessage", &["One, two", "", "0"]));
        assert_eq!(parse("Quit()"), is("Quit", &[]));
        assert_eq!(parse("HasCursor"), is("HasCursor", &[]));
    }

    #[test]
    fn a_name_without_a_text_gives_its_words() {
        let names = ["td_levelsWithoutPowerups", "td_total", "shop_label_try_on", "Map"];
        assert_eq!(names.map(plain), ["Levels without powerups", "Total", "Label try on", "Map"]);
    }
}
