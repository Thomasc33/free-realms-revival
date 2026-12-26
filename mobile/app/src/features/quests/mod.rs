//! Quests: what an NPC offers and thanks for, the signs over heads, and a small reminder on the main
//! screen of what comes next and how far it is.
mod journal;
mod log;
mod opening;
mod signs;

use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    input::Mode,
    ui::{Edge, FAINT, GAP, ROW, TEXT, Ui},
};
use freerealms_net::{
    Event, text,
    wire::{
        Op,
        quests::{self, End, Goal, News, Offer, Quest},
        reward::{self, Reward},
        talk,
    },
};
use glam::Vec2;
use journal::{Journal, Wish};
use log::{Book, Now};
use opening::Need;
use signs::Signs;
use std::collections::{HashMap, VecDeque};

const CARD: &str = "card";
const JOURNAL: &str = "journal";
const BANNER_S: f32 = 4.0;
/// (R) A quest that was accepted begins within a frame or two.
const BEGIN_S: f32 = 4.0;
/// (R) After a reward the next card waits, or it would hide the effect.
const REWARD_S: f32 = 2.5;
/// (R) Before a card shows in a new place.
const ARRIVED_S: f32 = 2.0;
/// More cards than this at once are not kept.
const MOST_CARDS: usize = 32;

/// Something to read and to answer, one after the other.
enum Card {
    Offer(Offer),
    /// A quest that began without an offer, as those of the opening story do.
    Started(Quest),
    End(End),
}

#[derive(Default)]
pub struct Quests {
    book: Book,
    journal: Journal,
    signs: Signs,
    cards: VecDeque<Card>,
    /// The first card is on the screen and waits for its answer.
    up: bool,
    /// So many seconds the next card still waits.
    rest: f32,
    /// The quest whose offer was taken, which needs no other card, and the seconds it has waited.
    taken: Option<(u32, f32)>,
    /// News for a moment: a title, a line, and the seconds left.
    banners: VecDeque<(String, String, f32)>,
    /// The quest the server was asked to show the way for.
    led: Option<i32>,
    /// Number in the bag of the things the story wants worn.
    bag: HashMap<i32, i32>,
}

fn words(id: i32) -> String {
    text(id).unwrap_or_default()
}

fn title(id: i32) -> String {
    text(id).unwrap_or_else(|| "A quest".into())
}

fn goal_text(goal: &Goal) -> String {
    let words = text(goal.name).or_else(|| text(goal.about));
    words.map_or_else(|| "Go on with the quest".into(), |words| by_touch(&words))
}

/// The server's own goals name menus of the original. Here a button under the quest does it.
fn by_touch(goal: &str) -> String {
    const MENUS: [&str; 5] = [
        " using the native Jobs menu.",
        " in the native Jobs menu.",
        " in the Jobs menu.",
        " in your Chef equipment screen.",
        " in the Chef equipment screen.",
    ];
    let what = MENUS.iter().find_map(|menu| goal.strip_suffix(menu));
    what.map_or_else(|| goal.into(), |what| format!("{what}. Tap the button under this quest on the main screen."))
}

/// A goal with how much of it is done, when that is more than once.
fn goal_line(goal: &Goal) -> String {
    let words = goal_text(goal);
    if goal.required > 1 { format!("{words} ({}/{})", goal.count.min(goal.required), goal.required) } else { words }
}

impl Quests {
    fn banner(&mut self, head: &str, line: impl Into<String>) {
        const MOST: usize = 5;
        // A new count takes the place of the one before.
        self.banners.retain(|(before, ..)| !before.is_empty());
        self.banners.push_back((head.into(), line.into(), BANNER_S));
        if self.banners.len() > MOST {
            self.banners.pop_front();
        }
    }

    fn show(&mut self, card: Card) {
        if self.cards.len() < MOST_CARDS {
            self.cards.push_back(card);
        }
    }

