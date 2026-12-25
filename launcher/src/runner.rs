//! Wine, seen from the window (macOS and Linux): which one runs the game, getting one, and the characters
//! of a player who had the packages before.
use super::*;
use osfr_launcher::{bring, wine::{self, Kind, NO_WINE}};
use redesign::{PANEL_PAD, panel_title};

/// What the player is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// Mach9 or Wine 11.0.
    Which,
    /// Whether to download this one.
    Download(Kind),
}

#[derive(Default)]
pub(crate) struct Runner {
    /// The player's own Wine program or app; empty finds one.
    pub choice: String,
    /// The question, and why the game did not start if that is the reason for it.
    asking: Option<(Ask, String)>,
    /// The realm whose PLAY had to stop for want of a Wine: the answer goes on with it.
    resume: Option<String>,
    download: Option<mpsc::Receiver<Result<(), String>>>,
    /// Characters in the packages' folder, and whether the settings there are of use too.
    characters: Option<(bring::Found, bool)>,
    copy: Option<mpsc::Receiver<Result<serde_json::Value, String>>>,
    /// The player chose to start without them, and expects a new world at the next PLAY.
    pub new_world: Arc<AtomicBool>,
    /// Shown in a Windows build for a screenshot.
    preview: bool,
}

impl Runner {
    pub fn preview() -> Self {
        Self { asking: Some((Ask::Which, String::new())), preview: true, ..Self::default() }
    }
    pub fn load(&mut self, choice: String) {
        self.choice = choice;
        wine::choose(&self.choice);
    }
    pub fn busy(&self) -> bool {
        self.download.is_some() || self.copy.is_some()
    }
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }
    pub fn offering(&self) -> bool {
        self.characters.is_some()
    }
    /// A failed start: true when it was for want of a Wine, which the player is then asked about.
    pub fn takes(&mut self, error: &str, realm: &str) -> bool {
        let ours = error.starts_with(NO_WINE);
        if ours {
            self.resume = Some(realm.to_owned());
            self.ask(error.to_owned());
        }
        ours
    }
    /// Whether PLAY goes on by itself, once, now that there is a Wine: not when the question came from
    /// Settings, or when another realm has been chosen since.
    fn resumes(&mut self, realm: &str) -> bool {
        self.resume.take().is_some_and(|waiting| waiting == realm)
    }
    fn ask(&mut self, why: String) {
        let ask = match wine::kind() {
            None => Ask::Which,
            Some(kind) => Ask::Download(kind),
        };
        self.asking = Some((ask, why));
    }
    fn platform(&self) -> &'static str {
        if self.preview { "macos-arm64" } else { osfr_launcher::platform::NAME }
    }
    fn shown(&self) -> bool {
        osfr_launcher::platform::USES_WINE || self.preview
    }
}

const MACH9: &str = "Mach9 0.8.1 is a Wine made for Apple Silicon. It needs no Rosetta 2. It is a young third-party project, and the game was tested with it on one Mac only.";

