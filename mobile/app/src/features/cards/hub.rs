//! The card house: who is challenged and with which deck, the player's decks, the packs, and the end
//! of a duel. The table itself is `board.rs`.
use super::{
    board::{Rival, Table, cards_in, large},
    data::{ASPECT, Book, Data, Look, counted},
    words::Known,
};
use crate::{
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    ui::{Entry, FAINT, GAP, ROW, TEXT, Ui},
};
use fr_assets::tcg::Kind;
use freerealms_net::{
    text,
    wire::cards::{self, Deck, LEAST_CARDS, MOST_COPIES, News, STARTER, Service},
};
use glam::Vec2;
use std::{collections::BTreeMap, sync::Arc};

/// The practice run is number 38, which the PC's program has built in. (R) The files hold a Sam Potts
/// of the number 99999, with a deck for each side, and nothing else asks for her.
const PRACTICE: i32 = 38;
const SAM: i32 = 99_999;
/// Those after it are no opponents for everybody.
const LAST: i32 = 121;
/// The server pays for a duel that lasted this long, in seconds, with some room for the way there.
const PAYS_AFTER: f32 = 61.0;

const HELP: &str = "The first to score 12 cards wins. Every turn you draw two cards.

1. Drag one card to your corner, the inventory. Every card there gives you a coin each turn. Resources lie open there and go on helping.
2. Drag creatures into the three columns. They cost coins.
3. Drag a creature up: it hunts where nobody stands opposite and scores a card, or it attacks who stands there. It hunts past a stunned creature. Then it is zapped until your next turn.

In a battle both may play tricks and use stars, one for every card in the inventory. Then each flips a card: every gem on it adds one to the attacker's attack or the defender's defense, and gems of the right colours set off a creature's power-up. The stronger one stays. An attacker that wins scores a card; a tie destroys both.

Tap a card to read it and to see everything it can do. A card with an orange ! has a line that does nothing in this version of the game yet; tap it to see which.";

/// (R) So long the server may take to say what a win pays, in seconds. It answers in a few steps.
const ANSWERS_IN: f32 = 10.0;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    House,
    Rivals,
    Decks,
    Edit,
    Packs,
    Help,
}

struct Editing {
    /// The deck's name before; `None` for a new one.
    was: Option<String>,
    name: String,
    cards: BTreeMap<i32, i32>,
    tab: usize,
    changed: bool,
    /// Remove was pressed once.
    sure: bool,
    /// So was Back, with changes that are not saved.
    drops: bool,
}

/// What the server said to a win.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prize {
    /// Nothing yet.
    Asked,
    /// It counts, and paid these coins.
    Paid(u32),
    /// It does not count, or could not be saved.
    Refused,
    /// The line broke before the end, so the server was not asked.
    Unasked,
    /// No answer came.
    Unknown,
}

struct Ended {
    won: bool,
    tie: bool,
    kind: cards::Kind,
    prize: Prize,
    /// Too short to be paid.
    short: bool,
    /// How long it is over.
    seconds: f32,
}

impl Ended {
    fn title(&self) -> &'static str {
        match self {
            Self { tie: true, .. } => "Nobody won",
            Self { won: true, .. } => "You won!",
            _ => "You lost",
        }
    }

    /// A prize is only spoken of when the server has paid it.
    fn words(&self) -> String {
        if self.tie {
            return "The duel took too long, and both of you had the same score. A tie pays no prize.".into();
        }
        if !self.won {
            return "Your opponent won this time. A change of your deck may help.".into();
        }
        match self.prize {
            Prize::Unasked => "The line to the game's server broke during this duel, so it does not count and pays no prize.".into(),
            Prize::Unknown => "The game's server did not answer, so it is not sure that this win was saved. Your coins show it.".into(),
            Prize::Asked => "Your win is being saved...".into(),
            Prize::Refused if self.short => "A duel this short pays no prize.".into(),
            Prize::Refused => "This win could not be saved, so there is no prize for it.".into(),
            Prize::Paid(_) if self.kind == cards::Kind::Practice => "Well played! Practice pays no prize.".into(),
            Prize::Paid(0) => "Your win counts, but its coins could not be paid.".into(),
            Prize::Paid(coins) => format!("Your prize: {}.", counted(coins as i32, "coin")),
        }
    }
}

