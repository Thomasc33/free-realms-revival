//! The age question, and the way into somebody else's world: the join details, whose server it is, the
//! account there and the character. The words of the question are fixed in `mobile/README.md`, those about
//! strangers are the launcher's (`strangers.rs`).
use super::GRID;
use crate::{
    age::{self, Answer, Gate},
    creator::tidy_name,
    fonts::Face,
    hud::{GOLD, WHITE},
    ui::{Entry, FAINT, GAP, ROW, TEXT, Ui},
    worlds::{self, Book, Details, Known, Trip},
};
use freerealms_net::{Character, CharacterRow, Realm, StartingLook, new_character};
use glam::Vec2;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, TryRecvError},
    },
};

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
const STRANGER: [&str; 4] = [
    "Unless you know the owner yourself, a stranger runs this server. The people who made this app did not check it.",
    "What the game sends is not encrypted. The person who runs the server, and others on the network, can see your chat and everything you do.",
    "Never write a real password, your real name, your address or anything else that is private.",
    "Not an adult? Ask a parent or guardian before you go on.",
];
const LOOKS: [(&str, StartingLook); 4] = [
    ("Girl", StartingLook::HumanFemale),
    ("Boy", StartingLook::HumanMale),
    ("Pixie girl", StartingLook::PixieFemale),
    ("Pixie boy", StartingLook::PixieMale),
];
/// (R) Longer than any join details.
const PASTED: usize = 400;

#[derive(Default)]
pub enum Step {
    /// Look at the gate first.
    #[default]
    Start,
    Ask,
    Check(i32),
    Closed,
    List,
    World(Known),
    Add,
    /// First contact with this server.
    Stranger(Details),
    Busy(&'static str, Receiver<Result<Found, String>>, Stop),
    Server(Details, [u8; 32]),
    Characters(Realm, Vec<CharacterRow>),
    New(Realm),
    /// It did not work; `Some`: the address shows another server than before.
    Failed(String, Option<Known>),
    Going,
}

/// Tells the thread that asks to end. Nobody waits for it any more once this is gone, whichever way the
/// window was left.
#[derive(Default)]
pub struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

/// What a server answered.
pub enum Found {
    Server(Details, [u8; 32]),
    Characters(Realm, Vec<CharacterRow>),
}

#[derive(Default)]
pub struct Join {
    step: Step,
    // The month (from 1) and year as entered. They go as soon as they are answered or left.
    month: u32,
    year: String,
    pasted: String,
    handle: String,
    first: String,
    last: String,
    look: usize,
    error: String,
    /// The list, read when it comes up.
    known: Option<Vec<Known>>,
}

impl Join {
    /// The window was left. Nothing entered stays, and an answer that still comes is not used.
    pub fn leave(&mut self) {
        *self = Self::default();
    }

    /// Say why the player is back in their own world.
    pub fn failed_there(&mut self, error: String) {
        self.leave();
        self.step = Step::Failed(error, None);
    }

    /// Draw it. True when the window should close.
    pub fn screen(&mut self, ui: &mut Ui) -> bool {
        let step = std::mem::take(&mut self.step);
        let shown = std::mem::discriminant(&step);
        let (next, close) = self.show(step, ui);
        if std::mem::discriminant(&next) != shown && !matches!(next, Step::Failed(..)) {
            self.error.clear();
        }
        if !matches!(next, Step::List) {
            self.known = None;
        }
        self.step = next;
        close
    }

    /// Behind this gate is everything that knows of other servers.
    fn enter(&mut self) -> Step {
        let Some(folder) = worlds::folder() else { return Step::Closed };
        match age::gate(&folder, age::today()) {
            Gate::Open => Step::List,
            Gate::Ask => Step::Ask,
            Gate::OwnWorld => Step::Closed,
        }
    }

    fn forget_birthday(&mut self) {
        (self.month, self.year) = (0, String::new());
    }