/// The question's title, text, and the labels of its buttons for Mach9 and Wine 11.0 (or its download).
fn words(ask: Ask, why: &str, platform: &str) -> (&'static str, Vec<String>, [Option<&'static str>; 2]) {
    let megabytes = |kind| wine::build(platform, kind).map_or(0, |build| build.megabytes);
    let cage = "Wine is not a safety cage: a game in Wine can read your files like any other program.".to_owned();
    match ask {
        Ask::Which => {
            let now = wine::kind();
            let have = wine::downloaded(Kind::Mach9);
            let intro = match now {
                None => "This Mac can run the game in two ways.",
                Some(Kind::Normal) => "Your game on this Mac uses a Wine that needs Rosetta 2. You can keep it as it is.",
                Some(Kind::Mach9) => "Your game on this Mac uses Mach9. You can keep it as it is.",
            };
            let mach9 = match have {
                true => MACH9.to_owned(),
                false => format!(
                    "{MACH9} It is a download of {} MB from github.com/athei/mach9, checked against a fixed SHA-256.",
                    megabytes(Kind::Mach9)
                ),
            };
            let normal = "The other way is Wine 11.0. It needs Rosetta 2 from Apple. Only the launcher was tested with it on a Mac, not the game.";
            let first = match (now, have) {
                (Some(Kind::Mach9), true) => "Keep Mach9",
                (_, true) => "Use Mach9",
                (_, false) => "Download Mach9",
            };
            let second = if now == Some(Kind::Normal) { "Keep as it is" } else { "Wine 11.0" };
            let own = "Each has a Windows folder of its own. Your characters in this launcher stay, whichever you use.";
            ("How to run the game", vec![intro.into(), mach9, normal.into(), own.into(), cage], [Some(first), Some(second)])
        }
        Ask::Download(kind) => {
            let mut text = vec![why.to_owned()];
            text.retain(|why| !why.is_empty());
            let build = wine::build(platform, kind);
            if let Some(build) = build {
                let origin = match kind {
                    Kind::Mach9 => MACH9,
                    Kind::Normal => "It is a community build.",
                };
                text.push(format!(
                    "The launcher can download {} for you ({} MB). {origin} It is checked against a fixed SHA-256, stays in the launcher's own folder and needs no password.",
                    build.name, build.megabytes
                ));
                if kind == Kind::Normal && platform.starts_with("macos") {
                    text.push("Apple has not checked or notarised this Wine build, so macOS cannot vouch for it. Only continue if you accept that.".into());
                }
            }
            if kind == Kind::Normal {
                text.push(wine::advice(platform).into());
            }
            text.push(cage);
            let label = build.map(|_| "Download Wine");
            let labels = if kind == Kind::Mach9 { [label, None] } else { [None, label] };
            ("The game needs Wine", text, labels)
        }
    }
}

