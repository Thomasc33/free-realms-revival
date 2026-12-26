//! The player's own world on the phone and back (`savesync/README.md`): the code, the question before the
//! phone's world takes the place of the one here, and the earlier worlds.
//!
//! The code is a secret. It is drawn, and copied when the player asks: never logged, never part of a text.
use super::{own_world::Own, *};
use osfr_launcher::{age, bring::Making, local};
use savesync::{
    Access, Backup, Error, Sheet, Times, World,
    nearby::{Event, Incoming, Offer},
};
use std::cell::RefCell;
use zeroize::Zeroizing;

const LIFE: Duration = Duration::from_secs(3 * 60);
/// The first server that holds `state.lock`, without which it could write to a world that is moving.
const FIRST_SERVER: savesync::Version = savesync::Version(0, 6, 0);
/// The Windows launcher also runs on Macs and Linux, in Wine.
const HERE: &str = if cfg!(target_os = "macos") { "Mac" } else { "computer" };
/// Of a list of characters, in a line.
const SHOWN: usize = 6;

/// Players see the two buttons of this page: `true` once the phone app can be downloaded. Until then only
/// development builds and tests do. Earlier worlds goes with it, because only a phone's world makes one.
const PHONE_APP_IS_OUT: bool = false;
const SHOWN_TO_PLAYERS: bool = PHONE_APP_IS_OUT || cfg!(any(debug_assertions, test));

const TITLE: &str = "Continue on your phone";
const EARLIER: &str = "Earlier worlds";
const CLOSE: &str = "Close";
const NEW_CODE: &str = "New code";
const COPY: &str = "Copy code";
const USE: &str = "Use it";
/// The two instead of `USE` where the player would be no admin in their own world.
const USE_ADMIN: &str = "Use it as admin";
const USE_AS_IS: &str = "Use it as it is";
const KEEP: &str = "Keep mine";
/// Instead, while there is nothing here to keep.
const NO: &str = "Not now";

/// What the player asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Task {
    Phone,
    Earlier,
    Restore(String),
    Delete(String),
}

/// What the player says to the phone's world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    No,
    Yes,
    /// And make me admin in it.
    Admin,
}

/// The code as black and white squares, with its margin.
type Squares = egui::ColorImage;

/// The phone's world, before the player says yes to it.
#[derive(Clone, Debug, Default)]
struct Question {
    title: String,
    /// What the window says after a yes.
    doing: String,
    lines: Vec<String>,
    /// Who would start anew, and who could do more or less. In another colour.
    access: Vec<String>,
    /// This computer has a world.
    here: bool,
    /// It cannot be read, and one start of the game may repair it: to keep it is the first button.
    unreadable: bool,
    /// The player's own solo world, in which they are no admin yet: they may choose to be.
    admin: bool,
    /// All of `access` was in view: only then can the player say yes.
    read: bool,
    /// How far down `access` was in view without a gap from its start: a jump to the end shows only the end.
    seen: f32,
    /// The window for it, which only grows: a scroll bar that comes and goes would move the line breaks.
    size: Vec2,
}

/// An earlier world, as the list shows it.
#[derive(Clone, Debug)]
struct Kept {
    name: String,
    lines: [String; 2],
}

/// From the worker to the window.
enum Note {
    Code(Squares, Zeroizing<String>),
    /// Something that does not know the code tried. Said once for each code, however often it tries.
    Refused,
    Connected(String),
    Ask(Question, mpsc::Sender<Answer>),
    /// The world here is another one now.
    Changed,
    /// The end, in lines. `true`: a new code may help.
    Said(Vec<String>, bool),
    Earlier(Vec<Kept>, String),
}

enum Screen {
    Wait(String),
    Code { picture: egui::TextureHandle, code: Zeroizing<String>, until: Instant, note: &'static str },
    Question(Question, mpsc::Sender<Answer>),
    Said(Vec<String>, bool),
    /// The third is the one whose deletion waits for a second press.
    Earlier(Vec<Kept>, String, Option<String>),
}

struct Job {
    stop: Arc<AtomicBool>,
    notes: mpsc::Receiver<Note>,
    worker: std::thread::JoinHandle<()>,
}

#[derive(Default)]
pub(crate) struct Moving {
    job: Option<Job>,
    screen: Option<Screen>,
    /// To do once the game server is installed.
    after_server: Option<Task>,
}

impl Moving {
    /// The world may be read or replaced right now.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn open(&self) -> bool {
        self.screen.is_some()
    }

