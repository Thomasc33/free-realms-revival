//! Wine, seen from the window (macOS and Linux): which one runs the game, and getting one.
use super::*;
use osfr_launcher::wine::{self, NO_WINE};
use redesign::{PANEL_PAD, panel_title};

#[derive(Default)]
pub(crate) struct Runner {
    /// The player's own Wine program or app; empty finds one.
    pub choice: String,
    /// Why the game did not start, while the player is asked what to do.
    asking: Option<String>,
    download: Option<mpsc::Receiver<Result<(), String>>>,
    /// Shown in a Windows build for a screenshot.
    preview: bool,
}

impl Runner {
    pub fn preview() -> Self {
        Self {
            asking: Some(format!("{NO_WINE} No usable Wine was found (version 8 or newer).")),
            preview: true,
            ..Self::default()
        }
    }
    pub fn load(&mut self, choice: String) {
        self.choice = choice;
        wine::choose(&self.choice);
    }
    pub fn busy(&self) -> bool {
        self.download.is_some()
    }
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }
    /// A failed start: true when it was for want of a Wine, which the player is then asked about.
    pub fn takes(&mut self, error: &str) -> bool {
        let ours = error.starts_with(NO_WINE);
        if ours {
            self.asking = Some(error.to_owned());
        }
        ours
    }
    fn platform(&self) -> &'static str {
        if self.preview { "macos-arm64" } else { osfr_launcher::platform::NAME }
    }
    fn shown(&self) -> bool {
        osfr_launcher::platform::USES_WINE || self.preview
    }
}

impl Launcher {
    fn download_wine(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() || self.runner.busy() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(wine::download(&AtomicBool::new(false)));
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
        self.message = match result {
            Ok(()) => "Wine is ready. Press PLAY; the first start prepares it and takes a minute or two.".into(),
            Err(error) => error,
        };
    }

    /// The part of Settings about Wine.
    pub(crate) fn wine_settings(&mut self, ui: &mut egui::Ui, gap: f32) {
        if !self.runner.shown() {
            return;
        }
        ui.label(RichText::new("Wine").font(theme::display(22.0)));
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
            ui.small("The game is a Windows program and runs in Wine. The launcher and the servers do not need it.");
            if let Some(build) = wine::build(self.runner.platform()) {
                let label = match (self.runner.busy(), wine::downloaded()) {
                    (true, _) => "Downloading Wine...".into(),
                    (false, true) => "Download Wine again".into(),
                    (false, false) => format!("Download Wine ({} MB)", build.megabytes),
                };
                let idle = !self.runner.busy() && self.child.is_none() && self.pending.is_none() && self.pending_local.is_none();
                if ui.add_enabled(idle, egui::Button::new(label)).clicked() {
                    let ctx = ui.ctx().clone();
                    self.download_wine(&ctx);
                }
            }
        });
        ui.add_space(gap);
    }

    /// The game needs a Wine and there is none: the player decides, and nothing is downloaded until then.
    pub(crate) fn wine_window(&mut self, ctx: &egui::Context) {
        let Some(error) = self.runner.asking.clone() else { return };
        let size = (ctx.content_rect().size() - Vec2::splat(48.0)).min(Vec2::new(640.0, 430.0));
        let (mut close, mut download, mut settings) = (false, false, false);
        egui::Modal::new(egui::Id::new("rd-wine"))
            .backdrop_color(Color32::from_black_alpha(170))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let (panel, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().add(theme::panel_shape(&self.art, panel));
                let inner = egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD));
                ui.scope_builder(inner, |ui| {
                    panel_title(ui, "The game needs Wine");
                    ui.add_space(6.0);
                    let text = |ui: &mut egui::Ui, text: &str| {
                        ui.label(RichText::new(text).color(Color32::WHITE));
                        ui.add_space(6.0);
                    };
                    text(ui, &error);
                    if let Some(build) = wine::build(self.runner.platform()) {
                        text(ui, &format!(
                            "The launcher can download {} for you ({} MB). It is a community build, checked against a fixed SHA-256. It stays in the launcher's own folder and needs no password.",
                            build.name, build.megabytes
                        ));
                        if self.runner.platform().starts_with("macos") {
                            text(ui, "Apple has not checked this Wine build, so macOS cannot vouch for it. Only continue if you accept that.");
                        }
                    }
                    text(ui, wine::advice(self.runner.platform()));
                    text(ui, "Wine is not a safety cage: a game in Wine can read your files like any other program.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let mut button = |label: &str, width: f32| {
                            theme::button(ui, &self.art, label, Vec2::new(width, 44.0), true, theme::ButtonSkin::Standard).clicked()
                        };
                        download = wine::build(self.runner.platform()).is_some() && button("Download Wine", 190.0);
                        settings = button("Settings", 150.0);
                        close = button("Not now", 150.0);
                    });
                });
            });
        if download || settings || close {
            self.runner.asking = None;
        }
        if download {
            self.download_wine(ctx);
        }
        if settings {
            self.settings_page = true;
        }
    }
}
