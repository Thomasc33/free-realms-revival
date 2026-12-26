//! Before the world: who plays. A new player makes their character with a live figure and gives it a
//! name; who has some chooses one, makes another or deletes one. The original's screens are
//! `characterSelectV2`, `CharacterCreate` and `CharacterNameScreen`; the choices are its own tables, as
//! far as the server takes them (`freerealms_net::Offer`).
//!
//! It is no `Feature`: those live in a world. `app.rs` shows it while the session is
//! `State::Choosing`: [`Lobby::update`], then [`Lobby::screen`], then [`Lobby::paint_portrait`],
//! [`Lobby::camera`] and [`Lobby::backdrop`] with the player's own body at a [`Spot`] of the world.
use crate::{
    actor::{STAND, stand, turn_between},
    backup,
    cast::Cast,
    fonts::Face,
    gpu::Gpu,
    hud::{Color, GOLD, Hud, Rect, WHITE},
    icons::Icon,
    input::Disc,
    library::Library,
    scene::{Camera, Environment, PaintVertex, Scene},
    session::{Answer, NO_SPACE, Session, State},
    sky,
    stage::Paint,
    ui::{Entry, GAP, ROW, Ui},
    worlds,
};
use fr_assets::xml;
use freerealms_net::{Actor, CharacterRow, Choice, Draft, MAX_CHARACTERS, Offer, Part, Verdict, wire::server::identity::valid_name};
use glam::{Mat4, Vec2, Vec3};
use std::{collections::HashMap, f32::consts::FRAC_PI_2, sync::Arc};

mod faces;
mod kit;
use faces::Faces;
use kit::Plate;

/// Where the figure stands in the world, and the way the camera looks at it, from x towards z.
pub struct Spot {
    pub feet: Vec3,
    pub look: f32,
}

impl Spot {
    /// Ahead and to the right, as the camera sees it.
    pub fn axes(&self) -> (Vec3, Vec3) {
        let (sin, cos) = self.look.sin_cos();
        (Vec3::new(cos, 0.0, sin), Vec3::new(-sin, 0.0, cos))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    List,
    Look,
    Name,
}

/// What the camera shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Focus {
    All,
    Head,
    /// All of it, turned so far that the wings are seen beside the body.
    Wings,
}

/// The way a figure faces that looks into the camera.
const FRONT: f32 = FRAC_PI_2;
/// (R) A pause in writing this long asks the server about the name.
const PAUSE_S: f32 = 0.5;
/// The longest names the server takes, and a little more, so that it can say so itself.
const LETTERS: usize = 20;

pub struct Lobby {
    open: bool,
    page: Page,
    rows: Vec<CharacterRow>,
    /// The guid of the chosen row.
    chosen: u64,
    /// The row that may be deleted, once the player has said yes.
    doomed: Option<u64>,
    offer: Option<Arc<Offer>>,
    draft: Draft,
    part: usize,
    first: String,
    last: String,
    /// The name the server was asked about, and its answer.
    asked: Option<(String, String)>,
    verdict: Option<Verdict>,
    since_written: f32,
    /// The character is for somebody else's world. That server hears of it only when it is made: it lets
    /// a phone ask a few times a minute, too few for a name that is still being written.
    abroad: bool,
    /// The player goes back home from there.
    leaves: bool,
    /// What the server is doing for the player now.
    busy: Option<&'static str>,
    note: Option<String>,

    /// What the figure wears.
    worn: Option<Actor>,
    yaw: f32,
    /// How far a finger has turned the figure, and the seconds until it turns back.
    turned: f32,
    held: f32,
    finger: Option<Vec2>,
    time: f32,
    height: f32,
    /// How far the standing clip turns the face, where the eyes are to the side and over the ground; the
    /// middle of some seconds, for it moves.
    gaze: Option<Vec3>,
    /// The height of what the camera looks at, the metres that the screen shows of it from the top to the
    /// bottom, and how far the figure is from the middle of the screen, in metres.
    shown: Option<[f32; 4]>,
    /// The system's keyboard is open.
    writing: bool,
    /// The phone is set to less motion.
    calm: bool,
    /// Seconds since "Surprise me", and what the die shows.
    surprised: f32,
    pips: usize,
    /// How each kind begins.
    kinds: Vec<Actor>,
    faces: Faces,
    /// The screen, and the part of it for the figure.
    room: (Vec2, Rect),
    light: Option<Environment>,
    paint: Paint,
    tints: HashMap<i32, Color>,
    seed: u64,
}

impl Default for Lobby {
    fn default() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Self {
            open: false,
            page: Page::List,
            rows: Vec::new(),
            chosen: 0,
            doomed: None,
            offer: None,
            draft: Draft::default(),
            part: 0,
            first: String::new(),
            last: String::new(),
            asked: None,
            verdict: None,
            since_written: 0.0,
            abroad: false,
            leaves: false,
            busy: None,
            note: None,
            worn: None,
            yaw: FRONT,
            turned: 0.0,
            held: 0.0,
            finger: None,
            time: 0.0,
            height: 1.8,
            shown: None,
            gaze: None,
            writing: false,
            calm: false,
            surprised: f32::INFINITY,
            pips: 5,
            kinds: Vec::new(),
            faces: Faces::default(),
            room: (Vec2::ONE, Rect { min: Vec2::ZERO, max: Vec2::ONE }),
            light: None,
            paint: Paint::default(),
            tints: HashMap::new(),
            seed: now.map_or(1, |now| now.as_nanos() as u64) | 1,
        }
    }
}

