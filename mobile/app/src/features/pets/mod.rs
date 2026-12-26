//! The player's pets: calling them, their needs, feeding, brushing, stroking, a toy to fetch, tricks
//! drawn with a finger, names and clothes. The server walks the pet and decides what care is worth.
//!
//! There is no teaching on the server: a pet knows all tricks of its kind. What a player teaches here
//! is a favourite: a trick drawn well goes to one of the four places the server keeps for a pet, and
//! from there the pet does it at one tap.
use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    input::Disc,
    stage::{On, Shape, Shot},
    ui::{Edge, FAINT, GAP, ROW, Ui},
};
use draw::{Drawing, Grade, Shapes};
use freerealms_net::{
    Attachment, Event, text,
    wire::{
        Op,
        items::Items,
        pets::{self, FAVOURITES, Needs, News, Pet, kit},
        server::name_filter::star,
    },
};
use glam::{Vec2, Vec3};

mod draw;

/// All pets; one of them; and what can be done with it.
const LIST: &str = "list";
const PET: &str = "pet";
const HANDS: &str = "hands";
const TRICKS: &str = "tricks";
const DRAW: &str = "draw";
const CLOTHES: &str = "clothes";
const NAME: &str = "name";
const TOY_MARK: &str = "toy";

/// (R) The server ends a feed after 6 s and a trick after its animation; this is only for an answer
/// that never comes.
const PATIENCE_S: f32 = 25.0;
/// The nearest and farthest a toy flies (`pets.json` `follow`), with a little room.
const THROW_M: (f32, f32) = (9.0, 38.0);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Busy {
    Eating,
    /// Being brushed, with the seconds left.
    Brushed(f32),
    /// The toy is in the hand, and whether a place was tapped.
    Aiming(Option<Vec3>),
    /// A trick, or fetching the toy.
    Playing,
}

/// The two halves of a name, from `PetNames.txt`.
#[derive(Default)]
struct Names {
    lists: [Vec<String>; 2],
    chosen: [usize; 2],
}

impl Names {
    fn parse(table: &str) -> Self {
        let mut names = Self::default();
        for line in table.lines().filter(|line| !line.starts_with('#')) {
            let mut cells = line.split('^').skip(1).map(str::trim);
            let (Some(name), Some(part)) = (cells.next(), cells.next()) else { continue };
            let list = match part {
                "1" => &mut names.lists[0],
                "2" => &mut names.lists[1],
                _ => continue,
            };
            list.push(name.to_owned());
        }
        names
    }

    fn whole(&self) -> String {
        let half = |i: usize| self.lists[i].get(self.chosen[i]).map_or("", String::as_str);
        format!("{} {}", half(0), half(1)).trim().to_owned()
    }
}

/// A trick being drawn.
struct Lesson {
    trick: u32,
    drawing: Drawing,
    left: f32,
    /// A finger is on the board.
    touched: bool,
}

/// The hand on the pet: movement not told to the server yet.
#[derive(Default)]
struct Hand {
    at: Option<Vec2>,
    moved: f32,
    seconds: f32,
}

#[derive(Default)]
pub struct Pets {
    pets: Vec<Pet>,
    /// The one that is out, and its actor.
    out: Option<(u32, u64)>,
    /// Which way its actor faces.
    heading: f32,
    /// The one looked at.
    chosen: u32,
    items: Items,
    /// What it does, and for how long.
    busy: Option<(Busy, f32)>,
    hand: Hand,
    /// Which side the pet is looked at from.
    side: Option<Vec3>,
    /// It was asked to stay for that.
    stays: bool,
    lesson: Option<Lesson>,
    /// The favourite place the next trick goes to; none when all are taken.
    place: Option<usize>,
    shapes: Option<Shapes>,
    names: Option<Names>,
}

fn name(pet: &Pet) -> String {
    let given = Some(star(&pet.name)).filter(|name| !name.is_empty());
    given.or_else(|| text(pet.kind_name)).map_or_else(|| "Your pet".into(), |name| shown(&name))
}

