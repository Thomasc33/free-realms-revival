//! The touch interface kit: windows, buttons, tabs, scrolling lists and grids, pictures, bars and a
//! line to write in. A feature calls these every frame with what it wants to show, and each call
//! both draws and says what the player did with it; there are no widgets to keep.
//!
//! ```ignore
//! let mut body = ui.window("Shop", Vec2::new(560.0, 340.0));
//! ui.tabs(body.top(ROW), &["Buy", "Sell"], &mut self.tab);
//! ui.list("goods", body, self.goods.len(), ROW, |ui, i, row| {
//!     if ui.item(row, &self.goods[i].icon, &self.goods[i].name, "120 coins") { bought = Some(i) }
//! });
//! ```
//! Everything is in points. Nothing here knows the game, so a screen can be replaced by another way
//! of drawing without its feature noticing.
use crate::{
    fonts::Face,
    hud::{Color, GOLD, Hud, Layer, Rect, WHITE},
    icons::{Icon, Icons, Picture},
    input::{Disc, Phase, Screen, Touch},
};
use glam::Vec2;
use std::{collections::HashMap, sync::Arc};

/// The least height of anything to tap.
pub const ROW: f32 = 44.0;
pub const GAP: f32 = 8.0;
pub const TEXT: f32 = 14.0;
const TITLE: f32 = 22.0;
const PANEL: Color = [0.04, 0.08, 0.15, 0.94];
const SUNK: Color = [0.0, 0.0, 0.0, 0.35];
const BUTTON: Color = [0.16, 0.36, 0.62, 0.95];
const PRESSED: Color = [0.10, 0.24, 0.44, 1.0];
const OFF: Color = [0.25, 0.28, 0.33, 0.8];
pub const FAINT: Color = [1.0, 1.0, 1.0, 0.6];
/// (R) The most letters of a paragraph; the client's longest texts have about 2,000.
const PARAGRAPH: usize = 4000;
/// (R) A finger that moves less than this taps.
const SLACK: f32 = 10.0;

#[derive(Clone, Copy)]
struct Contact {
    id: u64,
    start: Vec2,
    at: Vec2,
    /// Movement in this frame.
    by: Vec2,
    /// It has left the place where it came down, so it does not tap.
    moved: bool,
    up: bool,
    /// A button has answered to it.
    used: bool,
    /// The layer of the panel it came down on, see [`Ui::layer`]. What lies under that does not get it.
    layer: u32,
}

/// A finger drawn over a board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    pub from: Vec2,
    pub at: Vec2,
    /// It was lifted here, in this frame.
    pub dropped: bool,
    /// It hardly moved: a tap.
    pub tap: bool,
}

/// Something on the screen that can be pressed, for the test scripts.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub rect: Rect,
}

#[derive(Default)]
struct Scroll {
    offset: f32,
    speed: f32,
    seen: u64,
}

/// What is written into a line, for the system's keyboard: its capitals, its corrections and its return key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    /// Sentences to others.
    #[default]
    Talk,
    /// A part of a name with another one after it, then the last.
    Name,
    LastName,
    /// Somebody's name to look for, a code, an address: nothing is corrected.
    Word,
    Number,
}

/// The line that is being written: where the shell lays its own text and caret.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    /// Where the words stand, in points.
    pub rect: Rect,
    pub em: f32,
    pub entry: Entry,
}

struct Field {
    key: String,
    /// What the keyboard is to show, and what it showed last.
    text: String,
    /// What the keyboard says, and whether the player pressed return.
    news: Option<(String, bool)>,
    /// The keyboard has gone.
    left: bool,
    /// Asked for in the last frame.
    fresh: bool,
}

/// What the kit keeps from one frame to the next.
#[derive(Default)]
pub struct Memory {
    contacts: Vec<Contact>,
    scrolls: HashMap<String, Scroll>,
    field: Option<Field>,
    asking: bool,
    line: Option<Line>,
    /// The one of the frame before.
    was: Option<Line>,
    /// That line, when it stands above the keyboard because its own place is covered: the words and the hint.
    bar: Option<(String, String)>,
    /// So many points at the bottom are under the system's keyboard.
    pub covered: f32,
    /// The shell shows the text and the caret itself.
    pub native: bool,
    /// Whether a button was pressed in this frame: it clicks.
    pub clicked: bool,
    zones: Vec<Rect>,
    frame: u64,
    /// The buttons and the words of the last frame.
    pub labels: Vec<Label>,
    pub words: Vec<String>,
    /// The panels of the last frame, with their layers.
    panels: Vec<(u32, Rect)>,
    /// The places given out at the edges in the last frame.
    slots: Vec<Rect>,
    /// How far down the buttons of the top right corner go: in the last frame, and in this one.
    corner: [f32; 2],
}

