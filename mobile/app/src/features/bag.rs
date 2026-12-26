//! The bag, the outfit and the item bar of four. The bag shows the player's own figure beside the
//! items, so that what is put on is seen at once.
use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::{Color, GOLD, Rect, WHITE},
    icons::Icon,
    input::{Disc, Mode},
    ui::{Edge, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{
    text,
    wire::{
        Op,
        fishing::{self, News},
        items::{self, BAR_SLOTS, Definition, Items, MayUse, Stack, slot},
        quests,
        reward::{self, Reward},
    },
};
use glam::Vec2;
use std::collections::BTreeMap;

mod figure;
pub(super) use figure::{Dyes, Figure};

const MAIN: &str = "main";
const CELL: f32 = 62.0;
/// The client's item type of style cards (`gameplay::style_card_use`).
const STYLE_CARD: i32 = 12;
/// Parts of a kart, parts of a derby car, and the cars. A part's slot is one of its car, not of a body.
const VEHICLES: std::ops::RangeInclusive<i32> = 9..=11;
/// Colours of `ItemRarityDefinitions.txt`, common to the rarest. (R) Brightened for a dark panel.
const RARITY: [Color; 4] = [WHITE, [0.45, 0.9, 0.45, 1.0], [0.45, 0.7, 1.0, 1.0], [0.85, 0.55, 1.0, 1.0]];
const FILTERS: [&str; 6] = ["Wearing", "All", "Clothes", "Weapons", "Extras", "To use"];

const WANTS: [Op; Items::WANTS.len() + 3] = with([items::MAY_USE, reward::PAID, fishing::FISHING]);

/// (R) How long a find waits for the server's own words about it before the bag tells it.
const TOLD_S: f32 = 0.5;

/// The messages of the item table and some more, for the features that keep one.
pub(super) const fn with<const MORE: usize, const ALL: usize>(more: [Op; MORE]) -> [Op; ALL] {
    let mut all = [Op::Family(0); ALL];
    let mut i = 0;
    while i < ALL {
        all[i] = if i < MORE { more[i] } else { Items::WANTS[i - MORE] };
        i += 1;
    }
    all
}

#[derive(Default)]
pub struct Bag {
    items: Items,
    filter: usize,
    chosen: Option<i32>,
    /// What a filter leaves, for this version of the items.
    shown: (u64, usize, Vec<i32>),
    asking: Option<MayUse>,
    /// What the player put into the item bar since they entered. The server says no more about a place
    /// than its name and picture, and some potions share both.
    placed: [Option<i32>; BAR_SLOTS],
    figure: Figure,
    finds: Finds,
}

/// What came into the bag while the player was out in the world: the item, how many, and for how long the
/// server may still say so itself. In a shop or a trade the window shows it.
#[derive(Default)]
struct Finds {
    new: Vec<(i32, u32, f32)>,
    /// What a reward has just told, which may come before the things themselves.
    told: Vec<(i32, f32)>,
    /// For so long what comes is the fish that its own card tells of.
    fish: f32,
}

impl Finds {
    fn came(&mut self, item: i32, count: u32) {
        if self.fish > 0.0 || self.told.iter().any(|(told, _)| *told == item) {
            return;
        }
        match self.new.iter_mut().find(|(new, ..)| *new == item) {
            Some((_, all, _)) => *all += count,
            None => self.new.push((item, count, TOLD_S)),
        }
    }

    fn told(&mut self, reward: &Reward) {
        for prize in &reward.prizes {
            self.new.retain(|(item, ..)| *item != prize.item);
            self.told.push((prize.item, TOLD_S));
        }
    }

    /// What nobody has told by now, all of it at once: a new job comes with a whole outfit.
    fn tell(&mut self, dt: f32) -> Vec<(i32, u32)> {
        self.told.retain_mut(|(_, left)| {
            *left -= dt;
            *left > 0.0
        });
        self.fish -= dt;
        self.new.iter_mut().for_each(|(.., left)| *left -= dt);
        if self.new.iter().any(|(.., left)| *left > 0.0) {
            return Vec::new();
        }
        self.new.drain(..).map(|(item, count, _)| (item, count)).collect()
    }
}

/// One line for all of them, however many.
fn into_the_bag(finds: &[String]) -> Option<String> {
    let all = match finds {
        [] => return None,
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, more @ ..] => format!("{first}, {second} and {} more", more.len()),
    };
    Some(format!("Into your bag: {all}"))
}

