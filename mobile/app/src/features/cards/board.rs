//! The table of a running duel: a tap looks at a card, a drag plays it. A hand card goes into a
//! column, a trick onto the battle, any card onto the player's own corner (the inventory); a creature
//! on the table is dragged up to hunt or attack. What a drag does, the looked-at card's buttons do
//! too.
use super::{
    ai,
    data::{ASPECT, Data, Look, counted},
    rules::{Act, Ask, COLUMNS, Duel, GOAL, Id, Spots, Stage},
    words::{Known, When},
};
use crate::{
    fonts::Face,
    hud::{Color, GOLD, Rect, WHITE},
    ui::{Drag, FAINT, GAP, ROW, Ui},
};
use fr_assets::tcg::Kind;
use glam::Vec2;
use std::sync::Arc;

const TABLE: Color = [0.05, 0.13, 0.20, 1.0];
const PLACE: Color = [1.0, 1.0, 1.0, 0.07];
/// Under dark words.
const SHEET: Color = [0.93, 0.89, 0.80, 1.0];
const OPEN: Color = [0.35, 0.95, 0.45, 0.35];
const CAN: Color = [0.35, 0.95, 0.45, 0.9];
/// (R) The opponent's pace, in seconds, so that one can follow.
const THINKS: f32 = 0.9;
const TOLD: f32 = 3.0;

/// The player on the other side.
#[derive(Debug, Clone, Default)]
pub struct Rival {
    pub name: String,
    pub avatar: String,
}

pub struct Table {
    pub duel: Duel,
    pub rival: Rival,
    /// The card that is looked at.
    looks: Option<Id>,
    /// The inventories are looked at.
    stock: bool,
    chosen: Option<Id>,
    leaving: bool,
    /// This duel can no longer pay, and whether the player has read so.
    unpaid: Option<bool>,
    tells: Option<(&'static str, f32)>,
    /// What the opponent did last.
    recent: Option<Id>,
    wait: f32,
    moves: (u32, u32),
    /// A test lets the computer play this side too.
    auto: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Column(usize),
    /// Over the opponent's half.
    Beyond(usize),
    Inventory,
}

impl Table {
    /// The player is side 0.
    pub fn new(decks: [Vec<Arc<Known>>; 2], rival: Rival, seed: u64) -> Self {
        Self {
            duel: Duel::new(decks, (seed >> 7) as usize & 1, seed),
            rival,
            looks: None,
            stock: false,
            chosen: None,
            leaving: false,
            unpaid: None,
            tells: None,
            recent: None,
            wait: THINKS,
            moves: (0, 0),
            auto: false,
        }
    }

    pub fn update(&mut self, dt: f32) {
        if let Some((_, left)) = &mut self.tells {
            *left -= dt;
        }
        self.tells = self.tells.filter(|(_, left)| *left > 0.0);
        if self.leaving || self.unpaid == Some(false) {
            return;
        }
        let Some(side) = self.duel.next().filter(|side| *side == 1 || self.auto) else {
            self.wait = THINKS;
            return;
        };
        self.wait -= dt;
        if self.wait > 0.0 {
            return;
        }
        self.wait = if self.auto { THINKS * 0.3 } else { THINKS };
        if self.moves.0 != self.duel.turn() {
            self.moves = (self.duel.turn(), 0);
        }
        self.moves.1 += 1;
        let Some(act) = ai::choose(&self.duel, side, self.moves.1) else { return };
        if side == 1
            && let Act::Play(id, _) | Act::Use(id, _) | Act::Trick(id) = act
        {
            self.recent = Some(id);
        }
        if self.duel.act(side, act).is_err() {
            // It cannot be, but a duel must never stand still.
            log::warn!("cards: the opponent chose {act:?}");
            self.duel.yield_to(1 - side);
        }
        // The next question starts without the answer to this one.
        self.chosen = None;
    }

    /// The server no longer counts this duel. The player hears it at once, and it stays on the table.
    pub fn lose_prize(&mut self) {
        self.unpaid.get_or_insert(false);
    }

    pub fn pays(&self) -> bool {
        self.unpaid.is_none()
    }

    /// The phone's back key: out of what is looked at, then the question whether to give up.
    pub fn back(&mut self) {
        if self.unpaid == Some(false) {
            self.unpaid = Some(true);
        } else if self.looks.is_some() || self.stock || self.leaving {
            (self.looks, self.stock, self.leaving) = (None, false, false);
        } else {
            self.leaving = true;
        }
    }

    fn act(&mut self, act: Act) {
        match self.duel.act(0, act) {
            Ok(()) => (self.looks, self.chosen, self.tells) = (None, None, None),
            Err(why) => self.tells = Some((why, TOLD)),
        }
    }

    fn can(&self, act: Act) -> bool {
        self.duel.may(0, act).is_ok()
    }

