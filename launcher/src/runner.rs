//! Wine, seen from the window (macOS and Linux): which one runs the game, getting one, and the characters
//! of a player who had the packages before.
use super::*;
use osfr_launcher::{bring, wine::{self, Kind, NO_WINE}};
use redesign::{PANEL_PAD, panel_title};

/// What the player is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    /// Whether to download this one, the usual for this computer.
    Download(Kind),
    /// Mach9 or Wine 11.0, for a player who wants to know more.
    Others,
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
        Self { asking: Some((Ask::Download(Kind::Mach9), String::new())), preview: true, ..Self::default() }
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
        self.asking = Some((Ask::Download(wine::kind().unwrap_or(if wine::mach9_runs_here() { Kind::Mach9 } else { Kind::Normal })), why));
    }
    fn platform(&self) -> &'static str {
        if self.preview { "macos-arm64" } else { osfr_launcher::platform::NAME }
    }
    fn shown(&self) -> bool {
        osfr_launcher::platform::USES_WINE || self.preview
    }
}

/// Every other way than the usual one is behind this button.
const OTHERS: &str = "Other ways";
const LATER: &str = "Not now";
const DOWNLOAD: &str = "Download and go on";

/// The question's title and text, and the labels of its buttons for Mach9 and Wine 11.0.
fn words(ask: Ask, why: &str, platform: &str) -> (&'static str, Vec<String>, [Option<&'static str>; 2]) {
    let system = if platform.starts_with("macos") { "a Mac" } else { "Linux" };
    match ask {
        Ask::Download(kind) => {
            let Some(build) = wine::build(platform, kind) else {
                return ("The game needs Wine", vec![why.into(), wine::advice(platform).into()], [None, None]);
            };
            let name = if kind == Kind::Mach9 { "Mach9" } else { "Wine" };
            let mut text = vec![format!(
                "Free Realms is a Windows game. To run on {system} it needs a helper program called {name} ({} MB, free, made by another project). Like any program you start, it can read your files.",
                build.megabytes
            )];
            if kind == Kind::Normal && system == "a Mac" {
                text.push("Apple has not checked this program.".into());
            }
            // A Wine is here, but not one that can run the game.
            if let Some(more) = why.strip_prefix(NO_WINE).map(str::trim).filter(|more| more.contains("cannot run")) {
                text.push(more.into());
            }
            let label = Some(if wine::downloaded(kind) && kind == Kind::Mach9 { "Go on" } else { DOWNLOAD });
            ("One more download", text, if kind == Kind::Mach9 { [label, None] } else { [None, label] })
        }
        Ask::Others if system == "Linux" => {
            ("Other ways to run the game", vec![wine::advice(platform).into(), "The launcher then finds it by itself. You can also choose one in Settings.".into()], [None, None])
        }
        Ask::Others => {
            let here = |kind: &Kind| *kind != Kind::Normal || wine::present(Kind::Normal);
            let (now, mach9) = (wine::kind().filter(here), wine::mach9_runs_here());
            let megabytes = |kind| wine::build(platform, kind).map_or(0, |build| build.megabytes);
            let mut text = Vec::new();
            match now {
                None => (),
                Some(Kind::Normal) => text.push("Your game uses Wine now, and you can keep it.".to_owned()),
                Some(Kind::Mach9) => text.push("Your game uses Mach9 now, and you can keep it.".to_owned()),
            }
            if mach9 {
                text.push(format!(
                    "Mach9 is made for Macs with Apple's own processor. It is young, and we tried the game with it on one Mac. {} MB from github.com/athei/mach9.",
                    megabytes(Kind::Mach9)
                ));
            }
            text.push(match wine::present(Kind::Normal) {
                true => "Wine is on this Mac already. On a Mac with Apple's own processor it needs Rosetta 2 from Apple. We have not tried the game itself with it.".to_owned(),
                false => format!(
                    "Wine 11.0 is older and better known. On a Mac with Apple's own processor it needs Rosetta 2 from Apple. We have not tried the game itself with it. {} MB from github.com/Gcenx; Apple has not checked it.",
                    megabytes(Kind::Normal)
                ),
            });
            text.push("You have CrossOver or another Wine? Choose it in Settings.".into());
            text.push("Your characters stay, whichever you use. The launcher only installs a download that is exactly the file it expects.".into());
            let first = match (now, wine::downloaded(Kind::Mach9)) {
                (Some(Kind::Mach9), true) => "Keep Mach9",
                (_, true) => "Use Mach9",
                (_, false) => "Download Mach9",
            };
            let second = if now == Some(Kind::Normal) { "Keep Wine" } else if wine::present(Kind::Normal) { "Use my Wine" } else { "Use Wine 11.0" };
            ("Other ways to run the game", text, [mach9.then_some(first), Some(second)])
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
        self.message = "Downloading the helper program. This can take a few minutes...".into();
    }

    pub(crate) fn poll_wine(&mut self) {
        let Some(job) = &self.runner.download else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The download of the helper program stopped.".into()),
        };
        self.runner.download = None;
        match result {
            Ok(()) => self.play_in_wine("The helper program is ready. Press PLAY; the first start prepares it and takes a minute or two."),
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
            "Empty: the launcher finds it. Or paste the path of a Wine program or app",
            Vec2::new(ui.available_width(), 40.0),
            32768,
        );
        if field.changed() {
            wine::choose(&self.runner.choice);
        }
        ui.horizontal_wrapped(|ui| {
            ui.small("It runs the Windows game. Leave it as it is.");
            let choose = wine::mach9_runs_here() && self.runner.choice.trim().is_empty();
            if choose || wine::build(self.runner.platform(), Kind::Normal).is_some() {
                let label = match (self.runner.busy(), choose, wine::downloaded(Kind::Normal)) {
                    (true, ..) => "Downloading...",
                    (false, true, _) => "Other ways to run the game",
                    (false, false, true) => "Download Wine again",
                    (false, false, false) => "Download Wine",
                };
                let idle = !self.runner.busy() && self.child.is_none() && self.pending.is_none() && self.pending_local.is_none();
                if ui.add_enabled(idle, egui::Button::new(label)).clicked() {
                    // The same questions as at PLAY: nothing is downloaded before the player agrees.
                    let ask = if choose { Ask::Others } else { Ask::Download(Kind::Normal) };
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
            redesign::scrolled(ui, "text", egui::ScrollArea::vertical().max_height(room), content);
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
        let Some((ask, why)) = self.runner.asking.clone() else { return };
        let (title, text, [mach9, normal]) = words(ask, &why, self.runner.platform());
        let usual = mach9.or(normal).filter(|_| ask != Ask::Others);
        let pressed = if let Some(usual) = usual {
            self.dialog_frame(ctx, "rd-wine", Vec2::new(600.0, 340.0), title, |ui| {
                let room = (ui.available_height() - 136.0).max(60.0);
                redesign::scrolled(ui, "text", egui::ScrollArea::vertical().max_height(room), |ui| {
                    for text in &text {
                        ui.label(RichText::new(text).size(17.0).color(Color32::WHITE));
                        ui.add_space(6.0);
                    }
                });
                ui.add_space(8.0);
                let go = theme::button(ui, &self.art, usual, Vec2::new(ui.available_width().min(340.0), 62.0), true, theme::ButtonSkin::Play);
                let small = self.dialog_buttons(ui, &[(OTHERS, 160.0, true), (LATER, 130.0, true)]);
                if go.clicked() { Some(usual) } else { small }
            })
        } else {
            let mut buttons: Vec<_> = [mach9, normal].into_iter().flatten().map(|label| (label, 190.0)).collect();
            buttons.push((LATER, 150.0));
            self.question(ctx, title, &text, &buttons)
        };
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let Some(pressed) = pressed.or(escape.then_some(LATER)) else { return };
        if pressed == OTHERS {
            self.runner.asking = Some((Ask::Others, why));
            return;
        }
        self.runner.asking = None;
        let kind = match pressed {
            LATER => {
                self.runner.resume = None;
                return;
            }
            label if Some(label) == mach9 => Kind::Mach9,
            _ => Kind::Normal,
        };
        if self.runner.preview {
            return;
        }
        if ask == Ask::Download(Kind::Normal) {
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

    #[test]
    fn the_first_question_is_one_download_and_names_no_technique() {
        for (platform, kind, needs) in [("macos-arm64", Kind::Mach9, "Mach9 (115 MB"), ("macos-x64", Kind::Normal, "Wine (185 MB"), ("linux-x64", Kind::Normal, "Wine (73 MB")] {
            let (title, text, labels) = words(Ask::Download(kind), &format!("{NO_WINE} No usable Wine was found (version 8 or newer)."), platform);
            let text = text.join(" ");
            assert_eq!(title, "One more download");
            assert!(text.contains(needs) && text.contains("can read your files"), "{text}");
            assert!(["SHA", "Rosetta", "No usable", "32-bit"].iter().all(|word| !text.contains(word)), "{text}");
            assert_eq!(labels.iter().flatten().count(), 1);
        }
        let (_, text, labels) = words(Ask::Others, "", "macos-arm64");
        let offered = [labels[0].is_some(), text.iter().any(|text| text.contains("Mach9 is made"))];
        assert_eq!(offered, [wine::mach9_runs_here(); 2], "only where it runs");
        let (_, text, labels) = words(Ask::Download(Kind::Normal), NO_WINE, "linux-arm64");
        assert!(text.join(" ").contains("ARM processor") && labels == [None, None], "nothing to download there");
    }
}
