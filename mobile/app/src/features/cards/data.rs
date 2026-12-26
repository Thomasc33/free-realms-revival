//! The cards from the player's own files: their words, who plays which deck, and their pictures. All
//! is read on a thread; a card's picture is put together once from its frame, art, cost and gems, and
//! what changes in play (attack, defense) or must stay sharp (words) is drawn over it.
use super::words::{Known, plain};
use crate::{
    fonts::Face,
    hud::{Color, Rect, WHITE},
    icons::Picture,
    library::Library,
    scene::Layouts,
    ui::Ui,
};
use fr_assets::{
    Format, Image, Packs,
    tcg::{self, Bundle, Kind, Opponent, Sphere},
};
use glam::Vec2;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

/// The size of the game's own card pictures; every place below is in their pixels.
const SIZE: (u32, u32) = (350, 489);
pub const ASPECT: f32 = 350.0 / 489.0;

/// "1 star", "2 stars".
pub fn counted(count: i32, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}
const INK: Color = [0.16, 0.08, 0.03, 1.0];
/// (R) Pictures kept; more, and those not shown lately go. A card's takes 0.9 MB.
const KEPT: usize = 90;
const LATELY: u64 = 120;
/// From this height a card shows all its words, in points.
const READABLE: f32 = 290.0;

pub struct Book {
    pub cards: HashMap<i32, Arc<Known>>,
    pub opponents: BTreeMap<i32, Opponent>,
}

impl Book {
    /// The cards somebody can own.
    fn read(library: &Library) -> Result<Self, String> {
        let read = |name: &str| library.packs.read_loose(&format!("tcg/data/{name}")).map_err(|error| error.to_string());
        let error = |error: fr_assets::Error| error.to_string();
        let all = tcg::cards(&read("archetypes/storage.dat")?).map_err(error)?;
        let playable = |card: &tcg::Card| card.set > 0 && !card.title.is_empty() && !card.text.contains("TBD");
        let cards = all.into_iter().filter(playable).map(|card| (card.id, Arc::new(Known::new(card)))).collect();
        // Without them there is still everybody's own deck to play against.
        let opponents = read("tutorial/index")
            .and_then(|index| tcg::opponents(&index, &read("tutorial/objects")?).map_err(error))
            .inspect_err(|error| log::warn!("card opponents: {error}"));
        Ok(Self { cards, opponents: opponents.unwrap_or_default() })
    }

