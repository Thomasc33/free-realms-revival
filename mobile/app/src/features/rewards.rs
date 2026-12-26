//! What the player has gathered: collections, achievements, titles, gifts to claim and letters.
use crate::{
    feature::{Entry, Feature, Game},
    features::note::Note,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    library::Library,
    ui::{FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op,
        mail::{self, Letter},
        quests,
        records::{self, Achievement, Change, Collection, Feat, Gift, Title, TitleNews},
        server::name_filter::star,
        talk,
    },
};
use glam::Vec2;
use std::collections::BTreeMap;

const MAIN: &str = "main";
const TABS: [&str; 5] = ["Collections", "Achievements", "Titles", "Gifts", "Mail"];
/// (R) The answer to a mail command comes within a frame or two.
const MAIL_S: f32 = 2.0;
/// (R) The answer to a claim, which another claim has to wait for; a lost one is not waited for longer.
const CLAIM_S: f32 = 8.0;
/// (R) The reason of a refusal comes right after it.
const REASON_S: f32 = 0.5;
/// (R) More collections, pieces of one, and titles than this are not kept.
const MOST: usize = 4096;
/// Lines of letters that are kept.
const MOST_LINES: usize = 200;

#[derive(Default)]
pub struct Rewards {
    tab: usize,
    collections: Vec<Collection>,
    chosen: Option<i32>,
    achievements: Vec<Achievement>,
    /// Names of the rows of the client's category tables.
    kinds: Option<[BTreeMap<i32, i32>; 2]>,
    /// The kind of collection and of achievement that is shown; 0 for all.
    kind: [usize; 2],
    titles: Vec<Title>,
    title: i32,
    gifts: Vec<Gift>,
    /// Requests for gifts, which are numbered.
    claims: u32,
    /// So many seconds the answer to a claim is still awaited.
    claiming: f32,
    /// A claim was refused; the server says why within so many seconds, or the phone says so.
    refused: Option<f32>,
    /// What the server answered to a claim, for the window.
    note: Note,
    /// So many gifts the player was told of, also before the connection was lost.
    told: usize,
    /// The lines of the letter that is shown, and what can be done with it.
    letters: Vec<String>,
    letter: Option<Letter>,
    /// So many seconds the server's lines still belong to the letters.
    listening: f32,
    /// "Throw away" was pressed and not yet confirmed.
    sure: bool,
    asked: bool,
}

fn name(id: i32, otherwise: &str) -> String {
    text(id).unwrap_or_else(|| otherwise.into())
}

/// The first column and the one with this header of a table with `^` between.
fn names(table: &str, column: &str) -> BTreeMap<i32, i32> {
    let mut lines = table.lines();
    let Some(at) = lines.next().and_then(|head| head.split('^').position(|cell| cell == column)) else {
        return BTreeMap::new();
    };
    let row = |line: &str| {
        let cells: Vec<_> = line.split('^').collect();
        Some((cells.first()?.parse().ok()?, cells.get(at)?.parse().ok()?))
    };
    lines.filter_map(row).collect()
}

fn kinds(library: &Library) -> [BTreeMap<i32, i32>; 2] {
    ["CollectionCategories.txt", "AchievementCategories.txt"].map(|file| {
        let bytes = library.read_loose(&format!("Resources/{file}")).unwrap_or_default();
        names(&String::from_utf8_lossy(&bytes), "NAME_ID")
    })
}

impl Rewards {
    fn change(&mut self, game: &mut Game, change: Change) {
        let find = |all: &mut Vec<Collection>, id: i32| all.iter().position(|one| one.id == id);
        match change {
            Change::Started(new) => {
                self.collections.retain(|one| one.id != new.id);
                game.say(format!("New collection: {}", name(new.name, "something")));
                if self.collections.len() < MOST {
                    self.collections.push(new);
                }
            }
            Change::Removed(id) => self.collections.retain(|one| one.id != id),
            Change::Piece(id, piece) => {
                let Some(at) = find(&mut self.collections, id) else { return };
                let all = &mut self.collections[at];
                all.pieces.retain(|one| one.id != piece.id);
                if all.pieces.len() < MOST {
                    all.pieces.push(piece);
                }
                all.pieces.sort_by_key(|piece| piece.index);
                if piece.found {
                    let (found, of) = (all.found(), all.pieces.len());
                    game.say(format!("{} found ({found}/{of})", name(piece.name, "A piece")));
                }
            }
            Change::PieceGone(id, piece) => {
                if let Some(at) = find(&mut self.collections, id) {
                    self.collections[at].pieces.retain(|one| one.id != piece);
                }
            }
        }
    }

