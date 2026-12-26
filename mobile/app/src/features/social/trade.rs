//! Trading with a player, and giving them something.
//!
//! Nothing moves before both said yes to the same offers. The server counts every change
//! (`trade::Session::counter`) and takes a yes only for the count it names, so what is asked last here
//! holds the offers it was asked about: any change takes the question away, and says so.
//! A gift is a trade in which the other gives nothing: the server has no other way.
use crate::{
    feature::Game,
    features::bag,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    ui::{Entry, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::wire::{
    items::Items,
    server::name_filter::star,
    social::{self, Name, Offer, TRADE_WAIT_S, TradeNews},
};
use std::collections::BTreeMap;

/// (R) After the other changed something the button waits, so that a finger already on its way does
/// not agree to it.
const LOOK_S: f32 = 2.0;
/// (R) The server counts its ten seconds from a little later than the phone.
const LATER_S: f32 = 0.5;
/// The most coins somebody can have (`trade::MAX_COINS` is private to the server).
const COINS: u32 = i32::MAX as u32;

/// What one player puts on the table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Side {
    coins: u32,
    items: BTreeMap<i32, Offer>,
}

impl Side {
    fn is_empty(&self) -> bool {
        self.coins == 0 && self.items.is_empty()
    }

    /// What it is, over its list.
    fn title(&self, who: &str) -> String {
        match self.items.len() + usize::from(self.coins > 0) {
            0 | 1 => format!("{who}:"),
            many => format!("{who} these {many} things:"),
        }
    }
}

/// What to call an item once the server has said what it is. The game has no word for a few hundred.
fn known(items: &Items, item: i32) -> Option<String> {
    let what = items.definitions.get(&item)?;
    Some(freerealms_net::text(what.name).filter(|name| !name.is_empty()).unwrap_or_else(|| format!("Item {item}")))
}

/// A trade that is going on.
#[derive(Clone, Debug, PartialEq)]
pub struct Deal {
    pub session: u32,
    pub with: Name,
    /// The player started it to give something.
    gift: bool,
    /// The server's count of the changes.
    counter: u32,
    mine: Side,
    theirs: Side,
    ready: bool,
    they_are_ready: bool,
    /// The count for which the player last pressed Ready, unless they took it back. The server's answer
    /// to an earlier "not ready" can come after it.
    asked: Option<u32>,
    /// Seconds since both are ready.
    both: Option<f32>,
    /// Seconds since the other changed something.
    changed: f32,
    /// A change took back a "ready" of the player.
    undone: bool,
    said_yes: bool,
}

impl Deal {
    fn new(session: u32, with: Name, gift: bool) -> Self {
        Self {
            session,
            with,
            gift,
            counter: 0,
            mine: Side::default(),
            theirs: Side::default(),
            ready: false,
            they_are_ready: false,
            asked: None,
            both: None,
            changed: LOOK_S,
            undone: false,
            said_yes: false,
        }
    }

    fn unready(&mut self) {
        (self.ready, self.they_are_ready, self.both, self.said_yes) = (false, false, None, false);
    }

    fn hear(&mut self, news: &TradeNews) {
        let (counter, mine) = match news {
            TradeNews::Coins { counter, mine, .. } | TradeNews::Item { counter, mine, .. } | TradeNews::Count { counter, mine, .. } => (*counter, *mine),
            TradeNews::Lock(true) => return self.they_are_ready = true,
            TradeNews::Lock(false) => {
                self.undone |= self.ready;
                return self.unready();
            }
            TradeNews::BothLocked => {
                // The server takes a "ready" only for the offers as they are now.
                if self.asked == Some(self.counter) {
                    (self.ready, self.undone) = (true, false);
                }
                (self.they_are_ready, self.both) = (true, self.ready.then_some(0.0));
                return;
            }
            _ => return,
        };
        let side = if mine { &mut self.mine } else { &mut self.theirs };
        let before = side.clone();
        match news {
            TradeNews::Coins { coins, .. } => side.coins = *coins,
            TradeNews::Item { offer, .. } if offer.count > 0 => drop(side.items.insert(offer.item, *offer)),
            TradeNews::Item { offer, .. } => drop(side.items.remove(&offer.item)),
            TradeNews::Count { item, count: 0, .. } => drop(side.items.remove(item)),
            TradeNews::Count { item, count, .. } => {
                if let Some(offer) = side.items.get_mut(item) {
                    offer.count = *count;
                }
            }
            _ => {}
        }
        // The answer to a refused offer repeats what is there.
        let same = *side == before && counter == self.counter;
        self.counter = counter;
        if !same {
            self.undone |= self.ready;
            self.unready();
            if !mine {
                self.changed = 0.0;
            }
        }
    }

    /// The player says that they are ready, or not any more. Gives the request.
    fn lock(&mut self, on: bool) -> Vec<u8> {
        if !on {
            self.unready();
        }
        (self.ready, self.undone, self.asked) = (on, false, on.then_some(self.counter));
        social::lock_trade(self.session, self.counter, on)
    }

    /// Whether the player can see what every thing on the table is. Nobody may agree to anything else.
    fn is_clear(&self, items: &Items) -> bool {
        self.mine.items.values().chain(self.theirs.items.values()).all(|offer| known(items, offer.definition).is_some())
    }

    /// Whether the player may say that they are ready.
    fn may_agree(&self) -> bool {
        !self.ready && self.changed >= LOOK_S && !(self.mine.is_empty() && self.theirs.is_empty())
    }

    /// Seconds until the last yes counts; `None` before both are ready.
    fn wait(&self) -> Option<f32> {
        self.both.map(|since| (TRADE_WAIT_S + LATER_S - since).max(0.0))
    }
}

#[derive(Default)]
pub struct Trade {
    pub deal: Option<Deal>,
    /// To whom the player wants to give something.
    gift_for: Option<u64>,
    /// The bag shows, to add from it.
    adding: bool,
    /// Coins as written.
    coins: String,
    /// How many of a stack to add.
    amount: Option<(i32, String)>,
}

impl Trade {
    /// Ask somebody, for a gift or for a trade.
    pub fn ask(&mut self, game: &mut Game, guid: u64, name: &str, gift: bool) {
        self.gift_for = gift.then_some(guid);
        for request in social::ask_trade(game.me(), guid) {
            game.send(&request);
        }
        let what = if gift { "They have to say yes before you can give them something." } else { "They have to say yes first." };
        game.say(format!("You asked {} to trade. {what}", star(name)));
    }

    /// Take in what the server said; true when a trade begins.
    pub fn hear(&mut self, session: u32, news: &TradeNews) -> bool {
        match news {
            TradeNews::Start { with, guid } => {
                let gift = self.gift_for.take() == Some(*guid);
                *self = Self { deal: Some(Deal::new(session, with.clone(), gift)), ..Self::default() };
                return true;
            }
            TradeNews::End => {
                if self.deal.as_ref().is_some_and(|deal| deal.session == session) {
                    *self = Self::default();
                }
            }
            news => {
                if let Some(deal) = self.deal.as_mut().filter(|deal| deal.session == session) {
                    deal.hear(news);
                }
            }
        }
        false
    }

    pub fn status(&mut self, code: u8) -> &'static str {
        self.gift_for = None;
        match code {
            1 => "The other player stopped the trade. Nothing was traded.",
            2 => "The other player has left. Nothing was traded.",
            3 | 4 => "Something on the table was no longer there. Nothing was traded.",
            6 => "The trade is done.",
            9 | 10 => "There is no room for so many of one thing. Nothing was traded.",
            _ => "The trade has ended. Nothing was traded.",
        }
    }

    pub fn update(&mut self, dt: f32) {
        if let Some(deal) = &mut self.deal {
            deal.changed += dt;
            if let Some(since) = &mut deal.both {
                *since += dt;
            }
        }
    }

    /// The window was closed: that ends the trade.
    pub fn leave(&mut self, game: &mut Game) {
        if let Some(deal) = self.deal.take() {
            game.send(&social::cancel_trade(deal.session));
            game.say(if deal.said_yes {
                // The yes and this cross on the way; the server's next line says which came first.
                "You left the trade after your yes. If the other player said yes too, it is done."
            } else {
                "You stopped the trade. Nothing was traded."
            });
        }
        *self = Self::default();
    }

    pub fn screen(&mut self, game: &mut Game, ui: &mut Ui, items: &Items) {
        let Some(deal) = &mut self.deal else {
            return game.close("trade");
        };
        let name = deal.with.shown();
        let title = if deal.gift { format!("A gift for {name}") } else { format!("Trade with {name}") };
        let mut body = ui.window(&title, super::GRID);
        let clear = deal.is_clear(items);
        if !clear {
            // The time to look begins when there is something to see.
            deal.changed = 0.0;
        }
        const UNCLEAR: &str = "The server has not said yet what everything here is. You cannot agree before it does.";
        // Both are ready: nothing but the last question, about exactly these offers.
        if let Some(wait) = deal.wait() {
            let mut foot = body.bottom(ROW);
            body.bottom(GAP);
            let last = match (deal.said_yes, wait > 0.0) {
                (true, _) => format!("Waiting for {name} to say yes too."),
                _ if !clear => UNCLEAR.into(),
                (_, true) => format!("Read it once more. You can say yes in {:.0} s.", wait.ceil()),
                _ => "Is this right? After your yes it cannot be undone.".into(),
            };
            let line = body.bottom(ui.measure(body.size().x, &last));
            ui.paragraph(line, if clear { FAINT } else { GOLD }, &last);
            body.bottom(GAP);
            // As many things as there are: they scroll, and the buttons stay where they are.
            let mut mine = body.left((body.size().x - GAP) * 0.5);
            body.left(GAP);
            ui.line(mine.top(22.0), Face::Bold, TEXT, GOLD, &deal.mine.title("You give"), 0.0);
            if deal.mine.is_empty() {
                ui.paragraph(mine, FAINT, "Nothing.");
            } else {
                side(ui, "social.last.mine", mine, &deal.mine, items, |_| {});
            }
            ui.line(body.top(22.0), Face::Bold, TEXT, GOLD, &deal.theirs.title("You get"), 0.0);
            if deal.theirs.is_empty() {
                let nothing = if deal.gift { "Nothing. A gift cannot be taken back." } else { "NOTHING. This cannot be taken back." };
                ui.paragraph(body, GOLD, nothing);
            } else {
                side(ui, "social.last.theirs", body, &deal.theirs, items, |_| {});
            }
            if ui.button(foot.left(150.0), "No, go back") {
                game.send(&deal.lock(false));
            }
            let yes = if deal.gift { "Yes, give it" } else { "Yes, trade" };
            if ui.button_if(wait == 0.0 && clear && !deal.said_yes, foot.right(170.0), yes) {
                deal.said_yes = true;
                game.send(&social::accept_trade(deal.session, deal.counter));
            }
            return;
        }
        if let Some((stack, text)) = &mut self.amount {
            let (stack, most) = (*stack, items.stacks.get(stack).map_or(0, |one| one.at_hand()));
            let item = items.stacks.get(&stack).map_or_else(String::new, |one| items.name(one.item));
            ui.text(body.top(28.0), WHITE, &format!("How many {item}? You have {most}."));
            let mut row = body.top(ROW);
            let done = ui.entry("social.amount", row.left(140.0), text, "Number", 9, (Entry::Number, TEXT));
            row.left(GAP);
            let count = text.trim().parse().ok().filter(|count| (1..=most).contains(count));
            let put = ui.button_if(count.is_some(), row.left(150.0), "Put on the table") || done;
            row.left(GAP);
            let back = ui.button(row.left(110.0), "Go back");
            if let (Some(count), true) = (count, put) {
                game.send(&social::offer_item(deal.session, stack, count));
            }
            if put && count.is_some() || back {
                self.amount = None;
            }
            return;
        }
        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        if self.adding {
            ui.text(body.top(24.0), WHITE, "What do you want to put on the table?");
            // The server takes nothing that is worn, rented or bound to its owner.
            let worn = |id: i32| items.jobs.values().any(|job| job.worn.values().any(|one| *one == id));
            let free = items.stacks.values().filter(|stack| {
                let bound = items.what(stack.id).is_none_or(|what| what.no_trade);
                !bound && stack.at_hand() > 0 && stack.rented_until.is_none() && !worn(stack.id) && !deal.mine.items.contains_key(&stack.id)
            });
            let mut free: Vec<_> = free.map(|stack| (items.name(stack.item), stack)).collect();
            free.sort_by(|a, b| (&a.0, a.1.id).cmp(&(&b.0, b.1.id)));
            if free.is_empty() {
                ui.paragraph(body, FAINT, "You have nothing in your bag that can be traded.");
            }
            ui.list("social.bag", body, free.len(), ROW + 2.0, |ui, i, row| {
                let (name, stack) = &free[i];
                let count = if stack.at_hand() > 1 { stack.at_hand().to_string() } else { String::new() };
                if ui.item(row, Some(&bag::icon(items, stack.item, stack.tint)), name, &count) {
                    self.adding = false;
                    if stack.at_hand() > 1 {
                        self.amount = Some((stack.id, String::new()));
                    } else {
                        game.send(&social::offer_item(deal.session, stack.id, 1));
                    }
                }
            });
            if ui.button(foot.left(150.0), "Go back") {
                self.adding = false;
            }
            return;
        }
        let ready = deal.ready;
        let words = match (ready, deal.they_are_ready, deal.undone) {
            _ if !clear => UNCLEAR.into(),
            (_, _, true) => format!("Look again: the offers have changed, so {name} and you have to agree anew."),
            (true, false, _) => format!("You are ready. Waiting for {name}."),
            (false, true, _) => format!("{name} is ready. Look at both sides, then press Ready."),
            _ if deal.gift => format!("Put your gift on your side and press Ready. {name} has to press Ready too."),
            _ => "Put what you give on your side. Nothing changes hands before you both said yes twice.".into(),
        };
        let high = ui.paragraph(body, if deal.undone || !clear { GOLD } else { FAINT }, &words);
        body.top(high + GAP);
        let half = (body.size().x - GAP) * 0.5;
        let mut mine = body.left(half);
        body.left(GAP);
        ui.line(mine.top(22.0), Face::Bold, TEXT, GOLD, "You give", 0.0);
        let mut row = mine.top(ROW);
        let set = row.right(84.0);
        row.right(GAP);
        let done = ui.entry("social.coins", row, &mut self.coins, &format!("Coins (you have {})", items.coins), 10, (Entry::Number, TEXT));
        let coins = if self.coins.trim().is_empty() { Some(0) } else { self.coins.trim().parse().ok() };
        let coins = coins.filter(|coins| *coins <= items.coins.min(COINS) && *coins != deal.mine.coins);
        if let (Some(coins), true) = (coins, ui.button_if(coins.is_some(), set, "Put") || done) {
            game.send(&social::offer_coins(deal.session, coins));
        }
        mine.top(4.0);
        let session = deal.session;
        side(ui, "social.mine", mine, &deal.mine, items, |offer| game.send(&social::offer_item(session, offer.item, 0)));
        ui.line(body.top(22.0), Face::Bold, TEXT, GOLD, &format!("{name} gives"), 0.0);
        side(ui, "social.theirs", body, &deal.theirs, items, |_| {});
        if ui.button(foot.left(130.0), "Stop") {
            return self.leave(game);
        }
        foot.left(GAP);
        if ui.button(foot.left(150.0), "Add from my bag") {
            self.adding = true;
        }
        let label = if ready { "Not ready" } else { "Ready" };
        if ui.button_if(ready || clear && deal.may_agree(), foot.right(130.0), label) {
            game.send(&deal.lock(!ready));
        }
    }
}