/// (R) Seconds from the loss of a line in a duel to the next login, after `lost` earlier ones.
fn waits(lost: u32) -> f32 {
    2f32.powi(lost.min(5) as i32)
}

struct Playing {
    table: Table,
    kind: cards::Kind,
    seconds: f32,
    /// How long the last look at the table has lasted.
    after: f32,
    /// How often the line was lost in this duel, and how long until the next login.
    lost: u32,
    again: Option<f32>,
}

impl Playing {
    fn new(table: Table, kind: cards::Kind) -> Self {
        Self { table, kind, seconds: 0.0, after: 0.0, lost: 0, again: None }
    }
}

#[derive(Default)]
pub struct Hub {
    page: Page,
    playing: Option<Playing>,
    ended: Option<Ended>,
    editing: Option<Editing>,
    /// Somebody chosen in the Card Hall.
    rival: Option<i32>,
    /// The deck to play with, by name.
    deck: String,
    looks: Option<i32>,
    /// New cards to show.
    won: Vec<i32>,
    buying: bool,
    /// A deck is being saved or removed, and the deck to play with after that.
    keeping: Option<String>,
    tells: Option<String>,
    /// Why the card service cannot be used.
    pub fault: Option<String>,
    /// The feature is to ask for a new ticket, or to leave the run.
    pub renew: bool,
    pub done: bool,
}

impl Hub {
    /// The run is over. The chosen deck stays chosen.
    pub fn leave(&mut self) {
        *self = Self { deck: std::mem::take(&mut self.deck), ..Self::default() };
    }

    pub fn hear(&mut self, news: News) {
        match news {
            News::Ready => (self.fault, self.buying) = (None, false),
            News::Won(cards) => {
                self.buying = false;
                self.won.extend(cards.iter().flat_map(|(card, count)| std::iter::repeat_n(*card, (*count).clamp(0, 9) as usize)));
            }
            News::Bought(true) => self.tells = None,
            News::Bought(false) => {
                self.buying = false;
                self.tells = Some("You could not buy this. You need more coins, or your collection is full.".into());
            }
            News::Settled(coins) => {
                if let Some(ended) = self.ended.as_mut().filter(|ended| matches!(ended.prize, Prize::Asked | Prize::Unknown)) {
                    ended.prize = coins.map_or(Prize::Refused, Prize::Paid);
                }
            }
            News::Kept(kept) => {
                let Some(deck) = self.keeping.take() else { return };
                if kept {
                    (self.deck, self.tells) = (deck, None);
                    if self.page == Page::Edit {
                        self.page = Page::Decks;
                    }
                } else {
                    self.tells = Some("This could not be saved. Your decks are as they were; try it again.".into());
                }
            }
            News::Both => {
                let Some(deck) = self.keeping.take() else { return };
                self.tells = Some(format!("{deck} is saved, but the old deck could not be removed. You have both now."));
                self.deck = deck;
                if self.page == Page::Edit {
                    self.page = Page::Decks;
                }
            }
            News::Lost(why) => {
                self.buying = false;
                if self.keeping.take().is_some() {
                    self.tells = Some("The line broke while your deck was being saved. Look at your decks to see if it is there.".into());
                }
                if let Some(ended) = self.ended.as_mut().filter(|ended| ended.prize == Prize::Asked) {
                    ended.prize = Prize::Unknown;
                }
                // A new login does not go on with this duel, but the card house needs one after it.
                if let Some(playing) = &mut self.playing {
                    playing.table.lose_prize();
                    playing.again = Some(waits(playing.lost));
                    playing.lost += 1;
                }
                self.fault = Some(why);
            }
        }
    }

    pub fn duelling(&self) -> bool {
        self.playing.is_some()
    }

    /// The phone's back key.
    pub fn back(&mut self) {
        self.tells = None;
        if let Some(playing) = &mut self.playing {
            playing.table.back();
        } else if self.looks.is_some() || self.ended.is_some() || !self.won.is_empty() {
            (self.looks, self.ended) = (None, None);
            self.won.clear();
        } else if self.page == Page::Edit {
            if let Some(editing) = self.editing.as_mut().filter(|editing| editing.changed && !editing.drops) {
                editing.drops = true;
                self.tells = Some("This deck is not saved. Go back once more to drop the changes.".into());
                return;
            }
            self.page = Page::Decks;
        } else if self.page != Page::House {
            self.page = Page::House;
        } else {
            self.done = true;
        }
    }

