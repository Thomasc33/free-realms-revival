//! Houses: the player's list, going into one and out again, and decorating it: furniture, walls and
//! floors. What the server has confirmed is `Standing::piece`; what the player sees while a finger
//! moves it is `Standing::shown`.
use crate::{
    cast::View,
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    stage::{On, Shape},
    ui::{Edge, FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op,
        housing::{self, House, News, Piece, Place, Surface},
        items::{self, Items, Stack},
    },
};
use glam::{Vec2, Vec3};
use std::{
    collections::{BTreeMap, HashSet},
    f32::consts::{PI, TAU},
};

const HOUSES: &str = "main";
const TRAY: &str = "furniture";
const OPTIONS: &str = "options";
/// (R) The solo server answers within a frame or two.
const ANSWER_S: f32 = 4.0;
/// (R) A house is loaded in a few seconds; a slow phone gets more.
const ENTER_S: f32 = 30.0;
/// One press of Up or Down, and the grid pieces can stick to.
const RAISE_M: f32 = 0.25;
const GRID_M: f32 = 0.5;
/// How far one press turns, in degrees.
const TURNS: [f32; 4] = [5.0, 15.0, 45.0, 90.0];
/// (R) How far before the player a new piece stands.
const AHEAD_M: f32 = 2.5;
/// (R) New pieces keep this far from the middle of others.
const APART_M: f32 = 1.0;
const LATER: &str = "Visiting other players, ratings, locking a house and naming it come later.";
const UNSEEN: &str = "Your house keeps what you choose, but the phone cannot draw it yet.";
const NO_ANSWER: &str = "The server did not answer. Everything is back where it was.";

#[derive(Debug, Clone, Copy, PartialEq)]
struct Standing {
    piece: Piece,
    shown: Place,
    /// The last place asked for, while the server has not answered `sent` moves for `waited` seconds.
    asked: Place,
    sent: u32,
    waited: f32,
}

impl Standing {
    fn new(piece: Piece) -> Self {
        Self { piece, shown: piece.place, asked: piece.place, sent: 0, waited: 0.0 }
    }

    /// Back to what the server knows.
    fn revert(&mut self) {
        (self.shown, self.sent, self.waited) = (self.piece.place, 0, 0.0);
    }
}

/// The house the player is in.
#[derive(Debug, Default)]
struct Home {
    id: u64,
    name: i32,
    most: u32,
    count: i32,
    areas: Vec<[[f32; 3]; 2]>,
    editing: bool,
    pieces: BTreeMap<u64, Standing>,
}

/// What to do to undo a step.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Placed(u64),
    Moved(u64, Place),
    Taken(Piece),
    /// The finish before, as an item; `None` for the house's own.
    Covered(Surface, Option<i32>),
}

/// A piece on its way out of the bag.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placing {
    stack: i32,
    place: Place,
    /// It stood here before under this number, and Undo brings it back.
    was: Option<u64>,
    waited: f32,
}

/// A finger on the chosen piece.
#[derive(Debug, Clone, Copy)]
struct Grab {
    /// Where it came down.
    rect: Rect,
    /// From the point under the finger to the piece.
    offset: Vec3,
}

/// Something of the bag that a house can use. The order is that of the tray.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Ware {
    name: String,
    stack: i32,
    item: i32,
    icon: i32,
    /// Its dye, and the one its kind has without.
    tints: [i32; 2],
    count: u32,
    tab: usize,
}

pub struct Housing {
    items: Items,
    wares: Vec<Ware>,
    /// The `Items::version` that `wares` was made from.
    sorted: Option<u64>,
    /// What the server said can be put down, on entering.
    placeable: HashSet<i32>,
    /// Items whose names were asked for.
    described: HashSet<i32>,
    houses: Option<Vec<House>>,
    asked: bool,
    entering: Option<(u64, f32)>,
    /// What the list of houses has to say.
    note: Option<&'static str>,
    home: Option<Home>,
    chosen: Option<u64>,
    grab: Option<Grab>,
    placing: Option<Placing>,
    /// Pieces on their way into the bag; true when Undo may bring them back.
    taking: BTreeMap<u64, bool>,
    /// The finish that was asked for, and whether it is a step to undo.
    covering: Option<(Surface, Option<i32>, bool)>,
    /// Seconds since the last of `taking` and `covering` was asked for.
    waited: f32,
    /// The items on the walls and the floor, as far as this visit knows them.
    covers: [Option<i32>; 2],
    steps: Vec<Step>,
    tab: usize,
    grid: bool,
    /// Of [`TURNS`].
    turn: usize,
    sure: bool,
}