    fn show(&mut self, step: Step, ui: &mut Ui) -> (Step, bool) {
        match step {
            Step::Start => {
                let step = self.enter();
                if matches!(step, Step::Start) { (step, true) } else { self.show(step, ui) }
            }
            Step::Ask => self.ask(ui),
            Step::Check(year) => self.check(year, ui),
            Step::Closed => {
                let mut body = ui.window("Your own world is open to you", Vec2::new(560.0, 300.0));
                let ok = body.bottom(ROW);
                for text in [
                    "You can play your own world on this device, with everything in it. Your characters and all they have stay as they are.",
                    "Playing with others is not open here for now. To play, choose your own world and press Play.",
                ] {
                    let high = ui.paragraph(body, WHITE, text);
                    body.top(high + GAP);
                }
                let close = ui.button(crate::hud::Rect::around(ok.center(), Vec2::new(160.0, ROW)), "OK");
                (Step::Closed, close)
            }
            Step::List => (self.list(ui), false),
            Step::World(world) => (self.world(world, ui), false),
            Step::Add => (self.add(ui), false),
            Step::Stranger(details) => (self.stranger(details, ui), false),
            Step::Busy(doing, answer, stop) => {
                let body = ui.window("Play with others", Vec2::new(560.0, 200.0));
                ui.line(body, Face::Body, TEXT, WHITE, doing, 0.5);
                let next = match answer.try_recv() {
                    Ok(Ok(Found::Server(details, identity))) => self.found(details, identity),
                    Ok(Ok(Found::Characters(realm, rows))) => Step::Characters(realm, rows),
                    Ok(Err(error)) => Step::Failed(worlds::plain(&error), None),
                    Err(TryRecvError::Disconnected) => Step::Failed("This did not work. Try again.".into(), None),
                    Err(TryRecvError::Empty) => Step::Busy(doing, answer, stop),
                };
                (next, false)
            }
            Step::Server(details, identity) => (self.server(details, identity, ui), false),
            Step::Characters(realm, rows) => (self.characters(realm, rows, ui), false),
            Step::New(realm) => (self.new_one(realm, ui), false),
            Step::Failed(error, changed) => (Self::failed(error, changed, ui), false),
            Step::Going => {
                let body = ui.window("Play with others", Vec2::new(560.0, 200.0));
                ui.line(body, Face::Body, TEXT, WHITE, "Going there. Your own world is saved and waits for you.", 0.5);
                (Step::Going, false)
            }
        }
    }

    // --- the question ---

    fn ask(&mut self, ui: &mut Ui) -> (Step, bool) {
        let mut body = ui.window("One question first", Vec2::new(560.0, 400.0));
        let mut buttons = body.bottom(ROW);
        body.bottom(GAP);
        ui.line(body.top(22.0), Face::Bold, 16.0, WHITE, "Which month and year were you born?", 0.0);
        body.top(4.0);
        let across = if body.size().x > 620.0 { 6 } else { 4 };
        for row in 0..12 / across {
            let mut line = body.top(ROW);
            body.top(4.0);
            let wide = line.size().x / across as f32;
            for i in 0..across {
                let month = row * across + i;
                let place = line.left(wide);
                if ui.tile(place.shrink(1.0), None, 0, self.month == month as u32 + 1, MONTHS[month]) {
                    self.month = month as u32 + 1;
                }
                ui.line(place.shrink(6.0), Face::Bold, TEXT, WHITE, MONTHS[month], 0.5);
            }
        }
        ui.entry("social.year", body.top(ROW).left(200.0), &mut self.year, "Year", 4, (Entry::Number, TEXT));
        body.top(4.0);
        ui.paragraph(body, FAINT, "The month and year are not saved and not sent to anyone.");
        let year = age::birth_year(self.month, &self.year, age::today());
        let next = ui.button_if(year.is_some(), buttons.right(160.0), "Next");
        buttons.right(GAP);
        if ui.button(buttons.right(160.0), "Not now") {
            self.forget_birthday();
            return (Step::Start, true);
        }
        match year.filter(|_| next) {
            Some(year) => (Step::Check(year), false),
            None => (Step::Ask, false),
        }
    }

    fn check(&mut self, year: i32, ui: &mut Ui) -> (Step, bool) {
        let mut body = ui.window("Please check", Vec2::new(560.0, 220.0));
        let mut buttons = body.bottom(ROW);
        let month = MONTHS.get(self.month as usize - 1).copied().unwrap_or_default();
        ui.paragraph(body, WHITE, &format!("You entered {month} {year}. Is that right?"));
        if !self.error.is_empty() {
            body.top(ROW);
            ui.paragraph(body, GOLD, &self.error);
        }
        let yes = ui.button(buttons.right(160.0), "Yes");
        buttons.right(GAP);
        if ui.button(buttons.right(160.0), "Change it") {
            return (Step::Ask, false);
        }
        if !yes {
            return (Step::Check(year), false);
        }
        let Some(folder) = worlds::folder() else { return (Step::Start, true) };
        if let Err(error) = Answer::new(self.month, year, age::today()).give(&folder) {
            log::error!("the settings: {error}");
            self.error = "This could not be saved on your device. Make some room and press Yes again.".into();
            return (Step::Check(year), false);
        }
        self.forget_birthday();
        (self.enter(), false)
    }

