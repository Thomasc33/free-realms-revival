//! "Made by this project" on the Mods page: get one of our own packs, or a newer one (`mods::Ours`).
use super::*;
use modding::size;
use osfr_launcher::mods::{self, Found, Ours, Trouble};
use std::sync::atomic::AtomicU64;

pub(crate) struct Packs {
    list: Vec<Ours>,
    /// One at a time.
    job: Option<Job>,
    /// The pack that did not come, and why.
    trouble: Option<(String, Trouble)>,
    /// Those that the server of the last PLAY uses and this player does not.
    missing: Vec<String>,
}

struct Job {
    id: String,
    cancel: Arc<AtomicBool>,
    loaded: Arc<AtomicU64>,
    result: mpsc::Receiver<Result<(), Trouble>>,
}

impl Default for Packs {
    fn default() -> Self {
        Self { list: mods::ours(), job: None, trouble: None, missing: Vec::new() }
    }
}

impl Packs {
    /// PLAY on a server with these new things in its world.
    pub(crate) fn server_has(&mut self, things: &mods::basics::Things, root: Option<&Path>) {
        let missing = root.filter(|_| !things.is_empty()).map(|root| mods::missing(&self.list, things, &mods::list(&root.join("mods"))));
        self.missing = missing.into_iter().flatten().map(|pack| pack.id.clone()).collect();
    }

    /// For whoever plays there without them: the game shows other things in their place, and says nothing.
    pub(crate) fn hint(&self) -> Option<String> {
        let what = match self.missing.as_slice() {
            [] => return None,
            [id] => self.list.iter().find(|pack| pack.id == *id)?.name.clone(),
            more => format!("{} packs of this project", more.len()),
        };
        Some(format!("This server uses {what}, which you do not use yet. The Mods page has it, for the next time."))
    }
}

impl Launcher {
    fn get_pack(&mut self, ctx: &egui::Context, pack: Ours) {
        let Some(root) = self.launcher_dir.clone().filter(|_| self.packs.job.is_none() && self.screenshot.is_none()) else {
            return;
        };
        self.packs.trouble = None;
        // Pack and launcher always fit: both are from one release.
        let release = format!("{}/v{}", self.release.download_base, env!("CARGO_PKG_VERSION"));
        let (sender, result) = mpsc::channel();
        let (cancel, loaded) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        self.packs.job = Some(Job { id: pack.id.clone(), cancel: cancel.clone(), loaded: loaded.clone(), result });
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(pack.get(&release, &root, &cancel, |bytes| loaded.store(bytes, Ordering::Relaxed)));
            ctx.request_repaint();
        });
    }

    pub(crate) fn poll_packs(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.packs.job else { return };
        let done = match job.result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return ctx.request_repaint_after(Duration::from_millis(100)),
            answer => answer.unwrap_or_else(|_| Err(Trouble::Other("The download stopped. Try again.".into()))),
        };
        let id = job.id.clone();
        self.packs.job = None;
        self.open_mods();
        match done {
            Ok(()) => {
                let name = self.packs.list.iter().find(|pack| pack.id == id).map_or(id.as_str(), |pack| pack.name.as_str());
                self.message = format!("{name} is ready. It counts from the next time you press Play.");
            }
            Err(trouble) => self.packs.trouble = Some((id, trouble)),
        }
    }

    pub(crate) fn packs_rows(&mut self, ui: &mut egui::Ui, found: &[Found]) {
        if self.packs.list.is_empty() {
            return;
        }
        let soft = Color32::from_rgb(214, 210, 250);
        let small = |text: String, color| RichText::new(text).size(14.0).color(color);
        ui.add_space(6.0);
        ui.label(RichText::new("Made by this project").font(theme::display(19.0)).color(Color32::WHITE));
        ui.label(small("Our own work, not part of the original game. Nothing is downloaded until you ask for it.".into(), soft));
        ui.add_space(6.0);
        let mut wanted = None;
        for pack in &self.packs.list {
            let old = pack.installed(found);
            let updates = old.is_some_and(|old| pack.updates(old));
            ui.label(RichText::new(&pack.name).size(18.0).strong().color(Color32::WHITE));
            ui.indent(("pack", &pack.id), |ui| {
                if self.packs.missing.contains(&pack.id) {
                    let why = "The server you played on last uses this pack. Without it you see the game's own things in place of the new ones, and new places stay closed.";
                    ui.label(small(why.into(), Color32::from_rgb(255, 236, 160)));
                }
                if old.is_some() && !updates {
                    ui.label(small("You have it. Its switch is in the list above.".into(), soft));
                    return;
                }
                let version = match old.and_then(|old| old.manifest.as_ref()) {
                    Some(manifest) => format!("Version {} is new, you have {}", pack.version, manifest.version),
                    None => format!("Version {}", pack.version),
                };
                let changes = if pack.world { "changes your own world too" } else { "changes only how things look" };
                ui.label(small(format!("{version} - {} - {changes}", size(pack.size)), soft));
                if pack.world {
                    ui.label(small("Friends who join your world without it see the game's own things in place of the new ones.".into(), soft));
                }
                ui.label(small(pack.description.clone(), Color32::WHITE));
                if let Some(job) = self.packs.job.as_ref().filter(|job| job.id == pack.id) {
                    ui.horizontal(|ui| {
                        let loaded = job.loaded.load(Ordering::Relaxed);
                        let stopping = job.cancel.load(Ordering::Relaxed);
                        let text = match loaded {
                            _ if stopping => "Stopping...".into(),
                            all if all >= pack.size => "Checking and unpacking...".into(),
                            part => format!("{} of {}", size(part), size(pack.size)),
                        };
                        let bar = egui::ProgressBar::new(loaded as f32 / pack.size as f32).desired_width(300.0).desired_height(26.0);
                        ui.add(bar.fill(Color32::from_rgb(38, 140, 62)).text(RichText::new(text).size(15.0).color(Color32::WHITE)));
                        if theme::button(ui, &self.art, "Cancel", Vec2::new(110.0, 40.0), !stopping && loaded < pack.size, theme::ButtonSkin::Standard).clicked() {
                            job.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                    return;
                }
                let trouble = self.packs.trouble.as_ref().filter(|(id, _)| *id == pack.id).map(|(_, trouble)| trouble);
                if let Some(trouble) = trouble {
                    ui.label(small(trouble.to_string(), Color32::from_rgb(255, 236, 160)));
                }
                let label = match trouble {
                    Some(Trouble::Stopped) => "Go on",
                    Some(_) => "Try again",
                    None if updates => "Update",
                    None => "Get",
                };
                // As for the switches: not while the game has the mods open.
                let free = self.packs.job.is_none() && self.child.is_none();
                if theme::button(ui, &self.art, label, Vec2::new(130.0, 40.0), free, theme::ButtonSkin::Standard).clicked() {
                    wanted = Some(pack.clone());
                }
            });
            ui.add_space(8.0);
        }
        if let Some(pack) = wanted {
            self.get_pack(ui.ctx(), pack);
        }
    }
}