impl Memory {
    /// Start a frame with what the fingers did.
    pub fn begin(&mut self, (dropped, touches): (bool, Vec<Touch>)) {
        self.frame += 1;
        self.contacts.retain(|c| !c.up);
        if dropped {
            self.contacts.clear();
        }
        for contact in &mut self.contacts {
            contact.by = Vec2::ZERO;
        }
        for Touch { id, phase, at } in touches {
            if phase == Phase::Down {
                self.contacts.retain(|c| c.id != id || c.up);
                let under = self.panels.iter().filter(|(_, panel)| panel.holds(at)).map(|(layer, _)| *layer);
                let layer = under.max().unwrap_or(0);
                self.contacts.push(Contact { id, start: at, at, by: Vec2::ZERO, moved: false, up: false, used: false, layer });
                // Who touches something else has done writing. A button keeps the keyboard: its screen knows
                // what comes next, and a line that is not drawn any more is closed below.
                if !self.labels.iter().any(|label| label.rect.holds(at)) {
                    self.field = None;
                }
            } else if phase == Phase::Cancel {
                self.contacts.retain(|c| c.id != id || c.up);
            } else if let Some(contact) = self.contacts.iter_mut().find(|c| c.id == id && !c.up) {
                contact.by += at - contact.at;
                contact.at = at;
                contact.moved |= at.distance(contact.start) > SLACK;
                contact.up = phase != Phase::Move;
            }
        }
        // The next line of a form may have been drawn before it was asked for.
        self.was = self.line.take();
        self.field.take_if(|field| !std::mem::take(&mut field.fresh) && self.was.is_none());
        self.bar = None;
        self.clicked = false;
        self.labels.clear();
        self.words.clear();
        let frame = self.frame;
        self.scrolls.retain(|_, scroll| scroll.seen + 2 > frame);
        self.panels.clear();
        self.slots.clear();
        // Under a window nothing stands there. What comes back after it is not to jump.
        let [before, now] = self.corner;
        self.corner = [if now > 0.0 { now } else { before }.max(ROW), 0.0];
    }

    /// The fingers that came down here, on nothing above this layer.
    fn fingers(&mut self, layer: u32, rect: Rect) -> impl Iterator<Item = &mut Contact> {
        self.contacts.iter_mut().filter(move |c| c.layer <= layer && rect.holds(c.start))
    }

    /// Where panels and small things at the edges stand.
    pub fn taken(&self) -> Vec<Rect> {
        self.panels.iter().map(|(_, panel)| *panel).chain(self.slots.iter().copied()).collect()
    }

    #[cfg(test)]
    pub fn touched(&self) -> bool {
        !self.contacts.is_empty()
    }

    pub fn take_zones(&mut self) -> Vec<Rect> {
        std::mem::take(&mut self.zones)
    }

    /// Whether the system's keyboard should come up now.
    pub fn take_asking(&mut self) -> bool {
        !self.between() && std::mem::take(&mut self.asking)
    }

    /// Return goes on in another line of the form, and that is drawn in the next frame. Until then the old one
    /// stays as it is, or the shell would end the writing.
    fn between(&self) -> bool {
        self.line.is_none() && self.was.is_some() && self.field.as_ref().is_some_and(|field| field.fresh)
    }

    /// The text the system's keyboard starts with.
    pub fn text(&self) -> &str {
        self.field.as_ref().map_or("", |field| &field.text)
    }

    /// The system's keyboard went away without return: what was written stays in the line.
    pub fn leave_line(&mut self, text: &str) {
        if let Some(field) = self.hearing() {
            (field.news, field.left) = (Some((text.into(), false)), true);
        }
    }

    /// Where the player writes now. `None`: the keyboard is to go away.
    pub fn line(&self) -> Option<Line> {
        let line = if self.between() { self.was } else { self.line };
        line.filter(|_| self.field.is_some())
    }

    /// The line has this text now. When something else than the keyboard changed it, that has to show it
    /// too, or it brings the old text back with the next letter.
    fn keep(&mut self, key: &str, text: &str) {
        if let Some(field) = self.field.as_mut().filter(|field| field.key == key && field.text != text) {
            (field.text, field.news, self.asking) = (text.into(), None, true);
        }
    }

    /// The system's keyboard says this. `done`: the player pressed return.
    pub fn write(&mut self, text: &str, done: bool) {
        if let Some(field) = self.hearing() {
            field.news = Some((text.into(), done));
        }
    }

    /// The line, while what the keyboard says is about it. A letter right after return still comes with the
    /// line that was finished, and so does everything until the shell has fetched the new text.
    fn hearing(&mut self) -> Option<&mut Field> {
        let waits = self.asking;
        self.field.as_mut().filter(|field| !waits && !matches!(field.news, Some((_, true))))
    }
}

/// The first letters of a text.
pub fn head(text: &str, letters: usize) -> &str {
    text.char_indices().nth(letters).map_or(text, |(at, _)| &text[..at])
}

/// The largest part of `room` that touches none of the `taken`; `None` when what is left is smaller than
/// `least`.
pub fn clear_room(room: Rect, taken: &[Rect], least: Vec2) -> Option<Rect> {
    let fits = |room: &Rect| room.size().cmpge(least).all();
    let area = |room: &Rect| room.size().x * room.size().y;
    let mut left = vec![room];
    for other in taken {
        let other = other.shrink(-GAP);
        let parts = left.iter().flat_map(|room| {
            if !room.meets(&other) {
                return vec![*room];
            }
            vec![
                Rect { max: Vec2::new(other.min.x, room.max.y), ..*room },
                Rect { min: Vec2::new(other.max.x, room.min.y), ..*room },
                Rect { max: Vec2::new(room.max.x, other.min.y), ..*room },
                Rect { min: Vec2::new(room.min.x, other.max.y), ..*room },
            ]
        });
        let mut parts: Vec<Rect> = parts.filter(|room| fits(room)).collect();
        // One inside another is of no use, and there would be more and more of them.
        parts.sort_by(|a, b| area(b).total_cmp(&area(a)));
        left.clear();
        for part in parts {
            if !left.iter().any(|room| room.overlap(&part) == part) {
                left.push(part);
            }
        }
    }
    left.into_iter().filter(fits).max_by(|a, b| area(a).total_cmp(&area(b)))
}