    pub fn update(&mut self, service: Option<&mut Service>, dt: f32) {
        /// Time to see the last card scored.
        const LINGER: f32 = 1.2;
        if let Some(ended) = &mut self.ended {
            ended.seconds += dt;
            if ended.prize == Prize::Asked && ended.seconds > ANSWERS_IN {
                ended.prize = Prize::Unknown;
            }
        }
        let Some(playing) = &mut self.playing else { return };
        playing.seconds += dt;
        playing.table.update(dt);
        if let Some(left) = &mut playing.again {
            *left -= dt;
            if *left <= 0.0 {
                (playing.again, self.renew) = (None, true);
            }
        }
        if let Some(winner) = playing.table.duel.winner {
            playing.after += dt;
            if playing.after > LINGER {
                self.end(service, winner == 0);
            }
        }
    }

    fn end(&mut self, service: Option<&mut Service>, won: bool) {
        let Some(playing) = self.playing.take() else { return };
        // The player goes back to the card house, which needs the line now.
        self.renew |= playing.again.is_some();
        let asked = match service.filter(|service| service.ready() && playing.table.pays()) {
            Some(service) => {
                service.end(playing.kind, won);
                true
            }
            None => false,
        };
        self.ended = Some(Ended {
            won,
            tie: playing.table.duel.tie,
            kind: playing.kind,
            prize: if asked { Prize::Asked } else { Prize::Unasked },
            short: playing.seconds <= PAYS_AFTER,
            seconds: 0.0,
        });
    }

    pub fn draw(&mut self, ui: &mut Ui, data: &mut Data, service: Option<&mut Service>, coins: u32, testing: bool) {
        if let Some(playing) = &mut self.playing {
            if playing.table.draw(ui, data, testing) {
                self.end(service, false);
            }
            return;
        }
        let screen = Rect { min: Vec2::ZERO, max: ui.screen.size };
        ui.cover(screen);
        ui.hud.rect(screen, [0.05, 0.13, 0.20, 1.0]);
        let mut room = ui.safe();
        let mut head = room.top(ROW);
        room.top(GAP);
        let book = match &data.book {
            Some(Ok(book)) => book.clone(),
            Some(Err(why)) => {
                let text = format!("The card game's files are not here, so it cannot be played. {why}");
                return self.stop(ui, head, room, &text, false);
            }
            None => return self.stop(ui, head, room, "Reading the cards...", false),
        };
        if let Some(ended) = &self.ended {
            let panel = Rect::around(room.center(), Vec2::new(360.0, 190.0).min(room.size()));
            ui.panel(panel);
            let mut inside = panel.shrink(16.0);
            let line = inside.top(40.0);
            ui.line(line, Face::Title, 30.0, GOLD, ended.title(), 0.5);
            let on = inside.bottom(ROW);
            ui.paragraph(inside, WHITE, &ended.words());
            if ui.button(on, "Continue") {
                self.ended = None;
            }
            return;
        }
        let service = match service {
            Some(service) if service.ready() && self.fault.is_none() => service,
            _ => {
                let fault = self.fault.clone();
                return self.stop(ui, head, room, fault.as_deref().unwrap_or("Looking for your cards..."), fault.is_some());
            }
        };
        if let Some(known) = self.looks.and_then(|id| book.cards.get(&id)) {
            return self.look(ui, data, service, known);
        }
        if !self.won.is_empty() {
            return self.new_cards(ui, data, &book, room, head);
        }
        let back = head.left(130.0);
        let purse = head.right(130.0);
        ui.line(purse, Face::Bold, 14.0, GOLD, &format!("{coins} coins"), 1.0);
        let title = match self.page {
            Page::House => "Card Duelist",
            Page::Rivals => "Whom do you duel?",
            Page::Decks => "Your decks",
            Page::Edit => "Change a deck",
            Page::Packs => "Card packs",
            Page::Help => "How to play",
        };
        ui.line(head, Face::Title, 22.0, GOLD, title, 0.5);
        if ui.button(back, if self.page == Page::House { "Leave" } else { "Back" }) {
            return self.back();
        }
        if let Some(text) = &self.tells {
            let high = ui.measure(room.size().x, text) + 4.0;
            let line = room.bottom(high);
            ui.paragraph(line, [1.0, 0.65, 0.5, 1.0], text);
        }
        match self.page {
            Page::House => self.house(ui, data, service, &book, room, testing),
            Page::Rivals => self.rivals(ui, data, &book, room),
            Page::Decks => self.decks(ui, service, room),
            Page::Edit => self.edit(ui, data, service, &book, room),
            Page::Packs => self.packs(ui, service, room, coins),
            Page::Help => {
                let high = ui.measure(room.size().x - 12.0, HELP);
                ui.scroll("help", room, high, |ui, rect| {
                    ui.paragraph(rect, WHITE, HELP);
                });
            }
        }
    }