    /// Without a window nobody answers: a question that is open counts as no.
    fn close(&mut self) {
        self.screen = None;
        self.after_server = None;
        if let Some(job) = &self.job {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The launcher ends. A world that is just being put in place is finished first.
    pub fn end(&mut self) {
        self.close();
        if let Some(job) = self.job.take() {
            let _ = job.worker.join();
        }
    }
}

impl Launcher {
    /// Who may join comes from a file that a move can make.
    pub(crate) fn read_approved(&mut self) {
        self.approved = self.launcher_dir.as_deref().and_then(|root| LocalSettings::packaged(root).approved());
    }

    /// Under the cards of the Host page, while the world is only the player's own.
    pub(crate) fn moving_buttons(&mut self, ui: &mut egui::Ui) {
        if !SHOWN_TO_PLAYERS {
            return;
        }
        let playing = self.child.is_some() || self.pending.is_some();
        let playing = playing || self.local.is_some() || self.pending_local.is_some() || self.stopping.is_some();
        let ready = !playing && self.server_job.is_none() && !self.moving.busy() && !self.update_installing() && self.launcher_dir.is_some();
        for (label, width, task) in [(TITLE, 260.0, Task::Phone), (EARLIER, 170.0, Task::Earlier)] {
            if theme::button(ui, &self.art, label, Vec2::new(width, 44.0), ready, theme::ButtonSkin::Standard).clicked() {
                self.start_moving(ui.ctx(), task);
            }
        }
        let text = if playing {
            "Close the game first. Your world is saved when it closes."
        } else if self.server_job.is_some() {
            "The game server is being checked. Wait a moment."
        } else {
            "Take your own world to your phone, and bring it back."
        };
        ui.label(RichText::new(text).color(Color32::WHITE));
    }

    fn start_moving(&mut self, ctx: &egui::Context, task: Task) {
        let Some(root) = self.launcher_dir.clone().filter(|_| self.screenshot.is_none()) else { return };
        if !LocalSettings::packaged(&root).missing().is_empty() {
            // Its tools look at every world that comes in, and its content names jobs and levels.
            self.start_server_job(true);
            self.moving.screen = Some(Screen::Wait("The launcher gets the game server first. This happens once and can take some minutes.".into()));
            self.moving.after_server = Some(task);
            return;
        }
        let before = self.moving.job.take();
        let (sender, notes) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, ctx) = (stop.clone(), ctx.clone());
        let worker = std::thread::spawn(move || {
            if let Some(job) = before {
                job.stop.store(true, Ordering::Relaxed);
                let _ = job.worker.join();
            }
            let tell = |note| {
                let _ = sender.send(note);
                ctx.request_repaint();
            };
            if let Err(error) = work(&root, task, &stopped, &tell) {
                tell(Note::Said(vec![error], false));
            }
        });
        self.moving.job = Some(Job { stop, notes, worker });
        self.moving.screen = Some(Screen::Wait("One moment...".into()));
    }

    pub(crate) fn poll_moving(&mut self, ctx: &egui::Context) {
        if self.server_job.is_none()
            && let Some(task) = self.moving.after_server.take()
        {
            let root = self.launcher_dir.as_deref();
            if root.is_some_and(|root| LocalSettings::packaged(root).missing().is_empty()) {
                self.start_moving(ctx, task);
            } else {
                self.moving.screen = Some(Screen::Said(vec![self.message.clone()], false));
            }
        }
        while let Some(note) = self.moving.job.as_ref().and_then(|job| job.notes.try_recv().ok()) {
            self.take_note(ctx, note);
        }
        // Its last note is read in the next frame at the latest.
        if self.moving.job.as_ref().is_some_and(|job| job.worker.is_finished()) {
            while let Some(note) = self.moving.job.as_ref().and_then(|job| job.notes.try_recv().ok()) {
                self.take_note(ctx, note);
            }
            self.moving.job = None;
            if let Some(Screen::Wait(_) | Screen::Code { .. } | Screen::Question(..)) = self.moving.screen {
                self.moving.screen = Some(Screen::Said(vec!["That stopped before it was done. Try again.".into()], false));
            }
        } else if self.moving.busy() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn take_note(&mut self, ctx: &egui::Context, note: Note) {
        if let Note::Changed = note {
            self.read_approved();
            // Not a new world any more: PLAY starts the one that came.
            self.runner.new_world.store(false, Ordering::Relaxed);
            return;
        }
        if !self.moving.open() {
            // The player closed the window. What was already done is still worth a line.
            if let Note::Said(lines, _) = note {
                self.message = lines.join(" ");
            }
            return;
        }
        self.moving.screen = Some(match note {
            Note::Changed => return,
            // Later than the code, and no news once a phone is there.
            Note::Refused => {
                if let Some(Screen::Code { note, .. }) = &mut self.moving.screen {
                    *note = REFUSED;
                }
                return;
            }
            Note::Code(squares, code) => Screen::Code {
                code,
                note: "",
                picture: ctx.load_texture("code", squares, egui::TextureOptions::NEAREST),
                until: Instant::now() + LIFE,
            },
            Note::Connected(device) => Screen::Wait(format!("Connected to {device}.")),
            Note::Ask(question, answer) => Screen::Question(question, answer),
            Note::Said(lines, again) => Screen::Said(lines, again),
            Note::Earlier(list, said) => Screen::Earlier(list, said, None),
        });
    }

    pub(crate) fn moving_window(&mut self, ctx: &egui::Context) {
        let Some(screen) = self.moving.screen.take() else { return };
        let white = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).color(Color32::WHITE));
            ui.add_space(6.0);
        };
        let close = (CLOSE, 150.0, true);
        let new_code = (NEW_CODE, 150.0, true);
        let mut next = None;
        // Each screen has its own id, so that no button inherits the focus of another screen's.
        let (screen, pressed) = match screen {
            Screen::Wait(text) => {
                let pressed = self.dialog(ctx, "rd-move", Vec2::new(600.0, 220.0), TITLE, &[close], |ui| white(ui, &text));
                (Screen::Wait(text), pressed)
            }
            Screen::Code { picture, code, until, mut note } => {
                ctx.request_repaint_after(Duration::from_millis(500));
                let left = until.saturating_duration_since(Instant::now()).as_secs();
                let pressed = self.dialog(ctx, "rd-move-code", Vec2::new(700.0, 620.0), TITLE, &[(COPY, 150.0, true), new_code, close], |ui| {
                    white(ui, "Open Free Realms on your phone, tap Continue from my PC, and point it at this code.");
                    ui.vertical_centered(|ui| {
                        // Whole pixels for each square keep the edges sharp.
                        let (squares, scale) = (picture.size()[0] as f32, ui.ctx().pixels_per_point());
                        let side = (300.0 * scale / squares).floor().max(1.0) * squares / scale;
                        ui.image((picture.id(), Vec2::splat(side)));
                    });
                    ui.add_space(6.0);
                    white(ui, network());
                    white(ui, &format!("This code works once, for 3 minutes. Don't share a picture of it. Time left: {}:{:02}", left / 60, left % 60));
                    if !note.is_empty() {
                        ui.label(RichText::new(note).color(Color32::from_rgb(255, 236, 160)));
                    }
                });
                if pressed == Some(COPY) {
                    ctx.copy_text(code.to_string());
                    note = "The code is copied. On your phone choose Enter the code. Send it to nobody else.";
                }
                (Screen::Code { picture, code, until, note }, pressed.filter(|pressed| *pressed != COPY))
            }
            Screen::Question(mut question, answer) => {
                let no = (if question.here { KEEP } else { NO }, 130.0, true);
                let mut buttons = if question.admin { vec![(USE_ADMIN, 190.0, false), (USE_AS_IS, 180.0, false), no] } else { vec![(USE, 150.0, false), no] };
                if question.unreadable {
                    buttons.rotate_right(1);
                }
                let pressed = self.question_window(ctx, &mut question, &mut buttons);
                let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                let pressed = pressed.or(escape.then_some(no.0));
                if let Some(pressed) = pressed {
                    let said = match pressed {
                        USE_ADMIN => Answer::Admin,
                        USE | USE_AS_IS => Answer::Yes,
                        _ => Answer::No,
                    };
                    let _ = answer.send(said);
                    let text = if said != Answer::No { question.doing } else { "One moment...".into() };
                    (Screen::Wait(text), None)
                } else {
                    (Screen::Question(question, answer), None)
                }
            }
            Screen::Said(lines, again) => {
                let buttons = if again { vec![new_code, close] } else { vec![close] };
                let pressed = self.dialog(ctx, "rd-move-said", Vec2::new(600.0, 290.0), TITLE, &buttons, |ui| {
                    lines.iter().for_each(|line| white(ui, line));
                });
                (Screen::Said(lines, again), pressed)
            }
            Screen::Earlier(list, said, mut sure) => {
                let pressed = self.dialog(ctx, "rd-earlier", Vec2::new(700.0, 520.0), EARLIER, &[close], |ui| {
                    if !said.is_empty() {
                        white(ui, &said);
                    }
                    white(ui, if list.is_empty() {
                        "There are none yet. When a world from your phone takes the place of yours, yours is kept here."
                    } else {
                        "You can go back to one of these. Your present world is then kept here too."
                    });
                    for kept in &list {
                        ui.separator();
                        for line in &kept.lines {
                            ui.label(RichText::new(line).color(Color32::WHITE));
                        }
                        ui.push_id((&kept.name, sure.as_ref() == Some(&kept.name)), |ui| ui.horizontal(|ui| {
                            let mut button = |label, width| {
                                theme::button(ui, &self.art, label, Vec2::new(width, 40.0), true, theme::ButtonSkin::Standard).clicked()
                            };
                            if sure.as_ref() == Some(&kept.name) {
                                if button("Delete for good", 180.0) {
                                    next = Some(Task::Delete(kept.name.clone()));
                                }
                                if button("Don't delete", 150.0) {
                                    sure = None;
                                }
                            } else {
                                if button("Go back to this", 180.0) {
                                    next = Some(Task::Restore(kept.name.clone()));
                                }
                                if button("Delete", 110.0) {
                                    sure = Some(kept.name.clone());
                                }
                            }
                        }));
                    }
                });
                (Screen::Earlier(list, said, sure), pressed)
            }
        };
        // While something is running, only the button stops it.
        let escape = !matches!(screen, Screen::Wait(_) | Screen::Question(..)) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let pressed = pressed.or(escape.then_some(CLOSE));
        self.moving.screen = Some(screen);
        match pressed {
            Some(NEW_CODE) => next = Some(Task::Phone),
            Some(_) => return self.moving.close(),
            None => {}
        }
        if let Some(task) = next {
            self.start_moving(ctx, task);
        }
    }
}