    // --- worlds ---

    fn list(&mut self, ui: &mut Ui) -> Step {
        let mut body = ui.window("Play with others", GRID);
        let worlds = match self.known.take().map_or_else(|| book().map(|book| book.worlds), Ok) {
            Ok(worlds) => worlds,
            Err(error) => return Step::Failed(error, None),
        };
        let mut buttons = body.bottom(ROW);
        body.bottom(GAP);
        let mut next = Step::List;
        if worlds.is_empty() {
            let text = "Do you know somebody who runs a Free Realms world? Ask them for its join details, then press Add a world. You get your own characters there. Your own world stays as it is.";
            ui.paragraph(body, WHITE, text);
        }
        ui.list("social.worlds", body, worlds.len(), ROW + 4.0, |ui, i, row| {
            let world = &worlds[i];
            if ui.item(row, None, &format!("{} at {}", world.name, world.login), "Open") {
                next = Step::World(world.clone());
            }
        });
        if ui.button(buttons.right(180.0), "Add a world") {
            next = Step::Add;
        }
        self.known = Some(worlds);
        next
    }

    fn world(&mut self, world: Known, ui: &mut Ui) -> Step {
        let mut body = ui.window(&world.login.to_string(), Vec2::new(560.0, 280.0));
        let mut buttons = body.bottom(ROW);
        ui.text(body.top(26.0), WHITE, &format!("You play {} there.", world.name));
        ui.text(body.top(26.0), FAINT, &format!("Server: {}", worlds::fingerprint(&world.identity)));
        if ui.button(buttons.right(150.0), "Play") {
            return self.realm(world.login, world.broker, world.identity, None).map_or_else(
                |error| Step::Failed(error, None),
                |realm| {
                    go(realm, Character::Guid(world.character), world.name.clone());
                    Step::Going
                },
            );
        }
        buttons.right(GAP);
        if ui.button(buttons.right(170.0), "Other character") {
            let known = Details { login: world.login, identity: Some(world.identity) };
            self.handle = book().ok().and_then(|book| book.handle(&world.identity).map(Into::into)).unwrap_or_default();
            return Step::Server(known, world.identity);
        }
        buttons.right(GAP);
        if ui.button(buttons.right(150.0), "Take off the list") {
            // The key stays, so that adding it again leads to the same characters.
            return match book().and_then(|mut book| book.forget(world.login)) {
                Ok(()) => Step::List,
                Err(error) => Step::Failed(error, None),
            };
        }
        if ui.button(buttons, "Back to the list") { Step::List } else { Step::World(world) }
    }

    fn add(&mut self, ui: &mut Ui) -> Step {
        let mut body = ui.window("Add a world", Vec2::new(620.0, 280.0));
        let mut buttons = body.bottom(ROW);
        let high = ui.paragraph(body, WHITE, "Paste the join details that the owner of the world sent you: its address and its server identity.");
        body.top(high + GAP);
        let done = ui.entry("social.details", body.top(ROW), &mut self.pasted, "Realm address: ...", PASTED, (Entry::Word, TEXT));
        body.top(GAP);
        ui.paragraph(body, GOLD, &self.error);
        if ui.button(buttons.left(140.0), "Go back") {
            return Step::List;
        }
        if !(ui.button_if(!self.pasted.trim().is_empty(), buttons.right(160.0), "Next") || done) {
            return Step::Add;
        }
        let details = match worlds::details(&self.pasted) {
            Ok(details) => details,
            Err(error) => {
                self.error = error;
                return Step::Add;
            }
        };
        // This device itself is no stranger, as in the launcher.
        let known = book().is_ok_and(|book| book.identity(details.login).is_some());
        if known || details.login.ip().is_loopback() { contact(details) } else { Step::Stranger(details) }
    }