/// The one of [`FILTERS`] for what is worn or belongs to a car; 0 for other things.
fn group(what: &Definition) -> usize {
    match what.slot {
        _ if VEHICLES.contains(&what.kind) => 4,
        1..=6 | slot::COSTUME => 2,
        slot::WEAPON => 3,
        8..=16 => 4,
        _ => 0,
    }
}

/// The number of every thing in the bag that a message may change.
fn counts(items: &Items) -> BTreeMap<i32, u32> {
    let mut counts = BTreeMap::new();
    for stack in items.stacks.values() {
        *counts.entry(stack.item).or_default() += stack.at_hand();
    }
    counts
}

impl Bag {
    fn list(&mut self) -> &[i32] {
        let key = (self.items.version, self.filter);
        if (self.shown.0, self.shown.1) != key || self.shown.2.is_empty() {
            let wanted = |stack: &&Stack| {
                let Some(what) = self.items.definitions.get(&stack.item) else { return self.filter == 1 };
                stack.at_hand() > 0
                    && match self.filter {
                        0 | 1 => true,
                        5 => what.usable() || what.kind == STYLE_CARD,
                        filter => group(what) == filter,
                    }
            };
            // The newest first.
            let shown = self.items.stacks.values().rev().filter(wanted).map(|stack| stack.id).collect();
            self.shown = (key.0, key.1, shown);
        }
        &self.shown.2
    }

    fn outfit(&mut self, ui: &mut Ui, body: Rect) {
        let slots: Vec<i32> = slot::ALL.filter(|slot| slot::name(*slot) != 0).collect();
        ui.list("bag.outfit", body, slots.len(), ROW, |ui, i, row| {
            let place = text(slot::name(slots[i])).unwrap_or_default();
            let worn = self.items.worn(slots[i]).copied();
            let (name, icon) = match worn {
                Some(stack) => (self.items.name(stack.item), Some(icon(&self.items, stack.item, stack.tint))),
                None => ("Nothing".into(), None),
            };
            if self::row(ui, row, icon.as_ref(), &name, &place) && worn.is_some() {
                self.chosen = worn.map(|stack| stack.id);
            }
        });
    }

    /// Whether a place of the item bar that has this item's name holds the item itself, not its twin.
    fn placed_here(&self, place: usize, what: &Definition) -> bool {
        self.placed[place].map_or_else(
            || {
                let mut mine = self.items.stacks.values().filter_map(|stack| self.items.definitions.get(&stack.item));
                !mine.any(|other| other.name == what.name && other.id != what.id)
            },
            |placed| placed == what.id,
        )
    }

    /// One item in full, with what can be done with it.
    fn details(&mut self, game: &mut Game, ui: &mut Ui, mut body: Rect, stack: Stack) {
        let Some(what) = self.items.definitions.get(&stack.item).cloned() else {
            return ui.text(body.top(ROW), FAINT, "Nothing is known about this item yet.");
        };
        describe(ui, &mut body, &self.items, &what, stack.tint);
        let job = self.items.job;
        if what.usable() {
            let mut row = body.bottom(48.0);
            body.bottom(4.0);
            ui.text(body.bottom(18.0), FAINT, "Tap a place in the item bar");
            for place in 0..BAR_SLOTS {
                let slot = self.items.bar[place];
                let here = !slot.is_empty() && slot.name == what.name && self.placed_here(place, &what);
                let picture = (!slot.is_empty()).then_some(Icon::item(slot.icon, slot.tint, 0));
                let cell = row.left(52.0).shrink(2.0);
                if ui.tile(cell, picture.as_ref(), slot.count.max(0) as u32, here, &format!("Bar {}", place + 1)) {
                    game.send(&items::put_in_bar(place, if here { 0 } else { stack.id }));
                    self.placed[place] = (!here).then_some(what.id);
                }
            }
            body.bottom(GAP);
        }
        let mut row = body.bottom(ROW);
        body.bottom(GAP);
        if what.slot != 0 && !VEHICLES.contains(&what.kind) {
            let wide = row.size().x;
            if !self.items.is_worn(stack.id) {
                let why = self.items.cannot_wear(stack.item);
                if ui.button_if(why.is_none(), row.left(wide), "Wear") {
                    game.send(&items::wear(stack.id, job, what.slot));
                }
                if let Some(why) = why {
                    note(ui, &mut body, GOLD, &why);
                }
            } else if slot::may_be_empty(what.slot) {
                if ui.button(row.left(wide), "Take off") {
                    game.send(&items::take_off(what.slot, job));
                }
            } else {
                ui.button_if(false, row.left(wide), "Wearing");
                note(ui, &mut body, FAINT, "Wear another one to change this.");
            }
        } else if what.kind == STYLE_CARD || what.usable() {
            let wide = row.size().x;
            if ui.button(row.left(wide), "Use") {
                let card = what.kind == STYLE_CARD;
                game.send(&if card { items::use_card(stack.id) } else { items::ask_use(stack.id) });
            }
        }
        words(ui, "bag.words", body, &what);
    }

