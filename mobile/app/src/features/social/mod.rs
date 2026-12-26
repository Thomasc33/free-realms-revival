//! Playing with others: the age question and the way into somebody's world (`join`), and there the
//! chat, friends and groups, guilds, trades and gifts. In the player's own world there is nobody else, so
//! only the way out shows.
//!
//! `worlds::visiting` says whether the player is in another world. Nobody gets there without
//! `age::gate`, and none of the windows about other players opens anywhere else.
mod chat;
mod friends;
mod guild;
mod join;
mod questions;
mod trade;

use crate::{
    feature::{Entry, Feature, Game},
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    icons::Icon,
    ui::{Edge, FAINT, GAP, ROW, TEXT, Ui},
    worlds,
};
use freerealms_net::{
    ActorKind, Event, text,
    wire::{
        Op,
        items::{self, Items},
        mail,
        server::name_filter::star,
        social::{self, Channel, GuildNews, Look, Name, News, Reported, TradeNews},
    },
};
use glam::Vec2;
use questions::Kind;
use std::collections::{HashMap, HashSet, VecDeque};

/// The size of a window with a list.
const GRID: Vec2 = Vec2::new(720.0, 460.0);
/// Less than the server's `player_radial::DEFAULT_REACH_M`, for whoever walks.
const REACH: f32 = 35.0;

const WANTS: [Op; social::OPS.len() + Items::WANTS.len()] = {
    let mut all = [Op::Family(0); social::OPS.len() + Items::WANTS.len()];
    let mut i = 0;
    while i < all.len() {
        all[i] = if i < social::OPS.len() { social::OPS[i] } else { Items::WANTS[i - social::OPS.len()] };
        i += 1;
    }
    all
};

/// (R) Seconds until the player hears that a report has no answer yet. A busy server took 38.
const REPORT_S: f32 = 15.0;
/// (R) Seconds until it can be sent again. Before that the server would only get it twice.
const REPORT_AGAIN_S: f32 = 120.0;
const IGNORE_THEM: &str =
    "What works now: Ignore them. Then nothing they write reaches you, and they cannot invite you or trade with you.";

/// The page about reporting somebody. What was typed stays until it was kept or the window is closed.
#[derive(Default)]
struct Draft {
    /// The page is on screen.
    open: bool,
    reason: Option<u8>,
    words: String,
    answer: Option<Reported>,
}

/// A report without an answer.
struct Sent {
    number: u32,
    name: String,
    /// Seconds since it went.
    waited: f32,
}

#[derive(Default)]
struct Reports {
    /// The one about whom the window is about.
    draft: Draft,
    /// By the character they are about. They wait whatever window is open, and after a lost connection too:
    /// the server may have them.
    sent: HashMap<u64, Sent>,
    /// The number of the last one.
    last: u32,
}

impl Reports {
    /// Send off the draft about `guid`. Gives its number.
    fn send(&mut self, guid: u64, name: String) -> u32 {
        self.last += 1;
        self.sent.insert(guid, Sent { number: self.last, name, waited: 0.0 });
        self.last
    }

    /// An answer came while the window is about `who`. Gives words when its page does not show it. One to a
    /// report that was given up says nothing.
    fn answer(&mut self, number: u32, answer: Reported, who: u64) -> Option<String> {
        let guid = *self.sent.iter().find(|(_, sent)| sent.number == number)?.0;
        let sent = self.sent.remove(&guid)?;
        if guid == who {
            self.draft.answer = Some(answer);
        }
        (guid != who || !self.draft.open).then(|| outcome(answer, &sent.name))
    }

    /// The window about `guid` is closed. What was typed stays while there is no answer.
    fn close(&mut self, guid: u64) {
        self.draft.open = false;
        if !self.sent.contains_key(&guid) {
            self.draft = Draft::default();
        }
    }

    /// "Go back": to what was typed if it was not kept, else to the player.
    fn back(&mut self, guid: u64) {
        match (self.draft.answer, self.sent.get(&guid)) {
            (Some(Reported::Taken), _) => self.draft = Draft::default(),
            (Some(_), _) => self.draft.answer = None,
            (None, Some(sent)) if sent.waited >= REPORT_AGAIN_S => drop(self.sent.remove(&guid)),
            (None, _) => self.draft.open = false,
        }
    }
}