/// Adoption items are called "Pet: Dog: Small Floppy: solid-tan"; the server shows such a pet as
/// "Small Floppy Dog" (`pets.rs`, `shown_item_name`).
fn shown(name: &str) -> String {
    let parts: Option<Vec<&str>> = name.strip_prefix("Pet: ").map(|rest| rest.split(": ").collect());
    match parts.as_deref() {
        Some([kind, breed, _]) => format!("{breed} {kind}"),
        _ => name.into(),
    }
}

fn trick_name(pet: &Pet, trick: u32) -> String {
    let name = pet.tricks.iter().find(|one| one.id == trick).and_then(|one| text(one.name));
    name.unwrap_or_else(|| "A trick".into())
}

/// The build of a model, small or longhair, from `Models.txt`.
fn build(game: &Game, model: i32) -> String {
    let table = game.cast.library.read_loose("Resources/Models.txt").unwrap_or_default();
    let table = String::from_utf8_lossy(&table);
    let row = table.lines().map(|line| line.split('^')).find_map(|mut row| {
        (row.next()?.parse() == Ok(model)).then(|| row.nth(6))?
    });
    row.unwrap_or_default().to_lowercase()
}

impl Pets {
    fn pet(&self, id: u32) -> Option<&Pet> {
        self.pets.iter().find(|pet| pet.id == id)
    }

    fn pet_mut(&mut self, id: u32) -> Option<&mut Pet> {
        self.pets.iter_mut().find(|pet| pet.id == id)
    }

    /// The pet that is out.
    fn active(&self) -> Option<&Pet> {
        self.pet(self.out?.0)
    }

    fn free(&self) -> bool {
        self.busy.is_none()
    }

    fn begin(&mut self, what: Busy) {
        self.busy = Some((what, 0.0));
    }

    /// What the kit of this pet has in a place, or else the first thing in the bag that fits there.
    fn kit_item(&self, pet: &Pet, place: usize) -> Option<i32> {
        let fits = |id: &i32| {
            self.items.what(*id).is_some_and(|what| {
                what.slot == place as i32 + kit::SLOT
                    && (what.kind == pets::KIT_TYPE || place == kit::TOY && what.kind == pets::WEARABLE_TYPE)
                    && pet.classes.contains(&what.class)
            })
        };
        let there = Some(pet.kit[place]).filter(|id| self.items.stacks.contains_key(id));
        let mut mine = self.items.stacks.values().filter(|stack| stack.at_hand() > 0).map(|stack| stack.id);
        there.or_else(|| mine.find(fits))
    }

    /// Put what is needed into the pet's kit. False when the bag does not have it.
    fn fit(&self, game: &Game, places: &[usize]) -> bool {
        let Some(pet) = self.active() else { return false };
        let found: Vec<_> = places.iter().map(|place| (*place, self.kit_item(pet, *place))).collect();
        if found.iter().any(|(_, item)| item.is_none()) {
            return false;
        }
        for (place, item) in found {
            if let Some(item) = item.filter(|item| pet.kit[place] != *item) {
                game.send(&pets::fit(pet.id, place, item));
            }
        }
        true
    }

    fn feed(&mut self, game: &mut Game) {
        let Some((pet, _)) = self.out else { return };
        if self.fit(game, &[kit::BOWL, kit::FOOD]) {
            game.send(&pets::feed(pet));
            self.begin(Busy::Eating);
        } else {
            game.say("You need a bowl and pet food for that. Pet shops sell them.");
        }
    }

    fn brush(&mut self, game: &mut Game) {
        let Some((pet, needs)) = self.active().map(|pet| (pet.id, pet.needs)) else { return };
        if needs.groom >= 99.5 {
            game.say("Your pet is clean already.");
        } else if self.fit(game, &[kit::SHAMPOO, kit::BRUSH]) {
            game.send(&pets::groom(pet));
            game.open(HANDS);
        } else {
            game.say("You need a brush and pet shampoo for that. Pet shops sell them.");
        }
    }

    fn take_toy(&mut self, game: &mut Game) {
        if self.fit(game, &[kit::TOY]) {
            game.send(&pets::take_toy());
            self.close_all(game);
        } else {
            game.say("You need a toy that can be thrown. Pet shops sell them.");
        }
    }

    fn close_all(&self, game: &mut Game) {
        for screen in [LIST, PET, HANDS, TRICKS, DRAW, CLOTHES, NAME] {
            game.close(screen);
        }
    }