    fn news(&mut self, news: News) {
        self.book.hear(&news);
        match news {
            News::Offered(offer) => self.show(Card::Offer(offer)),
            News::Ended(end) => self.show(Card::End(end)),
            News::Added { quest, again: false, .. } => {
                if self.taken.take_if(|(taken, _)| i64::from(*taken) == i64::from(quest.id)).is_some() {
                    // What the player just chose is what they want to do now, before the story too.
                    self.book.track(quest.id);
                    self.banner("New quest", title(quest.name));
                } else {
                    self.show(Card::Started(quest));
                }
            }
            News::Counted { quest, goal, .. } => {
                let goal = self.book.get(quest).and_then(|quest| quest.goals.iter().find(|one| one.id == goal));
                // The last one is told by `GoalDone`.
                if let Some(line) = goal.filter(|goal| !goal.done()).map(goal_line) {
                    self.banner("", line);
                }
            }
            News::GoalDone { quest, goal } => {
                let goal = self.book.get(quest).and_then(|quest| quest.goals.iter().find(|one| one.id == goal));
                if let Some(line) = goal.map(goal_text) {
                    self.banner("Done", line);
                }
            }
            News::Finished(id) => {
                let name = self.book.finished.iter().find(|(one, _)| *one == id).map_or(0, |(_, name)| *name);
                self.banner("Quest complete!", title(name));
            }
            News::Added { .. } | News::Dropped(_) => {}
        }
    }

    /// Answer the card on the screen. `yes` is the button that goes on.
    fn answer(&mut self, game: &Game, yes: bool) {
        self.up = false;
        match self.cards.pop_front() {
            Some(Card::Offer(offer)) => {
                self.taken = yes.then_some((offer.quest, 0.0));
                game.send(&talk::answer_quest(offer.quest, yes));
            }
            // However it is closed, the reward is the player's.
            Some(Card::End(end)) => {
                self.rest = REWARD_S;
                game.send(&quests::thank(end.quest));
            }
            Some(Card::Started(_)) | None => {}
        }
    }

    /// The button that does what the story wants, where there is no place to go to.
    fn help(&self) -> Option<(String, Vec<u8>)> {
        match self.book.now()?.need()? {
            Need::At(_) => None,
            Need::Work(job) => Some((format!("Become {}", opening::job(job)), quests::change_job(job))),
            Need::Wear(item) => {
                let (job, slot) = opening::worn(item)?;
                Some(("Wear it".into(), quests::wear(*self.bag.get(&item)?, job, slot)))
            }
        }
    }

    fn banners(&mut self, ui: &mut Ui, dt: f32) {
        const SHOWN: usize = 2;
        for (head, line, left) in self.banners.iter_mut().take(SHOWN) {
            *left -= dt;
            let wide = ui.hud.width(Face::Bold, 16.0, head).max(ui.hud.width(Face::Body, TEXT, line)) + 32.0;
            let high = if head.is_empty() { 28.0 } else { 46.0 };
            let mut rect = ui.slot(Edge::Top, Vec2::new(wide.min(ui.safe().size().x * 0.5), high));
            ui.hud.rounded(rect, 10.0, [0.04, 0.08, 0.15, 0.8]);
            rect = rect.shrink(4.0);
            if !head.is_empty() {
                ui.line(rect.top(19.0), Face::Bold, 16.0, GOLD, head, 0.5);
            }
            ui.line(rect, Face::Body, TEXT, WHITE, line, 0.5);
        }
        self.banners.retain(|(.., left)| *left > 0.0);
    }

    /// What comes next, at the right edge.
    fn reminder(&mut self, game: &mut Game, ui: &mut Ui) {
        const PAD: f32 = 8.0;
        let Some(now) = self.book.now() else { return };
        let (name, line) = match &now {
            Now::Next(stage) => {
                let guide = opening::person(stage.from).map_or("the guide", |(name, _)| name);
                (title(stage.name), format!("Talk to {guide}"))
            }
            Now::Quest(quest) => {
                let goal = quest.goals.iter().find(|goal| !goal.done()).map(goal_line);
                let back = || match now.need() {
                    Some(Need::At(who)) => opening::person(who).map_or(String::new(), |(name, _)| format!("Go to {name}")),
                    _ => "Everything is done. Go and tell them.".into(),
                };
                (title(quest.name), goal.unwrap_or_else(back))
            }
        };
        let way = self.signs.target.map(|target| way(game, target.place));
        let wide = if ui.compact() { 200.0 } else { 240.0 };
        let words = ui.measure(wide - 2.0 * PAD, &line).min(5.0 * TEXT * 1.35);
        let high = 20.0 + words + if way.is_some() { 18.0 } else { 0.0 } + 2.0 * PAD;
        let rect = ui.slot(Edge::Right, Vec2::new(wide, high));
        ui.hud.rounded(rect, 10.0, [0.04, 0.08, 0.15, 0.62]);
        let tapped = ui.tapped(rect);
        let mut body = rect.shrink(PAD);
        ui.line(body.top(20.0), Face::Bold, TEXT, GOLD, &name, 0.0);
        ui.paragraph(body.top(words), WHITE, &line);
        if let Some(way) = way {
            ui.line(body, Face::Bold, 13.0, FAINT, &way, 0.0);
        }
        if tapped {
            let quest = match now {
                Now::Quest(quest) => Some(quest.id),
                Now::Next(_) => None,
            };
            self.journal.show(quest);
            return game.open(JOURNAL);
        }
        if let Some((label, request)) = self.help() {
            let place = ui.slot(Edge::Right, Vec2::new(wide, ROW));
            if ui.button(place, &label) {
                game.send(&request);
            }
        }
    }