impl Default for Housing {
    fn default() -> Self {
        Self {
            items: Items::default(),
            wares: Vec::new(),
            sorted: None,
            placeable: HashSet::new(),
            described: HashSet::new(),
            houses: None,
            asked: false,
            entering: None,
            note: None,
            home: None,
            chosen: None,
            grab: None,
            placing: None,
            taking: BTreeMap::new(),
            covering: None,
            waited: 0.0,
            covers: [None; 2],
            steps: Vec::new(),
            tab: 0,
            grid: false,
            turn: 2,
            sure: false,
        }
    }
}

/// The nearest place inside one of the areas things may stand in. Anywhere, if there are none.
fn inside(areas: &[[[f32; 3]; 2]], at: Vec3) -> Vec3 {
    /// Stay clear of the edge, which the server checks too.
    const RIM: f32 = 0.01;
    let nearest = areas.iter().map(|[a, b]| {
        let (a, b) = (Vec3::from(*a), Vec3::from(*b));
        let (low, high) = (a.min(b), a.max(b));
        let rim = Vec3::splat(RIM).min((high - low) * 0.5);
        at.max(low + rim).min(high - rim)
    });
    nearest.min_by(|a, b| a.distance_squared(at).total_cmp(&b.distance_squared(at))).unwrap_or(at)
}

/// Where a ray meets the level `height`, not too far away.
fn on_level(eye: Vec3, ray: Vec3, height: f32) -> Option<Vec3> {
    /// (R) Beyond this a finger's width is metres.
    const FAR: f32 = 40.0;
    let far = (height - eye.y) / ray.y;
    (ray.y.abs() > 0.02 && far > 0.0 && far < FAR).then(|| eye + ray * far)
}

/// Where a finger takes hold of a piece: the middle on the screen, and how far around it.
fn handle(view: &View, at: Vec3) -> Option<(Vec2, f32)> {
    /// (R) Half of a bed or a table; and at least a fingertip, at most a hand.
    const HALF_M: f32 = 0.8;
    const LEAST: f32 = 48.0;
    const MOST: f32 = 130.0;
    let at = at + Vec3::Y * 0.3;
    let middle = view.point(at)?;
    let side = (at - view.eye).cross(Vec3::Y).normalize_or(Vec3::X) * HALF_M;
    Some((middle, view.point(at + side)?.distance(middle).clamp(LEAST, MOST)))
}