    /// The cards of a deck; those that are not known are left out.
    pub fn deck(&self, cards: &[i32]) -> Vec<Arc<Known>> {
        cards.iter().filter_map(|id| self.cards.get(id).cloned()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Want {
    Card(i32),
    /// A file of the bundles by its whole name.
    File(String),
}

enum Made {
    Book(Result<Arc<Book>, String>),
    Picture(Want, Option<Picture>),
}

/// Everything about cards that comes from files.
#[derive(Default)]
pub struct Data {
    thread: Option<(Sender<Want>, Receiver<Made>)>,
    pub book: Option<Result<Arc<Book>, String>>,
    pictures: HashMap<Want, (Option<Arc<Picture>>, u64)>,
    frame: u64,
}

/// How a card lies on the table.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Look {
    /// Attack and defense now, if they are not as printed.
    pub power: Option<(i32, i32)>,
    pub dim: bool,
    /// A word across it, such as "Zapped".
    pub note: Option<&'static str>,
    /// A rim of this colour.
    pub rim: Option<Color>,
    /// How many cards lie beneath it.
    pub under: usize,
}

impl Data {
    /// Once per frame while the card game is open; the first time begins the reading.
    pub fn collect(&mut self, library: &Arc<Library>) {
        self.frame += 1;
        let (_, made) = self.thread.get_or_insert_with(|| start(library.clone()));
        for made in made.try_iter() {
            match made {
                Made::Book(book) => self.book = Some(book),
                Made::Picture(want, picture) => {
                    self.pictures.insert(want, (picture.map(Arc::new), self.frame));
                }
            }
        }
        if self.pictures.len() > KEPT {
            let frame = self.frame;
            self.pictures.retain(|_, (_, used)| *used + LATELY > frame);
        }
    }

    /// Nobody looks at cards now: their pictures go, and are made again when they are wanted.
    pub fn rest(&mut self) {
        self.pictures.clear();
        let Some((_, made)) = &self.thread else { return };
        for made in made.try_iter() {
            if let Made::Book(book) = made {
                self.book = Some(book);
            }
        }
    }

    fn picture(&mut self, want: Want) -> Option<Arc<Picture>> {
        if let Some((picture, used)) = self.pictures.get_mut(&want) {
            *used = self.frame;
            return picture.clone();
        }
        let (jobs, _) = self.thread.as_ref()?;
        let _ = jobs.send(want.clone());
        self.pictures.insert(want, (None, self.frame));
        None
    }

    /// A picture of the card files, as large as fits.
    pub fn file(&mut self, ui: &mut Ui, rect: Rect, name: &str) {
        if let Some(picture) = self.picture(Want::File(name.into())) {
            ui.hud.picture(rect, &picture, WHITE);
        }
    }

    /// Somebody's face, or the back of a card for nobody.
    pub fn face(&mut self, ui: &mut Ui, rect: Rect, avatar: &str) {
        ui.hud.rounded(rect, 8.0, [0.0, 0.0, 0.0, 0.4]);
        if avatar.is_empty() {
            let high = rect.size().y - 8.0;
            return self.back(ui, Rect::around(rect.center(), Vec2::new(high * ASPECT, high)));
        }
        self.file(ui, rect.shrink(2.0), &format!("images/chat/chat_bubble_avatar_{avatar}.png"));
    }

    pub fn back(&mut self, ui: &mut Ui, rect: Rect) {
        match self.picture(Want::File("images/card/template_cardback.png".into())) {
            Some(picture) => ui.hud.picture(rect, &picture, WHITE),
            None => ui.hud.rounded(rect, rect.size().x * 0.06, [0.05, 0.2, 0.5, 1.0]),
        }
    }

    /// A card, face up, with its words as far as they can be read at this size.
    pub fn card(&mut self, ui: &mut Ui, rect: Rect, known: &Known, look: Look) {
        let high = rect.size().y.min(rect.size().x / ASPECT);
        let rect = Rect::around(rect.center(), Vec2::new(high * ASPECT, high));
        let scale = high / SIZE.1 as f32;
        let at = |x: f32, y: f32, w: f32, h: f32| Rect::new(rect.min + Vec2::new(x, y) * scale, Vec2::new(w, h) * scale);
        if let Some(rim) = look.rim {
            ui.hud.rounded(rect.shrink(-3.0), 16.0 * scale + 3.0, rim);
        }
        let tint = if look.dim { [0.5, 0.5, 0.55, 1.0] } else { WHITE };
        match self.picture(Want::Card(known.card.id)) {
            Some(picture) => ui.hud.picture(rect, &picture, tint),
            None => ui.hud.rounded(rect, 16.0 * scale, [0.12, 0.14, 0.2, 1.0]),
        }
        let card = &known.card;
        let large = high >= READABLE;
        if large {
            let end = if card.hero || card.sphere.is_none() { 322.0 } else { 262.0 };
            ink_line(ui, at(80.0, 28.0, end - 80.0, 44.0), 24.0 * scale, &card.title);
            self.words(ui, at(52.0, 332.0, 264.0, 112.0), 19.0 * scale, &card.text);
        } else {
            // On a small card the name takes the room of the rules, as large as it fits.
            let room = at(42.0, 326.0, 280.0, 122.0);
            let em = (rect.size().x * 0.125).clamp(7.0, 13.0);
            // A long word makes the letters smaller; it is never broken.
            let longest = card.title.split_whitespace().map(|word| ui.hud.width(Face::Bold, em, word)).fold(1.0, f32::max);
            let mut em = em * (room.size().x / longest).min(1.0) * if longest > room.size().x { 0.98 } else { 1.0 };
            let mut lines = ui.hud.wrap(Face::Bold, em, &card.title, room.size().x);
            while lines.len() as f32 * em * 1.2 > room.size().y && em > 5.0 {
                em *= 0.93;
                lines = ui.hud.wrap(Face::Bold, em, &card.title, room.size().x);
            }
            let top = room.center().y - lines.len() as f32 * em * 0.6;
            for (i, line) in lines.iter().enumerate() {
                let middle = Vec2::new(room.center().x, top + (i as f32 + 0.5) * em * 1.2);
                let half = Vec2::new(room.size().x * 0.5, em * 0.6);
                ink_line(ui, Rect { min: middle - half, max: middle + half }, em, line);
            }
        }
        if card.kind == Kind::Creature {
            let (attack, defense) = look.power.unwrap_or((card.attack, card.defense));
            let side = if large { 74.0 } else { 104.0 };
            for (name, now, printed, x) in [
                ("attack", attack, card.attack, 4.0),
                ("defense", defense, card.defense, 346.0 - side),
            ] {
                let place = at(x, 312.0 - side, side, side);
                if now != printed {
                    let rim = if now > printed { [0.3, 1.0, 0.4, 0.9] } else { [1.0, 0.3, 0.25, 0.9] };
                    ui.hud.rounded(place.shrink(-1.5), place.size().x * 0.5, rim);
                }
                self.file(ui, place, &format!("images/card/icon_{name}_{:02}.png", now.clamp(0, 30)));
            }
        }
        if !known.unread.is_empty() {
            // Between attack and defense, at the lower edge of the picture.
            let side = (if large { 40.0 } else { 64.0 } * scale).max(9.0);
            let place = Rect::around(at(143.0, 242.0, 64.0, 64.0).center(), Vec2::splat(side));
            ui.hud.rounded(place.shrink(-1.0), side * 0.5 + 1.0, [0.1, 0.05, 0.0, 0.9]);
            ui.hud.rounded(place, side * 0.5, [1.0, 0.55, 0.1, 1.0]);
            ink(ui, |ui| ui.line(place, Face::Bold, side * 0.85, INK, "!", 0.5));
        }
        if look.under > 0 {
            let band = at(10.0, 86.0, 330.0, 60.0);
            ui.hud.rect(band, [0.05, 0.2, 0.5, 0.85]);
            ui.line(band, Face::Bold, (50.0 * scale).max(9.0), WHITE, &format!("+ {}", look.under), 0.5);
        }
        if let Some(note) = look.note {
            let band = at(10.0, 150.0, 330.0, 64.0);
            ui.hud.rect(band, [0.0, 0.0, 0.0, 0.75]);
            ui.line(band, Face::Bold, (54.0 * scale).max(9.0), WHITE, note, 0.5);
        }
    }

    /// A card's text with its small signs, smaller if it would not fit.
    pub fn words(&mut self, ui: &mut Ui, room: Rect, em: f32, text: &str) {
        let text = &text.lines().map(plain).collect::<Vec<_>>().join("\n");
        let mut em = em;
        let mut placed = lay(ui, room.size().x, em, text);
        while placed.1 > room.size().y && em > 6.0 {
            em *= 0.93;
            placed = lay(ui, room.size().x, em, text);
        }
        for (piece, at) in placed.0 {
            let at = room.min + at;
            match piece {
                Piece::Word(word) => ink(ui, |ui| ui.hud.write(at, Face::Body, em, INK, &word)),
                Piece::Sign(name, wide) => {
                    let rect = Rect::new(at + Vec2::new(0.0, em * 0.1), Vec2::new(wide * em, em));
                    self.file(ui, rect, &format!("images/card/text_icon_{name}.png"));
                }
            }
        }
    }
}

/// Dark letters on a light card, without the shadow that white ones need: `Hud::write` draws it first,
/// letter for letter.
fn ink(ui: &mut Ui, write: impl FnOnce(&mut Ui)) {
    let from = ui.hud.layer.vertices.len();
    write(ui);
    let new = &mut ui.hud.layer.vertices[from..];
    let half = new.len() / 2;
    new[..half].iter_mut().for_each(|vertex| vertex.color[3] = 0.0);
}

fn ink_line(ui: &mut Ui, rect: Rect, em: f32, text: &str) {
    ink(ui, |ui| ui.line(rect, Face::Bold, em, INK, text, 0.5));
}

enum Piece {
    Word(String),
    /// A small picture and its width in ems.
    Sign(String, f32),
}

/// Where the words and signs of a text go, and its height.
fn lay(ui: &Ui, wide: f32, em: f32, text: &str) -> (Vec<(Piece, Vec2)>, f32) {
    let space = ui.hud.width(Face::Body, em, " ").max(em * 0.2);
    let mut placed = Vec::new();
    let mut y = 0.0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let mut x = 0.0;
        for word in pieces(line) {
            let size: f32 = word.iter().map(|piece| match piece {
                Piece::Word(word) => ui.hud.width(Face::Body, em, word),
                Piece::Sign(_, wide) => wide * em,
            }).sum();
            if x > 0.0 && x + size > wide {
                (x, y) = (0.0, y + em * 1.2);
            }
            for piece in word {
                let size = match &piece {
                    Piece::Word(word) => ui.hud.width(Face::Body, em, word),
                    Piece::Sign(_, wide) => wide * em,
                };
                placed.push((piece, Vec2::new(x, y)));
                x += size;
            }
            x += space;
        }
        y += em * 1.45;
    }
    (placed, y)
}

/// The words of a line, each one or more pieces that stay together.
fn pieces(line: &str) -> Vec<Vec<Piece>> {
    // "[Spend 2]" is one word.
    let mut joined = String::new();
    let mut inside = false;
    for c in line.chars() {
        inside = (inside || c == '[') && c != ']';
        joined.push(if inside && c == ' ' { '\u{a0}' } else { c });
    }
    joined
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut found = Vec::new();
            let mut rest = word;
            while let Some((before, after)) = rest.split_once('[') {
                let Some((mark, after)) = after.split_once(']') else { break };
                if !before.is_empty() {
                    found.push(Piece::Word(before.into()));
                }
                match signs(mark) {
                    Some(signs) => found.extend(signs),
                    None => found.push(Piece::Word(format!("[{}]", mark.replace('\u{a0}', " ")))),
                }
                rest = after;
            }
            if rest == ">>" {
                found.push(Piece::Sign("arrow_black".into(), 1.35));
            } else if !rest.is_empty() {
                found.push(Piece::Word(rest.replace('\u{a0}', " ")));
            }
            found
        })
        .collect()
}

