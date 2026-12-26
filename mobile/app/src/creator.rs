//! Before the world: who plays. A new player makes their character with a live figure and gives it a
//! name; who has some chooses one, makes another or deletes one. The original's screens are
//! `characterSelectV2`, `CharacterCreate` and `CharacterNameScreen`; the choices are its own tables, as
//! far as the server takes them (`freerealms_net::Offer`).
//!
//! It is no `Feature`: those live in a world. `app.rs` shows it while the session is
//! `State::Choosing`: [`Lobby::update`], then [`Lobby::screen`], then [`Lobby::camera`] and
//! [`Lobby::backdrop`] with the player's own body at the origin.
use crate::{
    actor::{STAND, turn_between},
    backup,
    cast::Cast,
    fonts::Face,
    hud::{Color, GOLD, Rect, WHITE},
    icons::Icon,
    input::Disc,
    library::Library,
    scene::{Camera, Environment},
    session::{Answer, NO_SPACE, Session, State},
    sky,
    stage::Paint,
    ui::{FAINT, GAP, ROW, Ui},
};
use fr_assets::xml;
use freerealms_net::{Actor, CharacterRow, Draft, MAX_CHARACTERS, Offer, Part, Verdict};
use glam::{Vec2, Vec3};
use std::{collections::HashMap, f32::consts::FRAC_PI_2, f32::consts::PI, sync::Arc};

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
    Back,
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
    /// What the server is doing for the player now.
    busy: Option<&'static str>,
    note: Option<String>,

    /// What the figure wears.
    worn: Option<Actor>,
    yaw: f32,
    /// Seconds until the figure turns by itself again.
    held: f32,
    finger: Option<Vec2>,
    time: f32,
    height: f32,
    /// The middle and the size of the part that the camera shows, in metres.
    shown: Option<(f32, f32)>,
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
            busy: None,
            note: None,
            worn: None,
            yaw: FRONT,
            held: 0.0,
            finger: None,
            time: 0.0,
            height: 1.8,
            shown: None,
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
pub fn tidy_name(name: &str) -> String {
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
    pub fn update(&mut self, session: &mut Session, cast: &mut Cast, dt: f32) -> bool {
        let open = *session.state() == State::Choosing;
        if open && !std::mem::replace(&mut self.open, open) {
            // The body of whoever played last is still there.
            let seed = self.seed;
            let (light, tints) = (self.light.take(), std::mem::take(&mut self.tints));
            *self = Self { open, seed, light, tints, ..Self::default() };
            self.prepare(&cast.library);
        }
        self.open = open;
        if !open {
            return false;
        }
        while let Some(answer) = session.answer() {
            self.hear(session, answer);
        }
        self.time += dt;
        self.since_written += dt;
        let name = (self.first.clone(), self.last.clone());
        if self.page == Page::Name
            && self.since_written > PAUSE_S
            && self.asked.as_ref() != Some(&name)
            && !(name.0.is_empty() && name.1.is_empty())
        {
            session.check(&name.0, &name.1);
            self.asked = Some(name);
        }
        self.figure(cast, dt);
        self.open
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
                self.note = Some(why.words().into());
            }
            Answer::Trouble(why) => {
                // The same name may be asked about again.
                (self.busy, self.asked) = (None, None);
                self.since_written = -5.0;
                log::warn!("creator: {why}");
                self.note = Some(if backup::is_full(&why) {
                    format!("{NO_SPACE} Make some room, then try again.")
                } else {
                    "Your world did not answer. Please try again.".into()
                });
            }
        }
    }

    fn focus(&self) -> Focus {
        if self.page != Page::Look {
            return Focus::All;
        }
        match self.parts().and_then(|parts| parts.get(self.part)) {
            None | Some((Part::Skin | Part::Clothes, _)) => Focus::All,
            Some((Part::Wings, _)) => Focus::Back,
            _ => Focus::Head,
        }
    }

    fn parts(&self) -> Option<&Vec<(Part, Vec<freerealms_net::Choice>)>> {
        Some(&self.offer.as_ref()?.kinds.get(self.draft.kind)?.parts)
    }

    /// Dress, turn and move the figure.
    fn figure(&mut self, cast: &mut Cast, dt: f32) {
        /// (R) How fast it turns and the camera moves.
        const TURN: f32 = 0.45;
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
        }
        let ease = 1.0 - (-EASE * dt).exp();
        let focus = self.focus();
        self.held -= dt;
        if self.finger.is_none() && self.held < 0.0 {
            let sway = (self.time * 0.9).sin() * 0.45;
            match focus {
                Focus::All => self.yaw += TURN * dt,
                Focus::Head => self.yaw += turn_between(self.yaw, FRONT + sway) * ease,
                Focus::Back => self.yaw += turn_between(self.yaw, FRONT + PI + sway) * ease,
            }
        }
        // (R) The pixies' standing clip hovers this high; their wings reach over their heads.
        let pixie = self.worn.as_ref().is_some_and(|worn| [2, 61].contains(&worn.model));
        let lift = if pixie { 0.72 } else { 0.0 };
        let to = match focus {
            Focus::Head => (lift + self.height * 0.86, self.height * 0.5),
            _ => ((lift + self.height) * 0.5, (lift + self.height) * 1.25),
        };
        let from = self.shown.unwrap_or(to);
        self.shown = Some((from.0 + (to.0 - from.0) * ease, from.1 + (to.1 - from.1) * ease));

        self.paint = Paint::default();
        let floor = |down: f32| Vec3::new(0.0, -down, 0.0);
        // A meadow that gets paler towards the sky.
        for (i, far) in (0u8..).zip([90.0, 40.0, 22.0, 13.0, 8.0, 5.0]) {
            let near = f32::from(i) / 5.0;
            let mix = |pale: f32, deep: f32| pale + (deep - pale) * near;
            self.paint.ring(floor(0.09 - 0.01 * f32::from(i)), far, far, [mix(0.62, 0.30), mix(0.74, 0.52), mix(0.62, 0.26), 1.0]);
        }
        self.paint.ring(floor(0.02), 1.15, 1.15, [0.93, 0.88, 0.72, 1.0]);
        self.paint.ring(floor(0.01), 1.15, 0.10, [0.78, 0.62, 0.30, 1.0]);
    }

    /// The way the figure faces; it stands at the origin.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn backdrop(&self) -> (Option<&Environment>, &Paint) {
        (self.light.as_ref(), &self.paint)
    }

    /// The figure stands in the middle of its part of the screen.
    pub fn camera(&self) -> Camera {
        const FOV: f32 = 0.42;
        let (middle, span) = self.shown.unwrap_or((0.9, 2.4));
        let (screen, figure) = self.room;
        // So many metres of the screen's height are shown at the figure.
        let metres = span * screen.y / figure.size().y.max(1.0);
        let away = (figure.center() - screen * 0.5) / screen.y.max(1.0) * metres;
        let eye = Vec3::new(-away.x, middle + away.y, metres * 0.5 / (FOV * 0.5).tan());
        Camera { eye, forward: Vec3::NEG_Z, fov_y: FOV }
    }

    /// The panel beside the figure, and what the player does with it. `leads`: the shell has a screen for
    /// other worlds. True when the player wants that one.
    pub fn screen(&mut self, ui: &mut Ui, session: &mut Session, leads: bool) -> bool {
        let safe = ui.safe();
        let wide = (safe.size().x * 0.56).clamp(300.0, 560.0);
        let mut room = safe;
        let panel = room.right(wide);
        room.right(GAP);
        self.room = (ui.screen.size, room);
        if let Some(drag) = ui.drag(room) {
            let last = self.finger.unwrap_or(drag.from);
            self.yaw -= (drag.at.x - last.x) * 0.012;
            self.finger = (!drag.dropped).then_some(drag.at);
            self.held = 4.0;
        } else {
            self.finger = None;
        }
        ui.panel(panel);
        let mut body = panel.shrink(12.0);
        if self.offer.is_none() {
            ui.line(body, Face::Body, 16.0, WHITE, "One moment...", 0.5);
            return false;
        }
        if let Some(busy) = self.busy {
            ui.line(body, Face::Body, 16.0, WHITE, busy, 0.5);
            return false;
        }
        if let Some(note) = self.note.clone() {
            let button = body.bottom(ROW);
            ui.line(body.top(28.0), Face::Title, 20.0, GOLD, "That did not work", 0.0);
            body.top(GAP);
            ui.paragraph(body, WHITE, &note);
            if ui.button(button, "OK") {
                self.note = None;
            }
            return false;
        }
        match self.page {
            Page::List => self.list_page(ui, body, session),
            Page::Look => return self.look_page(ui, body, leads),
            Page::Name => self.name_page(ui, body, session),
        }
        false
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
            _ => return false,
        };
        true
    }

    fn list_page(&mut self, ui: &mut Ui, mut body: Rect, session: &mut Session) {
        let name = self.rows.iter().find(|row| row.guid == self.chosen).map_or("", |row| &row.name).to_owned();
        if let Some(guid) = self.doomed {
            ui.line(body.top(28.0), Face::Title, 20.0, GOLD, "Delete this character?", 0.0);
            body.top(GAP);
            let mut buttons = body.bottom(ROW);
            let warning = format!(
                "{name} will be gone for ever, with everything they own: clothes, coins, pets, houses and levels. \
                 Nobody can bring them back."
            );
            ui.paragraph(body, WHITE, &warning);
            let half = (buttons.size().x - GAP) * 0.5;
            if ui.button(buttons.left(half), &format!("Keep {name}")) {
                self.doomed = None;
            }
            buttons.left(GAP);
            if ui.button(buttons, "Delete for ever") {
                self.doomed = None;
                self.busy = Some("Saying goodbye...");
                session.delete(guid);
            }
            return;
        }
        ui.line(body.top(28.0), Face::Title, 22.0, GOLD, "Who do you want to play?", 0.0);
        body.top(GAP);
        let play = body.bottom(ROW);
        body.bottom(GAP);
        let mut more = body.bottom(ROW);
        body.bottom(GAP);
        let mut chosen = None;
        let at = self.rows.iter().position(|row| row.guid == self.chosen).unwrap_or(0);
        ui.open_at("characters", body, at, ROW + 4.0);
        ui.list("characters", body, self.rows.len(), ROW + 4.0, |ui, i, row| {
            let one = &self.rows[i];
            let mark = if one.guid == self.chosen { "chosen" } else { "" };
            if ui.item(row, None, &one.name, mark) {
                chosen = Some(one.guid);
            }
        });
        self.chosen = chosen.unwrap_or(self.chosen);
        let half = (more.size().x - GAP) * 0.5;
        let full = self.rows.len() >= MAX_CHARACTERS as usize;
        if ui.button(more.left(half), "New character") {
            if full {
                self.note = Some(Verdict::Full.words().into());
            } else {
                (self.page, self.part) = (Page::Look, 0);
            }
        }
        more.left(GAP);
        if ui.button_if(!name.is_empty(), more, "Delete") {
            self.doomed = Some(self.chosen);
        }
        if ui.button_if(!name.is_empty(), play, &format!("Play {name}")) {
            session.enter(self.chosen);
        }
    }

    fn look_page(&mut self, ui: &mut Ui, mut body: Rect, leads: bool) -> bool {
        let Some(offer) = self.offer.clone() else { return false };
        let mut kind = self.draft.kind;
        let kinds = offer.kinds.iter().map(|kind| match (kind.look.pixie(), kind.look.female()) {
            (false, true) => "Human girl",
            (false, false) => "Human boy",
            (true, true) => "Pixie girl",
            (true, false) => "Pixie boy",
        });
        ui.tabs(body.top(ROW), &kinds.collect::<Vec<_>>(), &mut kind);
        if kind != self.draft.kind {
            self.draft = offer.start(kind);
            self.held = -1.0;
        }
        body.top(GAP);
        let mut buttons = body.bottom(ROW);
        body.bottom(GAP);
        let parts = &offer.kinds[self.draft.kind].parts;
        self.part = self.part.min(parts.len().saturating_sub(1));

        // Two and two, so that a phone shows all of them at once.
        let column = body.left(174.0);
        body.left(GAP);
        let high = (column.size().y / parts.len().div_ceil(2) as f32 - 0.01).clamp(ROW + 4.0, 64.0);
        ui.grid("parts", column, parts.len(), Vec2::new(82.0, high), |ui, i, cell| {
            let mut row = cell;
            row.bottom(4.0);
            let name = part_name(parts[i].0);
            // Each is a tab of its own.
            let mut on = usize::from(i != self.part);
            ui.tabs(row, &[name], &mut on);
            if on == 0 && i != self.part {
                self.part = i;
                self.held = -1.0;
            }
        });
        if let (Some((part, choices)), Some(&picked)) = (parts.get(self.part), self.draft.picks.get(self.part)) {
            let name = choices.get(picked).map_or("", |choice| &choice.name);
            ui.line(body.top(20.0), Face::Bold, 14.0, GOLD, name, 0.0);
            body.top(4.0);
            let across = ((body.size().x - 8.0) / 72.0).floor().max(1.0);
            let side = (body.size().x - 8.0) / across;
            ui.grid(part_name(*part), body, choices.len(), Vec2::splat(side - 0.01), |ui, i, cell| {
                let choice = &choices[i];
                let place = cell.shrink(3.0);
                let color = match part {
                    Part::Skin => usize::try_from(choice.tint - 1).ok().and_then(|at| SKINS.get(at)).map(|&[r, g, b]| [r, g, b, 1.0]),
                    Part::HairColor | Part::Eyes => self.tints.get(&choice.tint).copied(),
                    _ => None,
                };
                // These are single pictures, the others sets of sizes.
                let single = matches!(part, Part::Face | Part::Paint | Part::Wings) || (*part == Part::Beard && choice.tint < 0);
                let icon = if single { Icon::Image(choice.icon) } else { Icon::Set(choice.icon) };
                if ui.tile(place, color.is_none().then_some(&icon), 0, i == picked, &choice.name) {
                    self.draft.picks[self.part] = i;
                }
                if let Some(color) = color {
                    ui.hud.rounded(place.shrink(8.0), 8.0, color);
                } else if let Some(color) = self.tints.get(&choice.tint).filter(|_| *part == Part::Clothes) {
                    // The pictures of clothes are white.
                    let center = place.max - Vec2::splat(16.0);
                    ui.hud.disc(Disc { center, radius: 9.0 }, *color, 0.0);
                    ui.hud.disc(Disc { center, radius: 9.0 }, WHITE, 1.5);
                }
            });
        }

        let third = (buttons.size().x - 2.0 * GAP) / 3.0;
        let mut other_world = false;
        if !self.rows.is_empty() {
            if ui.button(buttons.left(third), "Back") {
                self.page = Page::List;
            }
            buttons.left(GAP);
        } else if leads {
            // There is nobody to go back to, but perhaps the PC's world or an earlier one.
            other_world = ui.button(buttons.left(third), "Your world");
            buttons.left(GAP);
        }
        if ui.button(buttons.left(third), "Surprise me") {
            offer.shuffle(&mut self.draft, || random(&mut self.seed));
        }
        buttons.left(GAP);
        let next = if buttons.size().x < 130.0 { "Next" } else { "Next: the name" };
        if ui.button(buttons, next) {
            self.page = Page::Name;
        }
        other_world
    }

    fn name_page(&mut self, ui: &mut Ui, mut body: Rect, session: &mut Session) {
        let Some(offer) = self.offer.clone() else { return };
        ui.line(body.top(28.0), Face::Title, 22.0, GOLD, "What is your name?", 0.0);
        body.top(GAP);
        let before = (self.first.clone(), self.last.clone());
        // Side by side at the top: a phone's keyboard covers the lower half.
        let mut fields = body.top(ROW);
        let half = (fields.size().x - GAP) * 0.5;
        ui.field("creator.first", fields.left(half), &mut self.first, "First name", LETTERS);
        fields.left(GAP);
        ui.field("creator.last", fields, &mut self.last, "Last name", LETTERS);
        body.top(GAP);
        if ui.button(body.top(ROW), "Surprise me") {
            (self.first, self.last) = offer.name(self.draft.kind, || random(&mut self.seed));
            ui.rewrite("creator.first", &self.first);
            ui.rewrite("creator.last", &self.last);
        }
        if before != (self.first.clone(), self.last.clone()) {
            for name in [&mut self.first, &mut self.last] {
                *name = tidy_name(name);
            }
            (self.since_written, self.verdict) = (0.0, None);
        }
        body.top(GAP);
        let mut buttons = body.bottom(ROW);
        let now = (self.first.clone(), self.last.clone());
        let verdict = self.verdict.filter(|_| self.asked.as_ref() == Some(&now));
        let (color, words) = match verdict {
            Some(Verdict::Good) => ([0.55, 1.0, 0.55, 1.0], format!("{} {}: {}", now.0, now.1, Verdict::Good.words())),
            Some(bad) => ([1.0, 0.75, 0.45, 1.0], bad.words().into()),
            None if now.0.is_empty() && now.1.is_empty() => {
                (FAINT, "A first and a last name, or let us surprise you. Do not use your real name.".into())
            }
            None => (FAINT, "Checking the name...".into()),
        };
        ui.paragraph(body, color, &words);
        let third = (buttons.size().x - GAP) / 3.0;
        if ui.button(buttons.left(third), "Back") {
            self.page = Page::Look;
        }
        buttons.left(GAP);
        if ui.button_if(verdict == Some(Verdict::Good), buttons, "Enter the world")
            && let Some(new) = offer.creation(&self.draft, &now.0, &now.1)
        {
            self.busy = Some("Making your character...");
            session.create(new);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_phone_s_curly_marks_become_those_of_a_name() {
        assert_eq!(super::tidy_name(" O\u{2019}Brien\u{2013}Bee "), "O'Brien-Bee");
    }
}
