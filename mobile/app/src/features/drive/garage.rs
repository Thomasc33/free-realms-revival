//! The garage: the player's cars in a list, the chosen one on show, and its parts to change.
use super::vehicle::Body;
use crate::{
    feature::Game,
    hud::{Rect, WHITE},
    icons::Icon,
    input::Mode,
    stage::{On, Shape, Shot},
    ui::{FAINT, GAP, ROW, Ui},
};
use fr_driving::spec::Spec;
use freerealms_net::{
    text,
    wire::{
        garage::{self, Car, DERBY, KART, Message, slot},
        items::Items,
        kart::{self, Encounter},
    },
};
use glam::{Vec2, Vec3};

pub const SCREEN: &str = "garage";
/// (R) Seconds until an unanswered question goes out again.
const AGAIN: f32 = 2.0;
/// (R) Seconds in which the car on show turns round once.
const ROUND: f32 = 14.0;
/// (R) Seconds in which the server fits a part. It refuses without a word.
const FITS: f32 = 3.0;

#[derive(Default)]
pub struct Garage {
    cars: Vec<Car>,
    /// The chosen kart and derby car.
    chosen: [u32; 2],
    /// The server offers the way in; with its number, the way out.
    offered: bool,
    visit: Option<Encounter>,
    /// In the room, on this spot.
    inside: Option<Vec3>,
    shown: Option<(Spec, Body)>,
    /// The number of the car on show, 0 for none of the player's.
    showing: u32,
    /// The old one, to take off the stage.
    gone: Option<Body>,
    asked: f32,
    /// The bag, where the parts are.
    items: Items,
    /// Which item classes a vehicle takes.
    classes: Vec<(i32, i32)>,
    /// The page of the window: cars or parts.
    page: usize,
    /// The slot whose parts are listed.
    slot: Option<u32>,
    /// A part was asked for, this many seconds ago.
    fitting: Option<f32>,
}

fn list_width(screen: f32) -> f32 {
    (screen * 0.42).min(320.0)
}

impl Garage {
    pub fn hear(&mut self, game: &Game, packet: &[u8]) {
        self.items.read(packet);
        if garage::offered(packet) {
            // The way in shows the same details once more.
            self.offered = self.visit.is_none();
        } else if let (true, Some(visit)) = (self.offered, kart::entered(packet)) {
            // Nothing is asked at the door: go in.
            self.offered = false;
            self.visit = Some(visit);
            game.send(&kart::go(visit, game.me()));
        }
        if garage::RECORD.matches(packet) {
            if let Some((cars, chosen)) = garage::at_entry(packet) {
                (self.cars, self.chosen) = (cars, chosen);
            }
            return;
        }
        match garage::message(packet) {
            Some(Message::Cars(cars)) => self.cars = cars,
            Some(Message::Shown { definition, id, kind }) => {
                let Some((spec, _)) = Spec::read(definition) else { return };
                if let Some(chosen) = self.chosen.get_mut((kind as usize).wrapping_sub(1)) {
                    *chosen = id;
                }
                self.showing = id;
                let body = Body::new("show".into(), &spec);
                self.gone = self.shown.replace((spec, body)).map(|(_, body)| body);
            }
            Some(Message::Fitted { car, slot, item }) => {
                self.fitting = None;
                let car = self.cars.iter_mut().find(|one| one.id == car);
                if let Some(place) = car.and_then(|car| car.slots.get_mut(slot as usize)) {
                    *place = item;
                }
            }
            Some(Message::Decal(alias)) => {
                // It comes right behind its car.
                if let Some((spec, body)) = &mut self.shown
                    && let Some(decal) = spec.looks.paint.get_mut(1)
                {
                    *decal = alias.to_owned();
                    *body = Body::new("show".into(), spec);
                }
            }
            None => {}
        }
    }

    pub fn enter(&mut self, game: &mut Game, zone: &str) {
        self.shown = None;
        self.gone = None;
        self.inside = (zone == "sg_racing_garage").then_some(game.player.feet);
        self.asked = AGAIN;
        (self.page, self.slot, self.fitting) = (0, None, None);
        if self.inside.is_none() {
            self.visit = None;
        }
        if self.inside.is_some() {
            if self.classes.is_empty() {
                let table = game.cast.library.read_loose("Resources/VehicleItemClasses.txt");
                self.classes = table.map(|bytes| garage::classes(&String::from_utf8_lossy(&bytes))).unwrap_or_default();
            }
            game.take(Mode::Board);
            game.desk.show_me = false;
            game.open_beside(SCREEN);
        }
    }

    pub fn update(&mut self, game: &mut Game) {
        let Some(spot) = self.inside else { return };
        self.asked += game.dt;
        if let Some(waited) = &mut self.fitting {
            *waited += game.dt;
            if *waited > FITS {
                self.fitting = None;
                game.say("That part does not fit this car.");
            }
        }
        if self.shown.is_none() && self.asked > AGAIN {
            self.asked = 0.0;
            game.send(&garage::show());
        }
        if let Some(old) = self.gone.take() {
            old.remove(game);
        }
        // The room has only this: it comes back when the player closed it.
        if !game.is_open(SCREEN) {
            game.open_beside(SCREEN);
        }
        // (R) The server sends no room; the original's stands where the car does. Its lift would go
        // through the car, so it is left out.
        let room = "sg_garage_mainroom_01_encounter.adr";
        game.mark(room, On::Place(spot), Shape::Model { file: room.into(), yaw: 0.0, scale: 1.0 });
        // The car goes to the middle of what the list on the left leaves free.
        let (size, away, fov_y) = (game.view.size, 6.0, 1.0_f32);
        let covered = list_width(size.x) / size.x.max(1.0);
        let aside = Vec3::X * covered * away * (fov_y * 0.5).tan() * size.x / size.y.max(1.0);
        let eye = spot - aside + Vec3::new(0.0, 2.0, away);
        game.shoot(Shot { eye, target: spot - aside + Vec3::Y * 0.6, fov_y, alone: None });
        if let Some((spec, body)) = &self.shown {
            body.put_show(game, spec, spot, game.time / ROUND * std::f32::consts::TAU);
        }
    }