    fn question(&mut self, game: &mut Game, ui: &mut Ui, ask: MayUse) {
        let title = text(ask.title).unwrap_or_else(|| "Use this?".into());
        let mut body = ui.window(&title, Vec2::new(420.0, 230.0));
        let mut row = body.bottom(ROW);
        body.bottom(GAP);
        ui.paragraph(body, WHITE, &text(ask.body).unwrap_or_default());
        let half = (row.size().x - GAP) * 0.5;
        if ui.button(row.left(half), if ask.allowed { "Not now" } else { "Close" }) {
            game.close("use");
        }
        row.left(GAP);
        if ask.allowed && ui.button(row, "Use it") {
            game.send(&items::use_now(ask.stack));
            game.close("use");
        }
    }
}

pub(super) fn icon(items: &Items, item: i32, tint: i32) -> Icon {
    items.definitions.get(&item).map_or(Icon::Set(0), |what| Icon::item(what.icon, tint, what.icon_tint))
}

/// A frame for the right of the screen, with a title, the player's coins and a way back; gives the
/// room inside and whether the way back was taken.
pub(super) fn side_window(ui: &mut Ui, title: &str, coins: u32) -> (Rect, Rect, bool) {
    side_window_for(ui, title, &format!("{} coins", thousands(coins)))
}

/// The same, for another kind of money.
pub(super) fn side_window_for(ui: &mut Ui, title: &str, money: &str) -> (Rect, Rect, bool) {
    let safe = ui.safe();
    // The list and the details stand side by side in it; a phone needs more of its width for them.
    let wide = (safe.size().x * 0.64).max((safe.size().x - 230.0).min(560.0)).clamp(360.0_f32.min(safe.size().x), 680.0);
    let mut free = Rect { min: Vec2::ZERO, max: ui.screen.size };
    let mut frame = safe;
    let frame = frame.right(wide);
    free.max.x = frame.min.x;
    ui.cover(Rect { min: Vec2::ZERO, max: ui.screen.size });
    ui.panel(frame);
    let mut body = frame.shrink(12.0);
    let mut head = body.top(ROW);
    body.top(GAP);
    let back = head.left(ROW);
    let back = ui.round(Disc { center: back.center(), radius: 20.0 }, None, "Back", 0.0);
    let wide = ui.hud.width(Face::Bold, TEXT, money) + GAP;
    ui.line(head.right(wide.max(130.0)), Face::Bold, TEXT, GOLD, money, 1.0);
    head.left(GAP);
    ui.line(head, Face::Title, 22.0, GOLD, title, 0.0);
    (body, free, back)
}

pub(super) fn thousands(number: u32) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A row of a list as [`Ui::item`] draws it, but a long name takes two lines and stays clear of what
/// is at the right.
pub(super) fn row(ui: &mut Ui, rect: Rect, icon: Option<&Icon>, name: &str, right: &str) -> bool {
    let pressed = ui.tile(rect, None, 0, false, name);
    let mut rest = rect.shrink(4.0);
    if let Some(icon) = icon {
        let side = rest.size().y;
        ui.icon(rest.left(side), icon);
    }
    rest.left(GAP);
    let wide = ui.hud.width(Face::Body, TEXT, right);
    let end = rest.right(wide + GAP);
    rest.right(GAP);
    ui.text(end, GOLD, right);
    two_lines(ui, rest, Face::Body, TEXT, WHITE, name);
    pressed
}

/// A name on one line, or on two; smaller where it needs more than that.
fn two_lines(ui: &mut Ui, mut rect: Rect, face: Face, em: f32, color: Color, text: &str) {
    let wide = rect.size().x;
    if ui.hud.width(face, em, text) <= wide {
        return ui.line(rect, face, em, color, text, 0.0);
    }
    let fits = |ui: &Ui, em: f32| ui.hud.wrap(face, em, text, wide).len() <= 2;
    let em = [em.min(TEXT), 12.0].into_iter().find(|em| fits(ui, *em)).unwrap_or(11.0);
    let lines = ui.hud.wrap(face, em, text, wide);
    let Some((first, others)) = lines.split_first() else { return };
    let high = rect.size().y * 0.5;
    ui.line(rect.top(high), face, em, color, first, 0.0);
    ui.line(rect, face, em, color, &others.join(" "), 0.0);
}