/// One side of the table. A tap takes a thing off again.
fn side(ui: &mut Ui, key: &str, rect: Rect, side: &Side, items: &Items, mut tapped: impl FnMut(&Offer)) {
    let coins = usize::from(side.coins > 0);
    let offers: Vec<&Offer> = side.items.values().collect();
    if side.is_empty() {
        ui.text(Rect { max: glam::Vec2::new(rect.max.x, rect.min.y + 26.0), ..rect }, FAINT, "Nothing yet");
    }
    ui.list(key, rect, coins + offers.len(), ROW, |ui, i, row| {
        if i < coins {
            ui.item(row, None, &format!("{} coins", side.coins), "");
        } else {
            let offer = offers[i - coins];
            let count = if offer.count > 1 { offer.count.to_string() } else { String::new() };
            let name = known(items, offer.definition).unwrap_or_else(|| "Not known yet".into());
            // Two things that differ only in their colour must not look the same.
            if ui.item(row, Some(&bag::icon(items, offer.definition, offer.tint)), &name, &count) {
                tapped(offer);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use freerealms_net::wire::items::Definition;

    fn deal() -> Deal {
        let mut deal = Deal::new(5, Name::split("Rowan Fern"), false);
        let offer = Offer { item: 1, definition: 500, tint: 0, count: 3 };
        deal.hear(&TradeNews::Item { counter: 1, mine: false, offer });
        deal.changed = LOOK_S;
        deal
    }

    #[test]
    fn a_change_at_the_last_moment_takes_every_yes_back() {
        let mut deal = deal();
        assert!(deal.may_agree());
        deal.ready = true;
        deal.hear(&TradeNews::Lock(true));
        deal.hear(&TradeNews::BothLocked);
        assert_eq!(deal.wait(), Some(TRADE_WAIT_S + LATER_S));
        (deal.both, deal.said_yes) = (Some(20.0), true);
        assert_eq!(deal.wait(), Some(0.0));
        // One thing less. The server also sends its unlock, before or after.
        deal.hear(&TradeNews::Count { counter: 2, mine: false, item: 1, count: 1 });
        assert_eq!((deal.wait(), deal.ready, deal.said_yes, deal.undone, deal.counter), (None, false, false, true, 2));
        assert!(!deal.may_agree(), "time to look");
        deal.hear(&TradeNews::Lock(false));
        assert!(deal.undone);
        deal.changed = LOOK_S;
        assert!(deal.may_agree());
        // Without a "ready" of the player here, the server's word alone asks nothing.
        deal.hear(&TradeNews::BothLocked);
        assert_eq!(deal.wait(), None);
    }

    #[test]
    fn an_answer_that_changes_nothing_leaves_the_yes() {
        let mut deal = deal();
        deal.ready = true;
        deal.hear(&TradeNews::Count { counter: 1, mine: false, item: 1, count: 3 });
        assert!(deal.ready && !deal.undone);
        deal.hear(&TradeNews::Count { counter: 2, mine: false, item: 1, count: 0 });
        assert!(deal.theirs.is_empty() && !deal.ready);
    }

    #[test]
    fn a_late_answer_to_not_ready_does_not_undo_the_ready_after_it() {
        let mut deal = deal();
        deal.lock(true);
        deal.lock(false);
        deal.lock(true);
        deal.hear(&TradeNews::Lock(false));
        deal.hear(&TradeNews::Lock(true));
        deal.hear(&TradeNews::BothLocked);
        assert!(deal.ready && deal.wait().is_some());
        // That "ready" was for these offers only.
        deal.hear(&TradeNews::Count { counter: 2, mine: false, item: 1, count: 1 });
        deal.hear(&TradeNews::BothLocked);
        assert_eq!((deal.ready, deal.wait()), (false, None));
    }

    #[test]
    fn nobody_agrees_to_what_the_server_has_not_named() {
        assert!(!deal().is_clear(&Items::default()));
        assert!(Deal::new(5, Name::default(), false).is_clear(&Items::default()), "coins need no name");
        // Described, but the game has no word for it.
        let mut items = Items::default();
        items.definitions.insert(57001, Definition { id: 57001, name: -1, ..Default::default() });
        assert_eq!((known(&items, 57001).as_deref(), known(&items, 57002)), (Some("Item 57001"), None));
    }
}