/// Where small things stand at the edge of the screen without lying on each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// To the left from the top right corner: small buttons.
    TopRight,
    /// Down from the middle of the top: scores, timers, an enemy's health.
    Top,
    /// Down the right side, under the corner: lists such as quest goals.
    Right,
    /// Up from the middle of the bottom: ability bars.
    Bottom,
}

/// What of an edge is given out: along it, and the rows or columns before this one.
#[derive(Default, Clone, Copy)]
struct Used {
    along: f32,
    across: f32,
    thick: f32,
}

pub struct Ui<'a> {
    pub screen: Screen,
    pub hud: Hud,
    icons: Option<&'a Icons>,
    memory: &'a mut Memory,
    dt: f32,
    edges: [Used; 4],
    back: bool,
    /// Which screen is being drawn, counted from below; 0 is what stands under all of them.
    pub layer: u32,
}

impl<'a> Ui<'a> {
    pub fn new(screen: Screen, hud: Hud, icons: Option<&'a Icons>, memory: &'a mut Memory, dt: f32) -> Self {
        Self { screen, hud, icons, memory, dt, edges: Default::default(), back: false, layer: 0 }
    }

    pub fn finish(mut self) -> Layer {
        if let (Some((text, hint)), Some(line)) = (self.memory.bar.take(), self.memory.line) {
            self.hud.clip = None;
            let frame = line.rect.shrink(-GAP);
            self.panel(frame.shrink(-6.0));
            self.inset(frame, true);
            self.words(line.rect, line.em, &text, &hint, true);
        }
        self.hud.layer
    }

    /// The points at the bottom that the system's keyboard covers.
    pub fn covered(&self) -> f32 {
        self.memory.covered
    }

    /// The part of the screen that neither the device nor the system's keyboard covers.
    pub fn open_room(&self) -> Rect {
        let mut safe = self.safe();
        safe.max.y = safe.max.y.min(self.screen.size.y - self.memory.covered - 6.0);
        safe
    }

    /// Whether a window's way back was pressed since the last call.
    pub fn take_back(&mut self) -> bool {
        std::mem::take(&mut self.back)
    }

    /// The part of the screen that nothing covers, with a small margin.
    pub fn safe(&self) -> Rect {
        let [left, top, right, bottom] = self.screen.insets;
        Rect { min: Vec2::new(left, top) + 12.0, max: self.screen.size - Vec2::new(right, bottom) - 12.0 }
    }

    /// The largest part of the screen that is free of `others` and of what stands there already in this
    /// frame, if it is at least this large.
    pub fn free_room(&self, others: &[Rect], least: Vec2) -> Option<Rect> {
        clear_room(self.safe(), &[self.memory.taken(), others.to_vec()].concat(), least)
    }

    /// How much height the right side has under the corner's buttons and the small map.
    pub fn under_corner(&self) -> f32 {
        self.safe().size().y - self.memory.corner[0] - GAP
    }

    /// A phone rather than a tablet or a desktop window.
    pub fn compact(&self) -> bool {
        self.screen.size.min_element() < 500.0
    }

    /// A free place at an edge of the screen. It is always on the screen and at the right side never on
    /// the jump button: buttons that do not fit in the corner go on in a second row, what does not fit at
    /// the right in a second column, and what is too large gets less than it asked for.
    pub fn slot(&mut self, edge: Edge, size: Vec2) -> Rect {
        /// (R) The part of the width that the corner's buttons may take from the middle.
        const CORNER: f32 = 0.34;
        let safe = self.safe();
        let top = safe.min.y + self.memory.corner[0] + GAP;
        let (jump, slack) = (self.screen.jump(), 1.2);
        let (room, corner) = match edge {
            Edge::TopRight => (Vec2::new(safe.size().x * CORNER, safe.size().y), true),
            Edge::Right => (Vec2::new(safe.size().x, jump.center.y - jump.radius * slack - top), false),
            Edge::Top | Edge::Bottom => (safe.size(), false),
        };
        let size = size.min(room.max(Vec2::splat(ROW)));
        let (long, thick, most) = if corner { (size.x, size.y, room.x) } else { (size.y, size.x, room.y) };
        let used = &mut self.edges[edge as usize];
        // In the middle there is no second column; the last ones lie on each other.
        if matches!(edge, Edge::TopRight | Edge::Right) && used.along > 0.0 && used.along + long > most {
            *used = Used { across: used.across + used.thick + GAP, ..Used::default() };
        }
        let Used { along, across, .. } = *used;
        used.along += long + GAP;
        used.thick = used.thick.max(thick);
        let min = match edge {
            Edge::TopRight => Vec2::new(safe.max.x - along - size.x, safe.min.y + across),
            Edge::Top => Vec2::new(safe.center().x - size.x * 0.5, safe.min.y + along),
            Edge::Right => Vec2::new(safe.max.x - across - size.x, top + along),
            Edge::Bottom => Vec2::new(safe.center().x - size.x * 0.5, safe.max.y - along - size.y),
        };
        let place = Rect::new(min.min(safe.max - size).max(safe.min), size);
        if corner {
            self.memory.corner[1] = self.memory.corner[1].max(place.max.y - safe.min.y);
        }
        self.memory.slots.push(place);
        place
    }