fn snap(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

/// The same angle between -PI and PI.
fn wrapped(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

fn label(id: i32) -> String {
    text(id).filter(|text| !text.is_empty()).unwrap_or_else(|| "?".into())
}

/// Show a piece where it is now.
fn show(game: &mut Game, id: u64, place: &Place) {
    // The first call ends the last glide, so that the second one is short.
    for _ in 0..2 {
        game.cast.moved(housing::actor(id), place.at, place.turn[0]);
    }
}

/// A place `lift` above the floor there; `base` is the floor it comes from.
fn settle(game: &Game, at: Vec3, base: f32, lift: f32) -> Vec3 {
    /// (R) Stairs up, and terraces down, that a dragged piece follows.
    const UP: f32 = 1.0;
    const DOWN: f32 = 3.0;
    match game.floor(Vec3::new(at.x, base, at.z), UP).filter(|floor| base - floor < DOWN) {
        Some(floor) => Vec3::new(at.x, floor + lift, at.z),
        None => at,
    }
}

impl Housing {
    fn chosen(&self) -> Option<(u64, Standing)> {
        let id = self.chosen?;
        Some((id, *self.home.as_ref()?.pieces.get(&id)?))
    }

    /// The piece under a finger.
    fn nearest(&self, game: &Game, at: Vec2) -> Option<u64> {
        let away = |(id, one): (&u64, &Standing)| {
            let (middle, reach) = handle(&game.view, one.shown.at.into())?;
            Some((middle.distance(at), *id)).filter(|(away, _)| *away < reach)
        };
        let pieces = self.home.iter().flat_map(|home| &home.pieces);
        pieces.filter_map(away).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id)| id)
    }

    fn editing(&self) -> bool {
        self.home.as_ref().is_some_and(|home| home.editing)
    }

    fn step(&mut self, step: Step) {
        const KEPT: usize = 50;
        if self.steps.len() == KEPT {
            self.steps.remove(0);
        }
        self.steps.push(step);
    }

    /// Forget everything about the place the player was in.
    fn leave_home(&mut self) {
        (self.home, self.chosen, self.grab, self.placing) = (None, None, None, None);
        (self.covering, self.covers, self.sure) = (None, [None; 2], false);
        self.taking.clear();
        self.steps.clear();
    }

    /// Ask the server to put a piece somewhere, and show it there already.
    fn shift(&mut self, game: &mut Game, id: u64, place: Place, undo: bool) {
        let Some(one) = self.home.as_mut().and_then(|home| home.pieces.get_mut(&id)) else { return };
        // Several quick presses: each starts where the one before went.
        let before = if one.sent > 0 { one.asked } else { one.piece.place };
        if before == place {
            return;
        }
        (one.shown, one.asked, one.sent, one.waited) = (place, place, one.sent + 1, 0.0);
        show(game, id, &place);
        game.send(&housing::shift(id, &place));
        if undo {
            self.step(Step::Moved(id, before));
        }
    }

    /// The server said no, or nothing: everything goes back to what it knows.
    fn revert(&mut self, game: &mut Game) -> bool {
        let mut any = self.placing.take().is_some();
        any |= !self.taking.is_empty() || self.covering.is_some();
        self.taking.clear();
        self.covering = None;
        for (id, one) in self.home.iter_mut().flat_map(|home| &mut home.pieces) {
            if one.sent > 0 {
                one.revert();
                show(game, *id, &one.shown);
                any = true;
                if matches!(self.steps.last(), Some(Step::Moved(last, _)) if last == id) {
                    self.steps.pop();
                }
            }
        }
        any
    }

    fn put(&mut self, game: &mut Game, stack: i32, place: Place, was: Option<u64>) {
        self.placing = Some(Placing { stack, place, was, waited: 0.0 });
        game.send(&housing::choose(stack));
    }

    /// Put a thing of the bag down before the player.
    fn put_ahead(&mut self, game: &mut Game, stack: i32) {
        let Some(home) = &self.home else { return };
        if home.count.max(0) as u32 >= home.most {
            return game.say(format!("This house is full: {} pieces.", home.most));
        }
        let (sin, cos) = game.player.yaw.sin_cos();
        let (feet, ahead) = (game.player.feet, Vec3::new(cos, 0.0, sin));
        // A little to the side, or the player would stand before it; and not into another piece.
        let spot = |side: f32| {
            let way = (ahead + Vec3::new(-sin, 0.0, cos) * side).normalize();
            let far = game.free(feet + Vec3::Y, way, AHEAD_M + 0.5) - 0.5;
            feet + way * far.clamp(0.0, AHEAD_M)
        };
        let taken = |at: &Vec3| home.pieces.values().any(|one| at.distance(one.shown.at.into()) < APART_M);
        let mut at = [0.5, -0.5, 1.5, -1.5].map(spot).into_iter().find(|at| !taken(at)).unwrap_or(spot(0.5));
        if self.grid {
            (at.x, at.z) = (snap(at.x, GRID_M), snap(at.z, GRID_M));
        }
        at = settle(game, inside(&home.areas, at), feet.y, 0.0);
        if at.distance(feet) > AHEAD_M * 2.0 {
            return game.say("You cannot decorate here. Go inside the yellow lines.");
        }
        // Its front to the player.
        let turn = snap((-ahead.x).atan2(-ahead.z), TURNS[self.turn].to_radians());
        let place = Place { at: inside(&home.areas, at).into(), turn: [turn, 0.0, 0.0], scale: 1.0 };
        self.put(game, stack, place, None);
    }

    /// The blocks before the first house are no item the server knows; it refuses to take them back.
    fn fixed(&self, piece: &Piece) -> bool {
        !self.items.definitions.contains_key(&piece.item)
    }

    fn take(&mut self, game: &mut Game, id: u64, undo: bool) {
        let piece = self.home.as_ref().and_then(|home| home.pieces.get(&id));
        if piece.is_none_or(|one| self.fixed(&one.piece)) {
            return game.say("This came with the house and cannot go into your bag.");
        }
        self.taking.insert(id, undo);
        self.waited = 0.0;
        game.send(&housing::take(id));
    }

    /// `ware`: a bag entry and its item.
    fn cover(&mut self, game: &mut Game, surface: Surface, ware: Option<(i32, i32)>, undo: bool) {
        self.covering = Some((surface, ware.map(|(_, item)| item), undo));
        self.waited = 0.0;
        game.send(&housing::cover(surface, ware.map(|(stack, _)| stack)));
    }

    /// A bag entry of this item, of this colour if there is one.
    fn owned(&self, item: i32, tint: i32) -> Option<i32> {
        let mine = || self.items.stacks.values().filter(|stack| stack.item == item && stack.at_hand() > 0);
        mine().find(|stack| stack.tint == tint).or_else(|| mine().next()).map(|stack| stack.id)
    }

    fn undo(&mut self, game: &mut Game) {
        let gone = "That is not in your bag any more.";
        match self.steps.pop() {
            Some(Step::Placed(id)) => self.take(game, id, false),
            Some(Step::Moved(id, place)) => self.shift(game, id, place, false),
            Some(Step::Taken(piece)) => match self.owned(piece.item, piece.tint) {
                Some(stack) => self.put(game, stack, piece.place, Some(piece.id)),
                None => game.say(gone),
            },
            Some(Step::Covered(surface, None)) => self.cover(game, surface, None, false),
            Some(Step::Covered(surface, Some(item))) => match self.owned(item, 0) {
                Some(stack) => self.cover(game, surface, Some((stack, item)), false),
                None => game.say(gone),
            },
            None => {}
        }
    }

    /// In the list of houses while it is open: the lines of the world wait behind a window.
    fn tell(&mut self, game: &mut Game, note: &'static str) {
        if game.is_open(HOUSES) { self.note = Some(note) } else { game.say(note) }
    }

    fn hear(&mut self, game: &mut Game, news: News) {
        match &news {
            News::Houses(houses) => self.houses = Some(houses.clone()),
            News::Refused(why) => {
                self.entering = None;
                let why = match why {
                    1 => "That house does not exist any more.",
                    3 => "That house cannot be opened: a part of the game is missing.",
                    _ => "You may not go into that house.",
                };
                self.tell(game, why);
            }
            News::Inside { id, name, most, areas } => {
                self.leave_home();
                self.entering = None;
                self.home = Some(Home { id: *id, name: *name, most: *most, areas: areas.clone(), ..Home::default() });
            }
            News::Placeable(items) => {
                self.placeable = items.iter().copied().collect();
                self.sorted = None;
            }
            _ => {}
        }
        let Some(home) = &mut self.home else { return };
        match news {
            News::State { editing, pieces } => {
                (home.editing, home.count) = (editing, pieces);
                if !editing {
                    (self.chosen, self.grab) = (None, None);
                }
            }
            News::Piece(piece) => {
                let Place { at: [x, y, z], turn: [turn, ..], .. } = piece.place;
                log::info!(
                    "{} stands at {x:.2} {y:.2} {z:.2}, turned {:.0}",
                    self.items.name(piece.item),
                    turn.to_degrees()
                );
                // What only stands in houses is not in the table yet.
                if !self.items.definitions.contains_key(&piece.item) && self.described.insert(piece.item) {
                    game.send(&items::describe(piece.item));
                }
                let new = home.pieces.insert(piece.id, Standing::new(piece)).is_none();
                if let Some(placing) = self.placing.filter(|_| new) {
                    self.placed(piece.id, placing);
                }
            }
            News::Gone(id) => {
                let gone = home.pieces.remove(&id);
                self.chosen = self.chosen.filter(|chosen| *chosen != id);
                if let (Some(gone), Some(true)) = (gone, self.taking.remove(&id)) {
                    self.step(Step::Taken(gone.piece));
                }
            }
            News::Moved { actor, at, turn } => {
                let moved = home.pieces.iter_mut().find(|(id, _)| housing::actor(**id) == actor);
                let Some((id, one)) = moved else { return };
                (one.piece.place.at, one.piece.place.turn) = (at, turn);
                let (name, [x, y, z]) = (self.items.name(one.piece.item), at);
                log::info!("{name} moved to {x:.2} {y:.2} {z:.2}, turned {:.0}", turn[0].to_degrees());
                (one.sent, one.waited) = (one.sent.saturating_sub(1), 0.0);
                let held = self.grab.is_some() && self.chosen == Some(*id);
                if one.sent == 0 && !held {
                    one.revert();
                    show(game, *id, &one.shown);
                }
            }
            News::Chosen(stack) => {
                if let Some(placing) = self.placing.filter(|placing| placing.stack as u32 == stack) {
                    game.send(&housing::place(placing.stack, &placing.place));
                }
            }
            News::Full => {
                self.placing = None;
                game.say("This house is full.");
            }
            News::Finish { look, .. } => {
                // One for each part of the walls or the floor; the first says that it worked.
                let Some((surface, item, undo)) = self.covering.take() else {
                    return self.recognise(game, &look.unwrap_or_default().0);
                };
                let before = std::mem::replace(&mut self.covers[surface as usize], item);
                if undo {
                    self.step(Step::Covered(surface, before));
                    game.say(UNSEEN);
                }
            }
            _ => {}
        }
    }

    /// What was on a wall or floor before this visit: the item whose picture has the texture's name.
    fn recognise(&mut self, game: &Game, texture: &str) {
        let Some(name) = texture.strip_suffix(".dds") else { return };
        let Ok(sets) = game.cast.library.read_loose("Resources/Images/ImageSets.txt") else { return };
        let sets = String::from_utf8_lossy(&sets);
        let set = |line: &str| {
            let mut cells = line.split('^');
            let id = cells.next()?.parse::<i32>().ok()?;
            (cells.next()? == name).then_some(id)
        };
        let Some(icon) = sets.lines().find_map(set) else { return };
        let surface = if name.contains("_wall_") { Surface::Wall } else { Surface::Floor };
        let item = self.items.stacks.values().map(|stack| stack.item).find(|item| self.items.icon(*item) == icon);
        self.covers[surface as usize] = item;
    }

    /// The new piece stands. One that Undo brought back has a new number, which older steps must know.
    fn placed(&mut self, id: u64, placing: Placing) {
        (self.placing, self.chosen) = (None, Some(id));
        let Some(was) = placing.was else { return self.step(Step::Placed(id)) };
        for step in &mut self.steps {
            match step {
                Step::Placed(old) | Step::Moved(old, _) if *old == was => *old = id,
                _ => {}
            }
        }
    }

    /// What of the bag a house can use, by name.
    fn sort(&mut self) {
        /// Item categories: wallpaper, floors, and those of the server's `housing_fixtures.json`.
        const WALL: i32 = 59;
        const FLOOR: i32 = 51;
        const FURNITURE: [i32; 6] = [52, 53, 54, 56, 57, 147];
        if self.sorted == Some(self.items.version) {
            return;
        }
        self.sorted = Some(self.items.version);
        let ware = |stack: &Stack| {
            let what = self.items.definitions.get(&stack.item)?;
            let tab = match (what.kind, what.category) {
                _ if self.placeable.contains(&stack.item) => 0,
                (1, category) if FURNITURE.contains(&category) => 0,
                (17, WALL) => 1,
                (17, FLOOR) => 2,
                _ => return None,
            };
            let (count, item) = (stack.at_hand(), stack.item);
            (count > 0).then(|| Ware {
                name: self.items.name(stack.item),
                stack: stack.id,
                item,
                icon: what.icon,
                tints: [stack.tint, what.icon_tint],
                count,
                tab,
            })
        };
        let mut wares: Vec<_> = self.items.stacks.values().filter_map(ware).collect();
        wares.sort();
        self.wares = wares;
    }

    // --- on the screen ---

    fn list(&mut self, game: &mut Game, ui: &mut Ui) {
        let mut body = ui.window("My houses", Vec2::new(560.0, 420.0));
        if !std::mem::replace(&mut self.asked, true) {
            game.send(&housing::houses());
        }
        let high = ui.measure(body.size().x, LATER);
        ui.paragraph(body.bottom(high), FAINT, LATER);
        body.bottom(GAP);
        if let Some(note) = self.note {
            ui.text(body.top(28.0), GOLD, note);
        }
        if self.home.is_some() {
            if ui.button(body.top(ROW), "Leave this house") {
                game.send(&housing::leave());
                game.close(HOUSES);
            }
            body.top(GAP);
        }
        let Some(houses) = self.houses.as_ref().filter(|houses| !houses.is_empty()) else {
            let words = if game.client.is_none() { "Not connected." } else { "Looking for your houses..." };
            return ui.text(body.top(ROW), FAINT, words);
        };
        let (here, entering) = (self.home.as_ref().map(|home| home.id), self.entering.map(|(id, _)| id));
        let mut go = None;
        ui.list("housing.list", body, houses.len(), 64.0, |ui, i, row| {
            let house = &houses[i];
            let right = if here == Some(house.id) {
                "You are here".into()
            } else if entering == Some(house.id) {
                "Going in...".into()
            } else {
                format!("{} pieces", house.pieces.max(0))
            };
            if ui.item(row, Some(&Icon::Image(house.icon)), &label(house.name), &right) {
                go = Some(house.id);
            }
        });
        match go {
            Some(id) if here == Some(id) => game.close(HOUSES),
            Some(_) if here.is_some() => self.note = Some("Leave this house first."),
            Some(id) if entering.is_none() => {
                (self.entering, self.note) = (Some((id, 0.0)), None);
                game.send(&housing::enter(id));
            }
            _ => {}
        }
    }

    fn tray(&mut self, game: &mut Game, ui: &mut Ui) {
        const CELL: Vec2 = Vec2::new(96.0, 104.0);
        const EMPTY: &str = "There is no furniture in your bag. What you buy, win or take back from a house is here.";
        self.sort();
        let mut body = ui.window("Decorate", Vec2::new(640.0, 460.0));
        ui.tabs(body.top(ROW), &["Furniture", "Walls", "Floors"], &mut self.tab);
        body.top(GAP);
        let wares: Vec<&Ware> = self.wares.iter().filter(|ware| ware.tab == self.tab).collect();
        // The walls and floors begin with what the house was built with.
        let own = usize::from(self.tab > 0);
        if wares.is_empty() && own == 0 {
            ui.paragraph(body, FAINT, EMPTY);
            return;
        }
        if own > 0 {
            ui.text(body.bottom(24.0), FAINT, UNSEEN);
        }
        let on = self.tab.checked_sub(1).and_then(|surface| self.covers[surface]);
        let mut picked = None;
        ui.grid("housing.tray", body, wares.len() + own, CELL, |ui, i, cell| {
            let mut cell = cell.shrink(3.0);
            let ware = i.checked_sub(own).map(|i| wares[i]);
            let name = ware.map_or("Built-in", |ware| &ware.name);
            let words = cell.bottom(18.0);
            let icon = ware.map(|ware| Icon::item(ware.icon, ware.tints[0], ware.tints[1]));
            let chosen = own > 0 && on == ware.map(|ware| ware.item);
            if ui.tile(cell, icon.as_ref(), ware.map_or(0, |ware| ware.count), chosen, name) {
                picked = Some(ware.map(|ware| (ware.stack, ware.item)));
            }
            ui.line(words, Face::Body, 11.0, WHITE, name, 0.5);
        });
        let Some(picked) = picked else { return };
        game.close(TRAY);
        match (self.tab, picked) {
            (0, Some((stack, _))) => self.put_ahead(game, stack),
            (1, picked) => self.cover(game, Surface::Wall, picked, true),
            (_, picked) => self.cover(game, Surface::Floor, picked, true),
        }
    }

    fn options(&mut self, game: &mut Game, ui: &mut Ui) {
        let mut body = ui.window("House options", Vec2::new(480.0, 380.0));
        let Some(home) = &self.home else { return };
        let words = format!("{}: {} of {} pieces", label(home.name), home.count, home.most);
        ui.text(body.top(28.0), GOLD, &words);
        body.top(GAP);
        if ui.button(body.top(ROW), if self.grid { "Stick to a grid: on" } else { "Stick to a grid: off" }) {
            self.grid = !self.grid;
        }
        body.top(GAP);
        if ui.button(body.top(ROW), &format!("One turn: {} degrees", TURNS[self.turn])) {
            self.turn = (self.turn + 1) % TURNS.len();
        }
        body.top(GAP);
        let words = if self.sure { "Yes, take everything (no undo)" } else { "Take everything back" };
        let loose = |(id, one): (&u64, &Standing)| (!self.fixed(&one.piece)).then_some(*id);
        let pieces: Vec<u64> = home.pieces.iter().filter_map(loose).collect();
        if ui.button_if(!pieces.is_empty(), body.top(ROW), words) && std::mem::replace(&mut self.sure, true) {
            self.steps.clear();
            // The server takes everything or nothing, and nothing if one piece came with the house.
            if pieces.len() == self.home.as_ref().map_or(0, |home| home.pieces.len()) {
                game.send(&housing::take_all());
            } else {
                pieces.into_iter().for_each(|id| self.take(game, id, false));
            }
            game.close(OPTIONS);
        }
        body.top(GAP);
        ui.paragraph(body, FAINT, LATER);
    }

    /// The finger on the chosen piece.
    fn carry(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some((id, one)) = self.chosen() else {
            self.grab = None;
            return;
        };
        let at = Vec3::from(one.shown.at);
        let handle = handle(&game.view, at).map(|(middle, reach)| Rect::around(middle, Vec2::splat(reach * 2.0)));
        let Some(rect) = self.grab.map(|grab| grab.rect).or(handle) else { return };
        let Some(finger) = ui.drag(rect) else {
            // The finger was lost, not lifted: the piece stays where it was seen last.
            if self.grab.take().is_some() {
                self.shift(game, id, one.shown, true);
            }
            return;
        };
        let (eye, level) = (game.view.eye, at.y);
        if self.grab.is_none() {
            if finger.tap {
                // Perhaps for a piece beside this one.
                self.chosen = self.nearest(game, finger.at);
                return;
            }
            if finger.dropped || finger.at.distance(finger.from) < 6.0 {
                return;
            }
            let Some(start) = on_level(eye, game.view.ray(finger.from), level) else { return };
            self.grab = Some(Grab { rect, offset: at - start });
        }
        let (Some(grab), Some(home)) = (self.grab, &mut self.home) else { return };
        if let Some(point) = on_level(eye, game.view.ray(finger.at), level) {
            let mut to = point + grab.offset;
            if self.grid {
                (to.x, to.z) = (snap(to.x, GRID_M), snap(to.z, GRID_M));
            }
            // As high above the floor there as it was above the floor here.
            let base = game.floor(at, 0.3).unwrap_or(at.y);
            to = settle(game, inside(&home.areas, to), base, at.y - base);
            let place = Place { at: inside(&home.areas, to).into(), ..one.shown };
            if let Some(one) = home.pieces.get_mut(&id) {
                one.shown = place;
            }
            show(game, id, &place);
        }
        if finger.dropped {
            self.grab = None;
            if let Some((id, one)) = self.chosen() {
                self.shift(game, id, one.shown, true);
            }
        }
    }

    /// The buttons for the chosen piece.
    fn tools(&mut self, game: &mut Game, ui: &mut Ui) {
        const NAMES: [&str; 5] = ["< Turn", "Turn >", "Up", "Down", "Take"];
        const WIDE: f32 = 62.0;
        let Some((id, one)) = self.chosen() else { return };
        let mut row = ui.slot(Edge::Bottom, Vec2::new(5.0 * (WIDE + GAP) - GAP, ROW));
        let mut pressed = None;
        for (i, name) in NAMES.iter().enumerate() {
            if ui.button(row.left(WIDE), name) {
                pressed = Some(i);
            }
            row.left(GAP);
        }
        let title = ui.slot(Edge::Bottom, Vec2::new(300.0, 20.0));
        let name = if self.fixed(&one.piece) { "Part of the house".into() } else { self.items.name(one.piece.item) };
        ui.line(title, Face::Bold, 14.0, GOLD, &name, 0.5);
        let mut place = one.shown;
        let turn = TURNS[self.turn].to_radians();
        match pressed {
            Some(0) => place.turn[0] = wrapped(place.turn[0] - turn),
            Some(1) => place.turn[0] = wrapped(place.turn[0] + turn),
            Some(2) => place.at[1] += RAISE_M,
            Some(3) => {
                // Not into the floor.
                let floor = game.floor(Vec3::from(place.at), 0.3).unwrap_or(f32::MIN);
                place.at[1] = (place.at[1] - RAISE_M).max(floor.min(place.at[1]));
            }
            Some(4) => return self.take(game, id, true),
            _ => return,
        }
        if let Some(home) = &self.home {
            place.at = inside(&home.areas, place.at.into()).into();
        }
        self.shift(game, id, place, true);
    }

    /// The edge of the ground that can be decorated.
    fn border(&self, game: &mut Game) {
        const COLOR: [f32; 4] = [1.0, 0.86, 0.35, 0.8];
        let (eye, high) = (game.view.eye, game.player.feet.y + 0.06);
        for [a, b] in self.home.iter().flat_map(|home| &home.areas) {
            let corners = [[a[0], a[2]], [b[0], a[2]], [b[0], b[2]], [a[0], b[2]]];
            let corners = corners.map(|[x, z]| Vec3::new(x, high, z));
            for i in 0..4 {
                game.paint().line(eye, corners[i], corners[(i + 1) % 4], 0.08, COLOR);
            }
        }
    }
}