impl Launcher {
    /// As large as its text, if the launcher's window is. The warnings come first, and those that do not fit
    /// must be scrolled through before a yes.
    fn question_window(&self, ctx: &egui::Context, question: &mut Question, buttons: &mut [(&'static str, f32, bool)]) -> Option<&'static str> {
        let room = ctx.content_rect().size() - Vec2::splat(48.0);
        let width = (room.x * 0.75).clamp(640.0, 1200.0).min(room.x);
        if question.size.x != width {
            question.size = Vec2::new(width, 300.0);
            question.seen = 0.0; // other line breaks
        }
        let size = question.size.min(room);
        let (pressed, needed) = self.dialog_frame(ctx, "rd-move-question", size, &question.title, |ui| {
            let start = ui.available_height();
            let part = |ui: &mut egui::Ui, name: &str, height: f32, lines: &[String], color: Color32| {
                let area = egui::ScrollArea::vertical().max_height(height.max(44.0));
                redesign::scrolled(ui, name, area, |ui| lines.iter().for_each(|line| {
                    ui.label(RichText::new(line).color(color));
                    ui.add_space(3.0);
                }))
            };
            // Some lines of the two worlds and the buttons stay in view too.
            let warnings = part(ui, "warnings", start - 180.0, &question.access, Color32::from_rgb(255, 236, 160));
            let top = warnings.state.offset.y;
            if top <= question.seen + 1.0 {
                question.seen = question.seen.max(top + warnings.inner_rect.height());
            }
            question.read |= question.seen >= warnings.content_size.y - 1.0;
            let hidden = |part: &egui::scroll_area::ScrollAreaOutput<()>| part.content_size.y - part.inner_rect.height();
            if hidden(&warnings) > 1.0 {
                ui.small(RichText::new(if question.read { "" } else { "Scroll down to read all of this first." }).color(Color32::WHITE));
            }
            if !question.access.is_empty() {
                ui.separator();
            }
            let worlds = part(ui, "worlds", ui.available_height() - 60.0, &question.lines, Color32::WHITE);
            buttons.iter_mut().for_each(|(_, _, ready)| *ready |= question.read);
            let pressed = self.dialog_buttons(ui, buttons);
            (pressed, size.y + hidden(&warnings).max(0.0) + hidden(&worlds).max(0.0))
        });
        if needed > question.size.y + 0.5 {
            question.size.y = needed;
            ctx.request_repaint();
        }
        pressed
    }
}

fn network() -> &'static str {
    if osfr_launcher::on_wine() {
        "Your phone must be on the same Wi-Fi. If your computer asks about the network, allow the launcher."
    } else if cfg!(windows) {
        "Your phone must be on the same Wi-Fi. If Windows asks, allow the launcher on private networks."
    } else if cfg!(target_os = "macos") {
        "Your phone must be on the same Wi-Fi. If your Mac asks about the network, allow the launcher."
    } else {
        "Your phone must be on the same Wi-Fi."
    }
}

/// On the worker's thread: every call here may wait for the disk, the phone or the player.
fn work(root: &Path, task: Task, stop: &AtomicBool, tell: &dyn Fn(Note)) -> Result<(), String> {
    // Another window may be making its first world, or putting one here.
    let turn = osfr_launcher::bring::starting(root, false)?;
    let own = Own::of(root)?;
    if own.version.is_none() {
        return Err("This game server does not say which release it is, so it cannot move a world. PLAY works as before.".into());
    }
    if own.version.is_some_and(|version| version < FIRST_SERVER) {
        return Err("Your game server is too old for this. Open the launcher while you are online: it updates the server by itself. Then try again.".into());
    }
    let world = own.open().map_err(|error| own.explain(&error))?;
    match task {
        Task::Phone => {
            drop(turn); // until the player says yes
            serve(&own, &world, stop, tell)
        }
        Task::Earlier => list(&own, &world, String::new(), tell),
        Task::Delete(name) => {
            let said = world.forget(&name).map_or_else(|error| error.to_string(), |()| "That world is deleted.".into());
            list(&own, &world, said, tell)
        }
        Task::Restore(name) => {
            drop(turn); // here too
            let said = restore(&own, &world, &name, stop, tell)?;
            list(&own, &world, said, tell)
        }
    }
}

/// How a phone that is suddenly gone shows.
const LOST: [std::io::ErrorKind; 4] = {
    use std::io::ErrorKind::*;
    [UnexpectedEof, ConnectionReset, ConnectionAborted, BrokenPipe]
};

const REFUSED: &str = "A device tried to connect with a wrong or old code. This code still works: use the one shown here.";

/// Never "nothing was changed" then.
const UNFINISHED: &str = "The other world is here, but the last step did not work. Nothing is lost: the next PLAY finishes it.";

const NOBODY_NEW: &str = "Others play in this world too. If you host it, nobody new can join until you add their names on the Host page.";

const THEN_ADMIN: &str = "You are admin in it then.";

/// Another world is here: the next start must know its account, and the window who may join.
fn changed(own: &Own, world: &World, tell: &dyn Fn(Note)) {
    // The world is here all the same, and the next start notes it again.
    if let Err(error) = own.mark(world, true) {
        log::warn!("the account of the world that came in: {error}");
    }
    tell(Note::Changed);
}

fn serve(own: &Own, world: &World, stop: &AtomicBool, tell: &dyn Fn(Note)) -> Result<(), String> {
    let offer = Offer::open(&local::host_addresses(), LIFE).map_err(|error| {
        log::warn!("no address for the phone: {error}");
        format!("This {HERE} is on no home network. Connect it to the Wi-Fi that your phone uses, then try again.")
    })?;
    tell(Note::Code(squares(offer.code())?, offer.code().to_owned().into()));
    receive(own, world, offer, stop, tell)
}

fn receive(own: &Own, world: &World, offer: Offer, stop: &AtomicBool, tell: &dyn Fn(Note)) -> Result<(), String> {
    let closed_before = own.local.whitelist().is_file();
    #[derive(Default)]
    struct Seen {
        device: String,
        sent: bool,
        wanted: bool,
        kept: bool,
        received: bool,
        admin: bool,
        /// The phone took the world that is here, and only tells so.
        history: bool,
        /// From the player's yes until all is noted.
        turn: Option<Making>,
        /// The world that was here at that yes.
        before: [Option<Vec<u8>>; 2],
        /// Why a yes could not be followed.
        why: Option<String>,
    }
    let seen = RefCell::new(Seen::default());
    let mut refused = false;
    let done = offer.serve(
        world,
        stop,
        &mut |event| match event {
            Event::Refused if refused => {}
            Event::Refused => {
                refused = true;
                tell(Note::Refused);
            }
            Event::Connected { device } => {
                let device = called(&device);
                seen.borrow_mut().device.clone_from(&device);
                tell(Note::Connected(device));
            }
            Event::Sent => seen.borrow_mut().sent = true,
            Event::Received => seen.borrow_mut().received = true,
        },
        &mut |incoming| {
            if let Err(why) = own.room_for_earlier() {
                seen.borrow_mut().why = Some(why);
                return false;
            }
            let (answer, player) = mpsc::channel();
            let device = called(incoming.device);
            let lines = question(&device, incoming, now());
            let here = incoming.present.is_some();
            let admin = offers_admin(&incoming.access, own.others());
            let access = [start_anew(&incoming.without), access(&incoming.access, here, admin)].concat();
            let (title, doing) = (format!("Use the world from {device}?"), format!("Your {HERE} takes the world from {device}..."));
            tell(Note::Ask(Question { title, doing, lines, access, here, unreadable: incoming.unreadable.is_some(), admin, read: false, seen: 0.0, size: Vec2::ZERO }, answer));
            // The window drops its end when it closes, and that is a no.
            let said = player.recv().ok().filter(|_| !stop.load(Ordering::Relaxed)).unwrap_or(Answer::No);
            let yes = said != Answer::No;
            let mut seen = seen.borrow_mut();
            seen.admin = admin && said == Answer::Admin;
            // The phone may send its world again after a try that failed. This window has its turn then.
            if yes && seen.turn.is_none() {
                match own.turn() {
                    Ok(turn) => (seen.turn, seen.before) = (Some(turn), own.trace()),
                    Err(why) => {
                        seen.why = Some(why);
                        return false;
                    }
                }
            }
            if yes {
                own.choose_admin(seen.admin);
            }
            seen.history = incoming.only_history;
            (seen.wanted, seen.kept) = (yes, yes && incoming.present.is_some() && !incoming.only_history);
            yes
        },
    );
    let Seen { device, sent, wanted, kept, received, admin, history, turn: _turn, before, why } = seen.into_inner();
    let unchanged = format!("Nothing was changed on this {HERE}.");
    let mut again = false;
    let mut lines = Vec::new();
    let there = format!("Your world is on {device}. You can close this window.");
    // `savesync` first goes on with one that was cut off, or puts the world from the phone with the earlier ones.
    let waited = wanted && !received && own.keeps_waiting_one(world);
    // A move that failed at its very end, or that the phone's next question finished, is one that worked.
    let received = received || wanted && !own.cut_off() && own.trace() != before;
    if received && history {
        changed(own, world, tell);
        lines.push(there);
    } else if received {
        // It is here, however the connection ended.
        changed(own, world, tell);
        lines.push(format!("Your {HERE} now has the progress from {device}."));
        if kept {
            lines.push("Your earlier world is kept under Earlier worlds.".into());
        }
        if admin {
            lines.push(be_admin(own, world).into());
        }
        if !closed_before && own.local.whitelist().is_file() {
            lines.push(NOBODY_NEW.into());
        }
    } else if wanted && own.unfinished() {
        tell(Note::Changed);
        lines.push(UNFINISHED.into());
        if admin {
            lines.push(THEN_ADMIN.into());
        }
        lines.extend(own.room_for_earlier().err());
    } else if waited {
        own.choose_admin(false);
        lines.push(format!("The world from {device} could not be put in place. It is kept under {EARLIER}: you can go to it there."));
        lines.push(format!("Nothing else was changed on this {HERE}."));
    } else {
        own.choose_admin(false);
        match done {
            // First: a phone that keeps its own world has fetched this one too, as a copy.
            Ok(()) if wanted => lines.extend([format!("The world from {device} could not be used. Your phone says why."), unchanged]),
            Ok(()) if sent => lines.push(there),
            Ok(()) => lines.extend([capital(format!("{device} is done.")), unchanged]),
            Err(Error::Declined) => lines.extend(why.into_iter().chain([unchanged])),
            Err(Error::OfferClosed) => (lines, again) = (vec!["This code has run out.".into()], true),
            Err(Error::Stopped) => lines.push(format!("Stopped. {unchanged}")),
            Err(error) => {
                let gone = matches!(&error, Error::Io(why) if LOST.contains(&why.kind()));
                let what = if gone { format!("The connection to {device} was lost.") } else { error.to_string() };
                (lines, again) = (vec![what, unchanged], true);
                if sent {
                    lines.push(format!("Look at {device}: it may have your world already."));
                }
            }
        }
    }
    tell(Note::Said(lines, again));
    Ok(())
}

/// One pixel for each square, black on white, with the four squares of margin that readers need.
fn squares(code: &str) -> Result<Squares, String> {
    const MARGIN: usize = 4;
    let code = qrcode::QrCode::new(code).map_err(|_| "The code could not be drawn.")?;
    let (width, side) = (code.width(), code.width() + 2 * MARGIN);
    let mut picture = egui::ColorImage::filled([side, side], Color32::WHITE);
    for (at, color) in code.to_colors().into_iter().enumerate() {
        if color == qrcode::Color::Dark {
            picture[(at % width + MARGIN, at / width + MARGIN)] = Color32::BLACK;
        }
    }
    Ok(picture)
}

/// A device in a sentence. iOS tells apps no other name than these.
fn called(name: &str) -> String {
    match name {
        "iPhone" | "iPad" => format!("your {name}"),
        "" => "your phone".into(),
        name => name.into(),
    }
}

fn capital(text: String) -> String {
    if text.starts_with("your ") { format!("Y{}", &text[1..]) } else { text }
}

/// Whoever made that world chose the names in it, so none may push a line out of the window.
fn cut(name: &str) -> String {
    const MOST: usize = 32;
    if name.chars().count() > MOST { format!("{}...", name.chars().take(MOST).collect::<String>().trim_end()) } else { name.into() }
}

fn sheets(all: &[Sheet]) -> String {
    if all.is_empty() {
        return "Saves without a player".into();
    }
    let mut text = all.iter().take(SHOWN).map(|one| format!("{}, level {} {}", cut(&one.name), one.level, one.job)).collect::<Vec<_>>().join("; ");
    if all.len() > SHOWN {
        text += &format!("; and {} more", all.len() - SHOWN);
    }
    text
}

fn question(device: &str, incoming: &Incoming, now: u64) -> Vec<String> {
    if incoming.only_history {
        return vec![capital(format!("{device} goes on with the world of this {HERE}. Your progress stays as it is."))];
    }
    let here = match &incoming.unreadable {
        Some(why) => Some(unreadable(why)),
        None => incoming.present.as_deref().map(|here| here_now(&sheets(here))),
    };
    let mut lines = compare(&sheets(&incoming.characters), here);
    // Nothing but the phone's word says when its world was saved.
    let saved = |times: &Times| times.last_played.map_or_else(|| "unknown".into(), |then| ago(then, now));
    if incoming.present.is_some() {
        lines.insert(2, format!("Last saved: {}.", saved(&incoming.present_times)));
    }
    lines.insert(1, format!("Last saved, as {device} says: {}.", saved(&incoming.times)));
    lines
}

fn here_now(world: &str) -> String {
    format!("Here now: {world}.")
}

fn unreadable(why: &str) -> String {
    format!("The world on this {HERE} cannot be read: {why}")
}

fn compare(there: &str, here: Option<String>) -> Vec<String> {
    let mut lines = vec![format!("There: {there}.")];
    match here {
        Some(here) => lines.extend([here, "Your present world is kept under Earlier worlds.".into()]),
        None => lines.push(format!("There is no world on this {HERE} yet.")),
    }
    lines
}

const UNREADABLE: &str = "a world that cannot be read";
const ADMIN: &str = "This is your own world. As admin you can use the Admin page and cheats in it (suggested).";

/// Whether the player may choose to be admin in the world that comes in: they are here (or would be, in a
/// new world), are not there, and nobody else plays in it. `others`: how many do in the world that is here.
/// No world ever comes into a hosted server: `World::open` refuses its folder.
fn offers_admin(all: &[Access], others: usize) -> bool {
    let not_yet = |one: &Access| one.you && one.before.as_deref() == Some("admin") && one.after.as_deref().is_some_and(|role| role != "admin");
    let gone = all.iter().filter(|one| !one.you && one.after.is_none()).count();
    all.iter().any(not_yet) && all.iter().all(|one| one.you || one.after.is_none()) && gone == others
}

fn start_anew(without: &[String]) -> Vec<String> {
    without.iter().map(|who| format!("{} has no save in it and would start anew.", cut(who))).collect()
}

/// What changes for whom, and what to do about it.
fn access(all: &[Access], here: bool, admin: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for one in all {
        let mut who = one.characters.iter().take(3).map(|name| cut(name)).collect::<Vec<_>>().join(", ");
        match one.characters.len() {
            0 => who = "a player without a character".into(),
            count @ 4.. => who += &format!(" and {} more", count - 3),
            _ => {}
        }
        let (before, after) = (one.before.as_deref(), one.after.as_deref());
        match (before, after) {
            (Some(before), Some(after)) if one.you => {
                if before != after {
                    lines.push(format!("You would be {after}, not {before}."));
                }
                if one.sanctions {
                    lines.push("A mute or ban of yours changes.".into());
                }
                continue;
            }
            (None, after) => lines.push(format!("New player who can join: {who} ({}).", after.unwrap_or("player"))),
            (_, None) => lines.push(format!("No longer in this world: {who}.")),
            (Some(before), Some(after)) => {
                if before != after {
                    lines.push(format!("{who}: {after}, was {before}."));
                }
                if one.keys {
                    lines.push(format!("{who} can log in with another key."));
                }
                if one.sanctions {
                    lines.push(format!("A mute or ban of {who} changes."));
                }
            }
        }
    }
    if all.iter().any(|one| !one.you) {
        let no = if here { "keep yours" } else { "press Not now" };
        lines.push(format!("If you do not know them, {no}."));
    }
    if admin {
        lines.push(ADMIN.into());
    }
    lines
}

fn be_admin(own: &Own, world: &World) -> &'static str {
    match own.be_admin(world) {
        Ok(()) => "You are admin in it.",
        Err(error) => {
            log::warn!("the role in the world that came in: {error}");
            "You are not admin in it yet. The next PLAY tries that again."
        }
    }
}

/// Back to an earlier world, in what the list then says. It may be the phone's and never played here, so
/// the player is asked first if anyone could do more or less in it.
fn restore(own: &Own, world: &World, name: &str, stop: &AtomicBool, tell: &dyn Fn(Note)) -> Result<String, String> {
    own.room_for_earlier()?;
    let failed = |error: savesync::Error| own.explain(&error);
    let changes = world.access_to(name).map_err(failed)?;
    let (present, broken) = match world.snapshot() {
        Ok(mine) => (mine.map(|mine| here_now(&sheets(&world.characters(mine.header())))), false),
        Err(error @ (Error::Running | Error::Io(_))) => return Err(failed(error)),
        Err(error) => (Some(unreadable(&error.to_string())), true),
    };
    let here = present.is_some();
    let admin = changes.as_ref().is_some_and(|all| offers_admin(all, own.others()));
    let kept = world.backups().map_err(failed)?.into_iter().find(|one| one.name == name);
    let mut access = changes.as_ref().map_or_else(|| vec!["Who can join that world cannot be read.".into()], |all| access(all, here, admin));
    access.splice(..0, start_anew(&world.without_in(name).map_err(failed)?));
    let mut wish = Answer::Yes;
    if !access.is_empty() {
        let there = kept.and_then(|one| one.header).map_or_else(|| UNREADABLE.into(), |header| sheets(&world.characters(&header)));
        let (title, doing) = ("Go back to this world?".into(), format!("Your {HERE} goes back to that world..."));
        let (answer, player) = mpsc::channel();
        tell(Note::Ask(Question { title, doing, lines: compare(&there, present), access, here, unreadable: broken, admin, read: false, seen: 0.0, size: Vec2::ZERO }, answer));
        // As for the phone's world: a closed window is a no.
        wish = player.recv().ok().filter(|_| !stop.load(Ordering::Relaxed)).unwrap_or(Answer::No);
    }
    if wish == Answer::No {
        return Ok(format!("Nothing was changed on this {HERE}."));
    }
    let _turn = own.turn()?;
    if world.access_to(name).map_err(failed)? != changes {
        return Ok(format!("Your world has changed in the meantime. Nothing was changed on this {HERE}. Try again."));
    }
    let closed_before = own.local.whitelist().is_file();
    let admin = admin && wish == Answer::Admin;
    own.choose_admin(admin);
    Ok(match go_back(own, world, name) {
        Ok(()) => {
            changed(own, world, tell);
            let mut said = "You are back in that world. PLAY starts it. The one you had is kept here.".to_owned();
            if admin {
                said = format!("{said} {}", be_admin(own, world));
            }
            if !closed_before && own.local.whitelist().is_file() {
                said = format!("{said} {NOBODY_NEW}");
            }
            said
        }
        Err(_) if own.unfinished() => if admin { format!("{UNFINISHED} {THEN_ADMIN}") } else { UNFINISHED.into() },
        Err(error) => {
            own.choose_admin(false);
            error.to_string()
        }
    })
}

fn go_back(own: &Own, world: &World, name: &str) -> savesync::Result<()> {
    let _ = world.snapshot(); // notes what was played last, or `restore` would do it and leave another trace
    let before = own.trace();
    let done = world.restore(name).map(drop);
    // One that failed at its very end has worked too.
    if !own.cut_off() && own.trace() != before { Ok(()) } else { done }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn list(own: &Own, world: &World, said: String, tell: &dyn Fn(Note)) -> Result<(), String> {
    let now = now();
    let kept = world.backups().map_err(|error| own.explain(&error))?;
    let kept = kept.into_iter().filter(|one| one.name != own_world::TRY).map(|one| Kept { lines: kept_lines(world, &one, now), name: one.name }).collect();
    tell(Note::Earlier(kept, said));
    Ok(())
}

fn kept_lines(world: &World, one: &Backup, now: u64) -> [String; 2] {
    // The folder's name begins with the time when it was put there, by this computer's clock.
    let when = one.name.split('-').next().and_then(|seconds| seconds.parse().ok()).map_or_else(|| "Kept earlier".into(), |then| format!("Kept {}", ago(then, now)));
    match &one.header {
        Some(header) => [format!("{}.", sheets(&world.characters(header))), format!("{when}. From {}.", called(&header.device))],
        None => ["A world that cannot be read.".into(), format!("{when}. {:.1} MB.", one.size as f64 / 1e6)],
    }
}

fn ago(then: u64, now: u64) -> String {
    let count = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match now.saturating_sub(then) / 60 {
        0 => "just now".into(),
        minutes @ 1..60 => count(minutes, "minute"),
        minutes @ 60..1440 => count(minutes / 60, "hour"),
        _ => {
            let (year, month, day) = age::day((then / 86_400) as i64);
            format!("on {day} {} {year}", age::MONTHS[month as usize - 1])
        }
    }
}

#[cfg(test)]
impl Launcher {
    /// For the test of every page's layout, with the longest texts there are.
    pub(crate) fn preview_moving(&mut self, ctx: &egui::Context, which: usize) {
        let names = "Abcdefghijklmnop Abcdefghijklmnop, level 20 Demolition Derby Driver";
        let kept = |name: &str| Kept { name: name.into(), lines: [format!("{names}; {names}."), "Kept on 23 December 2026. From a phone with a name of forty letters..".into()] };
        self.moving.screen = Some(match which {
            0 => {
                let picture = squares(&"A7".repeat(120)).unwrap();
                Screen::Code {
                    picture: ctx.load_texture("code", picture, egui::TextureOptions::NEAREST),
                    code: Zeroizing::default(),
                    until: Instant::now() + LIFE,
                    note: REFUSED,
                }
            }
            1 => Screen::Question(
                Question { title: "Use the world from a phone with a name of forty letters..?".into(), doing: String::new(), lines: vec![format!("There: {names}."); 5], access: vec![format!("New player who can join: {names} (admin)."); 3], here: true, unreadable: true, admin: true, read: false, seen: 0.0, size: Vec2::ZERO },
                mpsc::channel().0,
            ),
            _ => Screen::Earlier(vec![kept("1"), kept("2")], NOBODY_NEW.into(), Some("2".into())),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn incoming(only_history: bool) -> Incoming<'static> {
        Incoming {
            device: "iPhone", characters: Vec::new(), present: None, unreadable: None, without: Vec::new(), times: Times::default(),
            present_times: Times::default(), access: Vec::new(), only_history,
        }
    }

    #[test]
    fn the_question_says_when_both_were_saved_and_why_one_cannot_be_read() {
        let at = |time| Times { last_played: Some(time), saved_at: None };
        let mut both = Incoming { present: Some(Vec::new()), times: at(9_400), present_times: at(2_800), ..incoming(false) };
        let lines = question("Anna's phone", &both, 10_000);
        assert_eq!(lines[1], "Last saved, as Anna's phone says: 10 minutes ago.");
        assert_eq!(lines[2..4], ["Here now: Saves without a player.", "Last saved: 2 hours ago."]);
        (both.times, both.present_times, both.unreadable) = (Times::default(), Times::default(), Some("The save is damaged.".into()));
        let lines = question("Anna's phone", &both, 10_000);
        assert_eq!(lines[1], "Last saved, as Anna's phone says: unknown.");
        assert_eq!(lines[2..4], [format!("The world on this {HERE} cannot be read: The save is damaged."), "Last saved: unknown.".into()]);
        assert_eq!(question("Anna's phone", &incoming(false), 10_000).len(), 3); // no world here, no time of one
    }

    #[test]
    fn a_phone_without_a_name_reads_well() {
        assert_eq!(question(&called("iPhone"), &incoming(true), 0)[0].split(" with").next(), Some("Your iPhone goes on"));
        assert_eq!((called("Anna's phone"), capital(called("iPad"))), ("Anna's phone".into(), "Your iPad".into()));
    }

    #[test]
    fn the_question_names_everyone_who_could_do_more_or_less() {
        let one = |you, name: &str, before: Option<&str>, after: Option<&str>, keys, sanctions| Access {
            you,
            characters: Some(name.to_owned()).filter(|name| !name.is_empty()).into_iter().collect(),
            before: before.map(Into::into),
            after: after.map(Into::into),
            keys,
            sanctions,
        };
        let yours = one(true, "", Some("admin"), Some("player"), false, false);
        assert_eq!(access(std::slice::from_ref(&yours), true, false), ["You would be player, not admin."]);
        let all = [
            yours,
            one(false, "Kim Reed", None, Some("admin"), true, false),
            one(false, "", Some("player"), None, false, false),
            one(false, "Bo Lark", Some("player"), Some("admin"), true, true),
        ];
        assert_eq!(access(&all, true, false), [
            "You would be player, not admin.",
            "New player who can join: Kim Reed (admin).",
            "No longer in this world: a player without a character.",
            "Bo Lark: admin, was player.",
            "Bo Lark can log in with another key.",
            "A mute or ban of Bo Lark changes.",
            "If you do not know them, keep yours.",
        ]);
        assert_eq!(access(&all[1..2], false, false)[1], "If you do not know them, press Not now.");
    }

    /// Six characters on each side, a lost save and three strangers, in the smallest window up to 4K. If there
    /// are more warnings than fit, a yes waits until the last one was seen.
    #[test]
    fn no_yes_before_the_warnings_were_in_view() {
        use redesign::update_popup_tests::{caption, frame_at};
        let stranger = |n: usize| Access { you: false, characters: vec![format!("Stranger{n} {}", "Moonwhisper".repeat(7))], before: None, after: Some("admin".into()), keys: true, sanctions: false };
        let sizes = (1200..1300).step_by(4).map(|width| (3, [width as f32, 790.0])); // a scroll bar can move the line breaks
        for (many, size) in [(3, [800.0, 600.0]), (3, [1407.0, 791.0]), (3, [2560.0, 1440.0]), (60, [1264.0, 790.0])].into_iter().chain(sizes) {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = Launcher::new(&cc, None, false, Default::default(), false, Some(1.0)).unwrap();
            let six = |who: &str| (1..=6).map(|n| format!("{who}{n} Moonwhisper, level 12 Demolition Derby Driver")).collect::<Vec<_>>().join("; ");
            let access = [start_anew(&["Theodora6 Moonwhisper".into()]), access(&(1..=many).map(stranger).collect::<Vec<_>>(), true, false)].concat();
            let question = Question { title: "Use the world from Anna's phone?".into(), lines: compare(&six("Penelope"), Some(here_now(&six("Theodora")))), access: access.clone(), here: true, ..Question::default() };
            let (answer, player) = mpsc::channel();
            app.moving.screen = Some(Screen::Question(question, answer));
            let mut show = |events| frame_at(&ctx, &mut app, events, size.into());
            (0..4).for_each(|_| drop(show(vec![])));
            let click = |show: &mut dyn FnMut(Vec<egui::Event>) -> egui::FullOutput| {
                let pos = caption(&show(vec![]), USE).unwrap().center();
                for pressed in [true, false] {
                    show(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
                }
            };
            let view = show(vec![]);
            let seen = access.iter().filter(|line| caption(&view, line).is_some()).count();
            if many > 3 {
                assert!(seen > 3 && seen < access.len());
                click(&mut show);
                assert!(player.try_recv().is_err(), "a yes before the last warning");
                let pos = caption(&view, &access[1]).unwrap().center();
                for _ in 0..40 {
                    show(vec![egui::Event::PointerMoved(pos), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, -400.0), modifiers: egui::Modifiers::NONE }]);
                }
                assert!(caption(&show(vec![]), access.last().unwrap()).is_some());
            } else {
                assert_eq!(seen, access.len(), "{size:?}");
                // Where there is room all of it shows, and the window keeps still.
                let last = "Your present world is kept under Earlier worlds.";
                let places: Vec<_> = (0..4).map(|_| { let view = show(vec![]); (caption(&view, USE).unwrap(), caption(&view, last)) }).collect();
                assert!(places.iter().all(|place| *place == places[0]), "{size:?}: {places:?}");
                assert!(size[0] == 800.0 || places[0].1.is_some(), "{size:?}");
            }
            click(&mut show);
            assert_eq!(player.try_recv(), Ok(Answer::Yes), "{many} {size:?}");
        }
    }

    /// The same with keys only, or with a controller: the warnings are read page by page, and Escape is no.
    #[test]
    fn the_keyboard_or_a_controller_can_say_yes_after_the_warnings_and_escape_is_no() {
        use redesign::update_popup_tests::{frame, steer, tab_round};
        for (here, controller) in [(true, false), (false, false), (true, true)] {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = Launcher::new(&cc, None, false, Default::default(), false, Some(1.0)).unwrap();
            let press = |app: &mut Launcher, key| {
                let key = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
                frame(&ctx, app, vec![key]);
                (0..4).for_each(|_| drop(frame(&ctx, app, vec![])));
            };
            let ask = |app: &mut Launcher| {
                let (answer, player) = mpsc::channel();
                let question = Question { title: "Use this world?".into(), lines: vec!["A line of the two worlds.".into(); 30], access: (0..60).map(|n| format!("Warning {n}")).collect(), here, ..Question::default() };
                app.moving.screen = Some(Screen::Question(question, answer));
                (0..4).for_each(|_| drop(frame(&ctx, app, vec![])));
                player
            };
            let player = ask(&mut app);
            // Only the no can be reached.
            let stops = tab_round(&ctx, &mut app, "rd-move-question", false, 2);
            assert_eq!(stops[0], stops[1]);
            let no = stops[0];
            for _ in 0..60 {
                if controller {
                    steer(&ctx, &mut app, vec![Navigation::PageDown], vec![]);
                } else {
                    press(&mut app, egui::Key::PageDown);
                }
            }
            let stops = tab_round(&ctx, &mut app, "rd-move-question", false, 3);
            assert!(stops[0] != stops[1] && stops[0] == stops[2]);
            let yes = stops.into_iter().find(|id| *id != no).unwrap();
            ctx.memory_mut(|memory| memory.request_focus(yes));
            if controller {
                steer(&ctx, &mut app, vec![Navigation::Confirm], vec![]);
            } else {
                press(&mut app, egui::Key::Enter);
            }
            assert_eq!(player.try_recv(), Ok(Answer::Yes));
            let player = ask(&mut app);
            press(&mut app, egui::Key::Escape);
            assert_eq!(player.try_recv(), Ok(Answer::No), "here: {here}");
        }
    }

    /// A jump to the end is no reading, key by key or with all keys in one frame. From the start page by page
    /// is, and the yes comes only when the last warning is drawn.
    #[test]
    fn a_jump_to_the_last_warning_unlocks_no_yes() {
        use egui::Key;
        use redesign::update_popup_tests::{caption, frame};
        let start = || {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = Launcher::new(&cc, None, false, Default::default(), false, Some(1.0)).unwrap();
            let (answer, player) = mpsc::channel();
            let question = Question { title: "Use this world?".into(), access: (0..60).map(|n| format!("Warning {n}")).collect(), ..Question::default() };
            app.moving.screen = Some(Screen::Question(question, answer));
            (0..4).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
            (ctx, app, player)
        };
        // Whether the yes can be pressed, and whether the last warning is in view.
        let show = |ctx: &egui::Context, app: &mut Launcher, keys: &[Key]| {
            let key = |key: &Key| egui::Event::Key { key: *key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let view = frame(ctx, app, keys.iter().map(key).collect());
            let read = matches!(&app.moving.screen, Some(Screen::Question(question, _)) if question.read);
            (read, caption(&view, "Warning 59").is_some())
        };
        for frames in [vec![vec![Key::End, Key::Tab, Key::Enter]], vec![vec![Key::End], vec![], vec![Key::Tab], vec![], vec![Key::Enter]]] {
            let (ctx, mut app, player) = start();
            for keys in &frames {
                assert!(!show(&ctx, &mut app, keys).0);
            }
            (0..4).for_each(|_| drop(show(&ctx, &mut app, &[])));
            assert_ne!(player.try_recv(), Ok(Answer::Yes), "{frames:?}");
        }
        let (ctx, mut app, _player) = start();
        show(&ctx, &mut app, &[Key::End]);
        assert_eq!(show(&ctx, &mut app, &[]), (false, true), "the end is in view, the middle never was");
        show(&ctx, &mut app, &[Key::Home]);
        let mut pages = 0;
        while !show(&ctx, &mut app, &[]).0 {
            assert!(pages < 60 && !show(&ctx, &mut app, &[Key::PageDown]).0, "before it was drawn");
            pages += 1;
        }
        assert!(pages > 2 && show(&ctx, &mut app, &[]) == (true, true));
    }

    /// What the window is told while a phone brings its world and the player says yes.
    #[cfg(unix)]
    fn bring(own: &Own, phone: &Own, at_the_question: impl Fn()) -> Vec<String> {
        bring_as(own, phone, |_| {
            at_the_question();
            Answer::Yes
        })
    }

    #[cfg(unix)]
    fn bring_as(own: &Own, phone: &Own, answers: impl Fn(&Question) -> Answer) -> Vec<String> {
        bring_then(own, phone, answers, |_, _| ())
    }

    /// `then`: what the phone still asks before it hangs up.
    #[cfg(unix)]
    fn bring_then(own: &Own, phone: &Own, answers: impl Fn(&Question) -> Answer, then: impl FnOnce(&World, &mut savesync::nearby::Joined) + Send) -> Vec<String> {
        let (world, theirs) = (own.open().unwrap(), phone.open().unwrap());
        let offer = Offer::open(&[std::net::Ipv4Addr::LOCALHOST.into()], LIFE).unwrap();
        let code = offer.code().to_owned();
        let said = RefCell::new(Vec::new());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut there = savesync::nearby::join(&code, "Phone").unwrap();
                let seen = savesync::plan(&theirs, &mut there).unwrap();
                let mine = matches!(seen, savesync::Plan::Choose { .. }).then_some(savesync::Choice::Mine);
                let _ = savesync::carry_out(&theirs, &mut there, &seen, mine);
                then(&theirs, &mut there);
            });
            let tell = |note| match note {
                Note::Ask(question, answer) => answer.send(answers(&question)).unwrap(),
                Note::Said(lines, _) => *said.borrow_mut() = lines,
                _ => {}
            };
            receive(own, &world, offer, &AtomicBool::new(false), &tell).unwrap();
        });
        said.into_inner()
    }

