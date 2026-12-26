//! The Station Cash shop. Station Cash is a play currency here: the server gives it for playing, and
//! this screen shows only the balance and the prices that the server reports.
use super::{
    bag::{Figure, describe, icon, note, row, side_window_for, thousands, with, words},
    shop::REST_S,
};
use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    ui::{FAINT, GAP, ROW, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op,
        items::{Definition, Items},
        market::{self, Bundle, Shelf},
    },
};
use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

const MAIN: &str = "main";
/// The menu's button, which shows the whole shop.
const ALL: &str = "all";

const WANTS: [Op; Items::WANTS.len() + 7] = with([
    market::STORE,
    market::GROUPS,
    market::SHELVES,
    market::BALANCE,
    market::OWNED,
    market::ORDERED,
    market::DISPLAY,
]);

#[derive(Default)]
pub struct Market {
    items: Items,
    balance: Option<u32>,
    bundles: Vec<Bundle>,
    shelves: Vec<Shelf>,
    groups: HashMap<u32, u32>,
    owned: HashSet<u32>,
    /// The shelves that have something, a part after its whole, with how deep each lies.
    aisles: Vec<(u32, String, usize)>,
    aisle: usize,
    /// The bundles shown, by their place in `bundles`.
    shown: Vec<usize>,
    /// Who shows what is for sale, and that alone, after a click in the world.
    display: Option<(u64, Vec<u32>)>,
    chosen: Option<u32>,
    figure: Figure,
    asked: HashSet<u32>,
    /// The order on its way and how long the answer may take.
    waiting: Option<(u32, f32)>,
    /// No answer came: nothing is sold again until the server has told the balance.
    checking: bool,
    /// How long the button still rests after an answer.
    rest: f32,
    /// The last order's number.
    number: u32,
    news: Option<(String, bool)>,
}

impl Market {
    fn name(bundle: &Bundle) -> String {
        text(bundle.name).unwrap_or_else(|| "Something".into())
    }

    /// Whether a shelf is this one or a part of it.
    fn within(&self, mut shelf: u32, whole: u32) -> bool {
        // (R) Parts of parts of parts are as deep as the shop goes; a circle must end.
        for _ in 0..8 {
            if shelf == whole {
                return true;
            }
            match self.shelves.iter().find(|one| one.id == shelf) {
                Some(one) if one.parent != 0 => shelf = one.parent,
                _ => return false,
            }
        }
        false
    }

    /// Put the shelves in order and the chosen one's things on it.
    fn arrange(&mut self) {
        let shelf = |bundle: &Bundle| self.groups.get(&bundle.group).copied();
        // What the player's body has no model for is not offered.
        let fits = |bundle: &&Bundle| !bundle.items.iter().any(|(item, _)| self.items.lacks_model(*item));
        let used: HashSet<u32> = self.bundles.iter().filter(fits).filter_map(shelf).collect();
        let mut aisles = Vec::new();
        self.gather(0, 0, &used, &mut aisles);
        self.aisles = aisles;
        self.aisle = self.aisle.min(self.aisles.len().saturating_sub(1));
        let aisle = self.aisles.get(self.aisle).map(|(id, ..)| *id);
        let here = |bundle: &Bundle| match &self.display {
            Some((_, only)) => only.contains(&bundle.id),
            None => aisle.zip(self.groups.get(&bundle.group)).is_some_and(|(aisle, shelf)| self.within(*shelf, aisle)),
        };
        let shown = self.bundles.iter().enumerate().filter(|(_, bundle)| here(bundle) && fits(bundle));
        let shown = shown.map(|(at, _)| at).collect();
        self.shown = shown;
    }

    fn gather(&self, whole: u32, deep: usize, used: &HashSet<u32>, out: &mut Vec<(u32, String, usize)>) {
        let mut parts: Vec<&Shelf> = self.shelves.iter().filter(|shelf| shelf.parent == whole).collect();
        parts.sort_by_key(|shelf| (shelf.order, shelf.id));
        for shelf in parts {
            // The bound also ends a shelf that is a part of itself.
            if deep < 4 && used.iter().any(|one| self.within(*one, shelf.id)) {
                out.push((shelf.id, text(shelf.name).unwrap_or_else(|| "Other things".into()), deep));
                self.gather(shelf.id, deep + 1, used, out);
            }
        }
    }