/// Xorshift, for looks and names; nothing here is a secret.
fn random(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 33) as usize
}

/// Spaces around a name are slips of the finger, and phones write ’ and – where the server takes ' and -.
fn tidy_name(name: &str) -> String {
    let plain = |c| match c {
        '\u{2018}' | '\u{2019}' | '\u{201b}' | '\u{2bc}' | '`' | '\u{b4}' => '\'',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        other => other,
    };
    name.trim().chars().map(plain).collect()
}

fn part_name(part: Part) -> &'static str {
    match part {
        Part::Face => "Face",
        Part::Skin => "Skin",
        Part::Hair => "Hair",
        Part::HairColor => "Hair color",
        Part::Eyes => "Eyes",
        Part::Beard => "Beard",
        Part::Wings => "Wings",
        Part::Paint => "Face paint",
        Part::Clothes => "Clothes",
    }
}

/// (R) The six skin tones as flat colours; the client has only textures.
const SKINS: [[f32; 3]; 6] =
    [[0.98, 0.86, 0.76], [0.95, 0.78, 0.65], [0.87, 0.68, 0.48], [0.74, 0.52, 0.34], [0.56, 0.37, 0.24], [0.38, 0.24, 0.17]];

impl Lobby {
    /// Once a frame. True while the player chooses; then nothing of a world is shown.
    pub fn update(&mut self, session: &mut Session, cast: &mut Cast, dt: f32, calm: bool) -> bool {
        let open = *session.state() == State::Choosing;
        if open && !std::mem::replace(&mut self.open, open) {
            // The body of whoever played last is still there.
            let seed = self.seed;
            let (light, tints) = (self.light.take(), std::mem::take(&mut self.tints));
            *self = Self { open, seed, light, tints, abroad: session.abroad(), ..Self::default() };
            self.prepare(&cast.library);
        }
        self.open = open;
        if !open {
            // The portraits are not for the world.
            if self.faces.any() {
                self.faces = Faces::default();
            }
            return false;
        }
        if std::mem::take(&mut self.leaves) {
            session.home();
            return false;
        }
        (self.calm, self.surprised) = (calm, self.surprised + dt);
        while let Some(answer) = session.answer() {
            self.hear(session, answer);
        }
        self.time += dt;
        self.since_written += dt;
        let name = self.name();
        if self.page == Page::Name
            && !self.abroad
            && self.since_written > PAUSE_S
            && self.asked.as_ref() != Some(&name)
            && !(name.0.is_empty() || name.1.is_empty())
        {
            session.check(&name.0, &name.1);
            self.asked = Some(name);
        }
        self.figure(cast, dt);
        self.faces.update(cast);
        self.open
    }

    /// The name as the server gets it.
    fn name(&self) -> (String, String) {
        (tidy_name(&self.first), tidy_name(&self.last))
    }

    fn prepare(&mut self, library: &Library) {
        if self.light.is_none() {
            let light = sky::Sky::load(library, "sky_portrait").and_then(|sky| sky.environment(library, 12.0));
            let light = light.inspect_err(|error| library.failed("the creator's sky", error));
            // The client's light for portraits, from beside the camera.
            self.light = light.ok().map(|light| Environment {
                to_sun: Vec3::new(-0.35, 0.55, 0.85).normalize(),
                ..light
            });
        }
        if self.tints.is_empty()
            && let Ok(bytes) = library.read_loose("Resources/Tints.xml")
        {
            let text = String::from_utf8_lossy(&bytes);
            let tint = |tag: xml::Tag| {
                let id = tag.get("id")?.trim().parse().ok()?;
                let [r, g, b] = ["r", "g", "b"].map(|c| tag.number(c).unwrap_or(0.0));
                (tag.name == "TintVal").then_some((id, [r, g, b, 1.0]))
            };
            self.tints = xml::tags(&text).filter_map(tint).collect();
        }
    }

    fn hear(&mut self, session: &mut Session, answer: Answer) {
        match answer {
            Answer::Characters { rows, last, offer } => {
                let known = |guid: &u64| rows.iter().any(|row| row.guid == *guid);
                let first = rows.first().map_or(0, |row| row.guid);
                self.chosen = Some(self.chosen).filter(known).or(last.filter(known)).unwrap_or(first);
                if self.offer.is_none() {
                    self.draft = offer.start(0);
                    let start = |kind| offer.figure(&offer.start(kind));
                    self.kinds = (0..offer.kinds.len()).map_while(start).collect();
                }
                (self.rows, self.offer, self.busy) = (rows, Some(offer), None);
                if self.rows.is_empty() && self.page == Page::List {
                    self.page = Page::Look;
                }
            }
            Answer::Name(first, last, verdict) => {
                if self.asked.as_ref() == Some(&(first, last)) {
                    self.verdict = Some(verdict);
                }
            }
            Answer::Created(Ok(guid)) => session.enter(guid),
            Answer::Created(Err(why)) => {
                self.busy = None;
                self.note = Some(match why {
                    // Characters are deleted only at home.
                    Verdict::Full if self.abroad => "That server has no room for another character of yours.".into(),
                    why => why.words().into(),
                });
            }
            Answer::Trouble(why) => {
                // The same name may be asked about again.
                (self.busy, self.asked) = (None, None);
                self.since_written = -5.0;
                log::warn!("creator: {why}");
                self.note = Some(if self.abroad {
                    worlds::plain_inside(&why)
                } else if backup::is_full(&why) {
                    format!("{NO_SPACE} Make some room, then try again.")
                } else {
                    "Your world did not answer. Please try again.".into()
                });
            }
        }
    }