    /// Nothing can be played now; there is always a way out.
    fn stop(&mut self, ui: &mut Ui, mut head: Rect, mut room: Rect, text: &str, again: bool) {
        let leave = head.left(130.0);
        if ui.button(leave, "Leave") {
            self.done = true;
        }
        let used = ui.paragraph(room, WHITE, text);
        room.top(used + GAP);
        let mut row = room.top(ROW);
        let button = row.left(160.0);
        if again && ui.button(button, "Try again") {
            (self.fault, self.renew) = (None, true);
        }
    }

    fn opponent(&self, service: &Service) -> Option<i32> {
        match service.opponent {
            Some(PRACTICE) => Some(SAM),
            Some(number) => Some(number),
            None => self.rival,
        }
    }

    fn house(&mut self, ui: &mut Ui, data: &mut Data, service: &mut Service, book: &Arc<Book>, room: Rect, testing: bool) {
        if !service.decks.iter().any(|deck| deck.name == self.deck) {
            self.deck = STARTER.into();
        }
        let rival = self.opponent(service).and_then(|number| book.opponents.get(&number));
        let mut rest = room;
        let mut left = rest.left(room.size().x * 0.5 - GAP);
        rest.left(GAP * 2.0);
        let line = left.top(26.0);
        ui.line(line, Face::Bold, 16.0, WHITE, rival.map_or("Choose somebody to duel", |rival| &rival.name), 0.5);
        if service.opponent.is_none() {
            let row = left.bottom(ROW);
            left.bottom(GAP);
            if ui.button(row, "Choose an opponent") {
                self.page = Page::Rivals;
            }
        }
        if let Some(rival) = rival {
            let side = left.size().min_element().min(170.0);
            data.face(ui, Rect::around(left.center(), Vec2::splat(side)), &rival.avatar);
        }
        let mut buttons = rest;
        let row = buttons.top(ROW + 10.0);
        buttons.top(GAP);
        if ui.button_if(rival.is_some(), row, "Duel")
            && let Some(rival) = rival
        {
            let kind = match service.opponent {
                Some(PRACTICE) => cards::Kind::Practice,
                Some(_) => cards::Kind::Challenge,
                None => cards::Kind::Skirmish,
            };
            let mine = service.decks.iter().find(|deck| deck.name == self.deck);
            let decks = [book.deck(mine.map_or(&[], |deck| &deck.cards)), book.deck(&rival.deck)];
            if decks.iter().any(|deck| deck.len() < LEAST_CARDS) {
                self.tells = Some(format!("This deck has fewer than {LEAST_CARDS} cards that are known here."));
                return;
            }
            service.begin(kind);
            // A test plays the same duel every time.
            let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let seed = if testing { 0x5EED } else { clock.map_or(1, |now| now.as_nanos() as u64) };
            let rival = Rival { name: rival.name.clone(), avatar: rival.avatar.clone() };
            self.playing = Some(Playing::new(Table::new(decks, rival, seed), kind));
            return;
        }
        let row = buttons.top(ROW);
        buttons.top(GAP);
        if ui.button(row, &format!("Deck: {}", self.deck)) {
            let at = service.decks.iter().position(|deck| deck.name == self.deck).map_or(0, |at| at + 1);
            self.deck = service.decks.get(at).or(service.decks.first()).map_or_else(String::new, |deck| deck.name.clone());
        }
        for (label, page) in [("Decks and cards", Page::Decks), ("Card packs", Page::Packs), ("How to play", Page::Help)] {
            let row = buttons.top(ROW);
            buttons.top(GAP);
            if ui.button(row, label) {
                (self.page, self.tells) = (page, None);
            }
        }
    }

