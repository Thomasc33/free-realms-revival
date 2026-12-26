//! Card Duelist. On the PC it is a program of its own beside the game; here it is a screen.
//!
//! An opponent is chosen from the menu or met in the world. The game then offers a run, whose start
//! window is `movie/lifecycle.rs`'s; from its Go to its end this feature has the whole screen: the
//! card house ([`hub`]) with the player's decks and packs, and the table ([`board`]). The server
//! keeps cards, decks and prizes (`wire::cards`); the duel is played here ([`rules`], [`ai`]).
mod ai;
mod board;
mod data;
mod deck_words;
mod decks;
mod effects;
mod hub;
mod instead;
mod laws;
mod phrases;
mod rules;
mod words;

use crate::{
    feature::{Entry, Feature, Game},
    hud::{Rect, WHITE},
    icons::Icon,
    ui::{GAP, ROW, Ui},
    worlds,
};
use data::Data;
use freerealms_net::{Event, wire::{
    Op,
    cards::{self, Service},
    items::Items,
    minigame::{self, News, Offer, kind},
    portal,
}};
use glam::Vec2;
use hub::Hub;

/// Everybody one can challenge from the menu.
const MAIN: &str = "main";
/// The card house and the table, while a run goes on.
const PLAY: &str = "play";

/// Why the card game is closed, when the player did not close it.
const GONE: &str = "gone";
/// The server ends the world's session after a minute without the app; coming back is a new one.
const AWAY: &str = "The connection to your world was lost, as it is when the app is away for more than about a minute.";
const VISITING: &str = "Card duels work only in your own world so far, not in the world you are visiting. Go back to your own world to play them.";

/// The card rows of the Games list and, by its number in the card files, who plays there; 0 is the
/// Card Hall, where one picks somebody. (R) They are the ones the server's content admits.
const CHALLENGES: [(u32, i32); 15] = [
    (7, 0),
    (490, 1),
    (491, 5),
    (492, 9),
    (494, 17),
    (495, 21),
    (496, 25),
    (497, 29),
    (498, 4),
    (499, 8),
    (500, 12),
    (502, 20),
    (503, 24),
    (504, 28),
    (505, 32),
];
/// `icon_UI_cards_128.dds` in `Images.txt`.
const ICON: Icon = Icon::Image(368);
/// Sam Potts' practice duel.
const PRACTICE: u32 = 1049;

const fn wanted() -> [Op; Items::WANTS.len() + 1] {
    let mut all = [minigame::RUNS; Items::WANTS.len() + 1];
    let mut at = 0;
    while at < Items::WANTS.len() {
        all[at + 1] = Items::WANTS[at];
        at += 1;
    }
    all
}
const WANTS: [Op; Items::WANTS.len() + 1] = wanted();

#[derive(Default)]
pub struct Cards {
    data: Data,
    items: Items,
    /// The run, from its offer until the server takes it away.
    run: Option<Offer>,
    /// Go was pressed.
    started: bool,
    service: Option<Service>,
    hub: Hub,
    /// What [`GONE`] says, until it was read.
    gone: Option<String>,
    /// The player stands somewhere: a window opened before that would be closed again.
    placed: bool,
}

impl Cards {
    fn over(&mut self, game: &mut Game) {
        (self.run, self.started, self.service) = (None, false, None);
        self.hub.leave();
        self.data.rest();
        game.close(PLAY);
    }
}

