//! The Mods page, and the question before a server's look pack is used (docs/Modding.md).
use super::*;
use osfr_launcher::mods::{self, Found, Offer, Pack};
use redesign::{PANEL_PAD, notes_text, panel_title, themed_scroll};
use std::collections::BTreeSet;

const GUIDE: &str = "https://github.com/Thomasc33/free-realms-revival/blob/main/docs/Modding.md";
/// The first server release that takes `--mod`.
const WORLD_MODS_SINCE: (u32, u32, u32) = (0, 5, 0);
const KEPT_ANSWERS: usize = 500;

type Answer = Result<Offer, String>;

#[derive(Default)]
pub(crate) struct Modding {
    pub page: bool,
    found: Vec<Found>,
    /// What the last start had to say, from its own thread.
    notes: Arc<Mutex<Vec<String>>>,
    /// Hashes of look packs the player said yes or no to. Saved in launcher.json.
    pub yes: BTreeSet<String>,
    pub no: BTreeSet<String>,
    /// The broker being asked, and its answer when it comes.
    asking: Option<(String, mpsc::Receiver<Answer>)>,
    /// On screen: the server's packs, waiting for yes or no.
    pub offer: Option<(String, Offer)>,
    /// Words of a picture's name, and the search for it.
    search: String,
    taking: Option<mpsc::Receiver<Result<usize, String>>>,
    /// Settled: PLAY goes on with these.
    ready: Option<(String, Offer)>,
}

/// What one start needs, moved to its thread.
pub(crate) struct Start {
    folders: Vec<PathBuf>,
    offer: Offer,
    store: PathBuf,
    /// Mods that take no part this time, and why.
    left_out: Vec<String>,
    notes: Arc<Mutex<Vec<String>>>,
}

impl Start {
    /// Put the looks into the client. The player's own mods go over a server's. Trouble with a mod
    /// never stops the game: it is left out and named on the Mods page.
    pub fn dress(&self, client: &Path, turn: &mods::Turn) {
        let (mut folders, mut notes) = (Vec::new(), self.left_out.clone());
        for pack in &self.offer.packs {
            match pack.fetch(&self.store, &AtomicBool::new(false)) {
                Ok(folder) => folders.push(folder),
                Err(error) => notes.push(error),
            }
        }
        folders.extend(self.folders.iter().cloned());
        match mods::dress(client, turn, &folders, self.offer.things.clone()) {
            Ok(done) => notes.extend(done.notes),
            Err(error) => notes.push(error),
        }
        for note in &notes {
            log::warn!("mods: {note}");
        }
        if let Ok(mut shown) = self.notes.lock() {
            *shown = notes;
        }
    }

    /// The own server could not start with these: their looks go out of the client again.
    pub fn leave_out(&mut self, client: &Path, faulty: &[(PathBuf, String)]) {
        self.folders.retain(|folder| faulty.iter().all(|(other, _)| other != folder));
        self.left_out.extend(faulty.iter().map(|(folder, error)| {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            format!("{name} was left out, because your world does not start with it. What your world has of it waits. {error}")
        }));
        match mods::Turn::take(client) {
            Ok(turn) => self.dress(client, &turn),
            Err(error) => log::warn!("mods: {error}"),
        }
    }
}

impl Modding {
    fn refresh(&mut self, root: Option<&Path>) {
        self.found = root.map_or_else(Vec::new, |root| mods::list(&root.join("mods")));
    }

    /// What is agreed for `broker`, once. `None`: it is being asked, and PLAY goes on by itself.
    pub fn agreed(&mut self, broker: &str, ask: impl FnOnce(String, mpsc::Sender<Answer>)) -> Option<Offer> {
        if let Some((_, offer)) = self.ready.take().filter(|(for_broker, _)| for_broker == broker) {
            return Some(offer);
        }
        if self.asking.is_none() {
            let (sender, receiver) = mpsc::channel();
            self.asking = Some((broker.to_owned(), receiver));
            ask(broker.to_owned(), sender);
        }
        None
    }

    pub fn busy(&self) -> bool {
        self.asking.is_some()
    }