    /// Give up now? True once the player said so.
    pub fn draw(&mut self, ui: &mut Ui, data: &mut Data, testing: bool) -> bool {
        let screen = Rect { min: Vec2::ZERO, max: ui.screen.size };
        ui.hud.rect(screen, TABLE);
        ui.cover(screen);
        let mut rest = ui.safe();
        let size = rest.size();
        let left = rest.left((size.x * 0.14).clamp(96.0, 170.0));
        let right = rest.right((size.x * 0.17).clamp(116.0, 200.0));
        rest.left(GAP);
        rest.right(GAP);
        let hand = rest.bottom((size.y * 0.30).clamp(90.0, 250.0));
        rest.bottom(4.0);
        let hint = rest.top(18.0);
        let ask = self.duel.ask.clone().filter(|ask| ask.side == 0);
        // What this frame's taps open is drawn in the next one, or the same tap would close it.
        let looks = self.looks;
        let hands = self.duel.stage == Stage::Hands;
        let over = self.looks.is_some() || self.stock || self.leaving || ask.is_some() || hands || self.unpaid == Some(false);

        self.corners(ui, data, left, over);
        let text = self.tells.map_or_else(|| self.hint(), |(why, _)| why);
        let mut hint = hint;
        if self.unpaid.is_some() {
            let note = hint.right(64.0);
            ui.line(note, Face::Bold, 12.0, [1.0, 0.55, 0.45, 1.0], "No prize", 1.0);
        }
        ui.line(hint, Face::Bold, 14.0, if self.tells.is_some() { [1.0, 0.55, 0.45, 1.0] } else { GOLD }, text, 0.5);
        let mut half = rest;
        let foes = half.top(rest.size().y * 0.5 - 2.0);
        half.top(4.0);
        let battle = self.duel.battle.is_some();
        let mut drag = None;
        for column in 0..COLUMNS {
            drag = drag.or(self.column(ui, data, [foes, half], column, over || battle));
        }
        if battle {
            self.battle(ui, data, rest, over);
        }
        drag = drag.or(self.hand(ui, data, hand, over));
        self.side(ui, data, right, over, testing);
        if let Some((id, drag)) = drag {
            self.dragged(ui, data, (id, drag), [foes, half, left], hand.size().y);
        }
        if self.unpaid == Some(false) {
            return self.no_prize(ui);
        } else if self.leaving {
            return self.leave(ui);
        } else if let Some(ask) = ask {
            self.ask(ui, data, &ask);
        } else if let Some(id) = looks {
            self.look(ui, data, id);
        } else if hands {
            self.first_hand(ui, data);
        } else if self.stock {
            self.stock(ui, data);
        }
        false
    }

    fn hint(&self) -> &'static str {
        let duel = &self.duel;
        let mine = &duel.sides[0];
        if duel.next() == Some(1) {
            return "Your opponent is thinking.";
        }
        if let Some(battle) = &duel.battle {
            return if battle.shown { "Every gem counts one." } else { "Play a trick for your stars, or fight." };
        }
        match duel.stage {
            Stage::Set if !mine.placed && !mine.hand.is_empty() => "Drag one card to your corner: every card there is a coin.",
            Stage::Set if duel.acts(0).iter().any(|act| matches!(act, Act::Play(..))) => "Drag a creature into a column.",
            Stage::Set | Stage::Go if (0..COLUMNS).any(|at| self.can(Act::Hunt(at)) || self.can(Act::Attack(at))) => {
                "Drag a creature up to hunt or attack."
            }
            _ => "End your turn when you are done.",
        }
    }

    /// The two players: face, score, cards and coins. The own one is where cards become coins.
    fn corners(&mut self, ui: &mut Ui, data: &mut Data, area: Rect, over: bool) {
        let mut rest = area;
        let top = rest.top(area.size().y * 0.5 - 3.0);
        rest.top(6.0);
        for (side, area) in [(1, top), (0, rest)] {
            ui.hud.rounded(area, 10.0, if self.duel.active == side { [0.16, 0.36, 0.62, 0.75] } else { [0.0, 0.0, 0.0, 0.35] });
            let mut room = area.shrink(6.0);
            let one = &self.duel.sides[side];
            let score = room.top((area.size().y * 0.26).clamp(26.0, 48.0));
            ui.line(score, Face::Title, score.size().y * 0.8, GOLD, &format!("{} / {GOAL}", one.score()), 0.5);
            let name = if side == 0 { "You" } else { self.rival.name.as_str() };
            let line = room.top(18.0);
            ui.line(line, Face::Bold, 13.0, WHITE, name, 0.5);
            let cards = [format!("Coins {} / {}", one.coins, one.inventory.len()), format!("Hand {}  Deck {}", one.hand.len(), one.deck.len())];
            for text in cards {
                let line = room.top(16.0);
                ui.line(line, Face::Body, 12.0, WHITE, &text, 0.5);
            }
            room.top(4.0);
            if side == 1 {
                let wide = room.size().min_element();
                data.face(ui, Rect::around(room.center(), Vec2::splat(wide)), &self.rival.avatar);
            } else {
                // The open cards of the inventory lie here.
                let open: Vec<Id> = one.inventory.iter().copied().filter(|id| self.duel.things[*id].open).collect();
                let step = room.size().x / open.len().max(2) as f32;
                for (at, id) in open.iter().enumerate() {
                    let place = Rect::new(room.min + Vec2::new(at as f32 * step, 0.0), Vec2::new(step - 2.0, room.size().y));
                    data.card(ui, place, self.duel.known(*id), Look::default());
                }
            }
            if !over && ui.tapped(area) {
                self.stock = true;
            }
        }
    }