    fn perform(&mut self, game: &mut Game, trick: u32) {
        // As the original does after a drawing, `UnlockPetTricksAfterGesture` (00cc7420).
        game.send(&pets::trick(trick));
        game.send(&pets::trick_drawn(trick));
        self.begin(Busy::Playing);
        self.close_all(game);
    }

    fn start_lesson(&mut self, game: &mut Game, trick: u32) {
        let shapes = self.shapes.get_or_insert_with(|| {
            let table = game.cast.library.read_loose("Resources/PetTrickGesturePoints.txt");
            table.map(|table| Shapes::parse(&String::from_utf8_lossy(&table))).unwrap_or_default()
        });
        let Some(drawing) = shapes.of(trick).map(Drawing::new) else {
            // Without the client's table there is nothing to draw.
            return self.perform(game, trick);
        };
        self.lesson = Some(Lesson { trick, drawing, left: draw::TIME_S, touched: false });
        game.open(DRAW);
    }

    fn end_lesson(&mut self, game: &mut Game) {
        let Some(lesson) = self.lesson.take() else { return };
        let grade = lesson.drawing.grade();
        game.say(match grade {
            Grade::Bad => "Your pet did not understand. Try again!",
            Grade::Fair => "Not bad! Your pet got it.",
            Grade::Good => "Good!",
            Grade::Great => "Great!",
        });
        game.close(DRAW);
        if grade == Grade::Bad {
            return;
        }
        if let (Some(place), Some(pet)) = (self.place.take(), self.active())
            && !pet.favourites.contains(&lesson.trick)
        {
            game.send(&pets::favourite(pet.id, place, lesson.trick));
        }
        self.perform(game, lesson.trick);
    }

    fn read(&mut self, game: &mut Game, news: News) {
        match news {
            News::List(pets, out) => {
                self.pets = pets;
                self.go(game, out);
            }
            News::Out(out) => self.go(game, out),
            News::Needs(pet, needs) => {
                if let Some(pet) = self.pet_mut(pet) {
                    pet.needs = needs;
                }
            }
            News::Favourite { pet, place, trick } => {
                if let Some(pet) = self.pet_mut(pet) {
                    pet.favourites[place] = trick;
                }
            }
            News::Kit { pet, place, item } => {
                if let Some(pet) = self.pet_mut(pet) {
                    pet.kit[place] = item;
                }
            }
            News::Eats => self.begin(Busy::Eating),
            News::Grooms(seconds) => {
                self.begin(Busy::Brushed(seconds.min(300) as f32));
                self.hand = Hand::default();
            }
            News::Free => {
                game.unmark(TOY_MARK);
                self.busy = None;
            }
            News::Trick(name) => {
                self.begin(Busy::Playing);
                if let Some(name) = text(name) {
                    game.say(format!("{name}!"));
                }
            }
            News::Aim => {
                self.begin(Busy::Aiming(None));
                game.say("Tap the ground where you want to throw the toy.");
            }
            News::CanGo(yes) => {
                let Some((Busy::Aiming(at), _)) = &mut self.busy else { return };
                let Some(place) = at.take() else { return };
                if yes {
                    game.send(&pets::throw_toy(place.to_array()));
                    self.begin(Busy::Playing);
                } else {
                    game.unmark(TOY_MARK);
                    game.say("Your pet cannot get there. Try another place, away from the last one.");
                }
            }
        }
    }

    /// Clothes of pets are made for a build, `pet_dog_<descriptor>_head_turban.adr`, which the cast does
    /// not know: name the file, and put `change` on or take it off.
    fn dress(&self, game: &mut Game, guid: u64, change: Option<Attachment>) {
        const BUILD: &str = "<descriptor>";
        let Some(person) = game.person(guid) else { return };
        let (mut actor, feet) = (person.actor.clone(), person.feet);
        let given = self.active().filter(|pet| !pet.name.is_empty() && pet.name != actor.name);
        // The server names the actor only when it comes.
        let renamed = given.map(|pet| actor.name.clone_from(&pet.name)).is_some();
        let known = change.is_none() && !renamed;
        if let Some(piece) = change {
            actor.attachments.retain(|worn| worn.slot != piece.slot);
            if !piece.model_name.is_empty() {
                actor.attachments.push(piece);
            }
        }
        if known && !actor.attachments.iter().any(|worn| worn.model_name.contains(BUILD)) {
            return;
        }
        let build = build(game, actor.model);
        for worn in &mut actor.attachments {
            worn.model_name = worn.model_name.replace(BUILD, &build);
        }
        (actor.position, actor.heading) = (feet.to_array(), self.heading);
        game.cast.add(actor);
    }