    fn rivals(&mut self, ui: &mut Ui, data: &mut Data, book: &Arc<Book>, room: Rect) {
        let all: Vec<_> = book.opponents.iter().filter(|(number, _)| **number <= LAST).collect();
        ui.grid("hall", room, all.len(), Vec2::new((room.size().x - 8.0) * 0.333, 62.0), |ui, at, cell| {
            let (number, rival) = all[at];
            let mut cell = cell.shrink(3.0);
            let face = cell.left(56.0);
            cell.left(4.0);
            data.face(ui, face, &rival.avatar);
            let button = Rect::around(cell.center(), Vec2::new(cell.size().x, ROW));
            if ui.button(button, &format!("{number}. {}", rival.name)) {
                (self.rival, self.page) = (Some(*number), Page::House);
            }
        });
    }

    fn decks(&mut self, ui: &mut Ui, service: &mut Service, mut room: Rect) {
        let new = room.bottom(ROW);
        room.bottom(GAP);
        let decks = service.decks.clone();
        let mut open: Option<(&Deck, bool)> = None;
        ui.list("decks", room, decks.len(), ROW + 6.0, |ui, at, row| {
            let deck = &decks[at];
            if ui.item(row, None, &deck.name, &format!("{} cards", deck.cards.len())) {
                open = Some((deck, deck.name == STARTER));
            }
        });
        if ui.button(new, "New deck") {
            open = decks.first().map(|deck| (deck, true));
        }
        if let Some((deck, copy)) = open {
            let free = |name: &String| !decks.iter().any(|deck| &deck.name == name);
            let name = (1..).map(|number| format!("Deck {number}")).find(free).unwrap_or_default();
            let mut cards = BTreeMap::new();
            deck.cards.iter().for_each(|card| *cards.entry(*card).or_insert(0) += 1);
            self.editing = Some(Editing {
                was: (!copy).then(|| deck.name.clone()),
                name: if copy { name } else { deck.name.clone() },
                cards,
                tab: 0,
                changed: copy,
                sure: false,
                drops: false,
            });
            (self.page, self.tells) = (Page::Edit, None);
        }
    }