    pub fn screen(&mut self, game: &mut Game, ui: &mut Ui) {
        let safe = ui.safe();
        let size = Vec2::new(list_width(safe.size().x), (safe.size().y - 60.0).min(420.0));
        let place = Rect::new(safe.min + Vec2::new(0.0, 50.0), size);
        ui.panel(place);
        let mut body = place.shrink(10.0);
        if let Some(visit) = self.visit
            && ui.button(body.bottom(ROW), "Leave the garage")
        {
            game.send(&kart::quit(visit));
        }
        body.bottom(GAP);
        ui.tabs(body.top(ROW), &["Cars", "Parts"], &mut self.page);
        body.top(GAP);
        if self.cars.is_empty() {
            ui.paragraph(body, WHITE, "You have no car yet. Drive a race or a derby first: it brings you one.");
            return;
        }
        if self.page == 1 {
            return self.parts(game, ui, body);
        }
        self.slot = None;
        let mut wanted = None;
        ui.list("garage", body, self.cars.len(), ROW + 4.0, |ui, i, row| {
            let car = self.cars[i];
            let name = text(car.name).unwrap_or_else(|| format!("Car {}", car.id));
            let mine = if self.chosen.contains(&car.id) { "chosen" } else { "" };
            if ui.item(row, Some(&Icon::Set(car.icon)), &name, mine) {
                wanted = Some(car.id);
            }
        });
        if let Some(id) = wanted {
            // The server takes only the type that the car has; the wrong one of the two does nothing.
            for kind in [KART, DERBY] {
                game.send(&garage::select(id, kind));
            }
            game.send(&garage::show());
        }
    }

    /// The car on show, whose parts the server changes.
    fn car(&self) -> Option<&Car> {
        // Its number came last with the car itself.
        self.cars.iter().find(|car| car.id == self.showing)
    }

    /// The bag entries that fit into a slot of this car.
    fn fitting_parts(&self, car: &Car, slot: u32) -> Vec<u32> {
        let takes = |class: i32| self.classes.contains(&(car.vehicle, class));
        let fits = |id: i32| {
            let what = self.items.what(id)?;
            // A shoe has a slot of the same number.
            (what.slot == slot as i32 && takes(what.class)).then_some(id as u32)
        };
        let at_hand = self.items.stacks.values().filter(|stack| stack.at_hand() > 0);
        at_hand.filter_map(|stack| fits(stack.id)).collect()
    }

    fn part(&self, id: u32) -> Option<(Icon, String)> {
        let what = self.items.what(i32::try_from(id).ok()?)?;
        Some((Icon::Set(what.icon), self.items.name(what.id)))
    }

    fn parts(&mut self, game: &mut Game, ui: &mut Ui, mut body: Rect) {
        let Some(car) = self.car().copied() else {
            ui.paragraph(body, WHITE, "Choose one of your cars first.");
            return;
        };
        let Some(slot) = self.slot else {
            ui.list("garage.slots", body, slot::ALL.len(), ROW + 4.0, |ui, i, row| {
                let (slot, name) = slot::ALL[i];
                let part = self.part(car.slots[slot as usize]);
                let (icon, part) = part.map_or((None, "-".into()), |(icon, part)| (Some(icon), part));
                if ui.item(row, icon.as_ref(), name, &part) {
                    self.slot = Some(slot);
                }
            });
            return;
        };
        let name = slot::ALL.iter().find(|(one, _)| *one == slot).map_or("", |(_, name)| name);
        let mut head = body.top(ROW);
        if ui.button(head.left(70.0), "Back") {
            self.slot = None;
        }
        head.left(GAP);
        ui.text(head, WHITE, name);
        body.top(GAP);
        let now = car.slots[slot as usize];
        // Nothing, where that is allowed, and what the bag has.
        let mut choice: Vec<u32> = if slot::may_be_empty(slot) { vec![0] } else { Vec::new() };
        choice.extend(self.fitting_parts(&car, slot));
        if choice.is_empty() || choice == [0] && now == 0 {
            ui.paragraph(body, FAINT, "You have no part for this. The merchants at the speedways sell them.");
            return;
        }
        let mut wanted = None;
        ui.list("garage.parts", body, choice.len(), ROW + 4.0, |ui, i, row| {
            let id = choice[i];
            let (icon, name) = self.part(id).map_or((None, "Nothing".into()), |(icon, name)| (Some(icon), name));
            if ui.item(row, icon.as_ref(), &name, if id == now { "fitted" } else { "" }) && id != now {
                wanted = Some(id);
            }
        });
        if let Some(id) = wanted.filter(|_| self.fitting.is_none()) {
            game.send(&if id == 0 { garage::take_out(slot) } else { garage::fit(id) });
            self.fitting = Some(0.0);
        }
    }
}
