//! Talking to an NPC: the menu a click opens and the dialogue that follows, in a panel that lets the
//! player walk away.
use crate::{
    feature::{Desk, Feature, Game, Open},
    features::games::ways::Names,
    fonts::Face,
    hud::{GOLD, Rect, WHITE},
    input::Mode,
    ui::{GAP, ROW, Ui},
    worlds,
};
use freerealms_net::{
    Event, text,
    wire::{
        Op, mail, portal,
        quests::{self, News},
        server::name_filter::star,
        talk::{self, Choice, Dialogue, GOODBYE_CHOICE, Menu},
    },
};
use glam::Vec2;

/// (R) The server answers a click from up to 12 m.
pub(super) const REACH: f32 = 11.0;
/// (R) The solo server answers within a frame or two.
const ANSWER_S: f32 = 3.0;
/// (R) A quest step or a new thing in the bag within this time is what a click did; later it is something else.
/// Another world may be far away, so there it has as long as every answer.
const DID_S: f32 = 1.0;
/// (R) What follows a close comes with it or a frame later.
const FOLLOWS_S: f32 = 1.0;
/// (R) Whoever is nearer than this gets the action button when the player chose nobody.
const BESIDE: f32 = 5.0;
const PANEL: &str = "panel";
/// The row "Talk" of a menu.
const TALK: i32 = 3300;
/// The row "Interact" of a thing that counts for a quest, such as the Hero's Journal. After its step it does no more.
const INTERACT: i32 = 432156;
const NOT_YET: &str = "(not on the phone yet)";
/// Lines of the server that are kept for the letter they belong to.
const MOST_LINES: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Answer {
    /// Send this to the server.
    Send(Vec<u8>),
    /// Pick a row of a menu: the request, and what the row is called.
    Pick(Vec<u8>, String),
    /// Send this after another question, because it cannot be undone.
    Sure(Vec<u8>),
    /// Back to what was there before that question.
    Back(Box<Panel>),
    /// A game that the phone cannot show.
    Undrawn,
    Close,
}

/// What the NPC said, with the answers to choose from.
#[derive(Debug, Clone, PartialEq, Default)]
struct Panel {
    title: String,
    text: String,
    /// The last one ends the talk; it stays on the screen while the others are scrolled.
    answers: Vec<(String, Answer)>,
}

#[derive(Debug, Clone, PartialEq)]
enum Reply {
    Show(Panel),
    Pick(Vec<u8>, String),
    Close,
}