/// What the items' table and the houses are made of.
const WANTS: [Op; 18] = {
    let mut all = [Op::Family(0); 18];
    let mut i = 0;
    while i < 18 {
        all[i] = if i < 15 { Items::WANTS[i] } else { housing::WANTS[i - 15] };
        i += 1;
    }
    all
};

impl Feature for Housing {
    fn name(&self) -> &'static str {
        "housing"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if !self.items.read(packet)
            && let Some(news) = housing::read(packet)
        {
            self.hear(game, news);
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => self.leave_home(),
            // The server's stand-in for a wall or floor of the house, not a person.
            Event::Added(actor) if housing::is_surface(actor.guid) => game.cast.remove(actor.guid),
            // A refusal has no message of its own, only this line, which the player sees already. One in
            // other words is found by the time that passes.
            Event::System(line) if housing::refused(line) => {
                self.revert(game);
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        if let Some((_, waited)) = &mut self.entering {
            *waited += game.dt;
            if *waited > ENTER_S {
                self.entering = None;
                self.tell(game, "The house did not open. Try again.");
            }
        }
        let mut late = false;
        if let Some(placing) = &mut self.placing {
            placing.waited += game.dt;
            late = placing.waited > ANSWER_S;
        }
        if self.covering.is_some() || !self.taking.is_empty() {
            self.waited += game.dt;
            late |= self.waited > ANSWER_S;
        }
        for one in self.home.iter_mut().flat_map(|home| home.pieces.values_mut()).filter(|one| one.sent > 0) {
            one.waited += game.dt;
            late |= one.waited > ANSWER_S;
        }
        if late && self.revert(game) {
            game.say(NO_ANSWER);
        }
        match self.chosen() {
            Some((_, one)) => {
                let ring = Shape::Ring(0.7, [GOLD[0], GOLD[1], GOLD[2], 0.9]);
                game.mark("chosen", On::Place(one.shown.at.into()), ring);
            }
            None => game.unmark("chosen"),
        }
        if self.editing() {
            self.border(game);
        }
    }

    fn tap(&mut self, game: &mut Game, at: Vec2, actor: Option<u64>) -> bool {
        let Some(home) = &self.home else { return false };
        let hit = home.pieces.keys().copied().find(|id| actor == Some(housing::actor(*id)));
        if !home.editing {
            // Furniture has nothing to say.
            return hit.is_some();
        }
        self.chosen = hit.or_else(|| self.nearest(game, at));
        true
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(home) = &self.home else { return };
        let names: &[&str] =
            if home.editing { &["Furniture", "Undo", "Options", "Done"] } else { &["Decorate", "Leave"] };
        // Down the side: what the server says stands at the top.
        let mut pressed = "";
        for name in names {
            let place = ui.slot(Edge::Right, Vec2::new(84.0, ROW));
            if ui.button_if(*name != "Undo" || !self.steps.is_empty(), place, name) {
                pressed = name;
            }
        }
        match pressed {
            "Decorate" => game.send(&housing::edit(true)),
            "Done" => game.send(&housing::edit(false)),
            "Leave" => game.send(&housing::leave()),
            "Furniture" => game.open(TRAY),
            "Options" => game.open(OPTIONS),
            "Undo" => self.undo(game),
            _ => {}
        }
        if self.editing() {
            self.tools(game, ui);
            self.carry(game, ui);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        match screen {
            TRAY => self.tray(game, ui),
            OPTIONS => self.options(game, ui),
            _ => self.list(game, ui),
        }
    }

    fn closed(&mut self, _: &mut Game, screen: &'static str) {
        match screen {
            HOUSES => (self.asked, self.note) = (false, None),
            OPTIONS => self.sure = false,
            _ => {}
        }
    }

    fn menu(&self) -> Option<Entry> {
        /// The picture of the first house.
        const CONDO: i32 = 38460;
        Some(Entry { label: "Houses", icon: Icon::Image(CONDO), screen: HOUSES })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREAS: [[[f32; 3]; 2]; 2] = [[[10.0, 0.0, 0.0], [0.0, 5.0, 10.0]], [[20.0, 0.0, 0.0], [30.0, 5.0, 10.0]]];

    #[test]
    fn pieces_stay_where_the_server_takes_them() {
        let within =
            |at: Vec3| AREAS.iter().any(|[a, b]| (0..3).all(|i| (a[i].min(b[i])..=a[i].max(b[i])).contains(&at[i])));
        assert_eq!(inside(&AREAS, Vec3::new(4.0, 1.0, 4.0)), Vec3::new(4.0, 1.0, 4.0));
        for at in [Vec3::splat(-50.0), Vec3::new(16.0, 9.0, 3.0), Vec3::new(400.0, 1.0, 40.0)] {
            assert!(within(inside(&AREAS, at)), "{at}");
        }
        assert!(inside(&AREAS, Vec3::new(16.0, 1.0, 3.0)).x > 19.0);
        // A flat or missing area does no harm.
        assert_eq!(inside(&[[[1.0; 3]; 2]], Vec3::ZERO), Vec3::ONE);
        assert_eq!(inside(&[], Vec3::ONE), Vec3::ONE);
    }

    #[test]
    fn a_finger_finds_the_level_of_the_piece() {
        let eye = Vec3::new(0.0, 4.0, 0.0);
        assert_eq!(on_level(eye, Vec3::new(1.0, -1.0, 0.0), 1.0), Some(Vec3::new(3.0, 1.0, 0.0)));
        assert_eq!(on_level(eye, Vec3::new(1.0, 1.0, 0.0), 1.0), None);
        assert_eq!(on_level(eye, Vec3::X, 1.0), None);
        assert!((wrapped(PI + 0.1) - (0.1 - PI)).abs() < 1e-5);
    }

    #[test]
    fn a_piece_that_came_back_keeps_its_history() {
        let place = Place::default();
        let steps = vec![Step::Placed(7), Step::Moved(7, place), Step::Placed(8)];
        let mut housing = Housing { steps, ..Housing::default() };
        housing.placed(9, Placing { stack: 1, place, was: Some(7), waited: 0.0 });
        assert_eq!(housing.steps, [Step::Placed(9), Step::Moved(9, place), Step::Placed(8)]);
        housing.placed(10, Placing { stack: 1, place, was: None, waited: 0.0 });
        assert_eq!((housing.steps.last(), housing.chosen), (Some(&Step::Placed(10)), Some(10)));
    }
}