    fn edit(&mut self, ui: &mut Ui, data: &mut Data, service: &mut Service, book: &Arc<Book>, room: Rect) {
        let Some(editing) = &mut self.editing else {
            self.page = Page::Decks;
            return;
        };
        let mut rest = room;
        let mut side = rest.right((room.size().x * 0.24).clamp(150.0, 230.0));
        rest.right(GAP);
        let tabs = rest.top(ROW);
        rest.top(6.0);
        ui.tabs(tabs, &["In the deck", "Creatures", "Tricks", "Resources"], &mut editing.tab);
        let shown = |known: &Known| match editing.tab {
            0 => editing.cards.contains_key(&known.card.id),
            1 => known.card.kind == Kind::Creature,
            2 => known.card.kind == Kind::Trick,
            _ => known.card.kind == Kind::Resource,
        };
        let mut cards: Vec<&Arc<Known>> = service.cards.keys().filter_map(|id| book.cards.get(id)).filter(|known| shown(known)).collect();
        cards.sort_by_key(|known| (known.card.sphere, known.card.cost, known.card.title.clone()));
        let wide = if ui.compact() { 112.0 } else { 150.0 };
        let mut change = None;
        ui.grid(["deck", "creatures", "tricks", "resources"][editing.tab.min(3)], rest, cards.len(), Vec2::new(wide, wide / ASPECT + ROW), |ui, at, cell| {
            let known = cards[at];
            let id = known.card.id;
            let (used, have) = (editing.cards.get(&id).copied().unwrap_or(0), service.cards.get(&id).copied().unwrap_or(0));
            let mut cell = cell.shrink(3.0);
            let mut row = cell.bottom(ROW - 6.0);
            cell.bottom(3.0);
            data.card(ui, cell, known, Look { dim: used == 0, ..Look::default() });
            if ui.tapped(cell) {
                self.looks = Some(id);
            }
            let third = row.size().x * 0.36;
            let (less, more) = (row.left(third), row.right(third));
            ui.line(row, Face::Bold, 13.0, WHITE, &format!("{used}/{}", have.min(MOST_COPIES)), 0.5);
            if ui.button_if(used > 0, less, "-") {
                change = Some((id, -1));
            }
            if ui.button_if(used < have.min(MOST_COPIES), more, "+") {
                change = Some((id, 1));
            }
        });
        if let Some((id, by)) = change {
            self.tells = None;
            editing.change(id, by);
        }
        let count: i32 = editing.cards.values().sum();
        let field = side.top(ROW);
        side.top(6.0);
        let before = editing.name.clone();
        ui.entry("deck name", field, &mut editing.name, "Name of the deck", 24, (Entry::Word, TEXT));
        editing.changed |= before != editing.name;
        let line = side.top(20.0);
        let color = if count < LEAST_CARDS as i32 { [1.0, 0.6, 0.45, 1.0] } else { WHITE };
        ui.line(line, Face::Bold, 14.0, color, &format!("{count} cards"), 0.5);
        let line = side.top(16.0);
        ui.line(line, Face::Body, 12.0, FAINT, &format!("At least {LEAST_CARDS}"), 0.5);
        side.top(6.0);
        let row = side.top(ROW);
        side.top(6.0);
        let keeps = self.keeping.is_some();
        if ui.button_if(editing.changed && !keeps, row, if keeps { "Saving..." } else { "Save" }) {
            let deck = Deck {
                name: editing.name.clone(),
                cards: editing.cards.iter().flat_map(|(card, count)| std::iter::repeat_n(*card, (*count).max(0) as usize)).collect(),
            };
            let name = deck.name.trim().to_owned();
            match service.save(deck, editing.was.as_deref()) {
                Ok(()) => (self.keeping, self.tells) = (Some(name), None),
                Err(why) => self.tells = Some(why),
            }
            return;
        }
        if let Some(was) = editing.was.clone() {
            let row = side.top(ROW);
            if ui.button_if(!keeps, row, if editing.sure { "Yes, remove it" } else { "Remove" }) {
                if editing.sure {
                    service.remove(&was);
                    (self.keeping, self.tells) = (Some(self.deck.clone()), None);
                } else {
                    editing.sure = true;
                }
            }
        }
    }

    /// A card of the collection, large.
    fn look(&mut self, ui: &mut Ui, data: &mut Data, service: &Service, known: &Known) {
        let id = known.card.id;
        let have = service.cards.get(&id).copied().unwrap_or(0).min(MOST_COPIES);
        let mut buttons = Vec::new();
        if self.page == Page::Edit
            && let Some(editing) = &self.editing
        {
            let used = editing.cards.get(&id).copied().unwrap_or(0);
            if used < have {
                buttons.push((1, "Put one in the deck"));
            }
            if used > 0 {
                buttons.push((-1, "Take one out"));
            }
        }
        let labels: Vec<&str> = buttons.iter().map(|(_, label)| *label).collect();
        let Some(pressed) = large(ui, data, known, Look::default(), &labels) else { return };
        self.looks = None;
        if let (Some(at), Some(editing)) = (pressed, &mut self.editing) {
            editing.change(id, buttons[at].0);
        }
    }

    fn packs(&mut self, ui: &mut Ui, service: &mut Service, mut room: Rect, coins: u32) {
        let text = "Packs cost coins that you earn by playing. A booster has ten cards, one of them rare. A starter deck has forty. A card with an orange ! has a line that does nothing here yet.";
        let used = ui.paragraph(room, WHITE, text);
        room.top(used + GAP);
        if service.packs.is_empty() {
            ui.text(room, FAINT, "Nothing is for sale here.");
        }
        let packs = service.packs.clone();
        let mut buy = None;
        ui.list("packs", room, packs.len(), ROW + 8.0, |ui, at, row| {
            let pack = packs[at];
            let mut row = row.shrink(3.0);
            let price = row.right(130.0);
            row.right(GAP);
            ui.line(row, Face::Bold, 15.0, WHITE, &text_of(pack.name), 0.0);
            let enough = i64::from(coins) >= i64::from(pack.coins) && !self.buying;
            if ui.button_if(enough, price, &format!("{} coins", pack.coins)) {
                buy = Some(pack.item);
            }
        });
        if let Some(item) = buy {
            (self.buying, self.tells) = (true, None);
            service.buy(item);
        }
    }