    fn column(&mut self, ui: &mut Ui, data: &mut Data, rows: [Rect; 2], column: usize, over: bool) -> Option<(Id, Drag)> {
        let mut held = None;
        for (side, row) in [(1, rows[0]), (0, rows[1])] {
            let cell = cell(row, column);
            ui.hud.rounded(cell, 10.0, PLACE);
            let (place, pile) = places(cell);
            let count = self.duel.sides[side].piles[column].len();
            if count > 0 {
                let high = (pile.size().x / ASPECT).min(pile.size().y * 0.6);
                let back = Rect::around(pile.center() - Vec2::new(0.0, 8.0), Vec2::new(high * ASPECT, high));
                data.back(ui, back);
                let line = Rect::around(Vec2::new(pile.center().x, back.max.y + 10.0), Vec2::new(pile.size().x, 18.0));
                ui.line(line, Face::Bold, 15.0, GOLD, &count.to_string(), 0.5);
            }
            let Some(id) = self.duel.sides[side].field[column] else { continue };
            let acts = side == 0 && (self.can(Act::Hunt(column)) || self.can(Act::Attack(column)));
            let look = Look { rim: (acts && !over).then_some(CAN), ..self.look_of(id) };
            data.card(ui, place, self.duel.known(id), look);
            if over {
                continue;
            }
            match ui.drag(place) {
                Some(drag) if drag.tap => self.looks = Some(id),
                Some(drag) if side == 0 => held = Some((id, drag)),
                _ => {}
            }
        }
        held
    }

    fn look_of(&self, id: Id) -> Look {
        let thing = &self.duel.things[id];
        let note = match (thing.stunned, thing.zapped) {
            (true, _) => Some("Stunned"),
            (_, true) => Some("Zapped"),
            _ => None,
        };
        Look { power: Some(self.duel.power(id)), dim: note.is_some(), note, rim: None, under: thing.under.len() }
    }

    fn hand(&mut self, ui: &mut Ui, data: &mut Data, area: Rect, over: bool) -> Option<(Id, Drag)> {
        let cards = self.duel.sides[0].hand.clone();
        let wide = area.size().y * ASPECT;
        let step = ((area.size().x - wide) / cards.len().saturating_sub(1).max(1) as f32).min(wide + 6.0);
        let start = area.center().x - (step * cards.len().saturating_sub(1) as f32 + wide) * 0.5;
        let mut held = None;
        for (at, id) in cards.iter().enumerate() {
            let place = Rect::new(Vec2::new(start + at as f32 * step, area.min.y), Vec2::new(wide, area.size().y));
            // What is under the next card is not this one's.
            let seen = if at + 1 == cards.len() { place } else { Rect { max: Vec2::new(place.min.x + step.min(wide), place.max.y), ..place } };
            let drag = if over { None } else { ui.drag(seen) };
            if let Some(drag) = drag {
                if drag.tap {
                    self.looks = Some(*id);
                } else {
                    held = Some((*id, drag));
                    if drag.at.distance(drag.from) > 10.0 {
                        continue;
                    }
                }
            }
            let plays = self.can(Act::Trick(*id)) || (0..COLUMNS).any(|column| self.can(Act::Play(*id, column)));
            let look = Look { rim: (plays && !over).then_some(CAN), ..Look::default() };
            data.card(ui, place, self.duel.known(*id), look);
        }
        held
    }

    /// What a drag to a place does.
    fn meaning(&self, id: Id, spot: Spot) -> Option<Act> {
        if let Some(column) = self.duel.column(id) {
            return match spot {
                // As the hint says: some cards let it hunt past a foe that it cannot attack.
                Spot::Beyond(_) if self.duel.hunts_past(id) => Some(Act::Hunt(column)),
                Spot::Beyond(_) => Some(Act::Attack(column)),
                _ => None,
            };
        }
        match spot {
            Spot::Inventory => Some(Act::Place(id)),
            _ if self.duel.known(id).card.kind == Kind::Trick => Some(Act::Trick(id)),
            Spot::Column(column) | Spot::Beyond(column) => Some(Act::Play(id, column)),
        }
    }

