//! The Mods page, and the question before a server's look pack is used (docs/Modding.md).
use super::*;
use osfr_launcher::mods::{self, Found, Pack};
use redesign::{PANEL_PAD, notes_text, panel_title, themed_scroll};
use std::collections::BTreeSet;

const GUIDE: &str = "https://github.com/Thomasc33/free-realms-revival/blob/main/docs/Modding.md";
/// The first server release that takes `--mod`.
const WORLD_MODS_SINCE: (u32, u32, u32) = (0, 5, 0);
const KEPT_ANSWERS: usize = 500;

type Offer = Result<Vec<Pack>, String>;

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
    asking: Option<(String, mpsc::Receiver<Offer>)>,
    /// On screen: the server's packs, waiting for yes or no.
    offer: Option<(String, Vec<Pack>)>,
    /// Words of a picture's name, and the search for it.
    search: String,
    taking: Option<mpsc::Receiver<Result<usize, String>>>,
    /// Settled: PLAY goes on with these.
    ready: Option<(String, Vec<Pack>)>,
}

/// What one start needs, moved to its thread.
pub(crate) struct Start {
    folders: Vec<PathBuf>,
    packs: Vec<Pack>,
    store: PathBuf,
    notes: Arc<Mutex<Vec<String>>>,
}

impl Start {
    /// Put the looks into the client. The player's own mods go over a server's. Trouble with a mod
    /// never stops the game: it is left out and named on the Mods page.
    pub fn dress(self, client: &Path) {
        let (mut folders, mut notes) = (Vec::new(), Vec::new());
        for pack in &self.packs {
            match pack.fetch(&self.store, &AtomicBool::new(false)) {
                Ok(folder) => folders.push(folder),
                Err(error) => notes.push(error),
            }
        }
        folders.extend(self.folders);
        match mods::dress(client, &folders) {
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
}

impl Modding {
    fn refresh(&mut self, root: Option<&Path>) {
        self.found = root.map_or_else(Vec::new, |root| mods::list(&root.join("mods")));
    }

    /// The packs agreed for `broker`, once. `None`: it is being asked, and PLAY goes on by itself.
    pub fn agreed(&mut self, broker: &str, ask: impl FnOnce(String, mpsc::Sender<Offer>)) -> Option<Vec<Pack>> {
        if let Some((_, packs)) = self.ready.take().filter(|(for_broker, _)| for_broker == broker) {
            return Some(packs);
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
        let packs = match receiver.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            // A server that says nothing about mods is a server without mods.
            answer => answer.ok().and_then(Result::ok).unwrap_or_default(),
        };
        let broker = broker.clone();
        self.asking = None;
        self.settle(broker, packs)
    }

    fn settle(&mut self, broker: String, packs: Vec<Pack>) -> bool {
        if packs.iter().any(|pack| !self.yes.contains(&pack.sha256) && !self.no.contains(&pack.sha256)) {
            self.offer = Some((broker, packs));
            return false;
        }
        let packs = packs.into_iter().filter(|pack| self.yes.contains(&pack.sha256)).collect();
        self.ready = Some((broker, packs));
        true
    }

    fn answer(&mut self, yes: bool) -> bool {
        let Some((broker, packs)) = self.offer.take() else {
            return false;
        };
        for pack in &packs {
            let (to, from) = if yes { (&mut self.yes, &mut self.no) } else { (&mut self.no, &mut self.yes) };
            from.remove(&pack.sha256);
            to.insert(pack.sha256.clone());
        }
        self.settle(broker, packs)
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

fn size(bytes: u64) -> String {
    if bytes < 1024 * 1024 { format!("{} KB", bytes.div_ceil(1024)) } else { format!("{} MB", bytes.div_ceil(1024 * 1024)) }
}

fn open_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    std::process::Command::new("explorer.exe").arg(folder).spawn().map(drop)
}

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or(url)
}

impl Launcher {
    pub(crate) fn mods_start(&self, packs: Vec<Pack>) -> Start {
        let root = self.launcher_dir.clone().unwrap_or_default();
        Start {
            folders: mods::look_folders(&root.join("mods")),
            packs,
            store: root.join("server-mods"),
            notes: self.modding.notes.clone(),
        }
    }

    /// The world mods for this PC's own server; none for a server too old to know them.
    pub(crate) fn world_mods(&self, root: &Path) -> Vec<PathBuf> {
        if !osfr_launcher::local::server_release_at_least(root, WORLD_MODS_SINCE) {
            return Vec::new();
        }
        mods::world_folders(&root.join("mods"))
    }

    pub(crate) fn poll_mods(&mut self, ctx: &egui::Context) {
        if self.modding.busy() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if self.modding.hear() {
            self.play();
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
            let mut on = found.on;
            let name = found.manifest.as_ref().map_or(found.title.as_str(), |m| m.name.as_str());
            let tick = egui::Checkbox::new(&mut on, RichText::new(name).size(18.0).strong().color(Color32::WHITE));
            if ui.add_enabled(self.child.is_none(), tick).changed() {
                turned = Some((at, on));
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
                    if found.world {
                        about += " - changes your own world (Local realm and Host)";
                    }
                    ui.label(RichText::new(about).size(14.0).color(soft));
                    ui.label(RichText::new(&manifest.description).size(14.0).color(Color32::WHITE));
                }
                if let Some(problem) = &found.problem {
                    ui.label(RichText::new(problem).size(14.0).color(warn));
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
        let Some((_, packs)) = self.modding.offer.clone() else {
            return;
        };
        let mut body = String::from(
            "This server has its own pictures and sounds. They can only be pictures and sounds, never programs, and the launcher checks every file. The people who made this launcher have not looked at them, so they may show things you do not like.\n\
             - They are used only when you play on a server that offers them.\n\
             - The download comes from the website named below, which then sees your internet address.\n\
             - You can play without them.\n",
        );
        for pack in &packs {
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
            self.message = "The game was not started.".into();
        } else if choice.is_some_and(|yes| self.modding.answer(yes)) {
            self.play();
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
            self.modding.offer = Some((String::new(), packs.into_iter().flatten().collect()));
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

    fn ask(modding: &mut Modding, broker: &str, packs: Offer) -> bool {
        assert!(modding.agreed(broker, |_, sender| sender.send(packs).unwrap()).is_none());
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
        assert_eq!(modding.agreed("a:1", |_, _| ()).unwrap(), [pack('a')]);
        // The same mod with other contents is a new question.
        assert!(!ask(&mut modding, "a:1", Ok(vec![pack('b')])));
        assert!(modding.answer(false));
        assert!(modding.agreed("a:1", |_, _| ()).unwrap().is_empty());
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
        assert!(modding.agreed("a:1", |_, _| ()).unwrap().is_empty());
    }
}
