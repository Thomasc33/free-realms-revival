//! What stands out in the world: the signs the server puts over heads, and the way to the next goal.
use super::{
    log::{Book, Now},
    opening::{self, Need},
};
use crate::{
    feature::Game,
    icons::Icon,
    input::Mode,
    library::Library,
    stage::{On, Shape},
};
use freerealms_net::wire::quests::Sign;
use glam::Vec3;
use std::collections::{BTreeMap, BTreeSet};

/// Rows of `NotificationImages.txt` the server uses for a quest to begin and one to end
/// (`data/content/quest_markers.json`).
const BEGIN: i32 = 2;
const END: i32 = 6;
/// (R) How far away an icon over a head still says something, and how large it is.
const SEEN: f32 = 70.0;
const SIZE: f32 = 30.0;
/// (R) An actor this near a place of the story is the one meant: some are bound to others of the
/// world under the same name.
const NEAR: f32 = 15.0;
const EVERY_S: f32 = 0.25;
/// Signs of more actors than this are not kept.
const MOST: usize = 4096;

/// Where the player should go now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub place: Vec3,
    pub guid: Option<u64>,
}

#[derive(Default)]
pub struct Signs {
    /// By actor, from the server.
    over: BTreeMap<u64, Sign>,
    /// `Images.txt` id by row of `NotificationImages.txt`.
    images: Option<BTreeMap<i32, i32>>,
    shown: BTreeSet<String>,
    wait: f32,
    pub target: Option<Target>,
    /// What the player is after: the quest and its goal.
    aim: Option<(i32, i32)>,
    /// Who was chosen when that began.
    old: Option<u64>,
    /// Who was chosen for the player since. Whoever they choose after that stays; when that is nobody,
    /// the one at the goal is chosen again.
    turned: Option<u64>,
}

fn aim(now: &Now) -> (i32, i32) {
    match now {
        Now::Quest(quest) => (quest.id, quest.goals.iter().find(|goal| !goal.done()).map_or(0, |goal| goal.id)),
        Now::Next(stage) => (stage.quest, -1),
    }
}

/// Whether the one at the goal, this far away, takes the place of the one who is chosen: whether that
/// was before the goal, and how far they are, if they are still there. `done`: it was chosen before.
/// Nobody chosen in a fight means the next enemy, so there it is not chosen again.
fn turns(done: bool, fight: bool, target: f32, chosen: Option<(bool, Option<f32>)>) -> bool {
    match chosen {
        Some(_) if done => false,
        None if done => !fight,
        Some((old, Some(away))) => away > NEAR || old && away > target,
        _ => true,
    }
}

/// The picture on top of each row; the others are the disc behind it.
fn images(library: &Library) -> BTreeMap<i32, i32> {
    let bytes = library.read_loose("Resources/NotificationImages.txt").unwrap_or_default();
    parse(&String::from_utf8_lossy(&bytes))
}

fn parse(table: &str) -> BTreeMap<i32, i32> {
    let mut top = BTreeMap::new();
    for line in table.lines() {
        let mut cells = line.split('^').map(|cell| cell.parse::<i32>().ok());
        if let (Some(Some(id)), Some(Some(image)), Some(Some(layer))) = (cells.next(), cells.next(), cells.next()) {
            let best = top.entry(id).or_insert((layer, image));
            *best = (*best).max((layer, image));
        }
    }
    top.into_iter().map(|(id, (_, image))| (id, image)).collect()
}

impl Signs {
    pub fn put(&mut self, signs: Vec<Sign>) {
        for sign in signs {
            if self.over.len() < MOST || self.over.contains_key(&sign.guid) {
                self.over.insert(sign.guid, sign);
            }
        }
    }

    pub fn take_away(&mut self, guid: u64) {
        self.over.remove(&guid);
    }

    /// Nobody of the old place is here.
    pub fn clear(&mut self) {
        (self.wait, self.target, self.old, self.turned) = (0.0, None, None, None);
        self.over.clear();
        self.shown.clear();
    }

    /// Those on the map: what the server marks, and where.
    pub fn picture(&mut self, library: &Library, image: i32) -> Option<Icon> {
        let images = self.images.get_or_insert_with(|| images(library));
        images.get(&image).map(|image| Icon::Image(*image))
    }