    fn open(&mut self, game: &mut Game, display: Option<(u64, Vec<u32>)>) {
        self.chosen = display.as_ref().and_then(|(_, only)| only.first().copied());
        (self.display, self.news) = (display, None);
        game.send(&market::ask());
        game.send(&market::ask_owned());
        self.arrange();
        game.open(MAIN);
    }

    fn goods(&mut self, ui: &mut Ui, body: Rect) {
        if self.shown.is_empty() {
            let waits = self.bundles.is_empty();
            let why = if waits { "The shop has not shown its goods yet." } else { "There is nothing here now." };
            return ui.text(body.shrink(2.0), FAINT, why);
        }
        let key = format!("market.{}", self.aisles.get(self.aisle).map_or(0, |(id, ..)| *id));
        ui.list(&key, body, self.shown.len(), ROW, |ui, i, place| {
            let bundle = &self.bundles[self.shown[i]];
            let price = if self.owned.contains(&bundle.id) { "Yours".into() } else { thousands(bundle.price) };
            if row(ui, place, Some(&Icon::Set(bundle.icon)), &Self::name(bundle), &price) {
                (self.chosen, self.news) = (Some(bundle.id), None);
            }
        });
    }

    /// The names of the shelves; true when another was chosen.
    fn aisles(&mut self, ui: &mut Ui, body: Rect) -> bool {
        let before = self.aisle;
        ui.list("market.aisles", body, self.aisles.len(), ROW, |ui, i, mut place| {
            let (_, name, deep) = &self.aisles[i];
            place.left(14.0 * *deep as f32);
            if row(ui, place, None, name, if i == before { "<" } else { "" }) {
                self.aisle = i;
            }
        });
        self.aisle != before
    }

    /// The chosen bundle and the button that buys it.
    fn order(&mut self, game: &mut Game, ui: &mut Ui, mut body: Rect, bundle: &Bundle) {
        let one = bundle.items.first().filter(|_| bundle.items.len() == 1);
        let what = one.and_then(|(item, _)| self.items.definitions.get(item)).cloned();
        if what.is_none() && self.asked.insert(bundle.id) {
            game.send(&market::describe(bundle));
        }
        match &what {
            Some(what) => describe(ui, &mut body, &self.items, what, 0),
            None => {
                let mut head = body.top(48.0);
                ui.icon(head.left(48.0), &Icon::Set(bundle.icon));
                head.left(GAP);
                ui.line(head, Face::Bold, 16.0, WHITE, &Self::name(bundle), 0.0);
                body.top(GAP);
            }
        }
        let mine = self.owned.contains(&bundle.id);
        let lacks = bundle.price.saturating_sub(self.balance.unwrap_or(0));
        let on = !mine && self.balance.is_some() && lacks == 0 && self.waiting.is_none() && self.rest <= 0.0;
        let label = format!("Buy for {} Station Cash", thousands(bundle.price));
        if ui.button_if(on, body.bottom(ROW), &label) {
            // Rises with the clock, so it is new for ever without being kept.
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs() as u32);
            self.number = now.max(self.number.wrapping_add(1));
            game.send(&market::order(bundle, self.number));
            (self.waiting, self.news) = (Some((self.number, 6.0)), None);
        }
        body.bottom(GAP);
        let why = if mine {
            Some("You have this already.".into())
        } else if self.balance.is_some() && lacks > 0 {
            Some(format!("You need {} more Station Cash.", thousands(lacks)))
        } else {
            what.as_ref().filter(|what| what.slot != 0).and_then(|what| self.items.cannot_wear(what.id))
        };
        if let Some(why) = why {
            note(ui, &mut body, GOLD, &why);
        }
        if bundle.items.len() > 1 {
            ui.text(body.top(20.0), FAINT, "In this pack:");
            let high = 36.0 * bundle.items.len() as f32;
            let place = body.top(high.min(body.size().y));
            return ui.list("market.pack", place, bundle.items.len(), 36.0, |ui, i, place| {
                let (item, count) = bundle.items[i];
                row(ui, place, Some(&icon(&self.items, item, 0)), &self.items.name(item), &format!("x{count}"));
            });
        }
        match &what {
            Some(what) => words(ui, "market.words", body, what),
            None => {
                ui.paragraph(body, FAINT, &text(bundle.description).unwrap_or_default());
            }
        }
    }
}