    fn new_cards(&mut self, ui: &mut Ui, data: &mut Data, book: &Book, mut room: Rect, head: Rect) {
        ui.line(head, Face::Title, 22.0, GOLD, "New cards!", 0.5);
        let on = room.bottom(ROW);
        room.bottom(GAP);
        let known: Vec<_> = self.won.iter().filter_map(|id| book.cards.get(id)).collect();
        cards_in(room, known.len(), |at, place| {
            data.card(ui, place, known[at], Look::default());
            if ui.tapped(place) {
                self.looks = Some(known[at].card.id);
            }
        });
        if ui.button(on, "Put them in the collection") {
            self.won.clear();
        }
    }
}

impl Editing {
    fn change(&mut self, card: i32, by: i32) {
        let count = self.cards.entry(card).or_insert(0);
        *count = (*count + by).clamp(0, MOST_COPIES);
        if *count == 0 {
            self.cards.remove(&card);
        }
        (self.changed, self.sure, self.drops) = (true, false, false);
    }
}

fn text_of(id: i32) -> String {
    text(id).unwrap_or_else(|| "Card pack".into())
}

#[cfg(test)]
mod tests {
    use super::{super::words::tests::card, *};

    #[test]
    fn a_prize_is_promised_only_when_the_server_paid_it() {
        let deck = || vec![Arc::new(card(1, Kind::Creature, [1; 3], [0; 4], "")); 40];
        let ended = |hub: &Hub| hub.ended.as_ref().map(Ended::words).unwrap_or_default();
        let play = |hub: &mut Hub, kind| {
            let table = Table::new([deck(), deck()], Rival::default(), 7);
            hub.playing = Some(Playing { seconds: 100.0, ..Playing::new(table, kind) });
        };
        let mut hub = Hub::default();
        play(&mut hub, cards::Kind::Skirmish);
        hub.hear(News::Lost("gone".into()));
        assert!(!hub.renew && hub.playing.as_ref().is_some_and(|playing| !playing.table.pays()));
        // A login that is refused again and again is tried ever more slowly.
        let tries = [0; 3].map(|_| {
            let mut frames = 0;
            while !std::mem::take(&mut hub.renew) {
                hub.update(None, 0.5);
                frames += 1;
            }
            hub.hear(News::Lost("refused".into()));
            frames
        });
        assert!(tries.is_sorted_by(|a, b| a < b), "{tries:?}");
        // A new login in the middle of it does not make it count again.
        hub.hear(News::Ready);
        hub.end(None, true);
        assert!(ended(&hub).contains("pays no prize"));

        let settled = |kind, short, news| {
            let mut hub = Hub::default();
            hub.ended = Some(Ended { won: true, tie: false, kind, prize: Prize::Asked, short, seconds: 0.0 });
            hub.hear(news);
            ended(&hub)
        };
        let skirmish = cards::Kind::Skirmish;
        assert_eq!(settled(skirmish, false, News::Settled(Some(25))), "Your prize: 25 coins.");
        assert!(settled(skirmish, false, News::Settled(None)).contains("could not be saved"));
        assert!(settled(skirmish, true, News::Settled(None)).contains("this short"));
        assert!(settled(skirmish, false, News::Lost("gone".into())).contains("not sure"));
        assert!(settled(cards::Kind::Practice, false, News::Settled(Some(0))).contains("Practice pays no prize"));
    }

    #[test]
    fn a_deck_that_was_not_saved_stays_open() {
        let mut hub = Hub { page: Page::Edit, keeping: Some("New".into()), deck: "Old".into(), ..Hub::default() };
        hub.hear(News::Kept(false));
        assert!(hub.page == Page::Edit && hub.tells.is_some() && hub.deck == "Old" && hub.keeping.is_none());
        hub.keeping = Some("New".into());
        hub.hear(News::Kept(true));
        assert!(hub.page == Page::Decks && hub.tells.is_none() && hub.deck == "New");
        (hub.page, hub.keeping) = (Page::Edit, Some("Newer".into()));
        hub.hear(News::Both);
        assert!(hub.page == Page::Decks && hub.deck == "Newer" && hub.tells.is_some_and(|tells| tells.contains("both")));
    }
}