    fn feat(&mut self, game: &mut Game, feat: Feat) {
        match feat {
            Feat::All(all) => self.achievements = all,
            Feat::Done(id) => {
                if let Some(one) = self.achievements.iter_mut().find(|one| one.id == id) {
                    (one.done, one.count) = (true, one.required);
                    let name = name(one.name, "well done");
                    game.say(format!("Achievement: {name}!"));
                }
            }
            Feat::Progress { id, count } => {
                if let Some(one) = self.achievements.iter_mut().find(|one| one.id == id) {
                    one.count = count;
                }
            }
        }
    }

    /// A row of buttons to show only one kind. Gives the kind's number, or `None` for all.
    fn filter(&mut self, ui: &mut Ui, row: Rect, which: usize, used: &[i32]) -> Option<i32> {
        let kinds = self.kinds.as_ref().map(|kinds| &kinds[which]);
        let mut shown = vec![(None, "All".to_owned())];
        shown.extend(kinds.into_iter().flatten().filter(|(id, _)| used.contains(id)).map(|(id, name_id)| (Some(*id), name(*name_id, "Other"))));
        let at = self.kind[which].min(shown.len() - 1);
        let mut row = row;
        if ui.button(row.left(ROW), "<") {
            self.kind[which] = (at + shown.len() - 1) % shown.len();
        }
        if ui.button(row.right(ROW), ">") {
            self.kind[which] = (at + 1) % shown.len();
        }
        ui.line(row, Face::Bold, 16.0, GOLD, &shown[at].1, 0.5);
        shown[at].0
    }

    fn collections(&mut self, ui: &mut Ui, mut body: Rect) {
        if self.collections.is_empty() {
            return empty(ui, body, "Nothing collected yet. Look for things that sparkle in the world.");
        }
        let mut list = body.left(body.size().x * 0.45);
        body.left(GAP * 2.0);
        let used: Vec<_> = self.collections.iter().map(|one| one.category).collect();
        let kind = self.filter(ui, list.top(ROW), 0, &used);
        list.top(GAP);
        let shown: Vec<_> = self.collections.iter().filter(|one| kind.is_none_or(|kind| one.category == kind)).collect();
        let mut chosen = None;
        ui.list("rewards.collections", list, shown.len(), ROW, |ui, i, row| {
            let one = shown[i];
            let count = format!("{}/{}", one.found(), one.pieces.len());
            if ui.item(row, Some(&Icon::Set(one.icon)), &name(one.name, "Collection"), &count) {
                chosen = Some(one.id);
            }
        });
        let one = self.chosen.and_then(|id| shown.iter().find(|one| one.id == id)).or(shown.first());
        if let Some(one) = one {
            ui.line(body.top(26.0), Face::Bold, 17.0, GOLD, &name(one.name, "Collection"), 0.0);
            let about = name(one.about, "");
            ui.paragraph(body.top(ui.measure(body.size().x, &about)), FAINT, &about);
            body.top(GAP);
            let all = one.reward.words();
            if !all.is_empty() {
                ui.text(body.bottom(24.0), GOLD, &format!("For all of them: {all}"));
            }
            ui.list("rewards.pieces", body, one.pieces.len(), ROW, |ui, i, row| {
                let piece = &one.pieces[i];
                ui.item(row, Some(&Icon::Set(piece.icon)), &name(piece.name, "?"), if piece.found { "found" } else { "" });
            });
        }
        self.chosen = chosen.or(self.chosen);
    }

    fn achievements(&mut self, ui: &mut Ui, mut body: Rect) {
        if self.achievements.is_empty() {
            return empty(ui, body, "This world has no achievements.");
        }
        let used: Vec<_> = self.achievements.iter().map(|one| one.category).collect();
        let kind = self.filter(ui, body.top(ROW), 1, &used);
        body.top(GAP);
        let mut shown: Vec<_> = self.achievements.iter().filter(|one| kind.is_none_or(|kind| one.category == kind)).collect();
        let done = shown.iter().filter(|one| one.done).count();
        ui.text(body.top(20.0), FAINT, &format!("{done} of {} done", shown.len()));
        // The nearest to its end first, then the done ones.
        let share = |one: &Achievement| one.count as f32 / one.required.max(1) as f32;
        shown.sort_by(|a, b| a.done.cmp(&b.done).then(share(b).total_cmp(&share(a))));
        ui.list("rewards.achievements", body, shown.len(), 58.0, |ui, i, row| {
            let one = shown[i];
            let mut row = Rect { max: row.max - Vec2::new(0.0, 4.0), ..row };
            ui.hud.rounded(row, 6.0, [0.0, 0.0, 0.0, 0.35]);
            ui.icon(row.left(54.0).shrink(5.0), &Icon::Set(one.icon));
            let mut right = row.right(120.0).shrink(8.0);
            if one.done {
                ui.line(right, Face::Bold, TEXT, GOLD, "Done", 1.0);
            } else if one.required > 0 {
                right = Rect::around(right.center(), Vec2::new(right.size().x, 20.0));
                ui.bar(right, share(one), [0.2, 0.55, 0.3, 1.0], &format!("{}/{}", one.count, one.required));
            }
            row.top(5.0);
            ui.line(row.top(22.0), Face::Bold, TEXT, if one.done { GOLD } else { WHITE }, &name(one.name, "Achievement"), 0.0);
            ui.text(row.top(22.0), FAINT, &name(one.about, ""));
        });
    }