fn signs(mark: &str) -> Option<Vec<Piece>> {
    let low = mark.to_lowercase().replace('\u{a0}', " ");
    if ["nature", "chaos", "machine", "order"].contains(&low.as_str()) {
        return Some(vec![Piece::Sign(low, 1.3)]);
    }
    for (word, sign, wide) in [("spend ", "cost", 1.0), ("stars ", "cost_trick", 1.2)] {
        if let Some(count) = low.strip_prefix(word) {
            return count.parse().ok().filter(|count: &u32| *count < 10).map(|count| vec![Piece::Sign(format!("{sign}_{count}"), wide)]);
        }
    }
    let gem = |c| Some(match c {
        'y' => "yellow",
        'r' => "red",
        'g' => "green",
        'b' => "blue",
        _ => return None,
    });
    low.chars().map(|c| Some(Piece::Sign(gem(c)?.into(), 1.0))).collect::<Option<Vec<_>>>().filter(|signs| !signs.is_empty())
}

fn start(library: Arc<Library>) -> (Sender<Want>, Receiver<Made>) {
    let (jobs, queue) = mpsc::channel();
    let (finished, done) = mpsc::channel();
    std::thread::spawn(move || {
        let book = Book::read(&library).map(Arc::new).inspect_err(|error| log::warn!("cards: {error}"));
        let cards = book.as_ref().ok().cloned();
        if finished.send(Made::Book(book)).is_err() {
            return;
        }
        let mut painter = Painter::new(&library);
        for want in queue {
            let raster = match &want {
                Want::Card(id) => cards.as_ref().and_then(|book| painter.card(book.cards.get(id)?)),
                Want::File(name) => painter.read(name),
            };
            let picture = raster.and_then(|raster| {
                let aspect = raster.wide as f32 / raster.high.max(1) as f32;
                let view = library.gpu.texture(&raster.image()).ok()?;
                Some(Picture { group: painter.layouts.picture(&library.gpu, &view), aspect })
            });
            if finished.send(Made::Picture(want, picture)).is_err() {
                return;
            }
        }
    });
    (jobs, done)
}