impl Feature for Cards {
    fn name(&self) -> &'static str {
        "cards"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        self.items.read(packet);
        if let Some(ticket) = cards::ticket(packet).filter(|_| self.run.is_some()) {
            match Service::connect(ticket) {
                Ok(service) => self.service = Some(service),
                Err(why) => self.hub.fault = Some(why),
            }
            return;
        }
        match minigame::news(packet) {
            Some(News::Offer(offer)) if offer.kind == kind::CARD_GAME => {
                self.over(game);
                if worlds::visiting().is_some() {
                    // No card service can be reached there, so its Go would lead nowhere.
                    game.send(&minigame::quit(&offer));
                    self.gone = Some(VISITING.into());
                    return;
                }
                // The server starts no card run before its ticket was asked for.
                game.send(&cards::ticket_request(offer.key));
                self.run = Some(offer);
            }
            Some(News::Started(key)) if self.run.as_ref().is_some_and(|run| run.key == key) => {
                self.started = true;
                game.close(MAIN);
                game.open(PLAY);
            }
            Some(News::Removed(key)) if self.run.as_ref().is_some_and(|run| run.key == key) => {
                if self.hub.duelling() {
                    self.gone = Some("The game's server has ended this card game, so your duel is over. It does not count and pays no prize.".into());
                }
                self.over(game);
            }
            _ => {}
        }
    }

    fn event(&mut self, _game: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => self.placed = false,
            Event::SelfMoved { .. } => self.placed = true,
            _ => {}
        }
    }

    fn hidden(&mut self, _game: &mut Game) {
        self.data.rest();
    }

    fn reset(&mut self) {
        self.items.reset();
        if self.started {
            self.gone = Some(if self.hub.duelling() {
                format!("{AWAY} Your duel has ended with it: it does not count and pays no prize. You can start a new one.")
            } else {
                format!("{AWAY} The card game was closed with it. What you saved, bought and won is still yours.")
            });
        }
        self.placed = false;
        self.data.rest();
        (self.run, self.started, self.service) = (None, false, None);
        self.hub.leave();
    }

    fn update(&mut self, game: &mut Game) {
        if self.gone.is_some() && self.placed && !game.is_open(GONE) {
            game.open(GONE);
        }
        if self.run.is_some() || game.is_open(MAIN) {
            self.data.collect(&game.cast.library);
        }
        if let Some(service) = &mut self.service {
            for news in service.poll() {
                self.hub.hear(news);
            }
        }
        if self.started {
            self.hub.update(self.service.as_mut(), game.dt);
        }
        if std::mem::take(&mut self.hub.renew)
            && let Some(run) = &self.run
        {
            game.send(&cards::ticket_request(run.key));
        }
        if std::mem::take(&mut self.hub.done)
            && let Some(run) = &self.run
        {
            game.send(&minigame::quit(run));
            // Without waiting for `Removed`, so that nobody is held here by a silent server.
            self.over(game);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if screen == PLAY {
            let testing = game.desk.testing;
            self.hub.draw(ui, &mut self.data, self.service.as_mut(), self.items.coins, testing);
            return;
        }
        if screen == GONE {
            let mut room = ui.window("Card Duelist", Vec2::new(520.0, 260.0));
            let ok = room.bottom(ROW);
            ui.paragraph(room, WHITE, self.gone.as_deref().unwrap_or_default());
            if ui.button(Rect::around(ok.center(), Vec2::new(160.0, ROW)), "OK") {
                self.gone = None;
                game.close(GONE);
            }
            return;
        }
        let room = ui.window("Card Duelist", Vec2::new(620.0, 560.0));
        if worlds::visiting().is_some() {
            ui.paragraph(room, WHITE, VISITING);
            return;
        }
        let book = match &self.data.book {
            Some(Ok(book)) => book.clone(),
            Some(Err(why)) => {
                ui.paragraph(room, WHITE, &format!("The card game's files are not here, so it cannot be played. {why}"));
                return;
            }
            None => return ui.text(room, WHITE, "Reading the cards..."),
        };
        let mut chosen = None;
        let rows: Vec<(u32, String, String)> = std::iter::once((PRACTICE, "Practice".into(), "sam_potts".into()))
            .chain(CHALLENGES.iter().filter_map(|(row, number)| {
                if *number == 0 {
                    return Some((*row, "The Card Hall: duel anybody".into(), String::new()));
                }
                let rival = book.opponents.get(number)?;
                // Everybody's fourth deck, a multiple of four, comes on a row of its own. (R) It is the hard one.
                let name = if number % 4 == 0 { format!("{}, once more", rival.name) } else { rival.name.clone() };
                Some((*row, name, rival.avatar.clone()))
            }))
            .collect();
        ui.grid("rivals", room, rows.len(), Vec2::new((room.size().x - 8.0) * 0.499, 62.0), |ui, at, cell| {
            let (row, name, avatar) = &rows[at];
            let mut cell = cell.shrink(3.0);
            let face = cell.left(56.0);
            cell.left(GAP);
            self.data.face(ui, face, avatar);
            let button = Rect::around(cell.center(), Vec2::new(cell.size().x, ROW));
            if ui.button(button, name) {
                chosen = Some(*row);
            }
        });
        if let Some(row) = chosen {
            game.send(&portal::play(row as i32));
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        // The phone's back key closes a screen; a running duel first asks.
        if screen == PLAY && self.started && self.run.is_some() {
            game.open(PLAY);
            self.hub.back();
        }
        // A change of place closes it too, before the player can have read it.
        if screen == GONE && self.placed {
            self.gone = None;
        }
        if screen == MAIN && self.run.is_none() {
            self.data.rest();
        }
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Card Duelist", icon: ICON, screen: MAIN })
    }
}