    // --- fingers ---

    fn visible(&self, rect: Rect) -> Rect {
        self.hud.clip.map_or(rect, |clip| rect.overlap(&clip))
    }

    /// Keep the fingers that come down here from walking or turning the camera.
    pub fn cover(&mut self, rect: Rect) {
        let rect = self.visible(rect);
        self.memory.zones.push(rect);
    }

    /// Something small that a feature puts here by itself: what is said and the names keep off it.
    pub fn hold(&mut self, rect: Rect) {
        self.memory.slots.push(rect);
    }

    /// Whether a finger tapped here.
    pub fn tapped(&mut self, rect: Rect) -> bool {
        self.cover(rect);
        let rect = self.visible(rect);
        let tap = |c: &&mut Contact| c.up && !c.moved && !c.used && rect.holds(c.at);
        self.memory.fingers(self.layer, rect).find(tap).map(|c| c.used = true).is_some()
    }

    /// Whether a finger is held here: a pedal, a charge.
    pub fn held(&mut self, rect: Rect) -> bool {
        self.cover(rect);
        let rect = self.visible(rect);
        self.memory.fingers(self.layer, rect).any(|c| !c.up)
    }

    /// The finger that came down here, wherever it is now: for boards and things to drag.
    pub fn drag(&mut self, rect: Rect) -> Option<Drag> {
        self.cover(rect);
        let rect = self.visible(rect);
        let contact = self.memory.fingers(self.layer, rect).find(|c| !c.used)?;
        Some(Drag { from: contact.start, at: contact.at, dropped: contact.up, tap: contact.up && !contact.moved })
    }

    /// Where each finger that came down here was in the last frame, and is now: to zoom with two.
    pub fn fingers(&mut self, rect: Rect) -> Vec<(Vec2, Vec2)> {
        let rect = self.visible(rect);
        let held = self.memory.fingers(self.layer, rect).filter(|c| !c.up && !c.used);
        held.map(|c| (c.at - c.by, c.at)).collect()
    }

    fn down(&mut self, rect: Rect) -> bool {
        let rect = self.visible(rect);
        self.memory.fingers(self.layer, rect).any(|c| !c.up && !c.moved)
    }

    /// Note a pressable thing for the scripts.
    fn note(&mut self, rect: Rect, text: &str) {
        let shown = self.visible(rect);
        if shown.size().min_element() > 8.0 {
            self.memory.labels.push(Label { text: text.into(), rect: shown });
        }
    }

    // --- text and pictures ---

    /// One line, from the left and in the middle of the height; cut where the box ends.
    pub fn text(&mut self, rect: Rect, color: Color, text: &str) {
        self.line(rect, Face::Body, TEXT, color, text, 0.0);
    }

    /// One line; `side` 0 is left, 0.5 the middle and 1 right. Too long a line becomes smaller, then is
    /// cut.
    pub fn line(&mut self, rect: Rect, face: Face, em: f32, color: Color, text: &str, side: f32) {
        /// (R) No line on any screen has room for more letters.
        const LONGEST: usize = 400;
        let text = head(text, LONGEST);
        self.memory.words.push(text.into());
        let room = rect.size().x;
        let wide = self.hud.width(face, em, text);
        let em = if wide > room { em * (room / wide).max(0.75) } else { em };
        let wide = self.hud.width(face, em, text);
        let at = Vec2::new(rect.min.x + (room - wide).max(0.0) * side, rect.center().y - em * 0.6);
        if wide <= room + 0.5 {
            return self.hud.write(at, face, em, color, text);
        }
        let mut left = room - self.hud.width(face, em, "...");
        let mut fits = |letter: char| {
            left -= self.hud.width(face, em, letter.encode_utf8(&mut [0; 4]));
            left >= 0.0
        };
        let end = text.char_indices().find(|(_, letter)| !fits(*letter)).map_or(text.len(), |(at, _)| at);
        self.hud.write(at, face, em, color, &format!("{}...", &text[..end]));
    }

    /// Text over several lines from the top of `rect`. Gives the height it took.
    pub fn paragraph(&mut self, rect: Rect, color: Color, text: &str) -> f32 {
        let text = head(text, PARAGRAPH);
        self.memory.words.push(text.into());
        let lines = self.hud.wrap(Face::Body, TEXT, text, rect.size().x);
        for (line, i) in lines.iter().zip(0u16..) {
            let at = rect.min + Vec2::new(0.0, f32::from(i) * TEXT * 1.35);
            self.hud.write(at, Face::Body, TEXT, color, line);
        }
        lines.len() as f32 * TEXT * 1.35
    }

    /// The height a paragraph needs.
    pub fn measure(&self, wide: f32, text: &str) -> f32 {
        self.hud.wrap(Face::Body, TEXT, head(text, PARAGRAPH), wide).len() as f32 * TEXT * 1.35
    }