/// What another feature has of the player's attention: its newest screen, and whose the input is.
type Elsewhere = (Option<Open>, &'static str);

/// An answer that is awaited.
struct Asked {
    guid: u64,
    /// For so many seconds.
    waited: f32,
    /// The row of the menu that was picked; none for a click.
    row: Option<String>,
    /// What the server said meanwhile: a refusal, what the click did, or a letter whose dialogue is
    /// still to come.
    lines: Vec<String>,
    /// Nothing else has to follow: they said something in a speech bubble, it was a goodbye, or the click
    /// did what it is for ([`did`]).
    enough: bool,
    /// What was there when it was asked. Anything else is the answer of another feature.
    before: Elsewhere,
}

#[derive(Default)]
pub struct Talk {
    asked: Option<Asked>,
    /// With whom, and what they said.
    open: Option<(u64, Panel)>,
    /// With whom the server closed a talk, and how many seconds ago: it closes before it shows
    /// something new, as the original's window is only filled while it is hidden.
    closed: Option<(u64, f32)>,
    /// To tell the games in a menu.
    names: Option<Names>,
}

impl Talk {
    fn end(&mut self, game: &mut Game) {
        self.open = None;
        game.close(PANEL);
    }

    /// Whom an answer of the server is about. The same messages also come unasked, on arrival for
    /// example; those are about nobody.
    fn with(&self) -> Option<u64> {
        let asked = self.asked.as_ref().map(|asked| asked.guid);
        asked.or(self.open.as_ref().map(|(guid, _)| *guid)).or(self.closed.map(|(guid, _)| guid))
    }

    /// The request that an answer belongs to. A close answers none: what was asked for is still to come.
    fn answered(&mut self, with: u64, close: bool) -> Option<Asked> {
        self.closed = close.then_some((with, 0.0));
        if close { None } else { self.asked.take() }
    }

    fn ask(&mut self, game: &Game, guid: u64, request: &[u8], row: Option<String>) {
        game.send(request);
        self.asked = Some(Asked { guid, waited: 0.0, row, lines: Vec::new(), enough: false, before: elsewhere(game.desk) });
    }
}

/// Whom the action button is about.
fn meant(game: &Game) -> Option<u64> {
    let walks = game.desk.mode() == Mode::Walk && !game.desk.goals;
    game.desk.selected.or_else(|| game.cast.nearest(game.player.feet, BESIDE).filter(|_| walks))
}

impl Feature for Talk {
    fn name(&self) -> &'static str {
        "talk"
    }

    fn wants(&self) -> &'static [Op] {
        &[talk::MENU, talk::DIALOGUE, talk::CLOSE, quests::QUESTS, quests::GAINED, quests::COUNTED, quests::FULL, portal::REFUSED]
    }

    fn packet(&mut self, game: &mut Game, packet: &[u8]) {
        if quests::FULL.matches(packet) || portal::REFUSED.matches(packet) {
            // The quests or the games say why nothing follows.
            self.asked = None;
            return;
        }
        let did_s = if worlds::visiting().is_some() { ANSWER_S } else { DID_S };
        if let Some(asked) = self.asked.as_mut().filter(|asked| asked.waited < did_s && did(packet)) {
            asked.enough = true;
        }
        let undrawn = |row: &Choice| {
            self.names.as_ref().and_then(|names| names.way(row)).is_some_and(|way| !way.drawn())
        };
        let Some(with) = self.with() else { return };
        let name = game.person(with).map_or_else(String::new, |person| person.actor.shown());
        let Some(reply) = reply(packet, &name, undrawn) else { return };
        let asked = self.answered(with, reply == Reply::Close);
        match reply {
            Reply::Show(mut panel) => {
                let letter = talk::dialogue(packet).is_some_and(|said| mail::letter(&said).is_some());
                if let Some(asked) = asked.filter(|asked| letter && !asked.lines.is_empty()) {
                    panel.text = asked.lines.join("\n");
                }
                self.open = Some((with, panel));
                game.open_beside(PANEL);
            }
            Reply::Pick(request, row) => self.ask(game, with, &request, Some(row)),
            Reply::Close => self.end(game),
        }
    }

    fn event(&mut self, _: &mut Game, event: &Event) {
        match event {
            Event::Zone(_) => self.reset(),
            Event::Chat { speaker, .. } => {
                if let Some(asked) = self.asked.as_mut().filter(|asked| asked.guid == *speaker) {
                    asked.enough = true;
                }
            }
            // It was picked up, or it brought the player somewhere.
            Event::Removed { guid } => {
                if let Some(asked) = self.asked.as_mut().filter(|asked| asked.guid == *guid) {
                    asked.enough = true;
                }
            }
            Event::SelfMoved { .. } => {
                if let Some(asked) = &mut self.asked {
                    asked.enough = true;
                }
            }
            Event::System(line) => {
                if let Some(asked) = self.asked.as_mut().filter(|asked| asked.lines.len() < MOST_LINES) {
                    asked.lines.push(star(&mail::plain(line)));
                }
            }
            _ => {}
        }
    }

    fn reset(&mut self) {
        (self.asked, self.open, self.closed) = (None, None, None);
    }

    fn update(&mut self, game: &mut Game) {
        if self.names.is_none() {
            self.names = Some(Names::load(&game.cast.library));
        }
        self.asked.take_if(|asked| elsewhere(game.desk) != asked.before);
        if let Some(asked) = &mut self.asked {
            asked.waited += game.dt;
        }
        if let Some((_, ago)) = &mut self.closed {
            *ago += game.dt;
        }
        self.closed.take_if(|(_, ago)| *ago > FOLLOWS_S);
        if let Some(asked) = self.asked.take_if(|asked| asked.waited > ANSWER_S)
            && asked.lines.is_empty()
            && !asked.enough
        {
            let line = match asked.row {
                Some(row) if ![TALK, INTERACT].map(label).contains(&row) => format!("\"{row}\" is not available on the phone yet."),
                _ => silent(game, asked.guid),
            };
            game.say(line);
        }
        // Walking away ends a talk.
        let far = |guid: u64| game.distance(guid).is_none_or(|away| away > REACH + 2.0);
        if self.open.as_ref().is_some_and(|(guid, _)| far(*guid)) {
            self.end(game);
        }
    }

    fn action(&self, game: &Game) -> Option<String> {
        // Ore, a chest and other things without a name do not talk.
        let thing = |guid| game.person(guid).is_some_and(|person| person.actor.name.is_empty());
        meant(game).map(|guid| if thing(guid) { "USE" } else { "TALK" }.into())
    }

    fn act(&mut self, game: &mut Game) -> bool {
        let Some(guid) = meant(game) else { return false };
        if game.desk.selected.is_none() {
            (game.desk.selected, game.desk.offered) = (Some(guid), Some(guid));
        }
        let Some(person) = game.person(guid) else { return false };
        let (guid, name, way) = (person.actor.guid, person.actor.shown(), person.feet - game.player.feet);
        if !person.actor.interactable {
            game.say(silent(game, guid));
        } else if way.length() > REACH {
            game.say(format!("{name} is too far away. Walk closer."));
        } else if game.client.is_some() {
            self.ask(game, guid, &talk::interact(guid), None);
            game.player.yaw = way.z.atan2(way.x);
        }
        true
    }

    fn screen(&mut self, game: &mut Game, _: &'static str, ui: &mut Ui) {
        const PAD: f32 = 14.0;
        const TITLE: f32 = 28.0;
        let Some((with, panel)) = &self.open else { return };
        let safe = ui.safe();
        let wide = safe.size().x.min(560.0);
        let words = ui.measure(wide - 2.0 * PAD - 8.0, &panel.text);
        let Some(((goodbye, end), others)) = panel.answers.split_last() else { return };
        let buttons = others.len() as f32 * (ROW + GAP);
        let high = (words + buttons + TITLE + 2.0 * PAD + GAP + ROW).min(safe.size().y);
        let frame = Rect::around(safe.center(), Vec2::new(wide, high));
        ui.panel(frame);
        let mut body = frame.shrink(PAD);
        ui.line(body.top(TITLE), Face::Title, 20.0, GOLD, &panel.title, 0.0);
        let mut chosen = None;
        if ui.button(body.bottom(ROW), goodbye) {
            chosen = Some((*with, end.clone()));
        }
        body.bottom(GAP);
        // What does not fit is scrolled, the other answers with it.
        ui.scroll("talk", body, words + buttons, |ui, mut content| {
            ui.paragraph(content.top(words), WHITE, &panel.text);
            for (label, answer) in others {
                content.top(GAP);
                if ui.button_if(*answer != Answer::Undrawn, content.top(ROW), label) {
                    chosen = Some((*with, answer.clone()));
                }
            }
        });
        let Some((with, answer)) = chosen else { return };
        match answer {
            Answer::Sure(request) => {
                if let Some((_, panel)) = &mut self.open {
                    *panel = sure(std::mem::take(panel), request);
                }
                return;
            }
            Answer::Back(before) => {
                self.open = Some((with, *before));
                return;
            }
            _ => {}
        }
        self.end(game);
        match answer {
            Answer::Send(request) => {
                self.ask(game, with, &request, None);
                if let Some(asked) = self.asked.as_mut().filter(|_| request == talk::answer(GOODBYE_CHOICE)) {
                    asked.enough = true;
                }
            }
            Answer::Pick(request, row) => self.ask(game, with, &request, Some(row)),
            Answer::Sure(_) | Answer::Back(_) | Answer::Undrawn | Answer::Close => {}
        }
    }

    fn closed(&mut self, game: &mut Game, _: &'static str) {
        // A panel that opened again at once stays.
        if !game.is_open(PANEL) {
            self.open = None;
        }
    }
}