/// What the head of a picture says, before any room is made for its pixels.
fn jpeg_size(decoder: &mut zune_jpeg::JpegDecoder<std::io::Cursor<Vec<u8>>>) -> Option<(u32, u32)> {
    /// (R) The art of a card is under 300 pixels wide.
    const MOST: u32 = 1024;
    decoder.decode_headers().ok()?;
    let (wide, high) = decoder.dimensions()?;
    let size = (u32::try_from(wide).ok()?, u32::try_from(high).ok()?);
    (size.0 <= MOST && size.1 <= MOST).then_some(size)
}

/// A picture in memory, four bytes a pixel.
#[derive(Clone)]
struct Raster {
    wide: u32,
    high: u32,
    rgba: Vec<u8>,
}

impl Raster {
    fn png(bytes: &[u8]) -> Option<Self> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = decoder.read_info().ok()?;
        let mut pixels = vec![0; reader.output_buffer_size().filter(|size| *size < 64 << 20)?];
        let info = reader.next_frame(&mut pixels).ok()?;
        pixels.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => pixels,
            png::ColorType::GrayscaleAlpha => pixels.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            _ => return None,
        };
        Some(Self { wide: info.width, high: info.height, rgba })
    }

    fn jpeg(bytes: Vec<u8>) -> Option<Self> {
        let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
        let (wide, high) = jpeg_size(&mut decoder)?;
        let pixels = decoder.decode().ok()?;
        let whole = pixels.len() == wide as usize * high as usize * 3;
        whole.then(|| Self { wide, high, rgba: pixels.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() })
    }

    /// Lay another picture over this one, at a place and in its own size.
    fn put(&mut self, over: &Self, (left, top): (u32, u32)) {
        for y in 0..over.high.min(self.high.saturating_sub(top)) {
            for x in 0..over.wide.min(self.wide.saturating_sub(left)) {
                let from = ((y * over.wide + x) * 4) as usize;
                let to = (((y + top) * self.wide + x + left) * 4) as usize;
                let (Some(from), Some(to)) = (over.rgba.get(from..from + 4), self.rgba.get_mut(to..to + 4)) else { continue };
                let (a, b) = (u32::from(from[3]), u32::from(to[3]));
                let alpha = a * 255 + b * (255 - a);
                if alpha == 0 {
                    continue;
                }
                for i in 0..3 {
                    to[i] = ((u32::from(from[i]) * a * 255 + u32::from(to[i]) * b * (255 - a)) / alpha) as u8;
                }
                to[3] = (alpha / 255) as u8;
            }
        }
    }

    /// With all its smaller sizes, so that a small card does not flicker.
    fn image(self) -> Image {
        let (mut wide, mut high) = (self.wide as usize, self.high as usize);
        let mut mips = vec![self.rgba];
        while wide > 16 && high > 16 {
            let last = &mips[mips.len() - 1];
            let (w, h) = (wide / 2, high / 2);
            let mut next = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| ((y * 2 + j) * wide + x * 2 + i) * 4);
                    let alpha: u32 = four.iter().map(|at| u32::from(last[at + 3])).sum();
                    for i in 0..3 {
                        let sum: u32 = four.iter().map(|at| u32::from(last[at + i]) * u32::from(last[at + 3])).sum();
                        next.push(sum.checked_div(alpha).unwrap_or(0) as u8);
                    }
                    next.push((alpha / 4) as u8);
                }
            }
            (wide, high) = (w, h);
            mips.push(next);
        }
        Image { format: Format::Rgba8, width: self.wide, height: self.high, mips }
    }
}