    /// The server says who is out.
    fn go(&mut self, game: &mut Game, out: Option<(u32, u64)>) {
        if self.out != out {
            (self.busy, self.lesson) = (None, None);
            game.unmark(TOY_MARK);
            for screen in [HANDS, TRICKS, DRAW, CLOTHES, NAME] {
                game.close(screen);
            }
        }
        self.out = out;
        if let Some((_, actor)) = out {
            self.dress(game, actor, None);
        }
    }

    /// The camera on the pet, from the side where its owner is not.
    fn look(&mut self, game: &mut Game) {
        let Some(person) = self.out.and_then(|(_, actor)| game.person(actor)) else { return };
        let (feet, high) = (person.feet, (person.top() - person.feet).y.clamp(0.3, 6.0));
        let side = *self.side.get_or_insert_with(|| {
            // From before its nose, on the side where the owner does not stand in the way.
            let away = (feet - game.player.feet).with_y(0.0).normalize_or(Vec3::X);
            let sides = [0.9, -0.9].map(|turn: f32| Vec3::new((self.heading + turn).sin(), 0.0, (self.heading + turn).cos()));
            if sides[0].dot(away) > sides[1].dot(away) { sides[0] } else { sides[1] }
        });
        let target = feet + Vec3::Y * high * 0.45;
        let way = (side + Vec3::Y * 0.45).normalize();
        let far = game.free(target, way, 1.2 + high * 1.6);
        game.shoot(Shot { eye: target + way * (far - 0.2).max(0.4), target, fov_y: 0.9, alone: None });
    }

    fn needs(ui: &mut Ui, mut place: Rect, needs: &Needs) {
        let rows = [
            ("Food", needs.food, [0.85, 0.5, 0.15, 1.0]),
            ("Clean", needs.groom, [0.2, 0.55, 0.9, 1.0]),
            ("Play", needs.play, [0.35, 0.7, 0.25, 1.0]),
        ];
        for (label, need, color) in rows {
            ui.bar(place.top(20.0), need / 100.0, color, &format!("{label} {need:.0}"));
            place.top(4.0);
        }
    }

    fn list(&mut self, game: &mut Game, ui: &mut Ui) {
        let body = ui.window("Pets", Vec2::new(520.0, 380.0));
        if self.pets.is_empty() {
            ui.paragraph(body, WHITE, "You do not have a pet yet. Pet shops and adoption centers have one for you.");
            return;
        }
        let mut opened = None;
        ui.list("pets", body, self.pets.len(), 56.0, |ui, i, row| {
            let pet = &self.pets[i];
            let out = self.out.is_some_and(|(id, _)| id == pet.id);
            if ui.item(row, Some(&Icon::Set(pet.icon)), &name(pet), if out { "with you" } else { "" }) {
                opened = Some(pet.id);
            }
        });
        if let Some(pet) = opened {
            self.chosen = pet;
            game.open(PET);
        }
    }