    fn titles(&mut self, game: &Game, ui: &mut Ui, body: Rect) {
        if self.titles.is_empty() {
            return empty(ui, body, "You have no title yet. Some achievements give one.");
        }
        let none = [Title { id: 0, name: 0 }];
        let all: Vec<_> = none.iter().chain(&self.titles).collect();
        ui.list("rewards.titles", body, all.len(), ROW, |ui, i, row| {
            let one = all[i];
            let label = if one.id == 0 { "No title".into() } else { name(one.name, "A title") };
            if ui.item(row, None, &label, if one.id == self.title { "worn" } else { "" }) {
                game.send(&records::wear_title(one.id));
            }
        });
    }

    fn gifts(&mut self, game: &Game, ui: &mut Ui, body: Rect) {
        if self.gifts.is_empty() {
            return empty(ui, body, "No gifts are waiting for you.");
        }
        let mut taken = None;
        ui.list("rewards.gifts", body, self.gifts.len(), ROW + GAP, |ui, i, mut row| {
            let gift = &self.gifts[i];
            row.bottom(GAP);
            let button = row.right(110.0);
            let things: i32 = gift.items.iter().map(|(_, count)| (*count).max(1)).fold(0, i32::saturating_add);
            let what = match things {
                0 => String::new(),
                1 => "one thing".into(),
                more => format!("{more} things"),
            };
            ui.item(row, (gift.icon > 0).then_some(Icon::Set(gift.icon)).as_ref(), &name(gift.name, "A gift"), &what);
            if ui.button_if(self.claiming <= 0.0, button, "Take") {
                taken = Some(i);
            }
        });
        if let Some(request) = taken.and_then(|i| records::claim(self.claims + 1, &self.gifts[i])) {
            self.claims += 1;
            self.claiming = CLAIM_S;
            self.note.ask();
            game.send(&request);
        }
    }

    /// The original has no mail; the server prints a letter as lines and then says what can be done
    /// with it.
    fn mail(&mut self, game: &Game, ui: &mut Ui, mut body: Rect) {
        let mut row = body.top(ROW);
        body.top(GAP);
        let third = (row.size().x - 2.0 * GAP) / 3.0;
        let (free, letter) = (self.listening <= 0.0, self.letter.unwrap_or_default());
        let mut wish = None;
        if self.sure {
            // "Keep it" stands where "Throw away" was: a second tap there does no harm.
            if ui.button(row.left(third), "Yes, throw it away") {
                (wish, self.sure) = (letter.delete.map(talk::answer), false);
            }
            if ui.button(row.right(third), "Keep it") {
                self.sure = false;
            }
        } else {
            let (label, request) = match letter.next {
                Some(next) => ("Next letter", talk::answer(next)),
                None if self.letter.is_some() => ("Newest letter", mail::read()),
                None => ("Read my mail", mail::read()),
            };
            if ui.button_if(free, row.left(third), label) {
                wish = Some(request);
            }
            row.left(GAP);
            if ui.button_if(free && letter.claim.is_some(), row.left(third), "Take what is in it") {
                wish = letter.claim.map(talk::answer);
            }
            row.left(GAP);
            if ui.button_if(free && letter.delete.is_some(), row, "Throw away") {
                self.sure = true;
            }
        }
        if let Some(request) = wish {
            self.letters.clear();
            (self.letter, self.listening) = (None, MAIL_S);
            game.send(&request);
        }
        let all = if self.letters.is_empty() {
            "Letters come from the people who run the world.".into()
        } else {
            self.letters.join("\n")
        };
        let high = ui.measure(body.size().x - 8.0, &all);
        ui.scroll("rewards.mail", body, high, |ui, content| _ = ui.paragraph(content, WHITE, &all));
    }
}