    /// A picture of the client; nothing until it is loaded.
    pub fn icon(&mut self, rect: Rect, icon: &Icon) {
        if let Some(picture) = self.icons.and_then(|icons| icons.get(icon)) {
            self.hud.picture(rect, &picture, WHITE);
        }
    }

    /// A picture multiplied with a colour, such as a grey one of hair.
    pub fn tinted(&mut self, rect: Rect, icon: &Icon, color: Color) {
        if let Some(picture) = self.picture(icon) {
            self.hud.picture(rect, &picture, color);
        }
    }

    pub fn picture(&self, icon: &Icon) -> Option<Arc<Picture>> {
        self.icons.and_then(|icons| icons.get(icon))
    }

    /// Letters that the scripts can wait for, drawn by somebody else.
    pub fn word(&mut self, text: &str) {
        self.memory.words.push(text.into());
    }

    /// A number in the corner of a picture.
    pub fn count(&mut self, rect: Rect, count: u32) {
        let text = count.to_string();
        let wide = self.hud.width(Face::Bold, 12.0, &text);
        self.hud.write(rect.max - Vec2::new(wide + 4.0, 16.0), Face::Bold, 12.0, WHITE, &text);
    }

    /// A bar filled from the left, with words on it.
    pub fn bar(&mut self, rect: Rect, share: f32, color: Color, text: &str) {
        let share = if share.is_finite() { share.clamp(0.0, 1.0) } else { 0.0 };
        self.hud.rounded(rect, 5.0, [0.0, 0.0, 0.0, 0.55]);
        let mut full = rect.shrink(1.5);
        full.max.x = full.min.x + full.size().x * share;
        if share > 0.0 {
            self.hud.rounded(full, 4.0, color);
        }
        let em = (rect.size().y * 0.8).min(TEXT);
        self.line(rect, Face::Bold, em, WHITE, text, 0.5);
    }

    // --- panels ---

    /// Keep the fingers here from what lies under it, for panels with a look of their own.
    pub fn block(&mut self, rect: Rect) {
        self.cover(rect);
        let shown = self.visible(rect);
        self.memory.panels.push((self.layer, shown));
    }

    /// A box that keeps its fingers from what lies under it.
    pub fn panel(&mut self, rect: Rect) {
        self.block(rect);
        self.hud.rounded(rect, 14.0, [1.0, 1.0, 1.0, 0.18]);
        self.hud.rounded(rect.shrink(1.5), 13.0, PANEL);
    }

    /// The frame of a screen in the middle, as large as asked for or as fits, with a title and a way
    /// back. Gives the room inside.
    pub fn window(&mut self, title: &str, size: Vec2) -> Rect {
        let screen = Rect { min: Vec2::ZERO, max: self.screen.size };
        self.hud.rect(screen, [0.0, 0.0, 0.0, 0.45]);
        let safe = self.safe();
        // On a phone a little more is better than a rim of nothing.
        let size = if self.compact() { size.max(safe.size() * 0.9) } else { size };
        let frame = Rect::around(safe.center(), size.min(safe.size()));
        self.panel(frame);
        let mut body = frame.shrink(12.0);
        let mut head = body.top(ROW);
        body.top(GAP);
        let back = head.left(ROW);
        self.back |= self.press(back, "Back", BUTTON, |ui, rect, color| {
            let disc = Disc { center: rect.center(), radius: 17.0 };
            ui.hud.disc(disc, color, 0.0);
            ui.hud.label(rect.center(), Face::Bold, 18.0, WHITE, "<");
        });
        head.right(ROW);
        self.line(head, Face::Title, TITLE, GOLD, title, 0.5);
        body
    }

    // --- things to press ---

    fn press(&mut self, rect: Rect, label: &str, color: Color, draw: impl FnOnce(&mut Self, Rect, Color)) -> bool {
        self.touch(rect, label, |ui, down| draw(ui, rect, if down { PRESSED } else { color }))
    }

    /// Something to press that draws itself, told whether a finger is on it.
    pub fn touch(&mut self, rect: Rect, label: &str, draw: impl FnOnce(&mut Self, bool)) -> bool {
        self.note(rect, label);
        let down = self.down(rect);
        draw(self, down);
        let pressed = self.tapped(rect);
        self.memory.clicked |= pressed;
        pressed
    }

    pub fn button(&mut self, rect: Rect, label: &str) -> bool {
        self.press(rect, label, BUTTON, |ui, rect, color| {
            ui.hud.rounded(rect, 8.0, color);
            ui.line(rect.shrink(6.0), Face::Bold, TEXT, WHITE, label, 0.5);
        })
    }

    /// A button that may not be pressed now.
    pub fn button_if(&mut self, on: bool, rect: Rect, label: &str) -> bool {
        if on {
            return self.button(rect, label);
        }
        self.hud.rounded(rect, 8.0, OFF);
        self.line(rect.shrink(6.0), Face::Bold, TEXT, FAINT, label, 0.5);
        self.cover(rect);
        false
    }

    /// A picture in a frame to press, for grids of things. `label` is for scripts; it is not drawn.
    pub fn tile(&mut self, rect: Rect, icon: Option<&Icon>, count: u32, chosen: bool, label: &str) -> bool {
        self.press(rect, label, SUNK, |ui, rect, color| {
            if chosen {
                ui.hud.rounded(rect, 8.0, GOLD);
            }
            ui.hud.rounded(rect.shrink(2.0), 7.0, if chosen { PANEL } else { color });
            if let Some(icon) = icon {
                ui.icon(rect.shrink(5.0), icon);
            }
            if count > 1 {
                ui.count(rect, count);
            }
        })
    }

