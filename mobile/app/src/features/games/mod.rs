//! The Games list: every minigame and battle of the server, by kind. It starts those that the phone
//! app can draw and says so of the others. The daily wheel is drawn here ([`wheel`]).
//!
//! Whoever gets into a game that nobody draws has a button here to leave it ([`ways`]).
pub mod ways;
mod wheel;

use crate::{
    feature::{Entry, Feature, Game},
    features::note::Note,
    fonts::Face,
    hud::{GOLD, WHITE},
    icons::Icon,
    library::Library,
    ui::{Edge, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op, mail,
        portal::{self, Activity, WHEEL},
        recipes::{self, Recipes},
        server::name_filter::star,
    },
};
use glam::Vec2;
use std::collections::HashMap;
use ways::Way;
use wheel::Wheel;

const MAIN: &str = "main";
const SPIN: &str = "wheel";

/// (R) So long somebody has to take care of a game that began, before the button to leave it shows.
const CARE_S: f32 = 1.0;
/// The feature with a start window and a Quit button of its own for every run that is offered.
const HOST: &str = "movie";

/// A game the player is in and that no part of this app draws.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Trap {
    /// The run, or `None` for a place of a game.
    run: Option<i32>,
    since: f32,
    told: bool,
}

#[derive(Default)]
pub struct Games {
    all: Vec<Activity>,
    /// The type of each row of `MiniGameData.txt`, and the name and picture of each category.
    tables: Option<(HashMap<i32, i32>, Vec<Category>)>,
    category: Option<i32>,
    chosen: Option<i32>,
    wheel: Wheel,
    recipes: Recipes,
    trap: Option<Trap>,
    /// [`HOST`] was seen at work.
    hosted: bool,
    /// What the server answered to "Play" while the window is open.
    note: Note,
    /// The window is open and the list was asked for: what may be played depends on the job and its level.
    fresh: bool,
}

struct Category {
    id: i32,
    name: i32,
    picture: String,
}