fn empty(ui: &mut Ui, body: Rect, text: &str) {
    ui.line(body, Face::Body, TEXT, FAINT, text, 0.5);
}

impl Feature for Rewards {
    fn name(&self) -> &'static str {
        "rewards"
    }

    fn wants(&self) -> &'static [Op] {
        const WANTS: [Op; 9] = [
            talk::DIALOGUE,
            quests::SELF,
            records::ACHIEVEMENTS,
            records::TITLES,
            records::GIFTS,
            records::COLLECTIONS[0],
            records::COLLECTIONS[1],
            records::COLLECTIONS[2],
            records::COLLECTIONS[3],
        ];
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if let Some(letter) = talk::dialogue(packet).and_then(|said| mail::letter(&said)) {
            if self.listening > 0.0 {
                (self.letter, self.listening) = (Some(letter), 0.0);
            }
        } else if let Some(own) = quests::own(packet) {
            self.collections = records::own_collections(&own);
        } else if let Some(change) = records::change(packet) {
            self.change(game, change);
        } else if let Some(feat) = records::feat(packet) {
            self.feat(game, feat);
        } else if let Some((gifts, refused)) = records::gifts(packet) {
            if gifts.len() > self.told {
                game.say("Gifts are waiting for you under Rewards.");
            }
            // After a new connection the list may still be on its way.
            if gifts.len() > self.told || !self.gifts.is_empty() {
                self.told = gifts.len();
            }
            self.note.answered();
            if refused {
                self.refused = Some(REASON_S);
            }
            (self.gifts, self.claiming) = (gifts, 0.0);
        }
        match records::titles(packet) {
            Some(TitleNews::All(all, worn)) => (self.titles, self.title) = (all, worn),
            Some(TitleNews::New(title)) => {
                game.say(format!("New title: {}", name(title.name, "a surprise")));
                self.titles.retain(|one| one.id != title.id);
                if self.titles.len() < MOST {
                    self.titles.push(title);
                }
            }
            Some(TitleNews::Gone(id)) => self.titles.retain(|title| title.id != id),
            None => {}
        }
    }

    fn event(&mut self, _: &mut Game, event: &Event) {
        if let Event::System(line) = event {
            self.refused = None;
            self.note.hear(mail::plain(line));
        }
        if let Event::System(line) = event
            && self.listening > 0.0
            && self.letters.len() < MOST_LINES
        {
            self.letters.push(star(&mail::plain(line)));
        }
    }

    fn reset(&mut self) {
        *self = Self { tab: self.tab, told: self.told, ..Self::default() };
    }

    fn update(&mut self, game: &mut Game) {
        self.listening = (self.listening - game.dt).max(0.0);
        self.claiming = (self.claiming - game.dt).max(0.0);
        self.note.update(game.dt);
        if let Some(left) = &mut self.refused {
            *left -= game.dt;
        }
        if self.refused.take_if(|left| *left <= 0.0).is_some() {
            let line = "You cannot take this gift now.";
            game.say(line);
            self.note.tell(line.into());
        }
        if self.kinds.is_none() {
            self.kinds = Some(kinds(&game.cast.library));
        }
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        if !std::mem::replace(&mut self.asked, true) {
            game.send(&records::ask_gifts());
            game.send(&records::ask_titles());
        }
        let mut body = ui.window("Rewards", Vec2::new(860.0, 560.0));
        ui.tabs(body.top(ROW), &TABS, &mut self.tab);
        body.top(GAP);
        self.sure &= self.tab == 4;
        self.note.draw(game, ui, &mut body);
        match self.tab {
            0 => self.collections(ui, body),
            1 => self.achievements(ui, body),
            2 => self.titles(game, ui, body),
            3 => self.gifts(game, ui, body),
            _ => self.mail(game, ui, body),
        }
    }

    fn closed(&mut self, _: &mut Game, _: &'static str) {
        (self.asked, self.sure) = (false, false);
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Rewards", icon: Icon::file("icon_ui_gamedock_collections.dds"), screen: MAIN })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_gives_the_names_of_its_rows() {
        let table = "#ID^PARENT^NAME_ID^\n1^0^3939^\n6^0^x^\n\n7^0^3376^\n";
        assert_eq!(names(table, "NAME_ID"), BTreeMap::from([(1, 3939), (7, 3376)]));
        assert!(names(table, "NOTHING").is_empty() && names("", "NAME_ID").is_empty());
    }
}