impl Feature for Market {
    fn name(&self) -> &'static str {
        "market"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if self.items.read(packet) {
            return;
        }
        if let Some(balance) = market::balance(packet) {
            self.balance = Some(balance);
            if std::mem::take(&mut self.checking) {
                (self.waiting, self.rest) = (None, REST_S);
                let news = "The shop did not answer. Your balance and bag are up to date now: look at them first.";
                self.news = Some((news.into(), false));
            }
        } else if let Some(bundles) = market::store(packet) {
            self.bundles = bundles;
            self.arrange();
        } else if let Some(shelves) = market::shelves(packet) {
            self.shelves = shelves;
            self.arrange();
        } else if let Some(groups) = market::groups(packet) {
            self.groups = groups;
            self.arrange();
        } else if let Some(owned) = market::owned(packet) {
            self.owned = owned.into_iter().collect();
        } else if let Some(display) = market::display(packet) {
            self.open(game, Some(display));
        } else if let Some(answer) = market::ordered(packet) {
            // The balance of a late answer comes before it, so it may find nothing waiting.
            if self.number == answer.order {
                (self.waiting, self.checking, self.rest) = (None, false, REST_S);
                let paid = format!("Bought for {} Station Cash.", thousands(answer.paid));
                self.news = Some((answer.refusal.clone().unwrap_or(paid), answer.refusal.is_none()));
            }
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        self.figure.hear(game, event);
    }

    fn reset(&mut self) {
        // The next order's number must still be new.
        *self = Self { number: self.number, ..Self::default() };
    }

    fn update(&mut self, game: &mut Game) {
        self.rest = (self.rest - game.dt).max(0.0);
        if let Some((_, left)) = &mut self.waiting {
            *left -= game.dt;
            if *left <= 0.0 {
                *left = 6.0;
                self.checking = true;
                self.news = Some(("The shop does not answer. Checking your balance and bag...".into(), false));
                game.send(&market::ask());
            }
        }
    }

    fn menu(&self) -> Option<Entry> {
        // `icon_ui_stationcash_128`.
        Some(Entry { label: "Station Cash", icon: Icon::Image(797), screen: ALL })
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if screen == ALL {
            game.close(ALL);
            return self.open(game, None);
        }
        let person = self.display.as_ref().and_then(|(guid, _)| game.person(*guid));
        let title = person.map(|person| person.actor.name.clone()).filter(|name| !name.is_empty());
        let money = self.balance.map_or_else(|| "...".into(), |sc| format!("{} Station Cash", thousands(sc)));
        let (mut body, free, back) = side_window_for(ui, &title.unwrap_or_else(|| "Station Cash Shop".into()), &money);
        if back {
            game.close(MAIN);
        }
        if let Some((news, good)) = &self.news {
            note(ui, &mut body, if *good { [0.6, 1.0, 0.6, 1.0] } else { GOLD }, news);
        }
        // (R) What earns it is the server's to tune (`sc_rewards.json`); these are its kinds.
        note(ui, &mut body, FAINT, "Station Cash is play money. You earn it by playing: races, games, dungeons and quests. Nothing here costs real money.");
        let bundle = self.chosen.and_then(|id| self.bundles.iter().find(|bundle| bundle.id == id)).cloned();
        let only = bundle.as_ref().and_then(|bundle| bundle.items.first().filter(|_| bundle.items.len() == 1));
        let worn = only.and_then(|(item, _)| self.items.definitions.get(item));
        let fits = |what: &&Definition| what.fits(self.items.gender) && !self.items.lacks_model(what.id);
        let worn = worn.filter(fits).filter(|what| what.worn_look(0).is_some()).cloned();
        self.figure.try_on(game, worn.as_ref().map(|what| (what, 0)));
        let shelves = self.display.is_none();
        if worn.is_some() {
            let mut free = free;
            if shelves {
                let mut foot = free.overlap(&ui.safe());
                if ui.button(foot.bottom(ROW).left(130.0), "Shelves") {
                    self.chosen = None;
                }
                free.bottom(ui.screen.size.y - foot.max.y);
            }
            self.figure.show(game, ui, free);
        } else {
            game.unshoot();
            if shelves {
                let mut place = free.overlap(&ui.safe());
                place.max.x -= GAP;
                ui.panel(place);
                if self.aisles(ui, place.shrink(10.0)) {
                    self.chosen = None;
                    self.arrange();
                }
            }
        }
        if let Some(bundle) = &bundle {
            let side = body.right(body.size().x * 0.5);
            body.right(GAP);
            self.order(game, ui, side, bundle);
        }
        self.goods(ui, body);
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if screen == MAIN {
            self.figure.put_away(game);
        }
    }
}