    pub fn update(&mut self, game: &mut Game, book: &Book) {
        self.wait -= game.dt;
        if self.wait > 0.0 {
            return;
        }
        self.wait = EVERY_S;
        let aim = book.now().map(|now| aim(&now));
        if aim != self.aim {
            (self.aim, self.old, self.turned) = (aim, game.desk.selected, None);
        }
        self.target = target(game, book);
        let mut marks: Vec<(String, On, Shape)> = Vec::new();
        for sign in self.over.values().filter(|sign| !sign.flat && sign.image > 0).copied().collect::<Vec<_>>() {
            if game.distance(sign.guid).is_some_and(|away| away < SEEN)
                && let Some(icon) = self.picture(&game.cast.library, sign.image)
            {
                marks.push((format!("sign {}", sign.guid), On::Actor(sign.guid), Shape::Icon(icon, SIZE)));
            }
        }
        if let Some(target) = self.target {
            marks.push(("way".into(), On::Place(target.place), Shape::Beam(16.0, [1.0, 0.82, 0.25, 0.30])));
            marks.push(("here".into(), On::Place(target.place), Shape::Ring(1.3, [1.0, 0.82, 0.25, 0.9])));
            // Somebody of the story has no sign from the server.
            let guid = target.guid.filter(|guid| {
                let signed = |other: &u64| game.person(*other).is_some_and(|one| one.feet.distance(target.place) < 1.0);
                !self.over.contains_key(guid) && !self.over.keys().any(signed)
            });
            let image = match book.now() {
                Some(Now::Next(_)) => BEGIN,
                _ => END,
            };
            if let (Some(guid), Some(icon)) = (guid, self.picture(&game.cast.library, image)) {
                marks.push(("sign".into(), On::Actor(guid), Shape::Icon(icon, SIZE)));
            }
        }
        let names: BTreeSet<_> = marks.iter().map(|(name, ..)| name.clone()).collect();
        for gone in self.shown.difference(&names) {
            game.unmark(gone);
        }
        for (name, on, shape) in marks {
            game.mark(name, on, shape);
        }
        self.shown = names;
        // Whoever it is about is chosen when the player comes to them, and again when nobody is.
        let Some(guid) = self.target.and_then(|target| target.guid) else {
            self.turned = None;
            return;
        };
        let chosen = game.desk.selected.map(|one| (Some(one) == self.old, game.distance(one)));
        // Not `Desk::mode`, which is another one while a window is open.
        let fight = game.desk.modes.now().1 == Mode::Fight;
        if turns(self.turned == Some(guid), fight, game.distance(guid).unwrap_or(f32::MAX), chosen) {
            (game.desk.selected, game.desk.offered) = (Some(guid), Some(guid));
        }
        if game.desk.selected == Some(guid) {
            self.turned = Some(guid);
        }
    }
}

/// `None` when nobody knows, or when it is in another place than the player.
fn target(game: &Game, book: &Book) -> Option<Target> {
    // (R) From here the target itself is chosen, not only its place shown.
    const REACH: f32 = 10.0;
    let now = book.now()?;
    let zone = game.desk.zone.as_ref()?.id;
    let (place, guid) = match now.need() {
        Some(Need::At(who)) => {
            // The whole story is in the open world.
            let (name, place) = opening::person(who).filter(|_| zone == 0)?;
            let near = |name: &str| {
                let guid = game.cast.find(name, place);
                guid.and_then(|guid| game.person(guid)).filter(|person| person.feet.distance(place) < NEAR)
            };
            // Plants and rocks have another name in the world: then whoever stands there.
            let near = near(name).or_else(|| near(""));
            near.map_or((place, None), |person| (person.feet, Some(person.actor.guid)))
        }
        Some(_) => return None,
        None => {
            let Now::Quest(quest) = now else { return None };
            let pin = book.pin.filter(|pin| pin.quest == quest.id && pin.zone == zone)?;
            let person = game.person(pin.guid);
            person.map_or((Vec3::from(pin.place), None), |person| (person.feet, Some(pin.guid)))
        }
    };
    let guid = guid.filter(|guid| game.distance(*guid).is_some_and(|away| away < REACH));
    Some(Target { place, guid })
}

#[cfg(test)]
mod tests {
    use crate::feature::{Desk, Follow};

    /// The Hero's Journal lies a few steps from Darkthorne, who was chosen for the talk before.
    #[test]
    fn who_is_at_the_goal_goes_before_an_old_choice_farther_away() {
        let turns = |target, chosen| super::turns(false, false, target, chosen);
        assert!(turns(2.0, Some((true, Some(6.0)))) && !turns(8.0, Some((true, Some(3.0)))));
        // Somebody chosen since then stays, unless the player left them.
        assert!(!turns(2.0, Some((false, Some(6.0)))) && turns(2.0, Some((false, Some(16.0)))));
        assert!(turns(2.0, None) && turns(2.0, Some((false, None))));
    }

    /// A tap on the ground chose nobody, and the button said DANCE beside the one of the quest.
    #[test]
    fn who_is_at_the_goal_is_chosen_again_when_nobody_is() {
        let turns = |chosen| super::turns(true, false, 2.0, chosen);
        assert!(turns(None));
        // Somebody the player taps stays chosen, also one farther away than the goal.
        assert!(!turns(Some((false, Some(6.0)))) && !turns(Some((false, Some(16.0)))));
    }

    /// Beside the one of the quest the next attacker got no ring, and the button said TALK.
    #[test]
    fn who_is_at_the_goal_gives_way_to_a_fight() {
        assert!(!super::turns(true, true, 2.0, None) && super::turns(false, true, 2.0, None));
        // The first blow comes before the fight: whoever was chosen for the player gives way, their own choice not.
        let mut desk = Desk::new(Follow { yaw: 0.0, pitch: 0.0, distance: 5.0 });
        assert!(desk.free());
        (desk.selected, desk.offered) = (Some(7), Some(7));
        assert!(desk.free());
        desk.offered = None;
        assert!(!desk.free());
    }

    #[test]
    fn the_top_layer_is_the_picture() {
        let table = "#ID^IMAGE_ID^LAYER_ORDER^\n1^371^2^0.3^\n1^369^0^0.7^\n2^20^2^\nx\n3^\n";
        assert_eq!(super::parse(table).into_iter().collect::<Vec<_>>(), [(1, 371), (2, 20)]);
    }
}