    /// A picture with its name below, pressed as one; the name has `low` points in `size`.
    pub fn named_tile(&mut self, rect: Rect, icon: &Icon, label: &str, low: f32, size: f32) -> bool {
        self.press(rect, label, SUNK, |ui, mut rect, color| {
            let name = rect.bottom(low);
            ui.hud.rounded(rect.shrink(2.0), 7.0, color);
            ui.icon(rect.shrink(5.0), icon);
            ui.line(name, Face::Bold, size, WHITE, label, 0.5);
        })
    }

    /// A row of a list: a picture, words, and something at the right, which has its room first: a name
    /// that is too long beside it is cut.
    pub fn item(&mut self, rect: Rect, icon: Option<&Icon>, label: &str, right: &str) -> bool {
        self.press(rect, label, SUNK, |ui, rect, color| {
            ui.hud.rounded(Rect { max: rect.max - Vec2::new(0.0, 3.0), ..rect }, 6.0, color);
            let mut rest = rect.shrink(4.0);
            if let Some(icon) = icon {
                let side = rest.size().y;
                let place = rest.left(side);
                ui.icon(place, icon);
            }
            rest.left(GAP);
            rest.right(GAP);
            if !right.is_empty() {
                /// (R) What stands at the right leaves the name at least this share.
                const NAME: f32 = 0.4;
                let wide = ui.hud.width(Face::Body, TEXT, right).ceil().min(rest.size().x * (1.0 - NAME));
                let end = rest.right(wide);
                rest.right(2.0 * GAP);
                ui.line(end, Face::Body, TEXT, GOLD, right, 1.0);
            }
            ui.text(rest, WHITE, label);
        })
    }

    /// A round button for the world, such as an ability; `wait` is the share of its cooldown left.
    pub fn round(&mut self, disc: Disc, icon: Option<&Icon>, label: &str, wait: f32) -> bool {
        let rect = Rect::around(disc.center, Vec2::splat(disc.radius * 2.0));
        self.press(rect, label, [0.05, 0.10, 0.18, 0.5], |ui, rect, color| {
            ui.hud.disc(disc, color, 0.0);
            match icon {
                Some(icon) => ui.icon(rect.shrink(disc.radius * 0.25), icon),
                None => ui.line(rect.shrink(6.0), Face::Bold, 13.0, WHITE, label, 0.5),
            }
            if wait > 0.0 {
                ui.hud.disc(Disc { radius: disc.radius * wait.min(1.0), ..disc }, [0.0, 0.0, 0.0, 0.65], 0.0);
            }
            ui.hud.disc(disc, [1.0, 1.0, 1.0, 0.75], 2.0);
        })
    }

    pub fn tabs(&mut self, rect: Rect, names: &[&str], chosen: &mut usize) {
        let wide = rect.size().x / names.len().max(1) as f32;
        let mut rest = rect;
        for (i, name) in names.iter().enumerate() {
            let tab = rest.left(wide);
            let tab = Rect { max: tab.max - Vec2::new(4.0, 0.0), ..tab };
            let color = if i == *chosen { BUTTON } else { SUNK };
            let pressed = self.press(tab, name, color, |ui, rect, color| {
                ui.hud.rounded(rect, 8.0, color);
                ui.line(rect.shrink(2.0), Face::Bold, TEXT, if i == *chosen { GOLD } else { WHITE }, name, 0.5);
            });
            if pressed {
                *chosen = i;
            }
        }
    }

    // --- scrolling ---

    /// `high` points of content seen through `rect`; `draw` gets the place of the content's top.
    pub fn scroll(&mut self, key: &str, rect: Rect, high: f32, draw: impl FnOnce(&mut Self, Rect)) {
        self.cover(rect);
        let clip = self.visible(rect);
        let by: f32 = self.memory.fingers(self.layer, clip).filter(|c| c.moved).map(|c| c.by.y).sum();
        let touched = self.memory.fingers(self.layer, clip).any(|c| !c.up);
        let (dt, frame) = (self.dt, self.memory.frame);
        let scroll = self.memory.scrolls.entry(key.into()).or_default();
        scroll.seen = frame;
        if touched || by != 0.0 {
            scroll.offset -= by;
            if dt > 0.0 {
                scroll.speed += (-by / dt - scroll.speed) * 0.4;
            }
        } else {
            scroll.offset += scroll.speed * dt;
            scroll.speed *= (-5.0 * dt).exp();
        }
        let most = (high - rect.size().y).max(0.0);
        scroll.offset = scroll.offset.clamp(0.0, most);
        let offset = scroll.offset;
        let before = self.hud.clip.replace(clip);
        let top = Vec2::new(rect.min.x, rect.min.y - offset);
        let wide = rect.size().x - if most > 0.0 { 8.0 } else { 0.0 };
        draw(self, Rect::new(top, Vec2::new(wide, high)));
        if most > 0.0 {
            let bar = (rect.size().y * rect.size().y / high).max(20.0);
            let y = rect.min.y + (rect.size().y - bar) * offset / most;
            self.hud.rounded(Rect::new(Vec2::new(rect.max.x - 4.0, y), Vec2::new(4.0, bar)), 2.0, [1.0, 1.0, 1.0, 0.4]);
        }
        self.hud.clip = before;
    }