    fn focus(&self) -> Focus {
        match self.page {
            // Half of the screen is left beside the keyboard: enough for a face.
            Page::Name if self.writing => return Focus::Head,
            Page::List | Page::Name => return Focus::All,
            Page::Look => {}
        }
        match self.parts().and_then(|parts| parts.get(self.part)) {
            None | Some((Part::Skin | Part::Clothes, _)) => Focus::All,
            Some((Part::Wings, _)) => Focus::Wings,
            _ => Focus::Head,
        }
    }

    fn parts(&self) -> Option<&Vec<(Part, Vec<freerealms_net::Choice>)>> {
        Some(&self.offer.as_ref()?.kinds.get(self.draft.kind)?.parts)
    }

    /// Dress, turn and move the figure.
    fn figure(&mut self, cast: &mut Cast, dt: f32) {
        /// (R) How fast it turns and the camera moves.
        const EASE: f32 = 5.0;
        let wanted = match self.page {
            Page::List => self.rows.iter().find(|row| row.guid == self.chosen).map(|row| row.look.clone()),
            _ => self.offer.as_ref().and_then(|offer| offer.figure(&self.draft)),
        };
        if let Some(wanted) = wanted.filter(|wanted| self.worn.as_ref() != Some(wanted)) {
            cast.dress_own(&wanted);
            self.worn = Some(wanted);
        }
        if let Some(body) = cast.own() {
            body.play(STAND, false);
            body.advance(dt);
            self.height = body.height.clamp(0.5, 4.0);
            if let Some((eyes, turned)) = body.gaze() {
                let now = Vec3::new(turned, eyes.x, eyes.y);
                // Another kind has its eyes elsewhere.
                let before = self.gaze.filter(|before| (before.z - now.z).abs() < 0.25).unwrap_or(now);
                self.gaze = Some(before.lerp(now, (dt * 0.7).min(1.0)));
            }
        }
        let ease = 1.0 - (-EASE * dt).exp();
        let focus = self.focus();
        self.held -= dt;
        if self.finger.is_none() && self.held < 0.0 {
            // The short way back to the player.
            self.turned = turn_between(0.0, self.turned) * (1.0 - ease * 0.6);
        }
        let sway = if self.calm { 0.0 } else { (self.time * 0.5).sin() * 0.16 };
        let gaze = self.gaze.unwrap_or(Vec3::new(0.0, 0.0, self.height * 0.92));
        let side = gaze.x + if focus == Focus::Wings { 0.45 } else { 0.1 };
        // A finger is followed at once, the rest slowly.
        let to = FRONT + side + sway + self.turned;
        self.yaw += turn_between(self.yaw, to) * if self.finger.is_some() { (ease * 4.0).min(1.0) } else { ease };

        let lift = self.worn.as_ref().map_or(0.0, lift);
        let all = lift + self.height;
        let (screen, figure) = self.room;
        let (middle, high, wide) = match focus {
            Focus::Head => {
                // A large screen need not be filled with a face.
                let span = self.height * if figure.size().y > 450.0 { 0.62 } else { 0.40 };
                (gaze.z - self.height * 0.02, span, self.height * 0.34)
            }
            // Room for a shadow below and for wings above and beside.
            // Who hovers is shown without most of the air below.
            _ if lift > 0.0 => ((all + 0.35) * 0.5, all - 0.1, 1.7),
            _ => (all * 0.5 - 0.03, all * 1.16, 1.1),
        };
        let size = figure.size().max(Vec2::ONE);
        // So many metres of the screen's height are shown at the figure.
        let metres = (high * screen.y / size.y).max(wide * screen.y / size.x);
        let away = (figure.center() - screen * 0.5) / screen.y.max(1.0) * metres;
        let to = [middle, metres, away.x, away.y];
        let from = self.shown.unwrap_or(to);
        self.shown = Some(std::array::from_fn(|i| from[i] + (to[i] - from[i]) * ease));
    }

    /// The figure's place at a spot of the world.
    pub fn stand(&self, spot: &Spot) -> Mat4 {
        stand(spot.feet, self.yaw + spot.look + FRAC_PI_2, 1.0)
    }

    /// The light where the world has none, and the figure's shadow.
    pub fn backdrop(&self) -> (Option<&Environment>, &Paint) {
        (self.light.as_ref(), &self.paint)
    }