    fn stranger(&mut self, details: Details, ui: &mut Ui) -> Step {
        let mut body = ui.window("Wait! Someone else runs this server", GRID);
        let mut buttons = body.bottom(ROW);
        body.bottom(GAP);
        let wide = body.size().x - 8.0;
        let high: f32 = STRANGER.iter().map(|text| ui.measure(wide, text) + GAP).sum();
        ui.scroll("social.stranger", body, high + 26.0, |ui, mut content| {
            for text in STRANGER {
                let high = ui.paragraph(content, WHITE, text);
                content.top(high + GAP);
            }
            ui.text(content, FAINT, &format!("Server: {}", details.login));
        });
        if ui.button(buttons.left(160.0), "Go back") {
            return Step::Add;
        }
        if ui.button(buttons.right(300.0), "I have read this, connect") { contact(details) } else { Step::Stranger(details) }
    }

    /// The server said who it is.
    fn found(&mut self, details: Details, identity: [u8; 32]) -> Step {
        let book = match book() {
            Ok(book) => book,
            Err(error) => return Step::Failed(error, None),
        };
        // Neither the join details nor an earlier visit may name another server.
        if details.identity.is_some_and(|told| told != identity) {
            let text = "Stopped: this is not the server that the join details name. Ask the owner for new ones.";
            return Step::Failed(text.into(), None);
        }
        if let Some(world) = book.worlds.iter().find(|world| world.login == details.login && world.identity != identity) {
            let text = format!(
                "Stopped: this is not the server you knew. Before it was {}, now it is {}. Ask the owner whether they set it up anew. If not, somebody may be pretending to be them.",
                worlds::fingerprint(&world.identity),
                worlds::fingerprint(&identity),
            );
            return Step::Failed(text, Some(world.clone()));
        }
        self.handle = book.handle(&identity).unwrap_or_default().into();
        Step::Server(details, identity)
    }

    fn server(&mut self, details: Details, identity: [u8; 32], ui: &mut Ui) -> Step {
        let mut body = ui.window("Your account there", Vec2::new(620.0, 330.0));
        let mut buttons = body.bottom(ROW);
        let who = worlds::fingerprint(&identity);
        ui.line(body.top(24.0), Face::Bold, TEXT, GOLD, &format!("Server: {who}"), 0.0);
        let sure = if details.identity.is_some() {
            "This is the server that your join details name."
        } else {
            "Your join details do not say which server it is. Ask the owner whether theirs has these letters and numbers."
        };
        let high = ui.paragraph(body, WHITE, sure);
        body.top(high + GAP);
        let done = ui.entry("social.handle", body.top(ROW), &mut self.handle, "Account name for this world", 32, (Entry::Word, TEXT));
        body.top(GAP);
        ui.paragraph(body, FAINT, "3 to 32 letters from a to z, digits, - or _. Do not use your real name. There is no password: this device has a key for this server alone.");
        if ui.button(buttons.left(140.0), "Go back") {
            return Step::List;
        }
        let valid = worlds::valid_handle(&self.handle);
        if !(ui.button_if(valid, buttons.right(160.0), "Next") || done && valid) {
            return Step::Server(details, identity);
        }
        match self.realm(details.login, worlds::broker(details.login), identity, Some(&self.handle)) {
            Ok(realm) => busy("Asking for your characters", move |folder, _| {
                age::characters(&realm, folder).map(|rows| Found::Characters(realm, rows))
            }),
            Err(error) => Step::Failed(error, None),
        }
    }

    fn realm(&self, login: std::net::SocketAddr, broker: std::net::SocketAddr, identity: [u8; 32], handle: Option<&str>) -> Result<Realm, String> {
        let mut book = book()?;
        let handle = handle.or(book.handle(&identity)).ok_or("You have no account on this server yet. Add the world again.")?.to_owned();
        book.realm(login, broker, identity, &handle)
    }

    fn characters(&mut self, realm: Realm, rows: Vec<CharacterRow>, ui: &mut Ui) -> Step {
        if rows.is_empty() {
            return self.new_one(realm, ui);
        }
        let mut body = ui.window("Who do you want to be there?", GRID);
        let mut buttons = body.bottom(ROW);
        body.bottom(GAP);
        let mut chosen = None;
        ui.list("social.characters", body, rows.len(), ROW + 4.0, |ui, i, row| {
            if ui.item(row, None, &rows[i].name, "Play") {
                chosen = Some(i);
            }
        });
        if let Some(row) = chosen.map(|i| &rows[i]) {
            go(realm, Character::Guid(row.guid), row.name.clone());
            return Step::Going;
        }
        if ui.button(buttons.left(140.0), "Go back") {
            return Step::List;
        }
        if ui.button(buttons.right(200.0), "New character") { Step::New(realm) } else { Step::Characters(realm, rows) }
    }