    fn page(&mut self, game: &mut Game, ui: &mut Ui) {
        const ACROSS: usize = 4;
        let Some(pet) = self.pet(self.chosen).cloned() else {
            game.close(PET);
            return;
        };
        let mut body = ui.window(&name(&pet), Vec2::new(560.0, 330.0));
        let mut head = body.top(72.0);
        let side = head.left(72.0);
        ui.icon(side, &Icon::Set(pet.icon));
        head.left(GAP);
        if pet.vanity {
            ui.paragraph(head, WHITE, "This pet is only for company. It needs nothing.");
        } else {
            Self::needs(ui, head, &pet.needs);
        }
        body.top(GAP);
        let out = self.out.is_some_and(|(id, _)| id == pet.id);
        let (cares, free) = (out && !pet.vanity, self.free());
        // The server ends brushing after its time only; until then the player may go on.
        let brushed = matches!(self.busy, Some((Busy::Brushed(_), _)));
        let labels = [
            (if out { "Send away" } else { "Call" }, true),
            ("Feed", cares && free),
            ("Brush", cares && (free || brushed)),
            ("Stroke", cares && free),
            ("Throw toy", cares && free),
            ("Tricks", cares && free && !pet.tricks.is_empty()),
            ("Clothes", cares),
            ("Name", out),
        ];
        let wide = (body.size().x + GAP) / ACROSS as f32;
        let mut pressed = None;
        for row in labels.chunks(ACROSS) {
            let mut line = body.top(ROW);
            body.top(GAP);
            for (label, on) in row {
                let mut place = line.left(wide);
                place.max.x -= GAP;
                if ui.button_if(*on, place, label) {
                    pressed = Some(*label);
                }
            }
        }
        match pressed {
            Some("Call") => {
                game.send(&pets::call(pet.id));
                self.close_all(game);
            }
            Some("Send away") => {
                game.send(&pets::send_away());
                self.close_all(game);
            }
            Some("Feed") => self.feed(game),
            Some("Brush") if brushed => game.open(HANDS),
            Some("Brush") => self.brush(game),
            Some("Stroke") => game.open(HANDS),
            Some("Throw toy") => self.take_toy(game),
            Some("Tricks") => {
                self.place = pet.favourites.iter().position(|trick| *trick == 0);
                game.open(TRICKS);
            }
            Some("Clothes") => game.open(CLOTHES),
            Some("Name") => game.open(NAME),
            _ => {}
        }
        if !out {
            ui.paragraph(body, FAINT, "Call your pet to look after it.");
            return;
        }
        let doing = match self.busy {
            Some((Busy::Eating, _)) => "Your pet is eating.",
            Some((Busy::Brushed(_), _)) => "Your pet waits to be brushed.",
            Some((Busy::Aiming(_), _)) => "The toy is in your hand. Tap the ground to throw it.",
            Some((Busy::Playing, _)) => "Your pet is playing.",
            None => "",
        };
        if !doing.is_empty() {
            ui.text(body.top(20.0), FAINT, doing);
        }
        // The tricks it was taught, at one tap.
        let mut line = body.top(ROW);
        for trick in pet.favourites.iter().copied().filter(|trick| *trick != 0) {
            let mut place = line.left(wide);
            place.max.x -= GAP;
            if ui.button_if(cares && free, place, &trick_name(&pet, trick)) {
                self.perform(game, trick);
            }
        }
    }

    fn tricks(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(pet) = self.active().cloned() else {
            game.close(TRICKS);
            return;
        };
        let mut body = ui.window("Tricks", Vec2::new(560.0, 380.0));
        ui.text(body.top(20.0), WHITE, "Draw a trick well and your pet learns it by heart. Choose its place:");
        body.top(4.0);
        let mut line = body.top(ROW);
        let wide = (line.size().x + GAP) / FAVOURITES as f32;
        for (i, trick) in pet.favourites.iter().enumerate() {
            let mut place = line.left(wide);
            place.max.x -= GAP;
            if self.place == Some(i) {
                ui.hud.rounded(Rect { min: place.min - 2.0, max: place.max + 2.0 }, 10.0, GOLD);
            }
            let label = if *trick == 0 { format!("Place {}", i + 1) } else { trick_name(&pet, *trick) };
            if ui.button(place, &label) {
                self.place = Some(i);
            }
        }
        body.top(GAP);
        let known: Vec<_> = pet.tricks.iter().filter(|trick| trick.known).collect();
        let mut chosen = None;
        ui.list("pets.tricks", body, known.len(), 52.0, |ui, i, row| {
            let trick = known[i];
            let taught = if pet.favourites.contains(&trick.id) { "by heart" } else { "draw" };
            if ui.item(row, Some(&Icon::Image(trick.icon)), &trick_name(&pet, trick.id), taught) {
                chosen = Some(trick.id);
            }
        });
        if let Some(trick) = chosen {
            self.start_lesson(game, trick);
        }
    }