/// What became of a report about `name`.
fn outcome(answer: Reported, name: &str) -> String {
    let name = star(name);
    match answer {
        Reported::Taken => format!("Your report about {name} is kept for the owner of this server. Only they can mute or ban somebody."),
        Reported::TooMany => "Your report was not kept: you sent several in the last hour. Try again later.".into(),
        Reported::Yourself => "You cannot report yourself.".into(),
        Reported::Unknown => format!("Your report was not kept: {name} is not here any more, and the server remembers nothing they wrote to you."),
        Reported::Failed => "The server could not keep your report. Tell the person who gave you the join details.".into(),
    }
}

/// What a part wants from the whole.
#[derive(Default)]
pub enum Tell {
    #[default]
    Nothing,
    /// Open the window about this player.
    About(u64, String),
    Sure(Sure),
}

enum Act {
    Send(Vec<u8>),
    Home,
}

/// A last question before something that cannot be undone.
pub struct Sure {
    question: String,
    detail: String,
    yes: String,
    act: Act,
}

impl Sure {
    fn new(question: &str, detail: &str, yes: &str, request: Vec<u8>) -> Self {
        Self { question: question.into(), detail: detail.into(), yes: yes.into(), act: Act::Send(request) }
    }
}

#[derive(Default)]
pub struct Social {
    join: join::Join,
    chat: chat::Chat,
    circle: friends::Circle,
    hall: guild::Hall,
    trade: trade::Trade,
    items: Items,
    /// Things of a trade the server was asked about, each once.
    described: HashSet<i32>,
    questions: questions::Questions,
    sure: Option<Sure>,
    /// Whom the window about a player is about.
    who: (u64, String),
    look: Option<Look>,
    reports: Reports,
    /// This server said that it keeps reports.
    takes_reports: bool,
    /// The server has put the player into the world.
    placed: bool,
    /// What people of the world said lately, the newest last.
    heard: VecDeque<String>,
}

impl Social {
    fn about(&mut self, game: &mut Game, guid: u64, name: String) {
        self.stop_looking(game);
        self.reports.close(self.who.0);
        if self.who.0 != guid {
            self.reports.draft = Draft::default();
        }
        self.who = (guid, name);
        if !self.takes_reports {
            game.send(&social::ask_for_reports());
        }
        game.open("player");
    }

    fn stop_looking(&mut self, game: &Game) {
        if self.look.take().is_some() {
            game.send(&social::stop_looking());
        }
    }

    fn tell(&mut self, game: &mut Game, tell: Tell) {
        match tell {
            Tell::Nothing => {}
            Tell::About(guid, name) => self.about(game, guid, name),
            Tell::Sure(sure) => self.sure = Some(sure),
        }
    }

    /// Whether this is somebody's world, and not another one than a moment ago.
    fn visiting(&mut self) -> bool {
        let world = worlds::identity();
        if world.is_some_and(|world| self.circle.arrive(world)) {
            self.reports.sent.clear();
        }
        world.is_some()
    }

    /// Nothing of them stays: what they said and what they ask.
    fn forget(&mut self, guid: u64, name: &str) {
        self.chat.forget(guid, name);
        self.questions.forget(guid);
    }