    /// Whether PLAY can go on now.
    fn hear(&mut self) -> bool {
        let Some((broker, receiver)) = &self.asking else {
            return false;
        };
        let offer = match receiver.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            // A server that says nothing about mods is a server without mods.
            answer => answer.ok().and_then(Result::ok).unwrap_or_default(),
        };
        let broker = broker.clone();
        self.asking = None;
        self.settle(broker, offer)
    }

    fn settle(&mut self, broker: String, mut offer: Offer) -> bool {
        if offer.packs.iter().any(|pack| !self.yes.contains(&pack.sha256) && !self.no.contains(&pack.sha256)) {
            self.offer = Some((broker, offer));
            return false;
        }
        offer.packs.retain(|pack| self.yes.contains(&pack.sha256));
        self.ready = Some((broker, offer));
        true
    }

    fn answer(&mut self, yes: bool) -> bool {
        let Some((broker, offer)) = self.offer.take() else {
            return false;
        };
        for pack in &offer.packs {
            let (to, from) = if yes { (&mut self.yes, &mut self.no) } else { (&mut self.no, &mut self.yes) };
            from.remove(&pack.sha256);
            to.insert(pack.sha256.clone());
        }
        self.settle(broker, offer)
    }

    pub fn saved(&self) -> serde_json::Value {
        serde_json::json!({ "yes": self.yes, "no": self.no })
    }

    pub fn load(&mut self, saved: &serde_json::Value) {
        let read = |key: &str| -> BTreeSet<String> {
            let rows = saved[key].as_array().into_iter().flatten().filter_map(|v| v.as_str());
            let hash = |v: &&str| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit());
            rows.filter(hash).take(KEPT_ANSWERS).map(str::to_owned).collect()
        };
        (self.yes, self.no) = (read("yes"), read("no"));
    }
}

pub(crate) fn size(bytes: u64) -> String {
    if bytes < 1024 * 1024 { format!("{} KB", bytes.div_ceil(1024)) } else { format!("{} MB", bytes.div_ceil(1024 * 1024)) }
}

fn open_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    osfr_launcher::platform::open_folder(folder)
}

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or(url)
}

/// A mod's switch and its name. On and off differ in word, colour and the name's brightness.
fn on_off(ui: &mut egui::Ui, name: &str, on: bool) -> bool {
    let (word, fill, edge, text) = if on {
        ("ON", Color32::from_rgb(38, 140, 62), Color32::WHITE, Color32::WHITE)
    } else {
        ("OFF", Color32::from_rgb(38, 34, 66), Color32::from_rgb(140, 134, 180), Color32::from_rgb(176, 170, 212))
    };
    ui.horizontal(|ui| {
        let word = RichText::new(word).size(15.0).strong().color(text);
        let switch = ui.add(egui::Button::new(word).fill(fill).stroke(egui::Stroke::new(1.5_f32, edge)).min_size(Vec2::new(56.0, 28.0)));
        switch.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), on, name));
        theme::focus_outline(ui, &switch);
        let title = ui.add(egui::Label::new(RichText::new(name).size(18.0).strong().color(text)).sense(egui::Sense::click()));
        switch.clicked() || title.clicked()
    })
    .inner
}

impl Launcher {
    pub(crate) fn mods_start(&self, offer: Offer) -> Start {
        let root = self.launcher_dir.clone().unwrap_or_default();
        Start {
            folders: mods::look_folders(&root.join("mods")),
            offer,
            store: root.join("server-mods"),
            left_out: mods::left_out(&root.join("mods")),
            notes: self.modding.notes.clone(),
        }
    }

    /// The world mods for this PC's own server; none for a server too old to know them.
    pub(crate) fn world_mods(&self, root: &Path) -> Vec<PathBuf> {
        if !osfr_launcher::local::server_release_at_least(root, WORLD_MODS_SINCE) {
            return Vec::new();
        }
        let since = |release| osfr_launcher::local::server_release_at_least(root, release);
        let format = match () {
            () if since(osfr_launcher::local::FORMAT_3_SINCE) => mods::FORMAT,
            () if since(osfr_launcher::local::NEW_THINGS_SINCE) => 2,
            () => 1,
        };
        mods::world_folders(&root.join("mods"), format)
    }