    fn board(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(title) = self.lesson.as_ref().and_then(|lesson| Some(trick_name(self.active()?, lesson.trick)))
        else {
            game.close(DRAW);
            return;
        };
        let mut body = ui.window(&title, Vec2::new(640.0, 640.0));
        let Some(lesson) = &mut self.lesson else { return };
        ui.bar(body.top(18.0), lesson.left / draw::TIME_S, GOLD, "");
        body.top(GAP);
        let side = body.size().min_element();
        let board = Rect::around(body.center(), Vec2::splat(side));
        ui.hud.rounded(board, 12.0, [0.0, 0.0, 0.0, 0.35]);
        // The shapes reach to the rim of their square; leave room for the finger.
        let paper = board.shrink(side * 0.04);
        let on = |at: Vec2| paper.min + at * paper.size();
        let (dot, line) = ((side * 0.012).max(2.5), (side * 0.016).max(3.5));
        for at in lesson.drawing.shape() {
            ui.hud.disc(Disc { center: on(*at), radius: dot }, [1.0, 1.0, 1.0, 0.45], 0.0);
        }
        // The clock runs from the first touch.
        let started = !lesson.drawing.strokes.is_empty();
        if let Some(next) = lesson.drawing.next() {
            ui.hud.disc(Disc { center: on(next), radius: side * 0.045 }, GOLD, 3.0);
            if !started {
                ui.hud.label(on(next) - Vec2::Y * side * 0.09, Face::Bold, 14.0, GOLD, "Start here");
            }
        }
        for stroke in &lesson.drawing.strokes {
            for pair in stroke.windows(2) {
                let (from, to) = (on(pair[0]), on(pair[1]));
                let steps = (from.distance(to) / line).ceil().clamp(1.0, 200.0);
                for step in 0..=steps as u32 {
                    let disc = Disc { center: from.lerp(to, step as f32 / steps), radius: line };
                    ui.hud.disc(disc, [0.35, 0.85, 1.0, 1.0], 0.0);
                }
            }
        }
        let finger = ui.drag(board);
        if let Some(finger) = finger {
            let there = |at: Vec2| (at - paper.min) / paper.size();
            if !lesson.touched {
                lesson.drawing.touch(there(finger.from), true);
            }
            lesson.drawing.touch(there(finger.at), false);
        }
        lesson.touched = finger.is_some_and(|finger| !finger.dropped);
        if started {
            lesson.left -= game.dt;
        }
        if lesson.left <= 0.0 || lesson.drawing.next().is_none() {
            self.end_lesson(game);
        }
    }

    fn hands(&mut self, game: &mut Game, ui: &mut Ui) {
        /// The server counts a stroke of the hand every half second, and at most three points of
        /// brushing a second (`pets.json` `care.groom`).
        const EVERY_S: (f32, f32) = (0.3, 0.55);
        /// (R) What the original counts for a movement is not known; this makes an easy stroke, a
        /// finger's 600 points a second, worth all the server gives.
        const PER_POINT: f32 = 80.0;
        let Some((id, needs)) = self.active().map(|pet| (pet.id, pet.needs)) else {
            game.close(HANDS);
            return;
        };
        let brushing = match self.busy {
            Some((Busy::Brushed(left), _)) => Some(left),
            _ => None,
        };
        let safe = ui.safe();
        let wide = 230.0_f32.min(safe.size().x * 0.5);
        let mut rest = safe;
        let mut head = rest.top(84.0);
        let bars = head.left(wide);
        ui.panel(bars);
        Self::needs(ui, bars.shrink(8.0), &needs);
        if ui.button(Rect::new(Vec2::new(safe.max.x - 96.0, safe.min.y), Vec2::new(96.0, ROW)), "Done") {
            game.close(HANDS);
            return;
        }
        let words = match brushing {
            Some(left) => format!("Brush your pet with your finger: {:.0} s", left.max(0.0).ceil()),
            None => "Stroke your pet with your finger.".into(),
        };
        ui.line(rest.bottom(30.0), Face::Bold, 16.0, WHITE, &words, 0.5);
        let Some(finger) = ui.drag(rest).filter(|finger| !finger.dropped) else {
            self.hand.at = None;
            return;
        };
        self.hand.moved += self.hand.at.replace(finger.at).map_or(0.0, |before| before.distance(finger.at));
        self.hand.seconds += game.dt;
        ui.hud.disc(Disc { center: finger.at, radius: 26.0 }, [1.0, 1.0, 1.0, 0.35], 3.0);
        if self.hand.seconds < if brushing.is_some() { EVERY_S.0 } else { EVERY_S.1 } {
            return;
        }
        let hand = std::mem::replace(&mut self.hand, Hand { at: Some(finger.at), ..Hand::default() });
        if hand.moved > 8.0 {
            let time = (hand.seconds * 1000.0).min(10_000.0) as u32;
            game.send(&pets::stroke(brushing.is_some(), time, (hand.moved * PER_POINT) as u32));
            if brushing.is_none()
                && let Some(pet) = self.pet_mut(id)
            {
                // The server tells its count only now and then; it adds one.
                pet.needs.play = (pet.needs.play + 1.0).min(100.0);
            }
        }
    }