    fn hear(&mut self, game: &mut Game, news: News) {
        let me = game.me();
        // The server still brings the questions of somebody who is only muted here.
        let asker = match &news {
            News::FriendAsks { guid, .. } => Some(*guid),
            News::GroupAsks(invite) => Some(invite.guid),
            News::Guild(GuildNews::Invite { guid, .. }) | News::Trade { news: TradeNews::Invite { guid, .. }, .. } => Some(*guid),
            _ => None,
        };
        if asker.is_some_and(|guid| self.circle.hides(guid)) {
            return;
        }
        let said = match &news {
            News::Line { channel, from, name, to, text } => {
                if self.circle.hides(*from) {
                    return;
                }
                let line = chat::Line { channel: *channel, from: *from, name: name.clone(), to: to.clone(), text: text.clone() };
                let said = line.over_world(me);
                self.chat.hear(line);
                Some(said)
            }
            News::Away(name) => Some(format!("{} is not here now.", star(name))),
            News::FriendAsks { guid, name } => {
                let ask = format!("{} wants to be your friend.", name.shown());
                let answer = |yes| social::answer_friend(*guid, name, yes);
                self.questions.ask(*guid, Kind::Friend, ask, answer(true), answer(false));
                None
            }
            News::GroupAsks(invite) => {
                let ask = format!("{} invites you to a group.", invite.from.shown());
                let answer = |yes| social::answer_group(invite, yes);
                self.questions.ask(invite.guid, Kind::Group, ask, answer(true), answer(false));
                None
            }
            News::Guild(GuildNews::Invite { guild, name, from, guid }) => {
                let ask = format!("{} invites you to the guild {name}.", from.shown());
                let answer = |yes| social::answer_guild(*guild, yes);
                self.questions.ask(*guid, Kind::Guild(*guild), ask, answer(true), answer(false));
                None
            }
            News::Guild(news) => self.hall.hear(news, me),
            News::Trade { session, news: TradeNews::Invite { from, guid } } => {
                let ask = format!("{} wants to trade with you or give you something.", from.shown());
                let answer = |yes| social::answer_trade(*session, yes);
                self.questions.ask(*guid, Kind::Trade, ask, answer(true), answer(false));
                None
            }
            News::Trade { session, news } => {
                if let TradeNews::Item { offer, .. } = news {
                    self.describe(game, offer.definition);
                }
                if self.trade.hear(*session, news) {
                    self.sure = None;
                    game.open("trade");
                }
                None
            }
            News::TradeStatus(code) => Some(self.trade.status(*code).into()),
            News::TradeRefused(name) => Some(format!("{} does not want to trade.", name.shown())),
            News::Look(look) => {
                if look.guid == self.who.0 && game.is_open("player") {
                    self.look = Some(look.clone());
                } else {
                    game.send(&social::stop_looking());
                }
                None
            }
            News::TakesReports => {
                self.takes_reports = true;
                None
            }
            // Late, with its page closed: said over the game.
            News::Reported { number, answer } => self.reports.answer(*number, *answer, self.who.0),
            News::IgnoreAdded(guid, name) => {
                self.forget(*guid, name);
                self.circle.hear(&news, me)
            }
            news => self.circle.hear(news, me),
        };
        if let Some(said) = said {
            game.say(said);
        }
    }

    /// Ask what a thing on the table is: at the start the server tells only of what the player owns and
    /// of some others.
    fn describe(&mut self, game: &Game, item: i32) {
        // It takes a number below 1 for a broken client.
        if item > 0 && !self.items.definitions.contains_key(&item) && self.described.insert(item) {
            game.send(&items::describe(item));
        }
    }

    // --- windows ---

    /// The way around in somebody's world.
    fn hub(&mut self, game: &mut Game, ui: &mut Ui) {
        let Some(place) = worlds::visiting() else { return };
        let mut body = ui.window("Playing with others", Vec2::new(620.0, 400.0));
        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        ui.text(body.top(24.0), FAINT, &format!("You are in the world at {place}. Your own world waits for you."));
        body.top(GAP);
        let mut row = body.top(ROW);
        let wide = (row.size().x - 2.0 * GAP) / 3.0;
        for (label, screen) in [("Chat", "chat"), ("Friends", "friends"), ("Guild", "guild")] {
            if ui.button(row.left(wide), label) {
                game.open(screen);
            }
            row.left(GAP);
        }
        body.top(GAP);
        ui.line(body.top(22.0), Face::Bold, TEXT, GOLD, "Waiting for your answer", 0.0);
        if self.questions.len() == 0 {
            ui.text(body.top(24.0), FAINT, "Nobody has asked you anything.");
        }
        self.questions.list(game, ui, body);
        if ui.button(foot.right(200.0), "Leave this world") {
            self.sure = Some(Sure {
                question: "Go back to your own world?".into(),
                detail: "Your character here is saved on this server. You can come back.".into(),
                yes: "Go home".into(),
                act: Act::Home,
            });
        }
    }