    /// The card under the finger, and where it may go.
    fn dragged(&mut self, ui: &mut Ui, data: &mut Data, (id, drag): (Id, Drag), [foes, mine, corner]: [Rect; 3], high: f32) {
        let own = Rect { min: Vec2::new(corner.min.x, corner.center().y), ..corner };
        let on_table = self.duel.column(id).is_some();
        let mut spots = vec![(Spot::Inventory, own)];
        for column in 0..COLUMNS {
            spots.push((Spot::Column(column), cell(mine, column)));
            spots.push((Spot::Beyond(column), cell(foes, column)));
        }
        let mut found = None;
        for (spot, rect) in spots {
            let Some(act) = self.meaning(id, spot) else { continue };
            // A creature acts in its own column, wherever above the finger is.
            let shown = !on_table || matches!(spot, Spot::Beyond(column) if Some(column) == self.duel.column(id));
            if shown && self.can(act) {
                ui.hud.rounded(rect, 10.0, OPEN);
            }
            if rect.shrink(-4.0).holds(drag.at) {
                found = Some(act);
            }
        }
        if drag.dropped {
            if let Some(act) = found {
                self.act(act);
            }
            return;
        }
        if drag.at.distance(drag.from) < 10.0 {
            return;
        }
        let size = Vec2::new(high * ASPECT, high) * 1.1;
        let place = Rect::around(drag.at - Vec2::new(0.0, size.y * 0.35), size);
        data.card(ui, place, self.duel.known(id), Look::default());
    }

    /// The buttons, the opponent's last card and what happened.
    fn side(&mut self, ui: &mut Ui, data: &mut Data, area: Rect, over: bool, testing: bool) {
        let mut rest = area;
        let up = rest.top(ROW);
        if ui.button_if(!over, up, "Give up") {
            self.leaving = true;
        }
        rest.top(GAP);
        let quiet = !over && self.duel.battle.is_none() && self.duel.next() == Some(0);
        let end = rest.bottom(ROW);
        if ui.button_if(quiet && self.can(Act::End), end, "End turn") {
            self.act(Act::End);
        }
        rest.bottom(GAP);
        let hunters: Vec<usize> = (0..COLUMNS).filter(|column| self.can(Act::Hunt(*column))).collect();
        if quiet && !hunters.is_empty() {
            let all = rest.bottom(ROW);
            if ui.button(all, if hunters.len() > 1 { "All hunt" } else { "Hunt" }) {
                for hunt in hunters.into_iter().map(Act::Hunt) {
                    // A hunt may bring up a question, which comes first.
                    if self.can(hunt) {
                        self.act(hunt);
                    }
                }
            }
            rest.bottom(GAP);
        }
        if testing {
            let auto = rest.bottom(26.0);
            if ui.button(auto, if self.auto { "Test: stop" } else { "Test: play" }) {
                self.auto = !self.auto;
            }
            rest.bottom(4.0);
        }
        if let Some(id) = self.recent.filter(|_| rest.size().y > 150.0) {
            let high = (rest.size().x * 0.62 / ASPECT).min(rest.size().y * 0.5);
            let place = rest.bottom(high);
            data.card(ui, place, self.duel.known(id), Look::default());
            if !over && ui.tapped(place) {
                self.looks = Some(id);
            }
            rest.bottom(4.0);
        }
        // The newest lines, from below.
        let em = 11.5;
        let mut y = rest.max.y;
        for (age, line) in self.duel.log.iter().rev().enumerate() {
            let lines = ui.hud.wrap(Face::Body, em, line, rest.size().x);
            y -= lines.len() as f32 * em * 1.2 + 3.0;
            if y < rest.min.y {
                break;
            }
            for (at, line) in lines.iter().enumerate() {
                let at = Vec2::new(rest.min.x, y + at as f32 * em * 1.2);
                ui.hud.write(at, Face::Body, em, if age == 0 { WHITE } else { FAINT }, line);
            }
        }
    }