    fn clothes(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(pet) = self.active() else {
            game.close(CLOTHES);
            return;
        };
        let body = ui.window("Pet clothes", Vec2::new(560.0, 380.0));
        let place = |slot: i32| pets::CLOTHES.iter().position(|(one, _)| *one == slot);
        let mut mine: Vec<_> = self
            .items
            .stacks
            .values()
            .filter_map(|stack| {
                let what = self.items.definitions.get(&stack.item)?;
                let fits = what.kind == pets::WEARABLE_TYPE && pet.classes.contains(&what.class);
                Some((place(what.slot).filter(|_| fits)?, stack.id, what))
            })
            .collect();
        mine.sort_by_key(|(place, id, _)| (*place, *id));
        if mine.is_empty() {
            let words = "You have nothing that this pet can wear. Pet shops sell collars, hats and more.";
            ui.paragraph(body, WHITE, words);
            return;
        }
        let mut pressed = None;
        ui.list("pets.clothes", body, mine.len(), 56.0, |ui, i, row| {
            let (place, id, what) = mine[i];
            let label = format!("{}: {}", pets::CLOTHES[place].1, self.items.name(what.id));
            let on = pet.wears.contains(&id);
            if ui.item(row, Some(&Icon::Set(what.icon)), &label, if on { "take off" } else { "put on" }) {
                pressed = Some((!on, what.slot, id));
            }
        });
        if let Some((on, slot, item)) = pressed {
            game.send(&pets::wear(on, slot, item));
        }
    }

    fn naming(&mut self, game: &mut Game, ui: &mut Ui) {
        let names = self.names.get_or_insert_with(|| {
            let table = game.cast.library.read_loose("Resources/PetNames.txt");
            table.map(|table| Names::parse(&String::from_utf8_lossy(&table))).unwrap_or_default()
        });
        let mut body = ui.window("Name your pet", Vec2::new(560.0, 420.0));
        let mut end = body.bottom(ROW);
        body.bottom(GAP);
        let whole = names.whole();
        let give = end.right(140.0);
        ui.line(end, Face::Title, 20.0, GOLD, &whole, 0.0);
        if ui.button_if(!whole.is_empty(), give, "Give name") {
            game.send(&pets::rename(&whole));
            game.close(NAME);
        }
        let wide = (body.size().x - GAP) * 0.5;
        for (half, key) in ["pets.first", "pets.second"].into_iter().enumerate() {
            let column = body.left(wide);
            body.left(GAP);
            let (list, chosen) = (&names.lists[half], &mut names.chosen[half]);
            ui.list(key, column, list.len(), ROW, |ui, i, row| {
                let label = if list[i].is_empty() { "(nothing)" } else { &list[i] };
                if ui.item(row, None, label, if i == *chosen { "<" } else { "" }) {
                    *chosen = i;
                }
            });
        }
    }
}