    fn player(&mut self, game: &mut Game, ui: &mut Ui) {
        let (guid, name) = self.who.clone();
        let shown = star(&name);
        let me = game.me();
        let mut body = ui.window(&shown, GRID);
        let near = game.distance(guid).is_some_and(|away| away < REACH);
        let standing = self.circle.standing(guid);
        if !standing.is_empty() {
            ui.text(body.top(22.0), FAINT, &format!("{shown}: {standing}."));
        }
        if self.reports.draft.open {
            return self.report(game, ui, body);
        }
        let mut labels: Vec<&str> = vec!["Whisper"];
        let friend = self.circle.friend(guid).is_some();
        labels.push(if friend { "End friendship" } else { "Be friends" });
        if self.circle.in_group(guid) {
            labels.extend(self.circle.leads(me).then_some("Out of group"));
        } else if !self.circle.grouped() || self.circle.leads(me) {
            labels.push("Invite to group");
        }
        if near {
            labels.extend(["Trade", "Give a gift", "Look at"]);
        }
        if self.hall.may_invite(me) && self.hall.member(guid).is_none() {
            labels.push("Invite to guild");
        }
        let ranks = self.hall.actions(me, guid);
        labels.extend(ranks.iter().map(|rank| rank.0));
        let (muted, ignored) = (self.circle.muted.contains_key(&guid), self.circle.ignored.contains_key(&guid));
        labels.push(if muted { "Hear again" } else { "Mute" });
        labels.push(if ignored { "Stop ignoring" } else { "Ignore" });
        labels.push("Report");
        let across = if body.size().x > 600.0 { 4 } else { 3 };
        let mut pressed = None;
        for row in labels.chunks(across) {
            let mut line = body.top(ROW);
            body.top(GAP);
            let wide = (line.size().x - GAP * (across - 1) as f32) / across as f32;
            for label in row {
                if ui.button(line.left(wide), label) {
                    pressed = Some(*label);
                }
                line.left(GAP);
            }
        }
        if !near {
            ui.text(body.top(24.0), FAINT, "To trade, give something or look closer, stand near each other.");
        }
        if let Some(look) = &self.look {
            self.jobs(ui, body, look);
        }
        let whole = Name::split(&name);
        match pressed {
            Some("Whisper") => {
                self.chat.whisper(&name);
                game.open("chat");
            }
            Some("Be friends") => game.send(&social::add_friend(&name)),
            Some("End friendship") => {
                let question = format!("End your friendship with {shown}?");
                self.sure = Some(Sure::new(&question, "They see it too.", "End it", social::remove_friend(&whole)));
            }
            Some("Invite to group") => game.send(&social::invite_to_group(&whole)),
            Some("Out of group") => {
                let mate = social::Mate { guid, name: whole };
                let question = format!("Take {shown} out of the group?");
                self.sure = Some(Sure::new(&question, "", "Take out", social::remove_from_group(&mate)));
            }
            Some("Invite to guild") => game.send(&social::invite_to_guild(self.hall.guid(), &name)),
            Some("Trade") => self.trade.ask(game, guid, &name, false),
            Some("Give a gift") => self.trade.ask(game, guid, &name, true),
            Some("Look at") => social::look_at(me, guid).iter().for_each(|request| game.send(request)),
            Some("Mute") => {
                self.forget(guid, &name);
                game.say(format!("{shown} does not reach you in this world until you go to another one or close the game."));
                self.circle.muted.insert(guid, name);
            }
            Some("Hear again") => drop(self.circle.muted.remove(&guid)),
            Some("Ignore") => {
                let detail = "Nothing they write reaches you, and they cannot invite you or trade with you. The server remembers it.";
                self.sure = Some(Sure::new(&format!("Ignore {shown}?"), detail, "Ignore", social::ignore(&whole, true)));
            }
            Some("Stop ignoring") => game.send(&social::ignore(&whole, false)),
            Some("Report") => self.reports.draft.open = true,
            Some(label) => self.sure = ranks.into_iter().find(|rank| rank.0 == label).map(|rank| rank.1),
            None => {}
        }
    }

    /// What `Look at` shows: the jobs. What they wear can be seen on them.
    fn jobs(&self, ui: &mut Ui, mut body: Rect, look: &Look) {
        let title = |id: i32| {
            let known = self.items.jobs.get(&id).and_then(|job| text(job.name));
            known.unwrap_or_else(|| format!("Job {id}"))
        };
        let now = look.jobs.iter().find(|job| job.0 == look.job).map_or(0, |job| job.1);
        ui.line(body.top(24.0), Face::Bold, TEXT, GOLD, &format!("{}, level {now}. Wears {} things.", title(look.job), look.worn), 0.0);
        let mut jobs: Vec<_> = look.jobs.iter().filter(|job| job.0 != look.job && job.1 > 1).collect();
        jobs.sort_by_key(|job| std::cmp::Reverse(job.1));
        ui.grid("social.jobs", body, jobs.len(), Vec2::new(200.0, 26.0), |ui, i, cell| {
            ui.text(cell.shrink(3.0), WHITE, &format!("{} {}", title(jobs[i].0), jobs[i].1));
        });
    }