    /// Before [`Ui::list`]: when it was not on the screen until now, it opens with this row in sight.
    pub fn open_at(&mut self, key: &str, rect: Rect, row: usize, high: f32) {
        if !self.memory.scrolls.contains_key(key) {
            // `scroll` keeps it within the content.
            let offset = (row + 1) as f32 * high - rect.size().y;
            self.memory.scrolls.insert(key.into(), Scroll { offset, ..Default::default() });
        }
    }

    /// Rows of one height; only those in view are drawn.
    pub fn list(&mut self, key: &str, rect: Rect, rows: usize, high: f32, row: impl FnMut(&mut Self, usize, Rect)) {
        self.grid(key, rect, rows, Vec2::new(f32::INFINITY, high), row);
    }

    /// Cells side by side, as many as fit across; only those in view are drawn.
    pub fn grid(&mut self, key: &str, rect: Rect, cells: usize, size: Vec2, mut cell: impl FnMut(&mut Self, usize, Rect)) {
        let across = (((rect.size().x - 8.0) / size.x) as usize).max(1);
        let high = cells.div_ceil(across) as f32 * size.y;
        self.scroll(key, rect, high, |ui, content| {
            let wide = if size.x.is_finite() { size.x } else { content.size().x };
            let first = ((rect.min.y - content.min.y) / size.y).max(0.0) as usize * across;
            let shown = ((rect.size().y / size.y).ceil() as usize + 1) * across;
            for i in first..(first + shown).min(cells) {
                let at = Vec2::new((i % across) as f32 * wide, (i / across) as f32 * size.y);
                cell(ui, i, Rect::new(content.min + at, Vec2::new(wide, size.y)));
            }
        });
    }

    // --- writing ---

    /// Bring the system's keyboard; [`Ui::written`] gives what the player wrote.
    pub fn ask(&mut self, key: &str) {
        self.ask_with(key, "");
    }

    /// Go on writing in another line, as return does in a form.
    pub fn ask_with(&mut self, key: &str, text: &str) {
        self.memory.field = Some(Field { key: key.into(), text: text.into(), news: None, left: false, fresh: true });
        self.memory.asking = true;
    }

    /// The keyboard may go. What was written stays in its line.
    pub fn stop_writing(&mut self) {
        self.memory.field = None;
    }

    /// The line the player finished for [`Ui::ask`].
    pub fn written(&mut self, key: &str) -> Option<String> {
        self.news(key).filter(|(_, done)| *done).map(|(text, _)| text)
    }

    fn news(&mut self, key: &str) -> Option<(String, bool)> {
        let field = self.memory.field.as_mut().filter(|field| field.key == key)?;
        let (text, done) = field.news.take()?;
        if done || field.left {
            self.memory.field = None;
        }
        // One line, whatever was pasted.
        if let Some(field) = &mut self.memory.field {
            field.text.clone_from(&text);
        }
        Some((text.chars().filter(|c| !c.is_control()).collect(), done))
    }

    /// A line to write in, at most `most` letters. True when the player pressed return.
    pub fn field(&mut self, key: &str, rect: Rect, value: &mut String, hint: &str, most: usize) -> bool {
        self.entry(key, rect, value, hint, most, (Entry::Talk, TEXT))
    }

    /// The same for something else than sentences, with letters of this size.
    pub fn entry(&mut self, key: &str, rect: Rect, value: &mut String, hint: &str, most: usize, (entry, em): (Entry, f32)) -> bool {
        let news = self.news(key);
        if let Some((text, _)) = &news {
            *value = text.chars().take(most).collect();
        }
        self.memory.keep(key, value);
        self.note(rect, hint);
        if self.tapped(rect) {
            self.ask_with(key, value);
        }
        let writing = self.memory.field.as_ref().is_some_and(|field| field.key == key);
        self.inset(rect, writing);
        let inside = rect.shrink(GAP);
        // The keyboard may cover the line. Then it is written above that.
        let open = self.open_room();
        let covered = writing && self.memory.covered > 0.0 && rect.max.y > open.max.y;
        if writing {
            let above = Rect { min: Vec2::new(open.min.x, open.max.y - ROW - 6.0), max: open.max - Vec2::new(0.0, 6.0) };
            self.memory.line = Some(Line { rect: if covered { above.shrink(GAP) } else { inside }, em, entry });
        }
        if covered {
            self.memory.bar = Some((value.clone(), hint.into()));
        }
        self.words(inside, em, value, hint, writing && !covered);
        news.is_some_and(|(_, done)| done)
    }

    /// The box of a line to write in.
    fn inset(&mut self, rect: Rect, writing: bool) {
        self.hud.rounded(rect, 8.0, if writing { GOLD } else { FAINT });
        self.hud.rounded(rect.shrink(if writing { 2.0 } else { 1.5 }), 7.0, [0.02, 0.04, 0.08, 1.0]);
    }