impl Feature for Pets {
    fn name(&self) -> &'static str {
        "pets"
    }

    fn wants(&self) -> &'static [Op] {
        const COUNT: usize = Items::WANTS.len() + 2;
        const ALL: [Op; COUNT] = {
            let mut all = [pets::ALL; COUNT];
            all[COUNT - 1] = pets::EQUIPS;
            let mut i = 0;
            while i < Items::WANTS.len() {
                all[i] = Items::WANTS[i];
                i += 1;
            }
            all
        };
        &ALL
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if let Some(news) = pets::news(packet) {
            self.read(game, news);
        } else if let Some((actor, piece)) = pets::equips(packet) {
            if self.out.is_some_and(|(_, pet)| pet == actor) {
                self.dress(game, actor, Some(piece));
            }
        } else {
            self.items.read(packet);
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        let mine = |guid: &u64| self.out.is_some_and(|(_, pet)| pet == *guid);
        match event {
            Event::Zone(_) => (self.busy, self.lesson, self.side, self.stays) = (None, None, None, false),
            Event::Moved { guid, heading, .. } if mine(guid) => self.heading = *heading,
            Event::Added(actor) if mine(&actor.guid) => {
                self.heading = actor.heading;
                self.dress(game, actor.guid, None);
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        let (shapes, names) = (self.shapes.take(), self.names.take());
        *self = Self { shapes, names, ..Self::default() };
    }

    fn update(&mut self, game: &mut Game) {
        if let Some((busy, waited)) = &mut self.busy {
            *waited += game.dt;
            let most = match busy {
                Busy::Brushed(left) => {
                    *left -= game.dt;
                    *waited + *left + PATIENCE_S
                }
                _ => PATIENCE_S,
            };
            if *waited > most {
                self.busy = None;
                game.unmark(TOY_MARK);
            }
        }
        if game.is_open(HANDS) {
            // Once: the pet itself may still be on its way.
            if !std::mem::replace(&mut self.stays, true) {
                game.send(&pets::stay(true));
            }
            self.look(game);
        }
    }

    fn tap(&mut self, game: &mut Game, at: Vec2, actor: Option<u64>) -> bool {
        const REACH: f32 = 60.0;
        if let Some((Busy::Aiming(asked), _)) = self.busy {
            // The ground under the finger.
            let ray = game.view.ray(at);
            let far = game.free(game.view.eye, ray, REACH);
            if asked.is_some() || far >= REACH {
                return true;
            }
            let feet = game.player.feet;
            let way = (game.view.eye + ray * far - feet).with_y(0.0);
            let to = feet + way.normalize_or_zero() * way.length().clamp(THROW_M.0, THROW_M.1);
            if let Some(floor) = game.floor(to, 6.0) {
                let place = to.with_y(floor);
                game.mark(TOY_MARK, On::Place(place), Shape::Ring(0.7, GOLD));
                game.send(&pets::can_go(place.to_array()));
                self.begin(Busy::Aiming(Some(place)));
            }
            return true;
        }
        let mine = self.out.filter(|(_, pet)| actor == Some(*pet));
        if let Some((pet, _)) = mine {
            self.chosen = pet;
            game.open(PET);
        }
        mine.is_some()
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some((pet, _)) = self.out else { return };
        let place = ui.slot(Edge::TopRight, Vec2::new(64.0, ROW));
        if ui.button(place, "Pet") {
            self.chosen = pet;
            game.open(PET);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        match screen {
            LIST => self.list(game, ui),
            PET => self.page(game, ui),
            HANDS => self.hands(game, ui),
            TRICKS => self.tricks(game, ui),
            DRAW => self.board(game, ui),
            CLOTHES => self.clothes(game, ui),
            NAME => self.naming(game, ui),
            _ => {}
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if screen == HANDS && !game.is_open(HANDS) {
            (self.side, self.stays, self.hand) = (None, false, Hand::default());
            game.unshoot();
            game.send(&pets::stay(false));
        }
        if screen == DRAW && !game.is_open(DRAW) {
            self.lesson = None;
        }
    }

    fn menu(&self) -> Option<Entry> {
        let icon = self.pets.first().map_or_else(|| Icon::file("icon_category_pets_128.dds"), |pet| Icon::Set(pet.icon));
        Some(Entry { label: "Pets", icon, screen: LIST })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_two_lists() {
        let mut names = Names::parse("#KEY^NAME^PART_ID^\r\nA^ ^1^\r\nB^Big^1^\r\nC^Rex^2^\r\nD^Odd^3^\r\nbad\r\n");
        assert_eq!((names.lists[0].len(), names.lists[1].len(), names.whole().as_str()), (2, 1, "Rex"));
        names.chosen = [1, 0];
        assert_eq!(names.whole(), "Big Rex");
        names.chosen = [9, 9];
        assert_eq!(names.whole(), "");
        assert_eq!(shown("Pet: Dog: Small Floppy: solid-tan"), "Small Floppy Dog");
    }
}