/// What a packet means for a talk; `None` when it cannot be read.
fn reply(packet: &[u8], name: &str, undrawn: impl Fn(&Choice) -> bool) -> Option<Reply> {
    if let Some(list) = talk::menu(packet) {
        Some(menu(&list, name, undrawn))
    } else if let Some(said) = talk::dialogue(packet) {
        Some(Reply::Show(dialogue(&said, name, undrawn)))
    } else {
        // An offer and an end are cards of the quests.
        let over = [talk::CLOSE, talk::QUEST_OFFER, quests::QUEST_END].iter().any(|op| op.matches(packet));
        over.then_some(Reply::Close)
    }
}

/// Whether a message tells what a click did without a word of its own: a step of a quest, or something
/// more or less in the bag. The quests and the bag show it.
fn did(packet: &[u8]) -> bool {
    let step = quests::news(packet).is_some_and(|news| {
        matches!(news, News::Added { .. } | News::Counted { .. } | News::GoalDone { .. } | News::Finished(_))
    });
    step || [quests::GAINED, quests::COUNTED].iter().any(|op| op.matches(packet))
}

/// What is open and who has the input, apart from the talk's own panel.
fn elsewhere(desk: &Desk) -> Elsewhere {
    let newest = desk.screens.shown().into_iter().rfind(|open| open.name != PANEL);
    (newest, desk.modes.now().0)
}