    /// Both fighters, large, with their stars, and the flipped cards once both have passed.
    fn battle(&mut self, ui: &mut Ui, data: &mut Data, area: Rect, over: bool) {
        let Some(battle) = self.duel.battle.clone() else { return };
        ui.panel(area);
        let mut room = area.shrink(8.0);
        let wide = (room.size().y * ASPECT).min(room.size().x * 0.3);
        let mine = if self.duel.things[battle.attacker].owner == 0 { battle.attacker } else { battle.defender };
        let theirs = battle.attacker + battle.defender - mine;
        let places = [room.left(wide), room.right(wide)];
        for (id, place) in [mine, theirs].into_iter().zip(places) {
            let look = Look { note: self.duel.column(id).is_none().then_some("Gone"), dim: false, ..self.look_of(id) };
            data.card(ui, place, self.duel.known(id), look);
            if !over && ui.tapped(place) {
                self.looks = Some(id);
            }
        }
        room.left(GAP);
        room.right(GAP);
        let attacks = battle.attacker == mine;
        let (a, d) = (self.duel.power(battle.attacker).0, self.duel.resists(battle.attacker, battle.defender));
        let line = room.top(20.0);
        ui.line(line, Face::Bold, 15.0, GOLD, if attacks { "You attack" } else { "You defend" }, 0.5);
        let line = room.top(26.0);
        let words = if attacks { format!("{a} against {d}") } else { format!("{d} against {a}") };
        ui.line(line, Face::Title, 20.0, WHITE, &words, 0.5);
        let go = room.bottom(ROW);
        if battle.shown {
            if ui.button_if(!over, go, "Go on") {
                self.act(Act::Settle);
                return;
            }
            room.bottom(4.0);
            for (side, half) in [(0, room.left(room.size().x * 0.5)), (1, room)] {
                let mut half = half.shrink(2.0);
                let gems = half.bottom(16.0);
                self.gems(ui, data, gems, battle.gems[side]);
                let cards = &battle.flipped[side];
                cards_in(half, cards.len(), |at, place| data.card(ui, place, self.duel.known(cards[at]), Look::default()));
            }
            return;
        }
        let line = room.top(18.0);
        ui.line(line, Face::Body, 13.0, WHITE, &format!("Stars: {} against {}", battle.stars[0], battle.stars[1]), 0.5);
        if ui.button_if(!over && battle.next == 0, go, "Fight") {
            self.act(Act::Pass);
            return;
        }
        room.bottom(4.0);
        // What the cards on the table can do with stars.
        let uses: Vec<Act> = self.duel.acts(0).into_iter().filter(|act| matches!(act, Act::Use(..))).collect();
        for act in uses {
            let Act::Use(id, at) = act else { continue };
            if room.size().y < ROW {
                break;
            }
            let row = room.top(ROW);
            let label = format!("{}: {}", self.duel.known(id).card.title, self.price(id, at));
            if ui.button_if(!over, row, &label) {
                self.act(act);
                return;
            }
            room.top(4.0);
        }
    }

    fn gems(&self, ui: &mut Ui, data: &mut Data, row: Rect, gems: [i32; 4]) {
        const APART: f32 = 30.0;
        let gems: Vec<_> = ["yellow", "red", "green", "blue"].into_iter().zip(gems).filter(|(_, count)| *count > 0).collect();
        let step = APART.min(row.size().x / gems.len().max(1) as f32);
        let mut at = Vec2::new(row.center().x - step * gems.len() as f32 * 0.5, row.min.y);
        for (name, count) in gems {
            data.file(ui, Rect::new(at, Vec2::splat(14.0)), &format!("images/card/text_icon_{name}.png"));
            ui.line(Rect::new(at + Vec2::new(15.0, 0.0), Vec2::new(step - 15.0, 14.0)), Face::Bold, 13.0, WHITE, &count.to_string(), 0.0);
            at.x += step;
        }
    }

    fn price(&self, id: Id, at: usize) -> String {
        match self.duel.known(id).abilities.get(at).map(|ability| &ability.when) {
            Some(When::Spend(count, _)) => counted(*count, "coin"),
            Some(When::Stars(count, _)) => counted(*count, "star"),
            _ => String::new(),
        }
    }

    /// One card as large as the screen, with everything that can be done with it.
    fn look(&mut self, ui: &mut Ui, data: &mut Data, id: Id) {
        let known = self.duel.known(id).clone();
        let mut acts = Vec::new();
        for act in self.duel.acts(0) {
            let label = match act {
                Act::Place(one) if one == id => "Into the inventory".into(),
                Act::Play(one, column) if one == id => {
                    let place = ["left", "middle", "right"][column.min(2)];
                    format!("Play {place} ({})", counted(self.duel.cost(id, column), "coin"))
                }
                Act::Trick(one) if one == id => format!("Play for {}", counted(known.card.cost, "star")),
                Act::Use(one, at) if one == id => format!("Use for {}", self.price(id, at)),
                Act::Hunt(column) if self.duel.column(id) == Some(column) => "Hunt".into(),
                Act::Attack(column) if self.duel.column(id) == Some(column) => "Attack".into(),
                _ => continue,
            };
            acts.push((act, label));
        }
        let labels: Vec<&str> = acts.iter().map(|(_, label)| label.as_str()).collect();
        let look = if self.duel.column(id).is_some() { Look { dim: false, note: None, ..self.look_of(id) } } else { Look::default() };
        match large(ui, data, &known, look, &labels) {
            Some(Some(at)) => {
                self.looks = None;
                self.act(acts[at].0);
            }
            Some(None) => self.looks = None,
            None => {}
        }
    }