    /// What stands in it. Of the line that is being written, the shell may show the text itself.
    fn words(&mut self, rect: Rect, em: f32, text: &str, hint: &str, writing: bool) {
        match (writing, text.is_empty()) {
            (true, true) if self.memory.native => self.line(rect, Face::Body, em, FAINT, hint, 0.0),
            (true, false) if self.memory.native => self.word(text),
            (true, _) => self.line(rect, Face::Body, em, WHITE, &format!("{text}|"), 0.0),
            (false, true) => self.line(rect, Face::Body, em, FAINT, hint, 0.0),
            (false, false) => self.line(rect, Face::Body, em, WHITE, text, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finger_belongs_to_the_panel_it_came_down_on() {
        let place = |x: f32| Rect::new(Vec2::new(x, 0.0), Vec2::splat(50.0));
        let mut memory = Memory::default();
        let down = |id, x| Touch { id, phase: Phase::Down, at: Vec2::new(x, 25.0) };
        // One beside the panel, then one on it.
        memory.begin((false, vec![down(1, 25.0)]));
        memory.panels.push((1, place(100.0)));
        memory.begin((false, vec![down(2, 125.0)]));
        let mut reached = |layer, x| memory.fingers(layer, place(x)).count();
        assert_eq!([reached(0, 0.0), reached(0, 100.0), reached(1, 100.0), reached(2, 100.0)], [1, 0, 1, 1]);
        // What is said stands beside the panels, under or over them, or not at all.
        let room = Rect::new(Vec2::ZERO, Vec2::new(300.0, 200.0));
        let clear = |taken: &[Rect]| clear_room(room, taken, Vec2::new(100.0, 20.0));
        assert_eq!(clear(&[]), Some(room));
        assert_eq!(clear(&[Rect::new(Vec2::new(208.0, 0.0), Vec2::splat(300.0))]).unwrap().size(), Vec2::splat(200.0));
        let bar = Rect::new(Vec2::new(50.0, 0.0), Vec2::new(200.0, 42.0));
        assert_eq!(clear(&[bar]).unwrap().min, Vec2::new(0.0, 50.0));
        assert_eq!(clear(&[bar, Rect::new(Vec2::new(60.0, 60.0), Vec2::splat(300.0))]), None);
        // A panel that opens over a held finger does not take it from its button.
        memory.panels.push((1, place(0.0)));
        memory.begin((false, vec![]));
        assert_eq!(memory.fingers(0, place(0.0)).count(), 1);
    }

    #[test]
    fn a_keyboard_that_goes_away_leaves_its_text() {
        let field = Field { key: "name".into(), text: "Fern".into(), news: None, left: false, fresh: false };
        let mut memory = Memory { field: Some(field), ..Memory::default() };
        assert_eq!(memory.text(), "Fern");
        // Another text for the line goes to the keyboard as well; what that wrote itself does not.
        memory.write("Bo", false);
        memory.keep("other", "Moonbee");
        memory.keep("name", "Fern");
        assert!(!memory.take_asking());
        memory.keep("name", "Willow");
        assert!(memory.take_asking() && memory.text() == "Willow" && memory.field.as_ref().unwrap().news.is_none());
        memory.leave_line("Ferny");
        let news = |memory: &Memory| memory.field.as_ref()?.news.clone();
        assert_eq!(news(&memory), Some(("Ferny".into(), false)));
        // Return comes first and the keyboard goes after it.
        memory.write("Fern W", true);
        memory.leave_line("");
        assert_eq!(news(&memory), Some(("Fern W".into(), true)));
        // A letter right after return does not bring the finished line back, not even into the next one.
        memory.write("Fern Wx", false);
        assert_eq!(news(&memory), Some(("Fern W".into(), true)));
        memory.field = Some(Field { key: "name".into(), text: String::new(), news: None, left: false, fresh: false });
        memory.asking = true;
        memory.write("Fern Wx", false);
        assert_eq!(news(&memory), None);
        assert!(memory.take_asking());
        memory.write("B", false);
        assert_eq!(news(&memory), Some(("B".into(), false)));
        // A touch beside it ends the writing, one on a button does not, and neither does a line that is not
        // drawn any more stay open.
        let down = |x| (false, vec![Touch { id: 1, phase: Phase::Down, at: Vec2::new(x, 5.0) }]);
        let place = Rect::new(Vec2::ZERO, Vec2::splat(10.0));
        let drawn = |memory: &mut Memory| {
            memory.line = Some(Line { rect: place, em: TEXT, entry: Entry::Name });
            memory.labels.push(Label { text: "First name".into(), rect: place });
        };
        drawn(&mut memory);
        memory.begin(down(5.0));
        drawn(&mut memory);
        assert!(memory.line().is_some());
        memory.begin(down(50.0));
        assert!(memory.field.is_none());
        memory.field = Some(Field { key: "name".into(), text: String::new(), news: None, left: false, fresh: false });
        memory.begin((false, vec![]));
        assert!(memory.field.is_none());
        // From one line of a form to the next the keyboard stays, and hears of the new line once that is drawn.
        drawn(&mut memory);
        memory.begin((false, vec![]));
        memory.field = Some(Field { key: "last".into(), text: String::new(), news: None, left: false, fresh: true });
        memory.asking = true;
        assert!(memory.line().is_some() && !memory.take_asking());
        memory.begin((false, vec![]));
        drawn(&mut memory);
        assert!(memory.line().is_some() && memory.take_asking());
    }
}