/// What to say of somebody or something that does not answer.
fn silent(game: &Game, guid: u64) -> String {
    let person = game.person(guid);
    let (name, model) = person.map_or_else(|| ("Nobody".into(), 0), |person| (person.actor.shown(), person.actor.model));
    unanswered(&name, game.cast.file(model))
}

/// Scenery has no answer in the original either: the boxes beside the houses are not those with the
/// player's mail, and a sign only has its words.
fn unanswered(name: &str, file: &str) -> String {
    /// (R) How the files of scenery begin; those of people and animals begin with what they are.
    const SCENERY: [&str; 6] = ["sg_", "sh_", "gw_", "hsg_", "evnt_", "env_"];
    match SCENERY.iter().any(|start| file.starts_with(start)) {
        true if file.contains("_mailbox") => {
            format!("{name}: a mailbox of the neighbors. Your own letters are at the postboxes in the towns.")
        }
        true if file.contains("_sign") => format!("The sign says \"{name}\"."),
        true => format!("{name}: nothing happens."),
        false => format!("{name} has nothing to say."),
    }
}

fn label(id: i32) -> String {
    text(id).filter(|text| !text.is_empty()).unwrap_or_else(|| "...".into())
}

/// Every row is the server's to answer; one alone needs no question. A game that the phone cannot show
/// is not asked for: the server would keep the player in it.
fn menu(menu: &Menu, name: &str, undrawn: impl Fn(&Choice) -> bool) -> Reply {
    let pick = |choice: &Choice| (talk::select(menu.guid, choice.id), label(choice.text));
    if let [only] = &menu.choices[..]
        && !undrawn(only)
    {
        let (request, row) = pick(only);
        return Reply::Pick(request, row);
    }
    let answer = |choice: &Choice| {
        let (request, row) = pick(choice);
        if undrawn(choice) { (format!("{row} {NOT_YET}"), Answer::Undrawn) } else { (row.clone(), Answer::Pick(request, row)) }
    };
    let mut answers: Vec<_> = menu.choices.iter().map(answer).collect();
    answers.push(("Close".into(), Answer::Close));
    Reply::Show(Panel { title: name.into(), text: String::new(), answers })
}

/// The question before something that cannot be undone. "Keep it" stands where the finger was.
fn sure(before: Panel, request: Vec<u8>) -> Panel {
    let title = before.title.clone();
    let keep = ("Keep it".into(), Answer::Back(Box::new(before)));
    Panel { title, text: "Throw this letter away?".into(), answers: vec![keep, ("Throw it away".into(), Answer::Send(request))] }
}