/// A sentence at the bottom of the room, over as many lines as it needs.
pub(super) fn note(ui: &mut Ui, body: &mut Rect, color: Color, text: &str) {
    let high = ui.measure(body.size().x, text);
    ui.paragraph(body.bottom(high), color, text);
    body.bottom(4.0);
}

/// Picture, name and the one line that says what it is.
pub(super) fn describe(ui: &mut Ui, body: &mut Rect, items: &Items, what: &Definition, tint: i32) {
    let mut head = body.top(48.0);
    ui.icon(head.left(48.0), &Icon::item(what.icon, tint, what.icon_tint));
    head.left(GAP);
    let color = RARITY[usize::try_from(what.rarity).unwrap_or(0).min(3)];
    let name = items.name(what.id);
    let high = if ui.hud.width(Face::Bold, 16.0, &name) > head.size().x { 32.0 } else { 26.0 };
    two_lines(ui, head.top(high), Face::Bold, 16.0, color, &name);
    let mut facts = Vec::new();
    if let Some(place) = text(slot::name(what.slot)) {
        facts.push(place);
    }
    if what.min_rank > 1 {
        facts.push(format!("from rank {}", what.min_rank));
    }
    if what.power > 0 {
        facts.push(format!("power {}", what.power));
    }
    if what.members_only {
        facts.push("members only".into());
    }
    ui.text(head, FAINT, &facts.join(", "));
    body.top(GAP);
}

/// The item's own description.
pub(super) fn words(ui: &mut Ui, key: &str, body: Rect, what: &Definition) {
    let words = text(what.description).unwrap_or_default();
    let high = ui.measure(body.size().x - 8.0, &words);
    ui.scroll(key, body, high, |ui, body| {
        ui.paragraph(body, FAINT, &words);
    });
}

impl Feature for Bag {
    fn name(&self) -> &'static str {
        "bag"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if let Some(ask) = items::may_use(packet) {
            self.asking = Some(ask);
            game.open("use");
        } else if let Some(reward) = reward::paid(packet) {
            self.finds.told(&reward);
        } else if fishing::FISHING.matches(packet) {
            if let Some(News::Caught(_)) = fishing::read(packet, game.me()) {
                self.finds.fish = TOLD_S;
            }
        } else {
            let more = [quests::GAINED, quests::COUNTED].iter().any(|op| op.matches(packet));
            let before = (more && game.desk.screens.window().is_none()).then(|| counts(&self.items));
            self.items.read(packet);
            if let Some(before) = before {
                for (item, count) in counts(&self.items) {
                    let new = count.saturating_sub(before.get(&item).copied().unwrap_or(0));
                    if new > 0 {
                        self.finds.came(item, new);
                    }
                }
            }
            self.chosen = self.chosen.filter(|id| self.items.stacks.get(id).is_some_and(|stack| stack.at_hand() > 0));
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        let mut finds = Vec::new();
        for (item, new) in self.finds.tell(game.dt) {
            // What was put on at once is not in the bag. What was worn before is not new.
            let stacks = || self.items.stacks.values().filter(|stack| stack.item == item);
            let all: u32 = stacks().map(Stack::at_hand).sum();
            let worn = stacks().filter(|stack| self.items.worn_by(stack.id).is_some()).count() as u32;
            let name = self.items.name(item);
            match new.saturating_sub(worn.saturating_sub(all.saturating_sub(new))) {
                0 => {}
                1 => finds.push(name),
                count => finds.push(format!("{count} x {name}")),
            }
        }
        if let Some(line) = into_the_bag(&finds) {
            game.say(line);
        }
    }