    /// Tell the owner of this server about somebody. A server that takes no reports never said that it does:
    /// then this sends nothing and says what helps.
    fn report(&mut self, game: &mut Game, ui: &mut Ui, mut body: Rect) {
        let (guid, name) = self.who.clone();
        let waited = self.reports.sent.get(&guid).map(|sent| sent.waited);
        let draft = &mut self.reports.draft;
        let mut foot = body.bottom(ROW);
        body.bottom(GAP);
        let mut words = Vec::new();
        let mut send = false;
        match (draft.answer, waited) {
            (None, None) if self.takes_reports => {
                for row in social::REASONS.chunks(3) {
                    let mut line = body.top(ROW);
                    body.top(GAP);
                    let wide = (line.size().x - GAP * 2.0) / 3.0;
                    for (reason, label) in row {
                        let label = if draft.reason == Some(*reason) { format!("> {label} <") } else { (*label).into() };
                        if ui.button(line.left(wide), &label) {
                            draft.reason = Some(*reason);
                        }
                        line.left(GAP);
                    }
                }
                ui.field("social.why", body.top(ROW), &mut draft.words, "What happened? (you can leave this empty)", social::REPORT_WORDS);
                body.top(GAP);
                words.push(format!(
                    "The owner of this server gets your name, the name {name}, your reason, and the last things they wrote to you. They also see your account number. The report is deleted after 90 days. {name} is not told."
                ));
                send = ui.button_if(draft.reason.is_some(), foot.right(170.0), "Send the report");
                foot.right(GAP);
            }
            (None, None) => {
                let world = worlds::visiting().map(|place| place.to_string()).unwrap_or_default();
                let last = self.chat.last_of(guid).map(|text| format!(" The last thing they wrote here: \"{text}\".")).unwrap_or_default();
                words.extend([
                    format!("This server takes no reports. Nothing was sent about {name}."),
                    IGNORE_THEM.into(),
                    format!("Then tell the person who gave you the join details: the name {name}, the world {world}, when it was and what happened. A picture of the screen helps. Only the owner can mute or ban somebody.{last}"),
                ]);
            }
            (None, Some(waited)) => {
                words.push(if waited < REPORT_S {
                    "Sending your report...".into()
                } else if waited < REPORT_AGAIN_S {
                    "The server has not answered yet, so nobody knows whether your report has arrived. Wait a little: when it answers, you are told. If the connection was lost since then, no answer comes.".into()
                } else {
                    "The server still has not answered, so nobody knows whether your report has arrived. You can go back and send it again.".into()
                });
            }
            (Some(answer), _) => {
                words.push(outcome(answer, &name));
                words.push(IGNORE_THEM.into());
            }
        }
        words.push("If somebody asks where you live, for pictures, or to meet you: leave this world and tell an adult you trust.".into());
        let wide = body.size().x - 8.0;
        let high = words.iter().map(|text| ui.measure(wide, text) + GAP).sum();
        ui.scroll("social.report", body, high, |ui, mut content| {
            for text in &words {
                let high = ui.paragraph(content, WHITE, text);
                content.top(high + GAP);
            }
        });
        if ui.button(foot.left(130.0), "Go back") {
            self.reports.back(guid);
        }
        foot.left(GAP);
        if !self.circle.ignored.contains_key(&guid) && ui.button(foot.right(180.0), "Ignore them now") {
            game.send(&social::ignore(&Name::split(&name), true));
        }
        if send && let Some(reason) = self.reports.draft.reason {
            let number = self.reports.send(guid, name);
            game.send(&social::report(number, guid, reason, self.reports.draft.words.trim()));
        }
    }

    /// The last question, over whatever asked it.
    fn ask_sure(&mut self, game: &Game, ui: &mut Ui, sure: Sure) {
        let mut body = ui.window("Are you sure?", Vec2::new(560.0, 240.0));
        let mut foot = body.bottom(ROW);
        let high = ui.paragraph(body, WHITE, &sure.question);
        body.top(high + GAP);
        ui.paragraph(body, FAINT, &sure.detail);
        if ui.button(foot.left(130.0), "No") {
            return;
        }
        if !ui.button(foot.right(160.0), &sure.yes) {
            self.sure = Some(sure);
            return;
        }
        match &sure.act {
            Act::Send(request) => game.send(request),
            Act::Home => worlds::go(None),
        }
    }
}