    /// The top of a question, which can also be answered by giving up.
    fn title(&mut self, ui: &mut Ui, room: &mut Rect, text: &str) {
        let mut head = room.top(ROW);
        room.top(4.0);
        let up = head.right(110.0);
        head.right(GAP);
        // What a price is stands at the end of a question: it goes over more lines rather than be cut.
        const HIGH: f32 = 1.25;
        let lines = |ui: &Ui, em: f32| ui.hud.wrap(Face::Title, em, text, head.size().x);
        let fits = |em: &f32| lines(ui, *em).len() as f32 * em * HIGH <= ROW;
        let em = [20.0, 17.0, 15.0, 13.0].into_iter().find(fits).unwrap_or(11.0);
        let lines = lines(ui, em);
        head.top((ROW - lines.len() as f32 * em * HIGH) * 0.5);
        for line in &lines {
            ui.line(head.top(em * HIGH), Face::Title, em, GOLD, line, 0.5);
        }
        if ui.button(up, "Give up") {
            self.leaving = true;
        }
    }

    fn first_hand(&mut self, ui: &mut Ui, data: &mut Data) {
        let safe = ui.safe();
        ui.panel(safe);
        let mut room = safe.shrink(12.0);
        self.title(ui, &mut room, "Your first cards");
        let mut buttons = room.bottom(ROW);
        room.bottom(GAP);
        let hand = self.duel.sides[0].hand.clone();
        cards_in(room, hand.len(), |at, place| {
            data.card(ui, place, self.duel.known(hand[at]), Look::default());
            if ui.tapped(place) {
                self.looks = Some(hand[at]);
            }
        });
        let half = (buttons.size().x - GAP) * 0.5;
        let keep = buttons.left(half);
        buttons.left(GAP);
        if ui.button_if(self.can(Act::Keep), keep, "Keep them") {
            self.act(Act::Keep);
        } else if ui.button_if(self.can(Act::Redraw), buttons, "Take six others") {
            self.act(Act::Redraw);
        }
    }

    fn ask(&mut self, ui: &mut Ui, data: &mut Data, ask: &Ask) {
        let safe = ui.safe();
        ui.panel(safe);
        let mut room = safe.shrink(12.0);
        self.title(ui, &mut room, &ask.what);
        let mut buttons = room.bottom(ROW);
        room.bottom(GAP);
        if ask.from.len() == 1 || self.chosen.is_some_and(|id| !ask.from.contains(&id)) {
            self.chosen = ask.from.first().copied();
        }
        // The chosen one stands large beside the others, or the one that moves.
        let spots = ask.spots();
        let large = match spots {
            Some(Spots::Field(id)) => Some(id),
            Some(Spots::Piles | Spots::Decks) => None,
            None => self.chosen,
        };
        if let Some(id) = large {
            let place = room.right(room.size().y * ASPECT);
            data.card(ui, place, self.duel.known(id), self.asked(id));
            room.right(GAP);
        }
        // What is agreed to, in the words of the card that asks; on a card they are too small to read.
        if let Some(id) = ask.priced() {
            let alone = ask.yes_or_no();
            let sheet = if alone { room.shrink(4.0) } else { room.top(room.size().y * 0.42) };
            let mut inside = sheet.shrink(if alone { 14.0 } else { 8.0 });
            ui.hud.rounded(sheet, 10.0, SHEET);
            let known = self.duel.known(id);
            if !alone {
                room.top(GAP);
                let name = inside.top(20.0);
                data.words(ui, name, 16.0, &format!("{}:", known.card.title));
            }
            data.words(ui, inside, if alone { 22.0 } else { 17.0 }, &known.card.text);
        }
        if let Some(spots) = spots {
            self.places(ui, data, room, ask, spots);
        } else if !ask.yes_or_no() && ask.looks().is_none() {
            cards_in(room, ask.from.len(), |at, place| {
                let id = ask.from[at];
                let rim = (self.chosen == Some(id)).then_some(GOLD);
                data.card(ui, place, self.duel.known(id), Look { rim, ..self.asked(id) });
                if ui.tapped(place) {
                    self.chosen = Some(id);
                }
            });
        }
        let looks = ask.looks();
        if ask.optional {
            let none = buttons.right(buttons.size().x * 0.3);
            buttons.right(GAP);
            let words = match looks {
                Some((_, back)) => back,
                None if ask.yes_or_no() => "No",
                None => "None",
            };
            if ui.button(none, words) {
                return self.act(Act::Choose(None));
            }
        }
        if ui.button_if(self.chosen.is_some(), buttons, match spots {
            Some(Spots::Field(_)) => "Move there",
            Some(Spots::Piles) => "Choose this pile",
            Some(Spots::Decks) => "Look at this deck",
            None if looks.is_some() => looks.map_or("", |(away, _)| away),
            None if ask.yes_or_no() => "Yes",
            None => "Choose this card",
        }) {
            self.act(Act::Choose(self.chosen));
        }
    }