    /// Two windows: the other one makes its first world while the player says yes in this one.
    #[cfg(unix)]
    #[test]
    fn a_world_does_not_come_in_while_another_window_starts_one() {
        use own_world::tests::{launcher, played};
        let ((here, own), (there, phone)) = (launcher("yes"), played("yes-phone", "Ari"));
        let other = RefCell::new(None);
        let said = bring(&own, &phone, || *other.borrow_mut() = Some(osfr_launcher::bring::starting(&here, false).unwrap()));
        assert!(said[0].contains("right now") && said[1].starts_with("Nothing was changed"), "{said:?}");
        assert!(!own.local.account_store().exists());
        // The other way round, PLAY waits its turn too.
        assert!(own_world::start(&here, false).unwrap_err().contains("right now"));
        other.take();
        assert!(bring(&own, &phone, || ())[0].starts_with("Your "));
        assert!(own.local.account_store().is_file());
        [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
    }

    /// Files under `0` that not even their owner may move or delete. However the test ends, they are free again.
    #[cfg(target_os = "macos")]
    struct Stuck(PathBuf);

    #[cfg(target_os = "macos")]
    impl Stuck {
        /// Staff files of the world here. They move on from the old world last, and `savesync` then takes the move back.
        fn last_step(root: &Path) -> Self {
            let (server, file) = (root.join("server"), root.join("server/state/savestates/1.json"));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "{}").unwrap();
            let stuck = Self(server);
            assert!(std::process::Command::new("chflags").arg("uchg").arg(file).status().unwrap().success());
            stuck
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Stuck {
        fn drop(&mut self) {
            let _ = std::process::Command::new("chflags").args(["-R", "nouchg"]).arg(&self.0).status();
        }
    }

    /// `state-backups` cannot be written to: found out before anything moves, and PLAY still works.
    #[cfg(unix)]
    #[test]
    fn a_world_that_could_not_be_kept_is_not_replaced() {
        use own_world::tests::played;
        use std::{fs, os::unix::fs::PermissionsExt};
        let ((here, own), (there, phone)) = (played("full", "Kim"), played("full-phone", "Ari"));
        let kept = here.join("server/state-backups");
        fs::create_dir_all(&kept).unwrap();
        let writable = |yes| fs::set_permissions(&kept, fs::Permissions::from_mode(if yes { 0o755 } else { 0o555 })).unwrap();
        let has = |name: &str| fs::read_to_string(own.local.account_store()).unwrap().contains(name);

        writable(false);
        let said = bring(&own, &phone, || panic!("asked"));
        assert!(said[0].contains("state-backups") && said[1].starts_with("Nothing was changed"), "{said:?}");
        assert!(has("Kim") && !own.cut_off());
        own.prepare().unwrap();

        // The very last step fails all the same: the old world is back.
        writable(true);
        #[cfg(target_os = "macos")]
        {
            let stuck = RefCell::new(None);
            let said = bring(&own, &phone, || drop(stuck.replace(Some(Stuck::last_step(&here)))));
            assert!(stuck.take().is_some() && has("Kim") && !own.cut_off());
            assert!(said.iter().any(|line| line.starts_with("Nothing was changed")), "{said:?}");
            own.prepare().unwrap();
            assert!(has("Kim") && fs::read_dir(&kept).unwrap().count() == 0);
        }
        assert!(bring(&own, &phone, || ())[0].contains("now has the progress") && has("Ari"));
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// The world here cannot be read. The player hears why, and it is kept all the same.
    #[cfg(unix)]
    #[test]
    fn a_world_that_cannot_be_read_says_why_before_it_is_given_up() {
        use own_world::tests::played;
        use std::fs;
        let ((here, own), (there, phone)) = (played("broken", "Kim"), played("broken-phone", "Ari"));
        fs::write(own.local.account_store(), "{").unwrap();
        for answer in [Answer::No, Answer::Yes] {
            let said = bring_as(&own, &phone, |question| {
                assert!(question.here && question.unreadable && question.lines[2].contains("cannot be read: "), "{:?}", question.lines);
                assert!(!question.lines.iter().any(|line| line.contains("without a player")));
                answer
            });
            let came = fs::read_to_string(own.local.account_store()).unwrap().contains("Ari");
            assert_eq!((came, said[0].contains("now has the progress")), (answer == Answer::Yes, answer == Answer::Yes), "{said:?}");
        }
        assert_eq!(fs::read_dir(here.join("server/state-backups")).unwrap().count(), 1);
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// The old world does not move and the new one cannot be deleted whole: what is left of it is no earlier world.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_half_deleted_world_is_not_kept() {
        use own_world::tests::played;
        use std::fs;
        let ((here, own), (there, phone)) = (played("half", "Kim"), played("half-phone", "Ari"));
        fs::create_dir_all(there.join("server/state/characters")).unwrap();
        fs::write(there.join("server/state/characters/1.json"), "{}").unwrap();
        let server = here.join("server");
        let (tool, real) = (server.join("bin/osfr-account"), server.join("bin/real"));
        fs::rename(&tool, &real).unwrap();
        // While the server looks at it, something takes hold of the old world and of one file of the new one.
        let hold = format!("chflags uchg '{0}/state' '{0}/state.incoming/identity.accounts.json'", server.display());
        fs::write(&tool, format!("#!/bin/sh\ncase \"$*\" in *incoming*) {hold};; esac\nexec '{}' \"$@\"\n", real.display())).unwrap();
        osfr_launcher::platform::make_runnable(&tool).unwrap();
        let stuck = Stuck(server.clone());
        let said = bring(&own, &phone, || ());
        drop(stuck);
        fs::rename(&real, &tool).unwrap();
        assert!(said.iter().any(|line| line.starts_with("Nothing was changed")) && !said[0].contains(EARLIER), "{said:?}");
        own.prepare().unwrap();
        assert!(own.open().unwrap().backups().unwrap().is_empty());
        assert!(fs::read_to_string(own.local.account_store()).unwrap().contains("Kim"));
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// A world begun on the phone: its player becomes admin here only by choosing it.
    #[cfg(unix)]
    #[test]
    fn a_player_is_made_admin_of_their_own_world_only_when_they_say_so() {
        use own_world::tests::{asked, launcher, played};
        for (answer, role) in [(Answer::Yes, false), (Answer::Admin, true)] {
            let ((here, own), (there, phone)) = (launcher("admin"), played("admin-phone", "Ari"));
            let said = bring_as(&own, &phone, |question| {
                assert!(question.admin);
                answer
            });
            assert_eq!((asked(&here).contains("set-role"), said.iter().any(|line| line == "You are admin in it.")), (role, role), "{said:?}");
            own.prepare().unwrap();
            assert_eq!(asked(&here).matches("set-role").count(), usize::from(role));
            [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
        }
    }

    #[test]
    fn admin_is_offered_only_in_a_world_of_ones_own() {
        let one = |you, before: Option<&str>, after: Option<&str>| Access {
            you, characters: Vec::new(), before: before.map(Into::into), after: after.map(Into::into), keys: false, sanctions: false,
        };
        let me = || one(true, Some("admin"), Some("player"));
        assert!(offers_admin(&[me()], 0));
        assert!(offers_admin(&[me(), one(false, Some("player"), None)], 1)); // the friend is only in the world here
        assert!(!offers_admin(&[me()], 1)); // in both
        assert!(!offers_admin(&[me(), one(false, None, Some("player"))], 0));
        assert!(!offers_admin(&[one(true, Some("player"), Some("player"))], 0) && !offers_admin(&[], 0));
    }

    /// A phone with a wrong code tries for 20 seconds.
    #[cfg(unix)]
    #[test]
    fn many_refused_tries_are_said_once() {
        let (here, own) = own_world::tests::launcher("refused");
        let world = own.open().unwrap();
        let offer = Offer::open(&[std::net::Ipv4Addr::LOCALHOST.into()], LIFE).unwrap();
        let place = offer.code().split('/').nth(1).unwrap().to_owned();
        let (stop, said) = (AtomicBool::new(false), RefCell::new((0, Vec::new())));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                (0..20).for_each(|_| drop(std::net::TcpStream::connect(&place)));
                std::thread::sleep(Duration::from_millis(500));
                stop.store(true, Ordering::Relaxed);
            });
            let tell = |note| match note {
                Note::Refused => said.borrow_mut().0 += 1,
                Note::Said(lines, _) => said.borrow_mut().1 = lines,
                _ => {}
            };
            receive(&own, &world, offer, &stop, &tell).unwrap();
        });
        let (times, lines) = said.into_inner();
        assert!(times == 1 && lines[0].starts_with("Stopped."), "{times} {lines:?}");
        std::fs::remove_dir_all(here).unwrap();
    }

    /// Both were played and the phone keeps its own: it fetches the world here first, as a copy. If its own
    /// cannot come in then, "your world is on the phone" would be wrong.
    #[cfg(unix)]
    #[test]
    fn a_fetched_world_is_no_moved_world() {
        use own_world::tests::played;
        let ((here, own), (there, phone)) = (played("fetched", "Kim"), played("fetched-phone", "Ari"));
        let said = bring(&own, &phone, || std::fs::write(here.join("server/bin/osfr-account"), "#!/bin/sh\nexit 1\n").unwrap());
        assert!(said[0].contains("could not be used") && said[1].starts_with("Nothing was changed"), "{said:?}");
        [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
    }

    /// The first step of the last three works, but not its flush: the world here has not moved.
    #[cfg(unix)]
    #[test]
    fn a_world_that_waits_beside_the_old_one_is_kept_and_not_called_here() {
        use own_world::tests::played;
        use std::{fs, os::unix::fs::PermissionsExt};
        let ((here, own), (there, phone)) = (played("waits", "Kim"), played("waits-phone", "Ari"));
        let server = here.join("server");
        fs::create_dir_all(server.join("state/characters")).unwrap();
        fs::write(server.join("state/characters/1.json"), "{}").unwrap(); // it was played
        let readable = |yes| fs::set_permissions(&server, fs::Permissions::from_mode(if yes { 0o755 } else { 0o333 })).unwrap();
        let has = |name: &str| fs::read_to_string(own.local.account_store()).unwrap().contains(name);
        let said = bring(&own, &phone, || readable(false));
        readable(true);
        assert!(has("Kim") && said[0].contains("could not be put in place") && said[0].contains(EARLIER), "{said:?}");
        own.prepare().unwrap();
        assert!(has("Kim"));
        let world = own.open().unwrap();
        world.restore(&world.backups().unwrap()[0].name).unwrap();
        assert!(has("Ari"));
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// The move fails at its end, and the world is here all the same before the phone hangs up.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_move_that_was_finished_late_is_told_as_done() {
        use own_world::tests::played;
        let ((here, own), (there, phone)) = (played("late", "Kim"), played("late-phone", "Ari"));
        let stuck = RefCell::new(None);
        let ask = |_: &Question| {
            stuck.replace(Some(Stuck::last_step(&here)));
            Answer::Yes
        };
        let (free, has) = (Stuck(here.join("server")), |name: &str| std::fs::read_to_string(own.local.account_store()).unwrap().contains(name));
        let said = bring_then(&own, &phone, ask, |theirs, _| {
            assert!(has("Kim"));
            drop(free);
            own.open().unwrap().import(&theirs.snapshot().unwrap().unwrap(), savesync::Replace::Chosen).unwrap();
        });
        assert!(has("Ari") && !own.cut_off());
        assert!(said[0].contains("now has the progress") && said[1].contains("is kept"), "{said:?}");
        [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn going_back_that_was_refused_is_not_told_as_done() {
        use own_world::tests::played;
        use std::fs;
        let ((here, own), (there, phone)) = (played("back", "Kim"), played("back-phone", "Ari"));
        bring(&own, &phone, || ());
        let (world, store) = (own.open().unwrap(), own.local.account_store());
        let name = world.backups().unwrap()[0].name.clone();
        let played_on = fs::read_to_string(&store).unwrap().replace("Vale", "Dale");
        fs::write(&store, &played_on).unwrap();
        let tool = here.join("server/bin/osfr-account");
        let works = fs::read(&tool).unwrap();
        fs::write(&tool, "#!/bin/sh\nexit 1\n").unwrap();
        assert!(go_back(&own, &world, &name).is_err());
        assert_eq!(fs::read_to_string(&store).unwrap(), played_on);
        fs::write(&tool, works).unwrap();
        go_back(&own, &world, &name).unwrap();
        assert!(fs::read_to_string(&store).unwrap().contains("Kim"));
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// The launcher ends right after the world came in. What the player chose is done at the next start, and
    /// only that, and only in that world.
    #[cfg(unix)]
    #[test]
    fn a_choice_to_be_admin_outlives_the_launcher() {
        use own_world::tests::{asked, launcher, played};
        for (answer, times) in [(Answer::Yes, 0), (Answer::Admin, 1)] {
            let ((here, own), (there, phone)) = (launcher("choice"), played("choice-phone", "Ari"));
            let (world, theirs) = (own.open().unwrap(), phone.open().unwrap());
            let offer = Offer::open(&[std::net::Ipv4Addr::LOCALHOST.into()], LIFE).unwrap();
            let code = offer.code().to_owned();
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| std::thread::scope(|scope| {
                scope.spawn(|| {
                    let mut there = savesync::nearby::join(&code, "Phone").unwrap();
                    let seen = savesync::plan(&theirs, &mut there).unwrap();
                    let _ = savesync::carry_out(&theirs, &mut there, &seen, None);
                });
                receive(&own, &world, offer, &AtomicBool::new(false), &|note| match note {
                    Note::Ask(_, player) => player.send(answer).unwrap(),
                    Note::Changed => panic!("the launcher ends here"),
                    _ => {}
                })
            })));
            assert!(ended.is_err() && own.local.account_store().is_file());
            drop(world);
            own.prepare().unwrap();
            own.prepare().unwrap();
            assert_eq!(asked(&here).matches("set-role").count(), times, "{answer:?}");
            [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
        }
        // Refused: nobody is made anything in the world that stays.
        let ((here, own), (there, phone)) = (launcher("choice-no"), played("choice-no-phone", "Ari"));
        let tool = here.join("server/bin/osfr-account");
        let works = std::fs::read(&tool).unwrap();
        let said = bring_as(&own, &phone, |_| {
            std::fs::write(&tool, "#!/bin/sh\nexit 1\n").unwrap();
            Answer::Admin
        });
        assert!(said[1].starts_with("Nothing was changed"), "{said:?}");
        std::fs::write(&tool, works).unwrap();
        own.prepare().unwrap();
        assert_eq!(asked(&here).matches("set-role").count(), 1); // of the new world, as always
        [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
    }

    /// The first try is refused, and the phone sends its world again before it hangs up.
    #[cfg(unix)]
    #[test]
    fn a_world_that_is_sent_again_is_not_another_windows_doing() {
        use own_world::tests::{launcher, played};
        let ((here, own), (there, phone)) = (launcher("again"), played("again-phone", "Ari"));
        let tool = here.join("server/bin/osfr-account");
        let works = std::fs::read(&tool).unwrap();
        let first = std::cell::Cell::new(true);
        let ask = |_: &Question| {
            if first.take() {
                std::fs::write(&tool, "#!/bin/sh\nexit 1\n").unwrap();
            }
            Answer::Yes
        };
        let said = bring_then(&own, &phone, ask, |theirs, there| {
            std::fs::write(&tool, &works).unwrap();
            let seen = savesync::plan(theirs, there).unwrap();
            let _ = savesync::carry_out(theirs, there, &seen, None);
        });
        assert!(said[0].contains("now has the progress") && own.local.account_store().is_file(), "{said:?}");
        [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
    }

    /// An earlier world has a friend in it, or the player is no admin there.
    #[cfg(unix)]
    #[test]
    fn going_back_asks_who_may_do_what_if_that_changes() {
        use own_world::tests::{asked, played};
        use std::fs;
        let ((here, own), (there, phone)) = (played("ask", "Kim"), played("ask-phone", "Ari"));
        let store = own.local.account_store();
        let change = |what: &str, id: &str, to: serde_json::Value| {
            let mut all: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
            all["store"][what][id] = to;
            fs::write(&store, all.to_string()).unwrap();
        };
        let has = |name: &str| fs::read_to_string(&store).unwrap().contains(name);
        change("characters", "2", serde_json::json!({"identity": {"first_name": "Bo", "last_name": "Vale"}}));
        change("accounts", "8", serde_json::json!({"login_name_hash": vec![8; 32], "character_guids": [2]}));
        bring(&own, &phone, || ());
        let world = own.open().unwrap();
        let earlier = |first: &str| {
            let all = world.backups().unwrap();
            let is = |one: &&Backup| one.header.as_ref().is_some_and(|header| sheets(&world.characters(header)).contains(first));
            all.iter().find(is).unwrap().name.clone()
        };
        let back = |to: &str, answer: Option<Answer>, meanwhile: &dyn Fn()| {
            let question = RefCell::new(None);
            let said = restore(&own, &world, &earlier(to), &AtomicBool::new(false), &|note| {
                if let Note::Ask(asked, player) = note {
                    meanwhile();
                    answer.into_iter().for_each(|answer| player.send(answer).unwrap());
                    question.replace(Some(asked));
                }
            });
            (said.unwrap(), question.into_inner())
        };

        // No, and a window that was closed.
        for answer in [Some(Answer::No), None] {
            let (said, question) = back("Kim", answer, &|| ());
            let question = question.unwrap();
            assert!(question.access[0] == "New player who can join: Bo Vale (player)." && question.access[1].contains("keep yours"));
            assert!(question.lines[0].contains("Kim") && question.lines[1].contains("Ari") && question.here && !question.admin);
            assert!(said.starts_with("Nothing was changed") && has("Ari"), "{said}");
        }
        // The player agreed to something else than what would happen now.
        let (said, _) = back("Kim", Some(Answer::Yes), &|| change("roles", "7", "admin".into()));
        assert!(said.contains("has changed") && has("Ari"), "{said}");
        let (said, _) = back("Kim", Some(Answer::Yes), &|| ());
        assert!(said.starts_with("You are back") && has("Kim"), "{said}");

        // Ari is admin in the world that was here last. The one of the phone, without it, waits on the phone still.
        let (_, question) = back("Ari", Some(Answer::Yes), &|| ());
        assert!(question.unwrap().access.iter().any(|line| line == "You would be admin, not player.") && has("Ari"));
        // Alone in both and no admin in the earlier one: offered, and done only if chosen.
        change("roles", "7", serde_json::Value::Null);
        change("characters", "1", serde_json::json!({"identity": {"first_name": "Lou", "last_name": "Vale"}}));
        world.import(&phone.open().unwrap().snapshot().unwrap().unwrap(), savesync::Replace::Chosen).unwrap();
        change("roles", "7", "admin".into());
        let before = asked(&here).matches("set-role").count();
        let (said, question) = back("Lou", Some(Answer::Admin), &|| ());
        assert!(question.unwrap().admin && said.contains("You are admin in it.") && has("Lou"), "{said}");
        assert_eq!(asked(&here).matches("set-role").count(), before + 1);
        // Nobody can do more or less: no question. (The stand-in for `osfr-account` changes no role.)
        world.import(&phone.open().unwrap().snapshot().unwrap().unwrap(), savesync::Replace::Chosen).unwrap();
        let (said, question) = back("Lou", None, &|| ());
        assert!(question.is_none() && said.starts_with("You are back"), "{said}");
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// One of two characters has a save here and none in the world that would come.
    #[cfg(unix)]
    #[test]
    fn a_lost_save_is_asked_about_by_name() {
        use own_world::tests::{launcher, played};
        use std::fs;
        let ((here, own), (there, phone)) = (played("lost", "Kim"), launcher("lost-phone"));
        let store = own.local.account_store();
        let mut all: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
        all["store"]["accounts"]["7"]["character_guids"] = serde_json::json!([1, 2]);
        all["store"]["characters"]["2"] = serde_json::json!({"identity": {"first_name": "Bo", "last_name": "Vale"}});
        fs::write(&store, all.to_string()).unwrap();
        let save = |root: &Path, who: u8| root.join(format!("server/state/characters/{who}.json"));
        fs::create_dir_all(here.join("server/state/characters")).unwrap();
        [1, 2].into_iter().for_each(|who| fs::write(save(&here, who), "{}").unwrap());
        let world = own.open().unwrap();
        phone.open().unwrap().import(&world.snapshot().unwrap().unwrap(), savesync::Replace::IfNewer).unwrap();
        fs::write(save(&there, 1), "{ }").unwrap();
        fs::remove_file(save(&there, 2)).unwrap();
        const LOST: &str = "Bo Vale has no save in it and would start anew.";
        for answer in [Answer::No, Answer::Yes] {
            let said = bring_as(&own, &phone, |question| {
                assert_eq!(question.access, [LOST]);
                answer
            });
            assert_eq!((save(&here, 2).exists(), said[0].starts_with("Nothing was changed")), (answer == Answer::No, answer == Answer::No), "{said:?}");
        }
        // The same for an earlier world.
        let name = world.backups().unwrap()[0].name.clone();
        let earlier = here.join("server/state-backups").join(&name);
        fs::remove_file(earlier.join("characters/2.json")).unwrap();
        let came = fs::read(save(&here, 1)).unwrap();
        for from_elsewhere in [false, true] {
            if from_elsewhere {
                // It does not know that Bo had a save. The world that is here now does.
                fs::remove_file(earlier.join("savesync.json")).unwrap();
                fs::write(save(&here, 2), "{}").unwrap();
                assert!(world.backups().unwrap()[0].without.is_empty());
            }
            let asked = std::cell::Cell::new(false);
            let said = restore(&own, &world, &name, &AtomicBool::new(false), &|note| {
                if let Note::Ask(question, player) = note {
                    asked.set(question.access[0] == LOST);
                    player.send(Answer::No).unwrap();
                }
            });
            assert!(asked.get() && said.unwrap().starts_with("Nothing was changed") && fs::read(save(&here, 1)).unwrap() == came, "{from_elsewhere}");
        }
        [here, there].into_iter().for_each(|root| fs::remove_dir_all(root).unwrap());
    }

    /// The launcher was ended while it tried whether earlier worlds can be kept.
    #[cfg(unix)]
    #[test]
    fn what_a_try_left_is_no_earlier_world() {
        let (here, own) = own_world::tests::played("try", "Kim");
        let left = here.join("server/state-backups/.try");
        std::fs::create_dir_all(&left).unwrap();
        let world = own.open().unwrap();
        assert!(!left.exists());
        std::fs::create_dir_all(&left).unwrap();
        list(&own, &world, String::new(), &|note| assert!(matches!(note, Note::Earlier(kept, _) if kept.is_empty()))).unwrap();
        std::fs::remove_dir_all(here).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_world_that_came_in_is_no_failure_because_of_a_marker() {
        let ((here, own), (there, phone)) = (own_world::tests::launcher("marker"), own_world::tests::played("marker-phone", "Ari"));
        std::fs::create_dir(here.join("realm/enrolled")).unwrap(); // the write of it fails
        let said = bring(&own, &phone, || ());
        assert!(said[0].starts_with("Your ") && said[0].contains("now has the progress"), "{said:?}");
        std::fs::remove_dir(here.join("realm/enrolled")).unwrap();
        own.prepare().unwrap();
        assert_eq!(std::fs::read_to_string(here.join("realm/enrolled")).unwrap(), "7");
        [here, there].into_iter().for_each(|root| std::fs::remove_dir_all(root).unwrap());
    }

    /// The window is closed, or the launcher ends, while the phone waits for an answer.
    #[test]
    fn a_closed_window_answers_no() {
        let (answer, player) = mpsc::channel();
        let (_, notes) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn(move || assert!(player.recv().is_err()));
        let mut moving = Moving { job: Some(Job { stop: stop.clone(), notes, worker }), screen: Some(Screen::Question(Question::default(), answer)), after_server: None };
        assert!(moving.busy() && moving.open());
        moving.end();
        assert!(stop.load(Ordering::Relaxed) && !moving.busy() && !moving.open());
    }
}