    /// The scene's lamps shine on people but throw no shadows, so the one under the feet is painted: a
    /// dark patch where they stand, and a wide one away from the sun.
    pub fn shade(&mut self, spot: &Spot) {
        self.paint = Paint::default();
        let (ahead, right) = spot.axes();
        let hovers = self.worn.as_ref().map_or(0.0, lift) > 0.0;
        let feet = spot.feet + Vec3::Y * 0.03;
        let away = (ahead * 0.8 + right * 0.55).normalize();
        let patches = if hovers { [(0.35, 0.8, 0.42, 0.65), (0.1, 0.4, 0.3, 0.4)] } else { [(0.55, 1.15, 0.42, 0.75), (0.02, 0.42, 0.34, 0.95)] };
        for (off, long, wide, dark) in patches {
            let across = Vec3::new(-away.z, 0.0, away.x) * wide;
            let (middle, along) = (feet + away * off, away * long);
            let corner = |x: f32, y: f32| PaintVertex {
                position: (middle + along * x + across * y).to_array(),
                uv: [x, y],
                color: [0.05, 0.03, 0.08, dark],
                // The rim of a disc, as wide as the disc.
                shape: [0.0, 1.0, 0.0],
            };
            let [a, b, c, d] = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)];
            self.paint.vertices.extend([a, b, c, c, b, d]);
        }
        // Haze in the sun some steps behind, or the bright meadow would take the eye from the figure.
        let (middle, wide) = (spot.feet + ahead * 7.0 + Vec3::Y * 2.7, right * 8.0);
        let corner = |x: f32, y: f32| PaintVertex {
            position: (middle + wide * x + Vec3::Y * 3.5 * y).to_array(),
            uv: [x, y],
            color: [1.0, 0.95, 0.80, 0.36],
            shape: [0.0, 1.0, 0.0],
        };
        let [a, b, c, d] = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)];
        self.paint.vertices.extend([a, b, c, c, b, d]);
        self.paint.runs.push((0..self.paint.vertices.len() as u32, None));
    }

    /// What is before the scene until that is loaded: 1 hides it.
    pub fn veil(&self, hud: &mut Hud, screen: Vec2, share: f32) {
        if share > 0.0 {
            hud.rect(Rect { min: Vec2::ZERO, max: screen }, [0.36, 0.60, 0.80, share]);
        }
    }

    pub fn paint_portrait(&mut self, scene: &mut Scene, gpu: &Gpu, letters: &wgpu::BindGroup) {
        self.faces.paint(scene, gpu, letters, self.light.as_ref());
    }

    /// The figure stands in the middle of its part of the screen.
    pub fn camera(&self, spot: &Spot) -> Camera {
        const FOV: f32 = 0.5;
        let [middle, metres, x, y] = self.shown.unwrap_or([0.9, 2.4, 0.0, 0.0]);
        let (ahead, right) = spot.axes();
        let eye = spot.feet - right * x + Vec3::Y * (middle + y) - ahead * (metres * 0.5 / (FOV * 0.5).tan());
        Camera { eye, forward: ahead, fov_y: FOV }
    }

    /// The panel beside the figure, and what the player does with it. `leads`: the shell has a screen for
    /// other worlds. True when the player wants that one.
    pub fn screen(&mut self, ui: &mut Ui, session: &mut Session, leads: bool) -> bool {
        self.writing = ui.covered() > 0.0;
        let open = ui.open_room();
        let ask = if self.offer.is_none() { Some("One moment...") } else { self.busy };
        if let Some(words) = ask {
            // The figure stays where it was.
            let place = Rect::around(open.center(), Vec2::new(300.0, 74.0));
            kit::panel(ui, place);
            ui.line(place.shrink(12.0), Face::Title, 20.0, WHITE, words, 0.5);
            return false;
        }
        if let Some(note) = self.note.clone() {
            if notice(ui, open, "That did not work", &note, &[("OK", Plate::Main)]).is_some() {
                self.note = None;
            }
            return false;
        }
        match self.page {
            Page::List => self.list_page(ui, open, session),
            Page::Look => return self.look_page(ui, open, leads),
            Page::Name => self.name_page(ui, open, session),
        }
        false
    }

    /// The part of the screen where the figure stands, and can be turned.
    fn stage(&mut self, ui: &mut Ui, room: Rect) {
        // Up to the edges of the screen: what is under the panels has been cut off already.
        // Wings reach far to the side that is turned to the panels, so who has some stands farther from them.
        let hovers = self.worn.as_ref().map_or(0.0, lift) > 0.0;
        let clear = room.size().x * if hovers { 0.16 } else { 0.07 };
        self.room = (ui.screen.size, Rect { max: Vec2::new(room.max.x - clear, room.max.y), ..room });
        if let Some(drag) = ui.drag(room) {
            let last = self.finger.unwrap_or(drag.from);
            self.turned -= (drag.at.x - last.x) * 0.012;
            self.finger = (!drag.dropped).then_some(drag.at);
            self.held = 3.0;
        } else {
            self.finger = None;
        }
        /// (R) Seconds that the stars fly.
        const FLY_S: f32 = 0.9;
        if self.surprised < FLY_S && !self.calm {
            kit::stars(ui, room.center(), room.size().min_element() * 0.62, self.surprised / FLY_S);
        }
    }

    /// "Surprise me" with its die. True when it was pressed.
    fn surprise(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        /// (R) Seconds that the die rolls.
        const ROLL_S: f32 = 0.55;
        let left = if self.calm { 0.0 } else { (1.0 - self.surprised / ROLL_S).max(0.0) };
        // While it rolls, its faces change.
        let pips = if left > 0.0 { 1 + (self.surprised * 18.0) as usize % 6 } else { self.pips };
        let mut die = |ui: &mut Ui, place: Rect| kit::die(ui, place, pips, 0.18 - left * left * 9.0);
        let pressed = kit::button_with(ui, rect, Plate::Surprise, true, "Surprise me", Some(&mut die));
        if pressed {
            (self.surprised, self.pips) = (0.0, 1 + random(&mut self.seed) % 6);
        }
        pressed
    }

    /// The system's back, which does what the button on the screen does. False where there is none.
    pub fn back(&mut self) -> bool {
        if self.offer.is_none() || self.busy.is_some() {
            return false;
        }
        if self.note.take().is_some() || self.doomed.take().is_some() {
            return true;
        }
        self.page = match self.page {
            Page::Name => Page::Look,
            Page::Look if !self.rows.is_empty() => Page::List,
            Page::Look if self.abroad => {
                self.leaves = true;
                return true;
            }
            _ => return false,
        };
        true
    }

    fn list_page(&mut self, ui: &mut Ui, open: Rect, session: &mut Session) {
        /// (R) A row, with the portrait in it.
        const HIGH: f32 = 60.0;
        let name = self.rows.iter().find(|row| row.guid == self.chosen).map_or("", |row| &row.name).to_owned();
        let rows = self.rows.len();
        let high = (12.0 + 30.0 + rows as f32 * HIGH + GAP + ROW + GAP + 54.0 + 12.0).min(open.size().y);
        let (panel, stage) = split(open, Vec2::new(348.0, high));
        self.stage(ui, stage);
        if let Some(guid) = self.doomed {
            let warning = format!(
                "{name} will be gone for ever, with everything they own: clothes, coins, pets, houses and levels. \
                 Nobody can bring them back."
            );
            let keep = format!("Keep {}", name.split(' ').next().unwrap_or(&name));
            let picked = notice(ui, panel, "Delete this character?", &warning, &[(&keep, Plate::Main), ("Delete", Plate::Quiet)]);
            if picked.is_some() {
                self.doomed = None;
            }
            if picked == Some(1) {
                self.busy = Some("Saying goodbye...");
                session.delete(guid);
            }
            return;
        }
        kit::panel(ui, panel);
        let mut body = panel.shrink(12.0);
        ui.line(body.top(26.0), Face::Title, 21.0, GOLD, "Who do you want to play?", 0.5);
        body.top(4.0);
        let play = body.bottom(54.0);
        body.bottom(GAP);
        let mut more = body.bottom(ROW);
        body.bottom(GAP);
        let mut chosen = None;
        let at = self.rows.iter().position(|row| row.guid == self.chosen).unwrap_or(0);
        ui.open_at("characters", body, at, HIGH);
        let time = self.time;
        ui.list("characters", body, rows, HIGH, |ui, i, row| {
            let one = &self.rows[i];
            let on = one.guid == self.chosen;
            let face = self.faces.get(&one.look, false);
            let place = Rect { max: row.max - Vec2::new(0.0, 4.0), ..row };
            let pressed = ui.touch(place, &one.name, |ui, _| {
                let mut words = place;
                words.min.x += 26.0;
                kit::plate(ui, words, if on { Plate::TabOn } else { Plate::Tab }, WHITE);
                words.left(40.0);
                words.right(10.0);
                words.top(3.0);
                let (ink, faint) = if on { (WHITE, [1.0, 1.0, 1.0, 0.85]) } else { (kit::DARK, [0.24, 0.15, 0.07, 0.8]) };
                ui.hud.shadow = on;
                ui.line(words.top(29.0), Face::Title, 19.0, ink, &one.name, 0.0);
                ui.line(words.top(14.0), Face::Title, 13.0, faint, kind_name(&one.look), 0.0);
                ui.hud.shadow = true;
            });
            let disc = Disc { center: Vec2::new(place.min.x + 28.0, place.center().y), radius: 27.0 };
            ui.hud.disc(disc, if on { GOLD } else { WHITE }, 0.0);
            let inner = Disc { radius: 24.5, ..disc };
            ui.hud.disc(inner, [0.20, 0.36, 0.55, 1.0], 0.0);
            kit::face(ui, inner, face.as_ref(), time);
            if pressed {
                chosen = Some(one.guid);
            }
        });
        self.chosen = chosen.unwrap_or(self.chosen);
        let half = (more.size().x - GAP) * 0.62;
        let full = rows >= MAX_CHARACTERS as usize;
        if kit::button(ui, more.left(half), Plate::Quiet, "New character") {
            if full {
                self.note = Some(Verdict::Full.words().into());
            } else {
                (self.page, self.part) = (Page::Look, 0);
            }
        }
        more.left(GAP);
        if kit::button_with(ui, more, Plate::Quiet, !name.is_empty(), "Delete", None) {
            self.doomed = Some(self.chosen);
        }
        if kit::button_with(ui, play, Plate::Main, !name.is_empty(), &format!("Play {name}"), None) {
            session.enter(self.chosen);
        }
    }

    fn look_page(&mut self, ui: &mut Ui, open: Rect, leads: bool) -> bool {
        let Some(offer) = self.offer.clone() else { return false };
        let Some(kind) = offer.kinds.get(self.draft.kind) else { return false };
        self.part = self.part.min(kind.parts.len().saturating_sub(1));
        let Some((part, choices)) = kind.parts.get(self.part) else { return false };
        let (tall, roomy) = (upright(open), open.size().min_element() > 500.0);

        // The tabs, the choices and the buttons stand together: at the right, or below on a screen that is
        // held upright.
        let count = kind.parts.len() as f32;
        let tab = Vec2::new(if roomy { 150.0 } else { 120.0 }, (open.size().y / count).min(if roomy { 64.0 } else { 46.0 }));
        let most = if roomy { 440.0 } else { 312.0 };
        let wide = if tall { (open.size().x - tab.x).min(most) } else { (open.size().x - tab.x - 68.0 - 176.0).clamp(230.0, most) };
        let (block, stage) = split(open, Vec2::new(tab.x + wide, tab.y * count));
        let (mut tabs, mut side) = (block, block);
        let mut panel = side.right(wide);
        tabs.max.x = panel.min.x + 4.0;

        // At the left edge, out of the way of the figure: the way back and the four kinds.
        let mut left = Rect { max: Vec2::new(stage.min.x + 64.0, stage.max.y), ..stage };
        let mut middle = Rect { min: Vec2::new(left.max.x, stage.min.y), ..stage };
        let mut other_world = false;
        if !self.rows.is_empty() || self.abroad {
            if back(ui, left.top(ROW)) {
                self.back();
            }
            left.top(4.0);
        }
        if self.rows.is_empty() && leads && !self.abroad {
            // There is nobody to go back to, but perhaps the PC's world or an earlier one.
            let place = Rect::around(Vec2::new(middle.center().x, middle.min.y + 19.0), Vec2::new(116.0, 38.0));
            other_world = kit::button(ui, place, Plate::Quiet, "Your world");
            middle.min.y = place.max.y;
        }
        if roomy && !tall {
            // Level with the tabs.
            left.min.y = left.min.y.max(block.min.y);
        }
        let one = (left.size().y / self.kinds.len().max(1) as f32).min(if roomy { 104.0 } else { 84.0 });
        let time = self.time;
        for (i, look) in self.kinds.iter().enumerate() {
            let mut cell = left.top(one);
            let label = cell.bottom(16.0);
            let disc = Disc { center: cell.center(), radius: (cell.size().min_element() * 0.5 - 1.0).min(if roomy { 41.0 } else { 31.0 }) };
            let name = kind_name(look);
            let picture = self.faces.get(look, false);
            if kit::medal(ui, disc, i == self.draft.kind, name, |ui, disc| kit::face(ui, disc, picture.as_ref(), time))
                && i != self.draft.kind
            {
                self.draft = offer.start(i);
            }
            let color = if i == self.draft.kind { GOLD } else { WHITE };
            let wide = ui.hud.width(Face::Title, 13.0, name) + 12.0;
            ui.hud.rounded(Rect::around(label.center(), Vec2::new(wide, 17.0)), 8.5, [0.03, 0.09, 0.18, 0.62]);
            ui.line(Rect::around(label.center(), Vec2::new(wide, 16.0)), Face::Title, 13.0, color, name, 0.5);
        }
        let grew = self.draft.kind != offer.kinds.iter().position(|one| std::ptr::eq(one, kind)).unwrap_or(0);
        self.stage(ui, middle);
        if grew {
            // Its parts are others; they are drawn in the next frame.
            return other_world;
        }

        for (i, (part, choices)) in kind.parts.iter().enumerate() {
            let place = tabs.top(tab.y).shrink(1.0);
            let picked = self.draft.picks.get(i).and_then(|pick| choices.get(*pick));
            let color = picked.and_then(|choice| self.color(*part, choice)).unwrap_or(WHITE);
            if kit::tab(ui, place, i == self.part, part_name(*part), |ui, place| tab_picture(ui, place, *part, color)) {
                self.part = i;
            }
        }
        // Few choices are shown large. The panel is as high as they need.
        let mut main = panel.bottom(if roomy { 62.0 } else { 52.0 });
        panel.bottom(2.0);
        let inside = panel.size().x - 20.0;
        let across = match choices.len() {
            0..=3 => 3.0,
            4..=8 => 4.0,
            9..=12 if roomy => 4.0,
            _ => 5.0,
        };
        let cell = (inside / across).floor();
        let rows = choices.len().div_ceil(across as usize) as f32;
        let mut frame = panel;
        let mut frame = frame.top(10.0 + 24.0 + rows * cell + 16.0);
        kit::panel(ui, frame);
        frame.top(8.0);
        let mut title = frame.top(24.0).shrink(0.0);
        title.left(14.0);
        title.right(14.0);
        ui.line(title, Face::Title, 18.0, GOLD, part_name(*part), 0.0);
        let picked = self.draft.picks.get(self.part).copied().unwrap_or(0);
        if let Some(choice) = choices.get(picked) {
            let from = ui.hud.width(Face::Title, 18.0, part_name(*part)) + 12.0;
            title.left(from);
            ui.line(title, Face::Title, 15.0, WHITE, &choice.name, 1.0);
        }
        frame.bottom(14.0);
        let grid = Rect { min: frame.min + Vec2::new(10.0, 0.0), max: Vec2::new(frame.max.x, frame.max.y + 2.0) };
        let mut pick = None;
        // The kit's list keeps 8 points for its bar.
        ui.grid(part_name(*part), grid, choices.len(), Vec2::splat(cell), |ui, i, place| {
            let disc = Disc { center: place.center(), radius: (cell * 0.5 - 3.0).min(62.0) };
            if self.choice(ui, disc, &offer, i, i == picked) {
                pick = Some(i);
            }
        });
        if let (Some(i), Some(at)) = (pick, self.draft.picks.get_mut(self.part)) {
            *at = i;
        }
        if self.surprise(ui, main.left((main.size().x * 0.5).max(142.0))) {
            offer.shuffle(&mut self.draft, || random(&mut self.seed));
        }
        main.left(4.0);
        if kit::button(ui, main, Plate::Main, "Next") {
            self.page = Page::Name;
        }
        other_world
    }

    /// The colour that a choice is, or that it gives to the pictures of its part.
    fn color(&self, part: Part, choice: &Choice) -> Option<Color> {
        match part {
            Part::Skin => usize::try_from(choice.tint - 1).ok().and_then(|at| SKINS.get(at)).map(|&[r, g, b]| [r, g, b, 1.0]),
            Part::HairColor | Part::Eyes => self.tints.get(&choice.tint).copied(),
            _ => None,
        }
    }

    /// One of the choices of the open tab. What the icons of the client do not tell apart, such as the faces,
    /// is shown on the player's own head.
    fn choice(&mut self, ui: &mut Ui, disc: Disc, offer: &Offer, i: usize, chosen: bool) -> bool {
        let Some((part, choices)) = offer.kinds.get(self.draft.kind).and_then(|kind| kind.parts.get(self.part)) else { return false };
        let Some(choice) = choices.get(i) else { return false };
        if let Some(color) = self.color(*part, choice) {
            return kit::medal(ui, disc, chosen, &choice.name, |ui, disc| kit::drop(ui, disc, color));
        }
        let icon = match part {
            // The pictures of clothes are white, with a part that takes the colour.
            Part::Clothes => Icon::item(choice.icon, choice.tint, 0),
            Part::Wings => Icon::Image(choice.icon),
            _ => {
                let mut draft = self.draft.clone();
                if let Some(pick) = draft.picks.get_mut(self.part) {
                    *pick = i;
                }
                let picture = offer.figure(&draft).and_then(|look| self.faces.get(&look, matches!(part, Part::Face | Part::Paint | Part::Beard)));
                let time = self.time;
                return kit::medal(ui, disc, chosen, &choice.name, |ui, disc| kit::face(ui, disc, picture.as_ref(), time));
            }
        };
        kit::medal(ui, disc, chosen, &choice.name, |ui, disc| {
            ui.icon(Rect::around(disc.center, Vec2::splat(disc.radius * 1.56)), &icon);
        })
    }

    fn name_page(&mut self, ui: &mut Ui, open: Rect, session: &mut Session) {
        let Some(offer) = self.offer.clone() else { return };
        /// Beside the keyboard of the smallest phone everything is a little closer, see `tight`.
        const HIGH: f32 = 214.0;
        const LEAST: f32 = 158.0;
        let mut open = open;
        if self.writing {
            // The keyboard's own edge is margin enough, and so is the top of the screen.
            open.min.y -= 6.0;
        }
        let tight = 1.0 - ((open.size().y - LEAST) / (HIGH - LEAST)).clamp(0.0, 1.0);
        let mix = |wide: f32, close: f32| wide + (close - wide) * tight;
        // A narrow window has the figure above, so the panel may have its whole width.
        let share = if upright(open) { 1.0 } else { 0.62 };
        let (panel, stage) = split(open, Vec2::new((open.size().x * share).min(430.0), mix(HIGH, LEAST)));
        self.stage(ui, stage);
        if back(ui, Rect::new(stage.min, Vec2::splat(ROW))) {
            self.page = Page::Look;
        }
        kit::panel(ui, panel);
        let mut body = panel.shrink(mix(14.0, 8.0));
        body.min.x = panel.min.x + 14.0;
        body.max.x = panel.max.x - 14.0;
        ui.line(body.top(mix(28.0, 22.0)), Face::Title, mix(23.0, 19.0), GOLD, "What is your name?", 0.5);
        body.top(mix(8.0, 3.0));
        let before = self.name();
        let mut fields = body.top(mix(46.0, 40.0));
        let half = (fields.size().x - GAP) * 0.5;
        const EM: f32 = 16.0;
        let (first, last) = ("creator.first", "creator.last");
        // Return goes on with the other half of the name, and then away.
        let go_on = ui.entry(first, fields.left(half), &mut self.first, "First name", LETTERS, (Entry::Name, EM));
        fields.left(GAP);
        ui.entry(last, fields, &mut self.last, "Last name", LETTERS, (Entry::LastName, EM));
        if go_on {
            ui.ask_with(last, &self.last);
        }
        body.top(mix(6.0, 3.0));
        let mut buttons = body.bottom(mix(50.0, 44.0));
        body.bottom(mix(6.0, 3.0));
        if self.surprise(ui, buttons.left((buttons.size().x - GAP) * 0.48)) {
            (self.first, self.last) = offer.name(self.draft.kind, || random(&mut self.seed));
        }
        buttons.left(GAP);
        let now = self.name();
        if before != now {
            (self.since_written, self.verdict) = (0.0, None);
        }
        let verdict = self.verdict.filter(|_| self.asked.as_ref() == Some(&now));
        // Another server is asked by "Enter the world"; until then only the letters are looked at.
        let ready = if self.abroad { valid_name(&now.0, &now.1) && !now.1.is_empty() } else { verdict == Some(Verdict::Good) };
        const CALM: Color = [1.0, 1.0, 1.0, 0.85];
        let (color, words) = match verdict {
            Some(Verdict::Good) => ([0.72, 1.0, 0.45, 1.0], format!("{} {} is free. It suits you!", now.0, now.1)),
            Some(bad) => ([1.0, 0.84, 0.45, 1.0], bad.words().into()),
            None if now.0.is_empty() && now.1.is_empty() => (CALM, "Make one up. Do not use your real name.".into()),
            None if now.1.is_empty() => (CALM, "And a last name?".into()),
            None if now.0.is_empty() => (CALM, "And a first name?".into()),
            None if self.abroad && ready => (CALM, "Everybody there sees this name. Do not use your real one.".into()),
            None if self.abroad => ([1.0, 0.84, 0.45, 1.0], Verdict::Letters.words().into()),
            None => (CALM, "Let me see...".into()),
        };
        let mut line = body;
        let good = verdict == Some(Verdict::Good);
        let wide = ui.hud.width(Face::Body, 13.5, &words) + if good { 24.0 } else { 0.0 };
        if wide > line.size().x * 1.3 && line.size().y > 34.0 {
            ui.paragraph(line, color, &words);
        } else {
            line.left(((line.size().x - wide) * 0.5).max(0.0));
            if good {
                ui.icon(line.left(20.0), &Icon::file("ui_dialog_greencheck.dds"));
                line.left(4.0);
            }
            ui.line(line, Face::Body, 13.5, color, &words, 0.0);
        }
        if kit::button_with(ui, buttons, Plate::Main, ready, "Enter the world", None)
            && let Some(new) = offer.creation(&self.draft, &now.0, &now.1)
        {
            self.busy = Some("Making your character...");
            session.create(new);
        }
    }
}