fn tables(library: &Library) -> (HashMap<i32, i32>, Vec<Category>) {
    let read = |file: &str| {
        let bytes = library.read_loose(&format!("Resources/{file}")).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (types(&read("MiniGameData.txt")), categories(&read("ActivityCategories.txt")))
}

fn types(table: &str) -> HashMap<i32, i32> {
    let row = |line: &str| {
        let mut cells = line.split('^');
        Some((cells.next()?.parse().ok()?, cells.next()?.parse().ok()?))
    };
    table.lines().filter_map(row).collect()
}

fn categories(table: &str) -> Vec<Category> {
    let row = |line: &str| {
        let cells: Vec<_> = line.split('^').collect();
        let (id, name) = (cells.first()?.parse().ok()?, cells.get(2)?.parse().ok()?);
        Some(Category { id, name, picture: cells.get(4)?.trim().into() })
    };
    table.lines().filter_map(row).collect()
}

/// Whether a game makes something, and the player has learned none of the recipes that it is named after:
/// "Cooking: Simone's Spiralmint Steak" is the recipe "Spiralmint Steak".
fn unlearned(category: i32, game: &str, learned: impl Iterator<Item = String>) -> bool {
    /// Cooking, forging and smelting in `ActivityCategories.txt`.
    const CRAFTS: [i32; 3] = [12, 14, 21];
    // One recipe has two spaces between its words.
    let plain = |name: &str| name.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let game = plain(game);
    CRAFTS.contains(&category) && !learned.into_iter().any(|recipe| !recipe.is_empty() && game.ends_with(&plain(&recipe)))
}

fn name(id: i32) -> String {
    text(id).unwrap_or_else(|| "A game".into())
}

impl Games {
    fn drawn(&self, game: &Activity) -> bool {
        let kind = self.tables.as_ref().and_then(|(types, _)| types.get(&game.content));
        match game.entry {
            2 => kind.is_some_and(|kind| Way::Kind(*kind).drawn()),
            _ => game.id == WHEEL && game.category == 17 || Way::Category(game.category).drawn(),
        }
    }

    /// A run began or ended. The type of an unknown row is unknown too: nobody draws it.
    fn run(&mut self, packet: &[u8]) {
        let Some((run, row)) = portal::run(packet) else { return };
        if portal::OVER.matches(packet) {
            self.trap.take_if(|trap| trap.run == Some(run));
        } else if portal::OFFERED.matches(packet) && row != WHEEL {
            let kind = self.tables.as_ref().and_then(|(types, _)| types.get(&row));
            if self.trap.is_none() && !kind.is_some_and(|kind| Way::Kind(*kind).drawn()) {
                self.trap = Some(Trap { run: Some(run), since: 0.0, told: false });
            }
        }
    }

    /// The way out of a game that nobody draws, for as long as the player is in it.
    fn leave(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(trap) = &mut self.trap else { return };
        if trap.since < CARE_S || !game.desk.modes.now().0.is_empty() {
            return;
        }
        if !std::mem::replace(&mut trap.told, true) {
            game.say("This game is not on the phone yet. Press Leave to go back.");
        }
        let rect = ui.slot(Edge::TopRight, Vec2::new(90.0, ROW));
        if ui.button(rect, "Leave") {
            game.send(&portal::leave());
            // A place is left when the next one comes; of a run the server need not say anything more.
            if trap.run.is_some() {
                self.trap = None;
            }
        }
    }

    /// The kinds with something in them, as pictures.
    fn kinds(&mut self, game: &mut Game, ui: &mut Ui) {
        let mut body = ui.window("Games", Vec2::new(860.0, 600.0));
        self.note.draw(game, ui, &mut body);
        let Some((_, categories)) = &self.tables else { return };
        let shown: Vec<_> = categories.iter().filter(|kind| self.all.iter().any(|game| game.category == kind.id)).collect();
        if shown.is_empty() {
            return ui.line(body, Face::Body, TEXT, FAINT, "The server has no games here.", 0.5);
        }
        let across = if ui.compact() { 4.0 } else { 3.0 };
        let wide = ((body.size().x - 8.0) / across).floor();
        let mut chosen = None;
        ui.grid("games.kinds", body, shown.len(), Vec2::new(wide, wide * 0.52 + 30.0), |ui, i, cell| {
            if ui.named_tile(cell.shrink(4.0), &Icon::file(&shown[i].picture), &name(shown[i].name), 22.0, TEXT) {
                chosen = Some(shown[i].id);
            }
        });
        self.category = chosen;
    }

    fn list(&mut self, game: &mut Game, ui: &mut Ui, kind: i32) {
        let title = self.tables.as_ref().and_then(|(_, all)| all.iter().find(|one| one.id == kind));
        let title = title.map_or_else(|| "Games".into(), |kind| name(kind.name));
        let mut body = ui.window(&title, Vec2::new(860.0, 560.0));
        self.note.draw(game, ui, &mut body);
        let mut list = body.left(body.size().x * 0.45);
        body.left(GAP * 2.0);
        if ui.button(list.top(ROW), "All games") {
            (self.category, self.chosen) = (None, None);
            return;
        }
        list.top(GAP);
        let shown: Vec<_> = self.all.iter().filter(|game| game.category == kind).collect();
        let one = self.chosen.and_then(|id| shown.iter().find(|one| one.id == id)).or(shown.first()).copied();
        let mut chosen = None;
        ui.list("games.list", list, shown.len(), ROW, |ui, i, row| {
            let right = if one.is_some_and(|one| one.id == shown[i].id) { ">" } else { "" };
            if ui.item(row, Some(&Icon::file(&shown[i].thumb)), &name(shown[i].name), right) {
                chosen = Some(shown[i].id);
            }
        });
        let Some(one) = one else { return };
        let foot = body.bottom(ROW);
        body.bottom(GAP);
        ui.line(body.top(26.0), Face::Bold, 17.0, GOLD, &name(one.name), 0.0);
        let (drawn, spins) = (self.drawn(one), one.id != WHEEL || self.wheel.spins > 0);
        let why = if !drawn {
            "This game is not on the phone yet."
        } else if !spins {
            "You are out of wheel spins for today."
        } else if !one.open && unlearned(one.category, &name(one.name), self.recipes.0.values().filter_map(|recipe| text(recipe.name))) {
            "You have not learned this recipe yet."
        } else if !one.open {
            "You cannot play this yet. It may need another job or a higher level."
        } else {
            ""
        };
        if !why.is_empty() {
            let high = ui.measure(body.size().x, why);
            ui.paragraph(body.bottom(high), GOLD, why);
        }
        // The picture gets what the words leave, and the words can be moved where that is too little.
        let about = text(one.about).unwrap_or_default();
        let high = ui.measure(body.size().x - 8.0, &about);
        let picture = (body.size().y - high - 2.0 * GAP).clamp(56.0, 180.0);
        ui.icon(body.top(picture), &Icon::file(&one.picture));
        body.top(GAP);
        ui.scroll("games.about", body, high, |ui, content| {
            ui.paragraph(content, WHITE, &about);
        });
        if ui.button_if(why.is_empty(), foot, "Play") {
            self.note.ask();
            game.send(&if one.id == WHEEL { portal::start_wheel() } else { portal::play(one.id) });
            if one.id != WHEEL {
                game.close(MAIN);
            }
        }
        self.chosen = chosen.or(self.chosen);
    }
}

impl Feature for Games {
    fn name(&self) -> &'static str {
        "games"
    }

    fn wants(&self) -> &'static [Op] {
        &[portal::GAMES, portal::REFUSED, portal::SPINS, portal::OFFERED, portal::LINE, portal::OVER, recipes::LIST]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        self.run(packet);
        if let Some((entry, rows)) = portal::games(packet) {
            // The world's activities are 1 and the minigames 2; there are no others.
            self.all.retain(|one| one.entry != entry);
            self.all.extend(rows.into_iter().filter(|_| matches!(entry, 1 | 2)));
        } else if let Some(why) = portal::refused(packet) {
            let why = text(why).unwrap_or_else(|| "You cannot play this now.".into());
            game.say(why.clone());
            self.note.tell(why);
        } else if self.wheel.hear(game, packet) {
            game.open(SPIN);
        } else {
            self.recipes.read(packet);
        }
    }

    fn event(&mut self, _: &mut Game, event: &Event) {
        if let Event::Zone(zone) = event {
            let undrawn = ways::place(&zone.name).filter(|way| !way.drawn());
            self.trap = undrawn.map(|_| Trap { run: None, since: 0.0, told: false });
        } else if let Event::System(line) = event {
            self.note.hear(star(&mail::plain(line)));
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        self.leave(game, ui);
    }

    fn update(&mut self, game: &mut Game) {
        self.note.update(game.dt);
        let open = game.is_open(MAIN);
        if open && !std::mem::replace(&mut self.fresh, open) {
            game.send(&portal::refresh());
        }
        self.fresh = open;
        self.hosted |= game.desk.screens.shown().iter().any(|open| open.owner == HOST);
        if self.hosted {
            self.trap.take_if(|trap| trap.run.is_some());
        }
        if let Some(trap) = &mut self.trap {
            trap.since += game.dt;
        }
        if self.tables.is_none() {
            self.tables = Some(tables(&game.cast.library));
        }
        self.wheel.update(game);
        if self.wheel.over() {
            game.close(SPIN);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        match (screen, self.category) {
            (SPIN, _) => self.wheel.draw(game, ui),
            (_, Some(kind)) => self.list(game, ui, kind),
            _ => self.kinds(game, ui),
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if screen == SPIN {
            self.wheel.leave(game);
        } else {
            (self.category, self.chosen) = (None, None);
        }
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Games", icon: Icon::file("icon_category_minigames_spotdiff_64.dds"), screen: MAIN })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_game_that_is_drawn_can_be_entered() {
        let tables = (types("#ID^TYPE^\n8^22^1^\n30^99^1^\n"), categories("#ID\n17^0^3717^0^daily_wheel_detail.dds^\nx\n"));
        assert_eq!((tables.1.len(), tables.1[0].picture.as_str()), (1, "daily_wheel_detail.dds"));
        let games = Games { tables: Some(tables), ..Games::default() };
        let game = |entry, content| Activity { entry, content, category: 99, ..Activity::default() };
        assert!(games.drawn(&game(2, 8)));
        assert!(!games.drawn(&game(2, 30)) && !games.drawn(&game(2, 999)) && !games.drawn(&game(1, 8)));
    }

    #[test]
    fn a_recipe_is_known_by_the_end_of_its_games_name() {
        let learned = || ["", "Spiralmint Steak", "Royal Stew Du Jour", "Spirited  Protector Axe"].map(String::from).into_iter();
        for (category, game, missing) in [
            (12, "Cooking: Simone's Spiralmint Steak", false),
            (12, "Cooking: Royal Stew du Jour", false),
            (14, "Forging: Spirited Protector Axe", false),
            (21, "Smelting: Gold Bar", true),
            (10, "Bandit Hideout", false),
        ] {
            assert_eq!(unlearned(category, game, learned()), missing, "{game}");
        }
    }
}