    /// The columns a creature may go to, each with who stands opposite there; or score piles.
    fn places(&mut self, ui: &mut Ui, data: &mut Data, mut room: Rect, ask: &Ask, spots: Spots) {
        const NAMES: [&str; COLUMNS] = ["Left", "Middle", "Right"];
        let wide = (room.size().x - GAP * (ask.from.len() - 1) as f32) / ask.from.len() as f32;
        for spot in ask.from.iter().copied() {
            if spots == Spots::Decks {
                let place = room.left(wide);
                room.left(GAP);
                ui.hud.rounded(place, 10.0, if self.chosen == Some(spot) { OPEN } else { PLACE });
                let mut inside = place.shrink(8.0);
                ui.line(inside.top(22.0), Face::Bold, 16.0, WHITE, if spot == 0 { "Your deck" } else { "Your opponent's deck" }, 0.5);
                cards_in(inside, 1, |_, place| data.back(ui, place));
                if ui.tapped(place) {
                    self.chosen = Some(spot);
                }
                continue;
            }
            let (side, column) = (spot / COLUMNS, spot % COLUMNS);
            let place = room.left(wide);
            room.left(GAP);
            ui.hud.rounded(place, 10.0, if self.chosen == Some(spot) { OPEN } else { PLACE });
            let mut inside = place.shrink(8.0);
            ui.line(inside.top(22.0), Face::Bold, 16.0, WHITE, NAMES[column], 0.5);
            match spots {
                Spots::Field(id) => match self.duel.sides[1 - self.duel.things[id].owner].field[column] {
                    Some(foe) => cards_in(inside, 1, |_, place| data.card(ui, place, self.duel.known(foe), self.asked(foe))),
                    None => ui.line(inside, Face::Body, 14.0, FAINT, "Nobody opposite", 0.5),
                },
                Spots::Decks => {}
                Spots::Piles => {
                    let whose = if side == 0 { "Your pile" } else { "Your opponent's pile" };
                    ui.line(inside.top(18.0), Face::Body, 14.0, FAINT, whose, 0.5);
                    let count = self.duel.sides[side].piles[column].len();
                    ui.line(inside.bottom(22.0), Face::Bold, 15.0, GOLD, &count.to_string(), 0.5);
                    if count > 0 {
                        cards_in(inside, 1, |_, place| data.back(ui, place));
                    }
                }
            }
            if ui.tapped(place) {
                self.chosen = Some(spot);
            }
        }
    }

    fn asked(&self, id: Id) -> Look {
        if self.duel.column(id).is_some() { self.look_of(id) } else { Look::default() }
    }

    fn stock(&mut self, ui: &mut Ui, data: &mut Data) {
        let safe = ui.safe();
        ui.panel(safe);
        let mut room = safe.shrink(12.0);
        let mut head = room.top(ROW);
        let close = head.right(110.0);
        ui.line(head, Face::Title, 20.0, GOLD, "Inventories", 0.0);
        if ui.button(close, "Close") {
            self.stock = false;
        }
        for (side, title) in [(1, "Your opponent's"), (0, "Yours")] {
            let mut part = if side == 1 { room.top(room.size().y * 0.5) } else { room };
            let line = part.top(20.0);
            let cards = self.duel.sides[side].inventory.clone();
            ui.line(line, Face::Bold, 14.0, WHITE, &format!("{title}: {} cards", cards.len()), 0.0);
            cards_in(part, cards.len(), |at, place| {
                let id = cards[at];
                // The player may look at the own hidden ones, but not at the other's.
                if side == 0 || self.duel.things[id].open {
                    let look = if self.duel.things[id].open { Look::default() } else { Look { dim: true, ..Look::default() } };
                    data.card(ui, place, self.duel.known(id), look);
                    if ui.tapped(place) {
                        self.looks = Some(id);
                    }
                } else {
                    data.back(ui, place);
                }
            });
        }
    }

    fn no_prize(&mut self, ui: &mut Ui) -> bool {
        let safe = ui.safe();
        let panel = Rect::around(safe.center(), Vec2::new(380.0, 190.0).min(safe.size()));
        ui.panel(panel);
        let mut room = panel.shrink(14.0);
        let mut buttons = room.bottom(ROW);
        let text = "The line to the game's server broke, so this duel no longer counts: a win pays no prize. You can play it to its end or stop here.";
        ui.paragraph(room, WHITE, text);
        let stop = buttons.left((buttons.size().x - GAP) * 0.5);
        buttons.left(GAP);
        if ui.button(buttons, "Play on") {
            self.unpaid = Some(true);
        }
        ui.button(stop, "Stop here")
    }

    fn leave(&mut self, ui: &mut Ui) -> bool {
        let safe = ui.safe();
        let panel = Rect::around(safe.center(), Vec2::new(320.0, 150.0).min(safe.size()));
        ui.panel(panel);
        let mut room = panel.shrink(14.0);
        let mut buttons = room.bottom(ROW);
        ui.paragraph(room, WHITE, "Give this duel up? Your opponent wins it.");
        let half = (buttons.size().x - GAP) * 0.5;
        let yes = buttons.left(half);
        buttons.left(GAP);
        if ui.button(buttons, "Play on") {
            self.leaving = false;
        }
        ui.button(yes, "Yes, give up")
    }
}