/// The pixies' standing clip hovers this high; their wings reach over their heads.
fn lift(look: &Actor) -> f32 {
    /// (R) Measured on the clip.
    const HOVER: f32 = 0.72;
    if [2, 61].contains(&look.model) { HOVER } else { 0.0 }
}

fn kind_name(look: &Actor) -> &'static str {
    match (lift(look) > 0.0, [60, 61].contains(&look.model)) {
        (false, true) => "Human girl",
        (false, false) => "Human boy",
        (true, true) => "Pixie girl",
        (true, false) => "Pixie boy",
    }
}

/// Whether the figure stands above the panel. (R) No window that lies is narrower.
fn upright(open: Rect) -> bool {
    open.size().y > open.size().x || open.size().x < 420.0
}

/// A panel of this size at the right, or below where the screen stands upright, and the rest.
fn split(open: Rect, size: Vec2) -> (Rect, Rect) {
    let size = size.min(open.size());
    let mut rest = open;
    if upright(open) {
        let below = rest.bottom(size.y);
        rest.bottom(GAP);
        return (Rect::around(below.center(), size), rest);
    }
    let beside = rest.right(size.x);
    rest.right(GAP);
    (Rect::around(beside.center(), size), rest)
}

/// The round way back.
fn back(ui: &mut Ui, place: Rect) -> bool {
    let disc = Disc { center: place.center(), radius: 21.0 };
    ui.touch(Rect::around(disc.center, Vec2::splat(ROW)), "Back", |ui, down| {
        ui.hud.disc(Disc { center: disc.center + Vec2::new(0.0, 1.5), radius: 22.0 }, [0.10, 0.06, 0.02, 0.6], 0.0);
        ui.hud.disc(disc, if down { [0.80, 0.68, 0.50, 1.0] } else { [0.96, 0.87, 0.72, 1.0] }, 0.0);
        ui.hud.disc(disc, [0.45, 0.30, 0.15, 1.0], 2.0);
        ui.icon(Rect::around(disc.center - Vec2::new(1.0, 0.0), Vec2::splat(28.0)), &Icon::file("ui_dialog_backup.dds"));
    })
}