    fn new_one(&mut self, realm: Realm, ui: &mut Ui) -> Step {
        let mut body = ui.window("A new character for this world", Vec2::new(620.0, 330.0));
        let mut buttons = body.bottom(ROW);
        ui.tabs(body.top(ROW), &LOOKS.map(|look| look.0), &mut self.look);
        body.top(GAP);
        let mut names = body.top(ROW);
        let half = (names.size().x - GAP) * 0.5;
        let go_on = ui.entry("social.first", names.left(half), &mut self.first, "First name", 32, (Entry::Name, TEXT));
        names.left(GAP);
        ui.entry("social.last", names, &mut self.last, "Last name", 32, (Entry::LastName, TEXT));
        if go_on {
            ui.ask_with("social.last", &self.last);
        }
        body.top(GAP);
        let high = ui.paragraph(body, FAINT, "Everybody there sees this name. Do not use your real one.");
        body.top(high);
        ui.paragraph(body, GOLD, &self.error);
        if ui.button(buttons.left(140.0), "Go back") {
            return Step::List;
        }
        let (first, last) = (&*tidy_name(&self.first), &*tidy_name(&self.last));
        let valid = freerealms_net::wire::server::identity::valid_name(first, last);
        if !ui.button_if(valid, buttons.right(180.0), "Create and play") {
            return Step::New(realm);
        }
        let Some(config) = worlds::config() else { return Step::Start };
        match new_character(&config.client, LOOKS[self.look.min(3)].1, first, last) {
            Ok(new) => {
                go(realm, Character::New(new), format!("{first} {last}").trim().into());
                Step::Going
            }
            Err(error) => {
                log::error!("a new character: {error}");
                self.error = "The game files on this device have no such character.".into();
                Step::New(realm)
            }
        }
    }

    fn failed(error: String, changed: Option<Known>, ui: &mut Ui) -> Step {
        let mut body = ui.window("Play with others", Vec2::new(560.0, 260.0));
        let mut buttons = body.bottom(ROW);
        ui.paragraph(body, WHITE, &error);
        if ui.button(buttons.right(160.0), "Go back") {
            return Step::Add;
        }
        if let Some(world) = &changed
            && ui.button(buttons.left(200.0), "Forget the old one")
        {
            return match book().and_then(|mut book| book.forget(world.login)) {
                Ok(()) => Step::Add,
                Err(error) => Step::Failed(error, None),
            };
        }
        Step::Failed(error, changed)
    }
}

fn book() -> Result<Book, String> {
    Book::open(&worlds::config().ok_or("There is no world here.")?.device)
}

fn go(realm: Realm, who: Character, name: String) {
    worlds::go(Some(Trip { realm, who, name }));
}

/// Ask the server who it is. It has to say so itself even when the join details name it.
fn contact(details: Details) -> Step {
    let config = worlds::config();
    busy("Looking for the server. The first time takes longer.", move |folder, stop| {
        // Nobody has named an account yet, so a refusal is about too many connections.
        let busy = |error: String| if error == "broker refused" { "The server is busy. Wait a minute and try again.".into() } else { error };
        let identity = age::server_identity(worlds::broker(details.login), folder).map_err(busy)?;
        worlds::need_key(&config.ok_or("There is no world here.")?, stop)?;
        Ok(Found::Server(details, identity))
    })
}

fn busy(doing: &'static str, ask: impl FnOnce(&Path, &AtomicBool) -> Result<Found, String> + Send + 'static) -> Step {
    let (done, answer) = mpsc::channel();
    let Some(folder) = worlds::folder() else { return Step::Start };
    let stop = Stop::default();
    let left = stop.0.clone();
    std::thread::spawn(move || {
        let _ = done.send(ask(&folder, &left));
    });
    Step::Busy(doing, answer, stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_the_window_ends_what_it_waits_for() {
        let (stop, (_done, answer)) = (Stop::default(), mpsc::channel());
        let told = stop.0.clone();
        let mut join = Join { step: Step::Busy("", answer, stop), ..Join::default() };
        assert!(!told.load(Relaxed));
        join.leave();
        assert!(told.load(Relaxed));
    }
}