struct Painter<'a> {
    library: &'a Library,
    layouts: Layouts,
    bundles: Vec<Bundle>,
    /// Packs beside the client's own, where part of the art is.
    more: Option<Packs>,
}

impl<'a> Painter<'a> {
    fn new(library: &'a Library) -> Self {
        let folder = library.packs.folder();
        let open = |name| {
            let path = folder.join("tcg").join(name);
            Bundle::open(&path).inspect_err(|error| log::warn!("card pictures: {error}")).ok()
        };
        Self {
            library,
            layouts: Layouts::new(&library.gpu.device),
            bundles: ["cards.rcc", "resources.rcc", "core_resources.rcc"].into_iter().filter_map(open).collect(),
            more: Packs::open(&folder.join("assets")).ok(),
        }
    }

    fn read(&self, name: &str) -> Option<Raster> {
        let find = |name: &str| self.bundles.iter().find(|bundle| bundle.contains(name))?.read(name).ok();
        // One opponent's face is only there under its name in the first set of cards.
        let bytes = find(name).or_else(|| find(&name.replace("bubble_avatar_", "bubble_avatar_set01_")))?;
        Raster::png(&bytes)
    }

    fn art(&self, id: i32) -> Option<Raster> {
        let name = format!("images/card/{id}.jpg");
        let packs = [Some(&self.library.packs), self.more.as_ref()].into_iter().flatten();
        let bytes = packs.filter(|packs| packs.contains(&name)).find_map(|packs| packs.read(&name).ok());
        bytes.and_then(Raster::jpeg)
    }