fn cell(row: Rect, column: usize) -> Rect {
    let wide = (row.size().x - 6.0 * (COLUMNS - 1) as f32) / COLUMNS as f32;
    Rect::new(row.min + Vec2::new(column as f32 * (wide + 6.0), 0.0), Vec2::new(wide, row.size().y))
}

/// The place of the creature, and that of its scored cards beside it.
fn places(cell: Rect) -> (Rect, Rect) {
    let mut room = cell.shrink(4.0);
    let wide = (room.size().y * ASPECT).min(room.size().x * 0.72);
    let pile = Rect { min: Vec2::new(room.min.x + wide + 4.0, room.min.y), ..room };
    (room.left(wide), pile)
}

/// Cards in as many rows as make them largest.
pub fn cards_in(room: Rect, count: usize, mut each: impl FnMut(usize, Rect)) {
    const APART: f32 = 6.0;
    let size = room.size();
    let fit = |rows: usize| {
        let across = count.div_ceil(rows).max(1) as f32;
        let high = size.y / rows as f32 - APART;
        high.min((size.x / across - APART) / ASPECT)
    };
    let Some(rows) = (1..=count.min(6)).max_by(|a, b| fit(*a).total_cmp(&fit(*b))) else { return };
    let (high, across) = (fit(rows), count.div_ceil(rows));
    let wide = high * ASPECT;
    for at in 0..count {
        let (row, column) = (at / across, at % across);
        let here = across.min(count - row * across) as f32;
        let left = room.center().x - here * (wide + APART) * 0.5;
        let top = room.center().y - rows as f32 * (high + APART) * 0.5;
        let min = Vec2::new(left + column as f32 * (wide + APART), top + row as f32 * (high + APART));
        each(at, Rect::new(min, Vec2::new(wide, high)));
    }
}

/// A card as large as the screen, with buttons beside it. `Some(None)`: the player is done looking.
pub fn large(ui: &mut Ui, data: &mut Data, known: &Known, look: Look, buttons: &[&str]) -> Option<Option<usize>> {
    let screen = Rect { min: Vec2::ZERO, max: ui.screen.size };
    ui.hud.rect(screen, [0.0, 0.0, 0.0, 0.88]);
    let mut safe = ui.safe();
    let high = safe.size().y.min(620.0);
    let wide = high * ASPECT;
    let beside = 230.0f32.min(safe.size().x - wide - 16.0);
    safe = Rect::around(safe.center(), Vec2::new(wide + 16.0 + beside, high));
    let card = safe.left(wide);
    data.card(ui, card, known, look);
    safe.left(16.0);
    let close = safe.bottom(ROW);
    let mut done = ui.button(close, "Close").then_some(None);
    safe.bottom(GAP);
    for (at, label) in buttons.iter().enumerate() {
        let row = safe.top(ROW);
        if ui.button(row, label) {
            done = Some(Some(at));
        }
        safe.top(6.0);
    }
    if !known.unread.is_empty() {
        let mut text = format!("(!) This part does nothing here yet: {}", known.unread.join(" "));
        // The card beside it has all the words; where they do not fit here, they are not repeated.
        if ui.measure(safe.size().x, &text) > safe.size().y {
            text = "(!) A part of this card does nothing here yet.".into();
        }
        let used = ui.paragraph(safe, [1.0, 0.75, 0.5, 1.0], &text);
        safe.top(used + 6.0);
    }
    if !known.card.lore.is_empty() && ui.measure(safe.size().x, &known.card.lore) < safe.size().y {
        ui.paragraph(safe, FAINT, &known.card.lore);
    }
    if done.is_none() && ui.tapped(screen) {
        done = Some(None);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::{super::words::tests::card, *};

    #[test]
    fn a_question_starts_without_the_last_answer() {
        let deck = || (0..40).map(|id| Arc::new(card(id, Kind::Creature, [1, 1, 1], [0; 4], ""))).collect();
        let mut table = Table::new([deck(), deck()], Rival::default(), 0);
        // The computer plays both sides, as in a test on the phone.
        table.auto = true;
        for _ in 0..2 {
            table.chosen = Some(0);
            table.update(THINKS);
            assert_eq!((table.moves.1 > 0, table.chosen), (true, None));
        }
    }

    #[test]
    fn cards_fill_their_room_and_stay_in_it() {
        let room = Rect::new(Vec2::new(10.0, 20.0), Vec2::new(500.0, 200.0));
        for count in 0..20 {
            let mut all: Vec<Rect> = Vec::new();
            cards_in(room, count, |_, place| all.push(place));
            assert_eq!(all.len(), count);
            for (at, one) in all.iter().enumerate() {
                assert!(room.shrink(-0.1).holds(one.min) && room.shrink(-0.1).holds(one.max), "{count}: {one:?}");
                assert!(all[..at].iter().all(|other| !other.meets(one)));
            }
        }
    }
}