fn dialogue(dialogue: &Dialogue, name: &str, undrawn: impl Fn(&Choice) -> bool) -> Panel {
    let answer = |choice: &Choice| {
        let (words, request) = (label(choice.text), talk::answer(choice.id));
        match () {
            () if undrawn(choice) => (format!("{words} {NOT_YET}"), Answer::Undrawn),
            () if mail::deletes(choice.id) => (words, Answer::Sure(request)),
            () => (words, Answer::Send(request)),
        }
    };
    let (goodbye, others): (Vec<_>, Vec<_>) = dialogue.choices.iter().partition(|choice| choice.id == GOODBYE_CHOICE);
    let mut answers: Vec<_> = others.into_iter().chain(goodbye.iter().copied()).map(answer).collect();
    if goodbye.is_empty() {
        answers.push(("Close".into(), Answer::Close));
    }
    let said = text(dialogue.text).filter(|text| !text.is_empty());
    Panel { title: name.into(), text: said.unwrap_or_else(|| format!("{name} has nothing to say.")), answers }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_picked_with_the_servers_number() {
        let (talk, shop) = (Choice { id: 4, icon: 138, text: 3300 }, Choice { id: 1, icon: 453, text: 30139 });
        let race = Choice { id: 2, icon: 7567, text: 17958 };
        let menu = |choices| menu(&Menu { guid: 7, choices }, "Majorie", |row| *row == race);
        let select = |id| vec![26, 0, 10, 0, 7, 0, 0, 0, 0, 0, 0, 0, id, 0, 0, 0];
        assert!(matches!(menu(vec![talk]), Reply::Pick(request, _) if request == select(4)));
        let Reply::Show(panel) = menu(vec![shop, talk]) else { panic!("no panel") };
        for (at, id) in [(0, 1), (1, 4)] {
            assert!(matches!(&panel.answers[at].1, Answer::Pick(request, _) if *request == select(id)));
        }
        assert_eq!(panel.answers[2].1, Answer::Close);
        let Reply::Show(panel) = menu(vec![race]) else { panic!("a game that nobody draws was picked") };
        assert_eq!((&panel.answers[0].1, &panel.answers[1].1), (&Answer::Undrawn, &Answer::Close));
    }

    /// A postbox answers with a close and then its window (`osfr_tools::mail::chat`), and an NPC may
    /// say something before.
    #[test]
    fn a_close_before_the_answer_ends_nothing() {
        let desk = Desk::new(crate::feature::Follow { yaw: 0.0, pitch: 0.0, distance: 5.0 });
        let asked = Asked { guid: 7, waited: 0.0, row: None, lines: Vec::new(), enough: false, before: elsewhere(&desk) };
        let close = vec![26, 0, 4, 0];
        assert_eq!(reply(&close, "Mailbox", |_| false), Some(Reply::Close));
        let mut talk = Talk { asked: Some(asked), ..Talk::default() };
        assert!(talk.answered(7, true).is_none());
        assert_eq!(talk.with(), Some(7));
        assert!(talk.answered(7, false).is_some_and(|asked| asked.guid == 7));
        assert_eq!(talk.with(), None);
        // The server itself puts a new window in the place of an open one.
        talk.open = Some((8, Panel::default()));
        assert!(talk.answered(8, true).is_none());
        talk.open = None;
        assert_eq!(talk.with(), Some(8));
        talk.answered(8, false);
        assert_eq!(talk.with(), None);
    }

    /// The Hero's Journal counts for its quest without a word; an unknown message tells nothing.
    #[test]
    fn a_step_of_a_quest_is_an_answer() {
        let quest = |kind: u32, body: &[i32]| -> Vec<u8> {
            let body = body.iter().flat_map(|v| v.to_le_bytes());
            [49, 0].into_iter().chain(kind.to_le_bytes()).chain(body).collect()
        };
        let more = vec![38, 0, 3, 0, 1, 0, 0, 0];
        for step in [quest(9, &[910001, 91000102, 1]), quest(10, &[910001, 91000102]), quest(4, &[910001]), more] {
            assert!(did(&step) && Talk::default().wants().iter().any(|op| op.matches(&step)), "{step:?}");
        }
        for other in [quest(6, &[910001]), quest(9, &[1]), vec![26, 0, 4, 0]] {
            assert!(!did(&other), "{other:?}");
        }
    }

    #[test]
    fn a_screen_of_another_feature_is_an_answer() {
        let mut desk = Desk::new(crate::feature::Follow { yaw: 0.0, pitch: 0.0, distance: 5.0 });
        let before = elsewhere(&desk);
        desk.screens.open(Open { owner: "talk", name: PANEL, beside: true });
        assert_eq!(elsewhere(&desk), before);
        desk.screens.open(Open { owner: "shop", name: "main", beside: false });
        assert_ne!(elsewhere(&desk), before);
    }

    #[test]
    fn the_way_out_is_the_last_answer() {
        let said = |ids: &[i32]| {
            let choices = ids.iter().map(|&id| Choice { id, icon: 0, text: 3300 }).collect();
            dialogue(&Dialogue { text: 0, choices }, "Majorie", |_| false).answers
        };
        assert_eq!(said(&[5, 6]).last().map(|(_, answer)| answer.clone()), Some(Answer::Close));
        let goodbye = Answer::Send(talk::answer(GOODBYE_CHOICE));
        assert_eq!(said(&[5, GOODBYE_CHOICE, 6]).last().map(|(_, answer)| answer.clone()), Some(goodbye));
    }
}