    pub(crate) fn poll_mods(&mut self, ctx: &egui::Context) {
        self.poll_packs(ctx);
        if self.modding.busy() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        // Another realm was picked while the server was asked: the answer was not for that one.
        let selected = &self.servers[self.selected].address;
        self.waits_unprotected.take_if(|realm| realm != selected);
        if self.modding.hear() {
            self.play_on();
        } else if self.modding.offer.is_some() {
            self.message = "This server has its own look. Choose whether to use it.".into();
        }
    }

    pub(crate) fn open_mods(&mut self) {
        self.modding.refresh(self.launcher_dir.as_deref());
    }

    fn add_dropped(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        let Some(root) = self.launcher_dir.clone().filter(|_| !dropped.is_empty()) else {
            return;
        };
        for file in dropped.into_iter().filter_map(|file| file.path) {
            self.message = match mods::add_zip(&file, &root.join("mods")) {
                Ok(added) => format!("{} is added. It works from the next time you press Play.", added.name),
                Err(error) => format!("That mod was not added: {error}"),
            };
        }
        self.open_mods();
    }

    pub(crate) fn mods_screen(&mut self, ui: &mut egui::Ui) {
        self.add_dropped(ui.ctx());
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        ui.painter().add(theme::panel_shape(&self.art, rect));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(PANEL_PAD)), |ui| {
            panel_title(ui, "Mods");
            ui.label(RichText::new("Mods change how the game looks and sounds, or how your own world works. Drop a mod's .zip on this window to add it.").color(Color32::WHITE));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let standard = theme::ButtonSkin::Standard;
                let size = Vec2::new(200.0, 42.0);
                if theme::button(ui, &self.art, "Open mods folder", size, self.launcher_dir.is_some(), standard).clicked()
                    && let Some(folder) = self.launcher_dir.as_ref().map(|root| root.join("mods"))
                {
                    if open_folder(&folder).is_err() {
                        self.message = format!("Your mods are in {}", folder.display());
                    }
                }
                if theme::button(ui, &self.art, "Refresh", Vec2::new(120.0, 42.0), true, standard).clicked() {
                    self.open_mods();
                }
                if theme::button(ui, &self.art, "How to make one", size, true, standard).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(GUIDE));
                }
            });
            ui.add_space(8.0);
            themed_scroll(ui);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.mods_rows(ui));
        });
    }

    fn mods_rows(&mut self, ui: &mut egui::Ui) {
        let soft = Color32::from_rgb(214, 210, 250);
        let warn = Color32::from_rgb(255, 236, 160);
        if self.modding.found.is_empty() {
            ui.label(RichText::new("You have no mods yet.").color(Color32::WHITE));
        }
        let mut turned = None;
        for (at, found) in self.modding.found.iter().enumerate() {
            let name = found.manifest.as_ref().map_or(found.title.as_str(), |m| m.name.as_str());
            if ui.add_enabled_ui(self.child.is_none(), |ui| on_off(ui, name, found.on)).inner {
                turned = Some((at, !found.on));
            }
            ui.indent(("mod", at), |ui| {
                if let Some(manifest) = &found.manifest {
                    let mut about = format!("Version {}", manifest.version);
                    if !manifest.author.is_empty() {
                        about += &format!(" by {}", manifest.author);
                    }
                    if found.looks > 0 {
                        about += &format!(" - {} pictures and sounds", found.looks);
                    }
                    if found.text > 0 {
                        about += &format!(" - {} new texts", found.text);
                    }
                    if found.things > 0 {
                        about += &format!(" - {} new models, icons and clothes", found.things);
                    }
                    if found.world {
                        about += " - changes your own world, also when you host it";
                    }
                    ui.label(RichText::new(about).size(14.0).color(soft));
                    ui.label(RichText::new(&manifest.description).size(14.0).color(Color32::WHITE));
                }
                if let Some(problem) = &found.problem {
                    ui.label(RichText::new(problem).size(14.0).color(warn));
                }
                if let Some((winner, all)) = &found.beaten {
                    let what = if *all { "the same things, so you see that one" } else { "some of the same things, and wins there" };
                    ui.label(RichText::new(format!("{winner} changes {what}. Turn it off to see this one.")).size(14.0).color(warn));
                }
            });
            ui.add_space(8.0);
        }
        if let Some((at, on)) = turned {
            if let Err(error) = mods::turn(&self.modding.found[at], on) {
                self.message = error;
            }
            self.open_mods();
        }
        let notes = self.modding.notes.lock().map(|notes| notes.clone()).unwrap_or_default();
        if !notes.is_empty() {
            ui.label(RichText::new("When you last pressed Play").strong().color(Color32::WHITE));
            for note in notes {
                ui.label(RichText::new(note).size(14.0).color(warn));
            }
            ui.add_space(8.0);
        }
        let found = std::mem::take(&mut self.modding.found);
        self.packs_rows(ui, &found);
        self.modding.found = found;
        self.pictures_row(ui);
        let answers = self.modding.yes.len() + self.modding.no.len();
        if answers > 0 {
            ui.label(RichText::new(format!("You said yes to {} and no to {} mods from servers.", self.modding.yes.len(), self.modding.no.len())).color(Color32::WHITE));
            if ui.button("Forget my answers and ask me again").clicked() {
                self.modding.yes.clear();
                self.modding.no.clear();
            }
        }
    }

    /// The game's own pictures as .png files, to draw over.
    fn pictures_row(&mut self, ui: &mut egui::Ui) {
        let Some(to) = self.launcher_dir.as_ref().map(|root| root.join("game-pictures")) else {
            return;
        };
        ui.add_space(6.0);
        ui.label(RichText::new("Making a mod? Copy pictures out of your game to draw over. Type a part of the name, such as sg_grass.").color(Color32::WHITE));
        ui.horizontal(|ui| {
            theme::text_field(ui, &self.art, &mut self.modding.search, "Part of a picture's name", Vec2::new(300.0, 40.0), 60);
            let ready = self.modding.taking.is_none() && !self.modding.search.trim().is_empty() && !self.needs_client();
            if theme::button(ui, &self.art, "Copy", Vec2::new(110.0, 40.0), ready, theme::ButtonSkin::Standard).clicked() {
                let (sender, receiver) = mpsc::channel();
                let (client, search) = (PathBuf::from(&self.client), self.modding.search.clone());
                self.modding.taking = Some(receiver);
                self.message = "Looking for pictures...".into();
                let (ctx, to) = (ui.ctx().clone(), to.clone());
                std::thread::spawn(move || {
                    let _ = sender.send(mods::take_out(&client, &search, &to));
                    ctx.request_repaint();
                });
            }
        });
        if let Some(taken) = take_reply(&mut self.modding.taking) {
            self.message = match taken {
                Ok(0) => "The game has no picture with that in its name.".into(),
                Ok(count) => {
                    let more = if count == mods::MOST_PICTURES { " There are more; type more of the name." } else { "" };
                    let _ = open_folder(&to);
                    format!("{count} pictures are in {}.{more}", to.display())
                }
                Err(error) => error,
            };
        }
        ui.add_space(8.0);
    }

    /// Before a server's look pack is downloaded. Escape stays on the launcher.
    pub(crate) fn offer_window(&mut self, ctx: &egui::Context) {
        let Some((_, offer)) = self.modding.offer.clone() else {
            return;
        };
        let mut body = String::from(
            "This server has its own pictures, sounds, models or clothes. A pack never holds programs, and the launcher checks every file. The people who made this launcher have not looked at them, so they may show things you do not like.\n\
             - They are used only when you play on a server that offers them.\n\
             - The download comes from the website named below, which then sees your internet address.\n\
             - You can play without them. You then see the game's own things in their place, and new places of this server may stay closed.\n",
        );
        for pack in &offer.packs {
            let by = if pack.author.is_empty() { String::new() } else { format!(" by {}", pack.author) };
            body += &format!("### {} {}{by}\n{}\n- {} from {}\n", pack.name, pack.version, pack.description, size(pack.size), host(&pack.url));
        }
        let mut choice = None;
        let screen = ctx.content_rect().size() - Vec2::splat(40.0);
        egui::Modal::new(egui::Id::new("rd-server-mods"))
            .backdrop_color(Color32::from_black_alpha(190))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let (panel, _) = ui.allocate_exact_size(screen.min(Vec2::new(680.0, 460.0)), egui::Sense::hover());
                ui.painter().add(theme::panel_shape(&self.art, panel));
                ui.scope_builder(egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD)), |ui| {
                    panel_title(ui, "Use this server's look?");
                    ui.add_space(6.0);
                    let height = (ui.available_height() - 66.0).max(60.0);
                    ui.scope(|ui| {
                        themed_scroll(ui);
                        egui::ScrollArea::vertical()
                            .max_height(height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| notes_text(ui, &body));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 432.0) / 2.0).max(0.0));
                        for (yes, label) in [(false, "Play without"), (true, "Download and use")] {
                            let size = Vec2::new(210.0, 50.0);
                            if theme::button(ui, &self.art, label, size, true, theme::ButtonSkin::Standard).clicked() {
                                choice = Some(yes);
                            }
                        }
                    });
                });
            });
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.modding.offer = None;
            self.waits_unprotected = None;
            self.message = "The game was not started.".into();
        } else if choice.is_some_and(|yes| self.modding.answer(yes)) {
            self.play_on();
        }
    }

    /// For `--screenshot`.
    pub(crate) fn preview_mods(&mut self, offer: bool) {
        let pack = |id: &str, name: &str, about: &str| {
            serde_json::from_value::<Pack>(serde_json::json!({
                "id": id, "name": name, "version": "1.2", "author": "Rowan", "description": about,
                "sha256": "ab".repeat(32), "size": 3_400_000, "url": "https://example.com/looks.zip",
            }))
            .ok()
        };
        if offer {
            let packs = [pack("winter", "Winter Sanctuary", "Snow on the plaza and a winter sky.")];
            self.modding.offer = Some((String::new(), Offer { packs: packs.into_iter().flatten().collect(), ..Offer::default() }));
        } else {
            self.modding.page = true;
            self.open_mods();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(hash: char) -> Pack {
        serde_json::from_value(serde_json::json!({
            "id": "sky", "name": "Sky", "version": "1", "size": 5, "url": "https://example.com/a.zip",
            "sha256": hash.to_string().repeat(64),
        }))
        .unwrap()
    }

    fn ask(modding: &mut Modding, broker: &str, packs: Result<Vec<Pack>, String>) -> bool {
        let answer = packs.map(|packs| Offer { packs, ..Offer::default() });
        assert!(modding.agreed(broker, |_, sender| sender.send(answer).unwrap()).is_none());
        modding.hear()
    }

    #[test]
    fn a_server_look_is_used_only_after_a_yes_to_that_very_file() {
        let mut modding = Modding::default();
        assert!(!ask(&mut modding, "a:1", Ok(vec![pack('a')])), "asks first");
        assert!(modding.answer(true));
        assert!(modding.agreed("b:1", |_, _| ()).is_none(), "an answer for another server is not used");
        modding.asking = None;
        assert!(ask(&mut modding, "a:1", Ok(vec![pack('a')])), "known now");
        assert_eq!(modding.agreed("a:1", |_, _| ()).unwrap().packs, [pack('a')]);
        // The same mod with other contents is a new question.
        assert!(!ask(&mut modding, "a:1", Ok(vec![pack('b')])));
        assert!(modding.answer(false));
        assert!(modding.agreed("a:1", |_, _| ()).unwrap().packs.is_empty());
        let mut later = Modding::default();
        later.load(&modding.saved());
        assert_eq!((&later.yes, &later.no), (&modding.yes, &modding.no));
        later.load(&serde_json::json!({"yes": ["junk", 3], "no": 1}));
        assert!(later.yes.is_empty() && later.no.is_empty());
    }

    #[test]
    fn a_server_that_does_not_answer_still_lets_you_play() {
        let mut modding = Modding::default();
        assert!(ask(&mut modding, "a:1", Err("old server".into())));
        assert!(modding.agreed("a:1", |_, _| ()).unwrap().packs.is_empty());
    }

    use super::super::{Server, TEST_LOGIN, redesign::update_popup_tests::{caption, click, frame}};
    use osfr_launcher::Protection::{Off, Required};

    /// Two realms of other people, with the first one selected.
    fn launcher(ctx: &egui::Context, client: &Path) -> Launcher {
        std::fs::create_dir_all(client).unwrap();
        for file in ["FreeRealms.exe", "d3dx9_31.dll"] {
            std::fs::write(client.join(file), "").unwrap();
        }
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, None, false, Default::default(), false, Some(1.0)).unwrap();
        app.client = client.display().to_string();
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: osfr_launcher::age::today() });
        app.selected = app.servers.len();
        for address in ["203.0.113.7:20042", "203.0.113.8:20042"] {
            app.strangers.known.insert(address.into(), "07".repeat(32));
            app.servers.push(Server {
                name: address.into(),
                address: address.into(),
                profile_id: TEST_LOGIN.into(),
                patch: Default::default(),
            });
        }
        app
    }

    fn press(ctx: &egui::Context, app: &mut Launcher, label: &str) {
        frame(ctx, app, vec![]); // Let egui center its newly measured modal.
        let at = caption(&frame(ctx, app, vec![]), label).unwrap_or_else(|| panic!("{label} is not on screen"));
        click(ctx, app, at.center());
    }

    fn play_without_protection(ctx: &egui::Context, app: &mut Launcher) {
        let realm = app.servers[app.selected].address.clone();
        app.unprotected = Some((realm, osfr_launcher::UNPROTECTED.into()));
        press(ctx, app, "Play without protection");
        assert!(app.modding.busy(), "the server is asked first");
        let (sender, receiver) = mpsc::channel();
        std::mem::forget(sender); // no answer until `hear`
        app.modding.asking.as_mut().unwrap().1 = receiver;
    }

    /// The server's answer comes, with these packs.
    fn hear(ctx: &egui::Context, app: &mut Launcher, packs: Vec<Pack>) {
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(Offer { packs, ..Offer::default() })).unwrap();
        app.modding.asking.as_mut().unwrap().1 = receiver;
        app.poll_mods(ctx);
    }

    /// A PC without a sandbox asked the same question forever.
    #[test]
    fn play_without_protection_outlives_the_question_for_mods_once_and_for_that_realm_only() {
        let ctx = egui::Context::default();
        let client = std::env::temp_dir().join(format!("osfr-unprotected-{}", std::process::id()));
        let mut app = launcher(&ctx, &client);
        play_without_protection(&ctx, &mut app);
        hear(&ctx, &mut app, vec![]);
        assert_eq!(app.would_start, [Off]);
        app.play();
        hear(&ctx, &mut app, vec![]);
        assert_eq!(app.would_start, [Off, Required], "the next PLAY is protected again");

        // Another realm is picked before the server answers, and then the first one again.
        play_without_protection(&ctx, &mut app);
        app.selected += 1;
        app.poll_mods(&ctx);
        app.selected -= 1;
        hear(&ctx, &mut app, vec![]);
        play_without_protection(&ctx, &mut app);
        app.selected += 1;
        hear(&ctx, &mut app, vec![]);
        assert_eq!(app.would_start[2..], [Required, Required]);
        std::fs::remove_dir_all(client).unwrap();
    }

    #[test]
    fn play_without_protection_outlives_the_window_about_the_servers_look() {
        let ctx = egui::Context::default();
        let client = std::env::temp_dir().join(format!("osfr-unprotected-look-{}", std::process::id()));
        let mut app = launcher(&ctx, &client);
        play_without_protection(&ctx, &mut app);
        hear(&ctx, &mut app, vec![pack('a')]);
        assert!(app.would_start.is_empty(), "the player chooses first");
        press(&ctx, &mut app, "Play without");
        assert_eq!(app.would_start, [Off]);

        // Escape there ends that start and its answer.
        play_without_protection(&ctx, &mut app);
        hear(&ctx, &mut app, vec![pack('b')]);
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, &mut app, vec![escape]);
        assert!(app.modding.offer.is_none() && app.waits_unprotected.is_none());
        app.play();
        hear(&ctx, &mut app, vec![]);
        assert_eq!(app.would_start, [Off, Required]);
        std::fs::remove_dir_all(client).unwrap();
    }
}