    fn card(&mut self, ui: &mut Ui) -> Option<bool> {
        let (head, about, goals, reward, yes, no) = match self.cards.front()? {
            Card::Offer(offer) => {
                let mut about = vec![words(offer.intro), words(offer.about)];
                about.retain(|text| !text.is_empty());
                about.dedup();
                let about = about.join("\n\n");
                (title(offer.name), about, Vec::new(), Some(&offer.reward), "Accept", Some("Not now"))
            }
            Card::Started(quest) => {
                (title(quest.name), words(quest.about), quest.goals.iter().map(goal_line).collect(), None, "Let's go", None)
            }
            Card::End(end) => {
                let name = i32::try_from(end.quest).ok().and_then(|id| self.book.get(id)).map_or(0, |quest| quest.name);
                (title(name), words(end.text), Vec::new(), Some(&end.reward), "Thank you", None)
            }
        };
        let mut body = ui.window(&head, Vec2::new(560.0, 380.0));
        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        let wide = body.size().x - 8.0;
        let prizes = reward.map_or(&[][..], |reward| &reward.prizes[..]);
        let line = 1.35 * TEXT;
        let high = ui.measure(wide, &about)
            + goals.iter().map(|goal| ui.measure(wide - 16.0, goal)).sum::<f32>()
            + if goals.is_empty() { 0.0 } else { 2.0 * line }
            + if reward.is_some_and(|reward| !reward.is_empty()) { 2.5 * line } else { 0.0 }
            + prizes.len() as f32 * ROW;
        ui.scroll("quests.card", body, high, |ui, mut content| {
            let room = ui.measure(wide, &about);
            ui.paragraph(content.top(room), WHITE, &about);
            if !goals.is_empty() {
                content.top(line * 0.5);
                ui.line(content.top(line * 1.5), Face::Bold, 16.0, GOLD, "What to do", 0.0);
                for goal in &goals {
                    let mut row = content.top(ui.measure(wide - 16.0, goal));
                    let dot = row.left(16.0);
                    ui.text(Rect { max: Vec2::new(dot.max.x, dot.min.y + line), ..dot }, GOLD, "-");
                    ui.paragraph(row, WHITE, goal);
                }
            }
            if let Some(reward) = reward.filter(|reward| !reward.is_empty()) {
                content.top(line * 0.5);
                let paid = Reward { prizes: Vec::new(), ..reward.clone() };
                let mut row = content.top(line * 2.0);
                ui.line(row.left(90.0), Face::Bold, 16.0, GOLD, "Reward", 0.0);
                ui.text(row, WHITE, &paid.words());
                for prize in prizes {
                    let count = if prize.count > 1 { format!("x {}", prize.count) } else { String::new() };
                    let icon = (prize.icon > 0).then_some(Icon::Set(prize.icon));
                    ui.item(content.top(ROW), icon.as_ref(), &text(prize.name).unwrap_or_else(|| "Something".into()), &count);
                }
            }
        });
        let button = 170.0f32.min((foot.size().x - GAP) * 0.5);
        if ui.button(foot.right(button), yes) {
            return Some(true);
        }
        foot.right(GAP);
        (no.is_some_and(|no| ui.button(foot.right(button), no))).then_some(false)
    }
}