/// A question or a message as high as its words. Gives the button that was pressed.
fn notice(ui: &mut Ui, room: Rect, title: &str, words: &str, buttons: &[(&str, Plate)]) -> Option<usize> {
    let wide = room.size().x.min(380.0);
    let high = ui.measure(wide - 32.0, words);
    let place = Rect::around(room.center(), Vec2::new(wide, 14.0 + 30.0 + high + 16.0 + 50.0 + 14.0));
    kit::panel(ui, place);
    let mut body = Rect { min: place.min + Vec2::new(16.0, 14.0), max: place.max - Vec2::new(16.0, 14.0) };
    ui.line(body.top(26.0), Face::Title, 21.0, GOLD, title, 0.5);
    body.top(4.0);
    let mut row = body.bottom(50.0);
    ui.paragraph(body, WHITE, words);
    let one = (row.size().x - GAP * (buttons.len() - 1) as f32) / buttons.len() as f32;
    let mut pressed = None;
    for (i, (label, look)) in buttons.iter().enumerate() {
        if kit::button(ui, row.left(one), *look, label) {
            pressed = Some(i);
        }
        row.left(GAP);
    }
    pressed
}

/// The client's own picture of a part; the grey ones in the colour that is chosen.
fn tab_picture(ui: &mut Ui, place: Rect, part: Part, color: Color) {
    let icon = match part {
        Part::Face => Icon::Image(31553),
        Part::Skin => Icon::Set(6562),
        Part::Hair => Icon::Set(6541),
        Part::HairColor => Icon::Set(6526),
        Part::Eyes => Icon::Set(6495),
        Part::Beard => Icon::Set(6520),
        Part::Wings => Icon::Image(31736),
        Part::Paint => Icon::Image(31571),
        Part::Clothes => Icon::Set(3302),
    };
    ui.tinted(place, &icon, color);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_phone_s_curly_marks_become_those_of_a_name() {
        assert_eq!(super::tidy_name(" O\u{2019}Brien\u{2013}Bee "), "O'Brien-Bee");
    }
}