impl Feature for Social {
    fn name(&self) -> &'static str {
        "social"
    }

    fn wants(&self) -> &'static [Op] {
        &WANTS
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        self.items.read(packet);
        // Alone nobody can ask or say anything.
        if self.visiting()
            && let Some(news) = social::news(packet)
        {
            self.hear(game, news);
        }
    }

    fn event(&mut self, game: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => {
                self.placed = false;
                self.circle.near.clear();
            }
            Event::Added(actor) if actor.kind == ActorKind::Player && actor.guid != game.me() => {
                self.circle.near.insert(actor.guid);
            }
            Event::Removed { guid } => drop(self.circle.near.remove(guid)),
            Event::SelfMoved { .. } => self.placed = true,
            Event::Chat { speaker, name, text } => {
                let visiting = self.visiting();
                if visiting && self.circle.hides(*speaker) {
                    return;
                }
                let person = game.person(*speaker);
                // With others about, somebody out of sight can be one of them.
                let player = person.map_or(*speaker != 0, |one| one.actor.kind == ActorKind::Player);
                let known = person.map(|person| person.actor.name.clone());
                let name = if name.is_empty() { known.unwrap_or_default() } else { name.clone() };
                if player && visiting {
                    let name = if name.is_empty() { "Somebody".into() } else { name };
                    self.hear(game, News::Line { channel: Channel::Say, from: *speaker, name, to: String::new(), text: text.clone() });
                } else {
                    let (name, text) = (star(&name), star(text));
                    let line = if name.is_empty() { text } else { format!("{name}: {text}") };
                    // Some greet every few seconds. An answer to the player is always shown.
                    let asked = *speaker == 0 || game.desk.selected == Some(*speaker) || game.desk.goals;
                    if !asked && self.heard.contains(&line) {
                        return;
                    }
                    /// (R) More lines than people of one place say.
                    const HEARD: usize = 64;
                    if self.heard.len() >= HEARD {
                        self.heard.pop_front();
                    }
                    self.heard.push_back(line.clone());
                    game.say(line);
                }
            }
            // The rewards say it, once.
            Event::System(text) if mail::gifts_wait(text) => {}
            // The quest's own window has just said all of it.
            Event::System(text) if text.starts_with("Accepted: ") => {}
            // Letters of other players come this way too.
            Event::System(text) => game.say(star(&mail::plain(text))),
            _ => {}
        }
    }

    fn reset(&mut self) {
        let mut circle = std::mem::take(&mut self.circle);
        circle.reset();
        let reports = Reports { draft: Draft::default(), ..std::mem::take(&mut self.reports) };
        *self = Self { circle, reports, ..Self::default() };
    }

    fn update(&mut self, game: &mut Game) {
        self.questions.update(game.dt);
        self.trade.update(game.dt);
        self.reports.sent.values_mut().for_each(|sent| sent.waited += game.dt);
        // Back in the own world without having asked for it: say why, once there is a world to say it in.
        if self.placed
            && worlds::visiting().is_none()
            && let Some(problem) = worlds::take_problem()
        {
            self.join.failed_there(problem);
            game.open("main");
        }
    }

    fn action(&self, game: &Game) -> Option<String> {
        let person = game.desk.selected.and_then(|guid| game.person(guid))?;
        (person.actor.kind == ActorKind::Player && worlds::visiting().is_some()).then(|| "MEET".into())
    }

    fn act(&mut self, game: &mut Game) -> bool {
        if self.action(game).is_none() {
            return false;
        }
        let person = game.desk.selected.and_then(|guid| game.person(guid));
        let Some((guid, name)) = person.map(|person| (person.actor.guid, person.actor.name.clone())) else { return false };
        self.about(game, guid, name);
        true
    }

    fn hud(&mut self, game: &mut Game, ui: &mut Ui) {
        if worlds::visiting().is_none() {
            return;
        }
        let label = if self.chat.unread > 0 { format!("Chat {}", self.chat.unread.min(99)) } else { "Chat".into() };
        let place = ui.slot(Edge::TopRight, chat::BUTTON);
        if ui.button(place, &label) {
            game.open("chat");
        }
        if self.questions.len() > 0 {
            let wide = ui.safe().size().x.min(460.0);
            // Under the buttons of a narrow screen.
            let mut place = ui.slot(Edge::Top, Vec2::new(wide, 2.0 * ROW + 3.0 * GAP));
            if ui.safe().size().x < 860.0 {
                place = Rect::new(place.min + Vec2::new(0.0, ROW + GAP), place.size());
            } else {
                // Beside the corner, whose buttons and map take up to a third of the width (`Ui::slot`).
                let over = place.max.x + GAP - (ui.safe().max.x - ui.safe().size().x * 0.34);
                place = Rect::new(place.min - Vec2::new(over.max(0.0), 0.0), place.size());
            }
            self.questions.over_world(game, ui, place);
        }
    }

    fn screen(&mut self, game: &mut Game, screen: &'static str, ui: &mut Ui) {
        if worlds::visiting().is_none() {
            // Whatever was open: in the own world there is only the way out.
            if self.join.screen(ui) {
                game.close(screen);
            }
            return;
        }
        if let Some(sure) = self.sure.take() {
            return self.ask_sure(game, ui, sure);
        }
        let mut tell = Tell::Nothing;
        match screen {
            "chat" => self.chat.screen(game, ui, self.hall.guid(), self.circle.grouped(), &mut tell),
            "friends" => self.circle.screen(game, ui, &mut tell),
            "guild" => self.hall.screen(game, ui, &mut tell),
            "trade" => self.trade.screen(game, ui, &self.items),
            "player" => self.player(game, ui),
            _ => self.hub(game, ui),
        }
        self.tell(game, tell);
    }

    fn closed(&mut self, game: &mut Game, screen: &'static str) {
        if game.is_open(screen) {
            return;
        }
        self.sure = None;
        match screen {
            "player" => {
                self.stop_looking(game);
                self.reports.close(self.who.0);
            }
            "trade" => self.trade.leave(game),
            _ => self.join.leave(),
        }
    }

    fn menu(&self) -> Option<Entry> {
        let icon = Icon::file("icon_ui_friends_64.dds");
        Some(Entry { label: "Play with others", icon, screen: "main" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u64 = 7;
    const B: u64 = 8;

    #[test]
    fn a_draft_stays_until_its_own_report_was_kept() {
        let mut reports = Reports { draft: Draft { open: true, reason: Some(2), words: "mean".into(), answer: None }, ..Reports::default() };
        let first = reports.send(A, "Ann".into());
        // No answer yet: it cannot be sent twice, and the window may be closed meanwhile.
        reports.back(A);
        reports.close(A);
        assert!(!reports.draft.open && reports.sent.contains_key(&A));
        // None for long, typed again: the late one is about the report before.
        reports.draft.open = true;
        reports.sent.get_mut(&A).unwrap().waited = REPORT_AGAIN_S;
        reports.back(A);
        assert!(reports.draft.open && reports.sent.is_empty());
        let second = reports.send(A, "Ann".into());
        assert_eq!(reports.answer(first, Reported::Taken, A), None);
        assert!(reports.sent.contains_key(&A) && reports.draft.answer.is_none());
        assert_eq!(reports.answer(second, Reported::TooMany, A), None, "the page shows it");
        reports.back(A);
        reports.back(A);
        assert_eq!((reports.draft.open, reports.draft.reason, reports.draft.words.as_str()), (false, Some(2), "mean"));
        let third = reports.send(A, "Ann".into());
        assert!(reports.answer(third, Reported::Taken, A).is_some());
        reports.back(A);
        assert!(reports.draft.words.is_empty() && !reports.draft.open);
    }

    #[test]
    fn a_report_waits_while_another_player_is_looked_at_and_after_a_lost_connection() {
        let mut social = Social { who: (A, "Ann".into()), ..Social::default() };
        assert!(social.circle.arrive([1; 32]));
        let first = social.reports.send(A, "Ann".into());
        // B's window, with a report of its own.
        social.who = (B, "Bob".into());
        let second = social.reports.send(B, "Bob".into());
        social.reports.draft.open = true;
        let said = social.reports.answer(first, Reported::Taken, B).unwrap();
        assert!(said.contains("Ann") && social.reports.draft.answer.is_none());
        social.reset();
        assert!(!social.circle.arrive([1; 32]), "the same world");
        assert_eq!(social.reports.sent[&B].number, second);
        assert!(social.reports.send(A, "Ann".into()) > second, "no number twice");
        assert!(social.circle.arrive([2; 32]), "another world, where the same number is somebody else");
    }
}