/// How far a place is, and on which side of the picture the way there begins: that is where the marks on the
/// ground and the map lead, and it can be another side than the place itself.
fn way(game: &Game, place: glam::Vec3) -> String {
    let far = place.distance(game.player.feet);
    let metres = format!("{far:.0} m");
    let by = game.desk.ahead.unwrap_or(place) - game.player.feet;
    let side = (by.z.atan2(by.x) - game.desk.follow.yaw).sin();
    let ahead = (by.z.atan2(by.x) - game.desk.follow.yaw).cos();
    if far < 4.0 {
        "Here".into()
    } else if ahead > 0.85 {
        format!("{metres} ahead")
    } else if ahead < -0.7 {
        format!("{metres} behind you")
    } else if side > 0.0 {
        format!("{metres} to the right >")
    } else {
        format!("< {metres} to the left")
    }
}

impl Feature for Quests {
    fn name(&self) -> &'static str {
        "quests"
    }

    fn wants(&self) -> &'static [Op] {
        &[quests::QUESTS, quests::SELF, quests::PIN, quests::SIGNS, quests::NO_SIGNS, quests::GAINED, quests::FULL, reward::PAID]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if quests::FULL.matches(packet) {
            self.taken = None;
            game.say("Your quest log is full. Finish a quest or give one up first.");
            return;
        }
        if let Some(news) = quests::news(packet) {
            self.news(news);
        } else if let Some(own) = quests::own(packet) {
            self.book.arrive(quests::log(&own));
            let items = own.inventory.items.iter().map(|item| (item.definition_id, item.id));
            self.bag = items.filter(|(item, _)| opening::worn(*item).is_some()).collect();
        } else if let Some(pin) = quests::pin(packet) {
            self.book.pin = pin;
        } else if let Some(signs) = quests::signs(packet) {
            self.signs.put(signs);
        } else if let Some(gone) = quests::no_signs(packet) {
            gone.into_iter().for_each(|guid| self.signs.take_away(guid));
        } else if let Some((item, number)) = quests::gained(packet) {
            if opening::worn(item).is_some() {
                self.bag.insert(item, number);
            }
        } else if let Some(paid) = reward::paid(packet).filter(|paid| !paid.is_empty()) {
            self.banner("You got", paid.words());
        }
    }

    fn event(&mut self, _: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => {
                self.signs.clear();
                // The window is gone with the place. What it told is still news in the next one.
                if matches!(self.cards.front(), Some(Card::Started(_))) {
                    self.up = false;
                }
                // Until the place has said whether it is a battle.
                self.rest = self.rest.max(ARRIVED_S);
            }
            Event::Removed { guid } => self.signs.take_away(*guid),
            _ => {}
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, game: &mut Game) {
        if let Some((_, waited)) = &mut self.taken {
            *waited += game.dt;
        }
        if self.taken.take_if(|(_, waited)| *waited > BEGIN_S).is_some() {
            game.say("The quest did not begin. Talk to them again.");
        }
        // The server sends the place of a goal only for the quest it was told, and the story has its own.
        let shown = match self.book.now() {
            Some(Now::Quest(quest)) if opening::stage_of(quest.id).is_none() => Some(quest.id),
            _ => None,
        };
        if shown != self.led {
            self.led = shown;
            if let Some(quest) = shown {
                game.send(&quests::track(quest));
            }
        }
        self.signs.update(game, &self.book);
        // A fight or a ride is not disturbed, and neither is another window.
        let free = game.desk.screens.window().is_none() && matches!(game.desk.mode(), Mode::Walk) && !game.desk.goals;
        self.rest -= game.dt;
        if !self.up && free && self.rest <= 0.0 && !self.cards.is_empty() {
            self.up = true;
            game.open(CARD);
        }
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        self.banners(ui, game.dt);
        // A talk stands in the middle and needs the place.
        if game.desk.mode() == Mode::Walk && !game.desk.goals && !game.desk.screens.beside() {
            self.reminder(game, ui);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if screen == JOURNAL {
            match self.journal.draw(ui, &self.book) {
                Some(Wish::Track(quest)) => self.book.track(quest),
                Some(Wish::Drop(quest)) => game.send(&quests::drop_quest(quest)),
                None => {}
            }
            return;
        }
        // A window with nothing in it would only take the buttons away.
        if self.cards.is_empty() {
            game.close(CARD);
        } else if let Some(yes) = self.card(ui) {
            self.answer(game, yes);
            game.close(CARD);
        }
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if screen == CARD && std::mem::take(&mut self.up) {
            self.answer(game, false);
        }
    }

    fn menu(&self) -> Option<Entry> {
        Some(Entry { label: "Quests", icon: Icon::file("icon_ui_gamedock_quests.dds"), screen: JOURNAL })
    }
}