impl Launcher {
    fn download_wine(&mut self, ctx: &egui::Context, kind: Kind) {
        if self.screenshot.is_some() || self.runner.busy() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(wine::download(kind, &AtomicBool::new(false)));
            ctx.request_repaint();
        });
        self.runner.download = Some(receiver);
        self.message = "Downloading Wine. This can take some minutes...".into();
    }

    pub(crate) fn poll_wine(&mut self) {
        let Some(job) = &self.runner.download else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The Wine download stopped.".into()),
        };
        self.runner.download = None;
        match result {
            Ok(()) => self.play_in_wine("Wine is ready. Press PLAY; the first start prepares it and takes a minute or two."),
            Err(error) => {
                self.runner.resume = None;
                self.message = error;
            }
        }
    }

    /// Goes on with the PLAY that asked for a Wine, or says that it can be pressed now.
    fn play_in_wine(&mut self, ready: &str) {
        self.message = ready.into();
        if self.runner.resumes(&self.servers[self.selected].address) {
            self.play_selected();
        }
    }

    /// The part of Settings about Wine.
    pub(crate) fn wine_settings(&mut self, ui: &mut egui::Ui, gap: f32) {
        if !self.runner.shown() {
            return;
        }
        ui.label(RichText::new("Wine").font(theme::display(22.0)).color(Color32::from_rgb(255, 231, 153)));
        let field = theme::text_field(
            ui,
            &self.art,
            &mut self.runner.choice,
            "Empty: find Wine by itself. Or paste the path of a Wine program or app",
            Vec2::new(ui.available_width(), 40.0),
            32768,
        );
        if field.changed() {
            wine::choose(&self.runner.choice);
        }
        ui.horizontal_wrapped(|ui| {
            ui.small("The game is a Windows program and runs in Wine.");
            let choose = wine::mach9_runs_here() && self.runner.choice.trim().is_empty();
            if choose || wine::build(self.runner.platform(), Kind::Normal).is_some() {
                let label = match (self.runner.busy(), choose, wine::downloaded(Kind::Normal)) {
                    (true, ..) => "Downloading Wine...",
                    (false, true, _) => "Choose Mach9 or Wine 11.0",
                    (false, false, true) => "Download Wine again",
                    (false, false, false) => "Download Wine",
                };
                let idle = !self.runner.busy() && self.child.is_none() && self.pending.is_none() && self.pending_local.is_none();
                if ui.add_enabled(idle, egui::Button::new(label)).clicked() {
                    // The same questions as at PLAY: nothing is downloaded before the player agrees.
                    let ask = if choose { Ask::Which } else { Ask::Download(Kind::Normal) };
                    self.runner.asking = Some((ask, String::new()));
                    self.runner.resume = None;
                }
            }
        });
        ui.add_space(gap);
    }

    /// A window with a question. Returns the button that was pressed.
    fn question(&self, ctx: &egui::Context, title: &str, text: &[String], buttons: &[(&'static str, f32)]) -> Option<&'static str> {
        let buttons: Vec<_> = buttons.iter().map(|&(label, width)| (label, width, true)).collect();
        self.dialog(ctx, "rd-wine", Vec2::new(680.0, 470.0), title, &buttons, |ui| {
            for text in text {
                ui.label(RichText::new(text).color(Color32::WHITE));
                ui.add_space(6.0);
            }
        })
    }

    /// The same with any content. Each button has a label, a width and whether it can be pressed.
    pub(crate) fn dialog(
        &self,
        ctx: &egui::Context,
        id: &str,
        size: Vec2,
        title: &str,
        buttons: &[(&'static str, f32, bool)],
        content: impl FnOnce(&mut egui::Ui),
    ) -> Option<&'static str> {
        self.dialog_frame(ctx, id, size, title, |ui| {
            let room = (ui.available_height() - 60.0).max(60.0);
            egui::ScrollArea::vertical().max_height(room).show(ui, content);
            self.dialog_buttons(ui, buttons)
        })
    }

    pub(crate) fn dialog_frame<R>(&self, ctx: &egui::Context, id: &str, size: Vec2, title: &str, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
        let size = (ctx.content_rect().size() - Vec2::splat(48.0)).min(size);
        let modal = egui::Modal::new(egui::Id::new(id)).backdrop_color(Color32::from_black_alpha(170)).frame(egui::Frame::NONE);
        let shown = modal.show(ctx, |ui| {
            let (panel, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().add(theme::panel_shape(&self.art, panel));
            let inner = egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD));
            ui.scope_builder(inner, |ui| {
                panel_title(ui, title);
                ui.add_space(6.0);
                content(ui)
            })
        });
        shown.inner.inner
    }

    pub(crate) fn dialog_buttons(&self, ui: &mut egui::Ui, buttons: &[(&'static str, f32, bool)]) -> Option<&'static str> {
        let mut pressed = None;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (label, width, ready) in buttons {
                let skin = theme::ButtonSkin::Standard;
                if theme::button(ui, &self.art, label, Vec2::new(*width, 44.0), *ready, skin).clicked() {
                    pressed = Some(*label);
                }
            }
        });
        pressed
    }

    /// Which Wine runs the game, and whether to download it: the player decides, and nothing is
    /// downloaded until then.
    pub(crate) fn wine_window(&mut self, ctx: &egui::Context) {
        const LATER: &str = "Not now";
        const SETTINGS: &str = "Settings";
        let Some((ask, why)) = self.runner.asking.clone() else { return };
        let (title, text, [mach9, normal]) = words(ask, &why, self.runner.platform());
        let mut buttons: Vec<_> = [mach9, normal].into_iter().flatten().map(|label| (label, 190.0)).collect();
        if !self.settings_page && ask != Ask::Which {
            buttons.push((SETTINGS, 150.0));
        }
        buttons.push((LATER, 150.0));
        let Some(pressed) = self.question(ctx, title, &text, &buttons) else { return };
        self.runner.asking = None;
        let kind = match pressed {
            LATER => {
                self.runner.resume = None;
                return;
            }
            SETTINGS => {
                self.runner.resume = None;
                self.settings_page = true;
                return;
            }
            label if Some(label) == mach9 => Kind::Mach9,
            _ => Kind::Normal,
        };
        if self.runner.preview {
            return;
        }
        if ask == Ask::Download(kind) {
            self.download_wine(ctx, kind);
            return;
        }
        // Remembered on disk only once it has worked (`wine::ready`).
        wine::pick(kind);
        if wine::present(kind) {
            self.play_in_wine("Press PLAY to start the game with it.");
        } else if kind == Kind::Mach9 {
            self.download_wine(ctx, kind); // the window has said what it is and where it is from
        } else if wine::needs_rosetta() {
            self.runner.resume = None;
            self.message = wine::GET_ROSETTA.into();
        } else {
            self.runner.asking = Some((Ask::Download(kind), String::new()));
        }
    }

    /// On start, before our own settings are saved for the first time.
    pub(crate) fn find_characters(&mut self) {
        if self.screenshot.is_none() {
            let new = !Self::prefs_path().is_some_and(|path| path.is_file());
            self.runner.characters = self.launcher_dir.as_deref().and_then(bring::find).map(|found| (found, new));
        }
    }

    /// The packages keep their characters in the Windows folder; this launcher has none yet.
    pub(crate) fn characters_window(&mut self, ctx: &egui::Context) {
        const COPY: &str = "Copy";
        if self.runner.copy.is_some() {
            self.question(ctx, "Your characters", &["Copying your characters and the game...".into()], &[]);
            return;
        }
        let text = [
            "You have characters in the other Free Realms Revival app, the one that runs the Windows launcher in Wine. This launcher keeps its characters in a folder of its own, so it does not show those.",
            "Copy your characters, login keys and the downloaded game to this launcher?",
            "The other app stays as it is. After that the two are separate: what you do in one does not show in the other.",
            "This is asked at each start until this launcher has characters of its own.",
        ];
        let buttons = [(COPY, 150.0), ("Start without them", 230.0)];
        let Some(pressed) = self.question(ctx, "Your characters", &text.map(String::from), &buttons) else { return };
        let (Some((found, _)), Some(root), Ok(config), true) =
            (&self.runner.characters, self.launcher_dir.clone(), auth::ensure_app_directory(), pressed == COPY)
        else {
            self.runner.characters = None;
            self.runner.new_world.store(true, Ordering::Relaxed);
            return;
        };
        let (found, ctx) = (found.clone(), ctx.clone());
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(bring::copy(&found, &root, &config));
            ctx.request_repaint();
        });
        self.runner.copy = Some(receiver);
    }

    pub(crate) fn poll_characters(&mut self) {
        let Some(job) = &self.runner.copy else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The copy stopped.".into()),
        };
        self.runner.copy = None;
        match result {
            Ok(settings) => {
                if self.runner.characters.take().is_some_and(|(_, new)| new) && settings.is_object() {
                    self.apply_prefs(&settings);
                } else if self.needs_client() && let Some(root) = &self.launcher_dir {
                    self.client = root.join("client").display().to_string();
                }
                self.message = "Your characters are here. Press PLAY.".into();
            }
            Err(error) => {
                self.message = error;
                let root = self.launcher_dir.as_ref().filter(|root| bring::has_world(root));
                let Some(root) = root.cloned() else {
                    return; // the window stays open, so the player can try again
                };
                // Another launcher window was first: there is nothing to offer any more.
                self.runner.characters = None;
                let client = root.join("client").display().to_string();
                if self.needs_client() && client_folder_ok(&client) {
                    self.client = client;
                }
            }
        }
        self.profiles = saved_profiles();
        self.restore_servers(auth::profiles());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_play_that_waited_for_wine_goes_on_once_and_only_for_its_realm() {
        let mut runner = Runner::default();
        assert!(!runner.resumes("a"), "a question from Settings starts no game");
        assert!(runner.takes(NO_WINE, "a"));
        assert!(runner.resumes("a") && !runner.resumes("a"));
        assert!(runner.takes(NO_WINE, "a") && !runner.resumes("b"));
        assert!(!runner.takes("another fault", "a") && !runner.resumes("a"));
    }
}