    fn menu(&self) -> Option<Entry> {
        // `icon_ui_gamedock_inventory`.
        Some(Entry { label: "Bag", icon: Icon::Image(397), screen: MAIN })
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        // Who drives or plays a game uses nothing from the bag.
        let on_foot = matches!(game.desk.mode(), Mode::Walk | Mode::Fight);
        if !on_foot || self.items.bar.iter().all(items::BarSlot::is_empty) {
            return;
        }
        const SIDE: f32 = 50.0;
        let mut row = ui.slot(Edge::Bottom, Vec2::new((SIDE + GAP) * BAR_SLOTS as f32, SIDE));
        for (place, slot) in self.items.bar.iter().enumerate() {
            let cell = row.left(SIDE + GAP);
            if slot.is_empty() {
                continue;
            }
            let disc = Disc { center: cell.center(), radius: SIDE * 0.5 };
            let name = text(slot.name).unwrap_or_default();
            // What the server has switched off looks like one that still waits.
            let wait = if slot.enabled { slot.wait() } else { 1.0 };
            let pressed = ui.round(disc, Some(&Icon::item(slot.icon, slot.tint, 0)), &name, wait);
            if slot.count > 1 {
                ui.count(cell, slot.count as u32);
            }
            if pressed && wait == 0.0 {
                game.send(&items::use_bar(place, game.me()));
            }
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if screen == "use" {
            if let Some(ask) = self.asking {
                self.question(game, ui, ask);
            }
            return;
        }
        let (mut body, free, back) = side_window(ui, "Bag", self.items.coins);
        self.figure.show(game, ui, free);
        if back {
            game.close(MAIN);
        }
        ui.tabs(body.top(ROW), &FILTERS, &mut self.filter);
        body.top(GAP);
        if let Some(stack) = self.chosen.and_then(|id| self.items.stacks.get(&id)).copied() {
            let side = body.right(body.size().x * 0.5);
            body.right(GAP);
            self.details(game, ui, side, stack);
        }
        if self.filter == 0 {
            return self.outfit(ui, body);
        }
        let shown = self.list().to_vec();
        if shown.is_empty() {
            return ui.text(body.top(ROW), FAINT, "There is nothing of this kind in your bag.");
        }
        ui.grid(&format!("bag.{}", self.filter), body, shown.len(), Vec2::splat(CELL), |ui, i, cell| {
            let Some(stack) = self.items.stacks.get(&shown[i]).copied() else { return };
            let picture = icon(&self.items, stack.item, stack.tint);
            let chosen = self.chosen == Some(stack.id);
            if ui.tile(cell.shrink(3.0), Some(&picture), stack.at_hand(), chosen, &self.items.name(stack.item)) {
                self.chosen = Some(stack.id);
            }
            if self.items.is_worn(stack.id) {
                ui.hud.disc(Disc { center: cell.min + 12.0, radius: 5.0 }, [0.45, 0.9, 0.45, 1.0], 0.0);
            }
        });
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if screen == MAIN {
            self.figure.put_away(game);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine sits in slot 1 of its car, which is the head of a player.
    #[test]
    fn the_parts_of_a_car_are_no_clothes() {
        let group = |kind, slot| FILTERS[group(&Definition { kind, slot, ..Default::default() })];
        assert_eq!([group(9, 1), group(10, 7), group(11, 0)], ["Extras"; 3]);
        assert_eq!([group(1, 1), group(1, 17), group(1, 7), group(1, 8)], ["Clothes", "Clothes", "Weapons", "Extras"]);
    }

    #[test]
    fn a_find_is_told_once_and_not_when_a_reward_tells_it() {
        let reward = |item| Reward { prizes: vec![reward::Prize { item, ..Default::default() }], ..Reward::default() };
        let mut finds = Finds::default();
        finds.came(1, 2);
        finds.came(1, 1);
        finds.came(2, 1);
        finds.told(&reward(2));
        finds.told(&reward(3));
        finds.came(3, 1);
        assert_eq!(finds.tell(0.3), []);
        assert_eq!((finds.tell(0.3), finds.tell(0.3)), (vec![(1, 3)], vec![]));
        finds.came(3, 1);
        assert_eq!(finds.tell(1.0), [(3, 1)]);
        // A fish has a card of its own, and what comes shortly after each other is told together.
        finds.fish = TOLD_S;
        finds.came(4, 1);
        assert_eq!(finds.tell(1.0), []);
        finds.came(5, 1);
        assert_eq!(finds.tell(0.3), []);
        finds.came(6, 1);
        assert_eq!((finds.tell(0.3), finds.tell(0.3)), (vec![], vec![(5, 1), (6, 1)]));
        let names = ["Hat", "2 x Boots", "Belt", "Ring"].map(String::from);
        assert_eq!(into_the_bag(&names).unwrap(), "Into your bag: Hat, 2 x Boots and 2 more");
    }
}