    /// The frame over the art, then the cost and the gems.
    fn card(&mut self, known: &Known) -> Option<Raster> {
        const ART: (u32, u32) = (30, 66);
        const COST: (u32, u32) = (16, 30);
        const GEMS: (u32, u32) = (6, 92);
        let card = &known.card;
        let sphere = match card.sphere {
            Some(Sphere::Chaos) => "chaos",
            Some(Sphere::Machine) => "machine",
            Some(Sphere::Order) => "order",
            Some(Sphere::Nature) | None => "nature",
        };
        let kind = match card.kind {
            Kind::Creature => "creature",
            Kind::Resource => "resource",
            Kind::Trick => "trick",
        };
        let hero = card.kind == Kind::Creature && (card.hero || card.sphere.is_none());
        let frame = self.read(&format!("images/card/template_{kind}_{}.png", if hero { "hero" } else { sphere }))?;
        let mut whole = Raster { rgba: vec![0; frame.rgba.len()], ..frame };
        if let Some(art) = self.art(card.id).or_else(|| self.read("images/card/image_placeholder.png")) {
            whole.put(&art, ART);
        }
        whole.put(&frame, (0, 0));
        if card.kind != Kind::Resource
            && let Some(cost) = self.read(&format!("images/card/icon_cost_{:02}.png", card.cost.min(30)))
        {
            whole.put(&cost, COST);
        }
        let mut place = GEMS;
        for (name, count) in ["yellow", "red", "green", "blue"].into_iter().zip(card.gems) {
            let Some(gem) = self.read(&format!("images/card/icon_{name}.png")).filter(|_| count > 0) else { continue };
            for _ in 0..count.min(4) {
                whole.put(&gem, place);
                place.1 += 42;
            }
        }
        Some(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_stand_for_the_marks_of_a_text() {
        let show = |line: &str| -> String {
            let one = |piece: &Piece| match piece {
                Piece::Word(word) => word.clone(),
                Piece::Sign(name, _) => format!("<{name}>"),
            };
            pieces(line).iter().map(|word| word.iter().map(one).collect::<String>()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(show("[Spend 2] >> My foe attacks."), "<cost_2> <arrow_black> My foe attacks.");
        assert_eq!(show("[RG]: an [Order] ally [x y] [Stars 3]"), "<red><green>: an <order> ally [x y] <cost_trick_3>");
        assert_eq!(show("a [ b"), "a [ b");
    }

    #[test]
    fn a_huge_jpeg_is_refused_by_its_head() {
        let size = |wide: u16, high: u16| {
            // The start, a frame of one colour, and the start of a scan without pixels.
            let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8];
            bytes.extend([high.to_be_bytes(), wide.to_be_bytes()].concat());
            bytes.extend([1, 1, 0x11, 0, 0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
            jpeg_size(&mut zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes)))
        };
        assert_eq!(size(290, 260), Some((290, 260)));
        assert_eq!((size(16_000, 16_000), size(290, 1025)), (None, None));
    }

    #[test]
    fn pictures_are_laid_over_each_other_and_made_smaller() {
        let full = |wide, high, color: [u8; 4]| Raster { wide, high, rgba: color.repeat((wide * high) as usize) };
        let mut under = full(40, 40, [100, 0, 0, 255]);
        under.put(&full(10, 10, [0, 200, 0, 128]), (35, 35));
        assert_eq!(under.rgba[..4], [100, 0, 0, 255]);
        let last = under.rgba.len() - 4;
        assert!(under.rgba[last + 1] > 95 && under.rgba[last + 3] == 255);
        let mut nothing = full(4, 4, [0; 4]);
        nothing.put(&full(4, 4, [9, 8, 7, 100]), (0, 0));
        assert_eq!(nothing.rgba[..4], [9, 8, 7, 100]);
        let image = under.image();
        assert_eq!(image.mips.iter().map(Vec::len).collect::<Vec<_>>(), [6400, 1600, 400]);
    }
}
