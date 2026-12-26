//! The launcher window as the approved redesign mockup (2026-10-30, v0.3.1): a navy top bar with the
//! small logo and plank tabs; Play = news and a play dock over full-window scenery;
//! Host = mode cards and fields beside a setup check; Settings in the same woodland panel.
use super::*;
use book::{Row, Tab};
use theme::Piece;

const INK: Color32 = theme::DARK_INK;
const TEAL_INK: Color32 = Color32::from_rgb(14, 95, 125);
const CHIP_H: f32 = 40.0;
const PLAY_H: f32 = 78.0;
const NEWS_H: f32 = 32.0;
const GAP: f32 = 10.0;
/// (R) On the disk: the game, the own world, and room to work in; elsewhere than on Windows Wine and its folder too.
#[cfg(windows)]
macro_rules! on_disk { () => { "6.5 GB" } }
#[cfg(not(windows))]
macro_rules! on_disk { () => { "8 GB" } }
const DOWNLOAD_SIZE: &str = concat!("About 3 GB to download, ", on_disk!(), " on your disk");
/// Keep the original content inset inside the brass corner caps.
pub(super) const PANEL_PAD: f32 = 36.0;
/// The play dock: realm chip, PLAY and the latest-news pill.
const DOCK_H: f32 = CHIP_H + GAP + PLAY_H + GAP + NEWS_H;

impl Launcher {
    pub(super) fn redesigned_ui(&mut self, ctx: &egui::Context) {
        let modal = self.show_update();
        egui::TopBottomPanel::top("rd-top")
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 12,
                right: 12,
                top: 10,
                bottom: 4,
            }))
            .show(ctx, |ui| {
                if modal { ui.disable(); }
                self.top_bar(ui)
            });
        egui::TopBottomPanel::bottom("rd-status")
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 18,
                right: 18,
                top: 2,
                bottom: 8,
            }))
            .show(ctx, |ui| {
                if modal { ui.disable(); }
                ui.horizontal_wrapped(|ui| {
                    let guide = theme::button(
                        ui,
                        &self.art,
                        "Get started",
                        Vec2::new(150.0, 44.0),
                        true,
                        theme::ButtonSkin::Standard,
                    );
                    if guide.clicked() {
                        self.welcome_open = true;
                    }
                    let staff = theme::button(
                        ui, &self.art, if self.admin_page { "Back to Play" } else { "Admin" },
                        Vec2::new(140.0, 44.0), true, theme::ButtonSkin::Standard,
                    );
                    self.record_focus(FocusTarget::Admin, &staff);
                    if staff.clicked() {
                        self.admin_page = !self.admin_page;
                        self.settings_page = false;
                        self.servers_page = false;
                        self.modding.page = false;
                        self.problem.page = false;
                        self.host_page = false;
                        self.realm_popup = false;
                    }
                    let report = theme::button(
                        ui, &self.art, "Report a problem", Vec2::new(190.0, 44.0), true, theme::ButtonSkin::Standard,
                    );
                    if report.clicked() {
                        self.admin_page = false;
                        self.settings_page = false;
                        self.servers_page = false;
                        self.modding.page = false;
                        self.host_page = false;
                        self.realm_popup = false;
                        self.problem.page = true;
                    }
                    // The intro line is what the guide explains; real news (errors, progress) still shows.
                    let loads = self.server_job.as_ref().is_some_and(|job| job.shown == self.message);
                    if loads {
                        // It changes all the time: one line in the room that is left, so that nothing moves.
                        let room = Vec2::new(ui.available_size_before_wrap().x, 44.0);
                        ui.allocate_ui_with_layout(room, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            // "Your world: 48%, 3 min left", or the end of it, or only the percents.
                            let end = self.message.rsplit(": ").next().unwrap_or_default();
                            let least = end.split(',').next().unwrap_or_default();
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let fits = |text: &&str| ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE).size().x < room.x;
                            let text = [self.message.as_str(), end].into_iter().find(fits).unwrap_or(least);
                            ui.add(egui::Label::new(RichText::new(text).color(Color32::WHITE)).truncate());
                        });
                    } else if self.message != INTRO {
                        ui.label(RichText::new(&self.message).color(Color32::WHITE));
                    }
                    if self.directx_missing {
                        ui.hyperlink_to(
                            "Get the DirectX End-User Runtime",
                            osfr_launcher::DIRECTX_RUNTIME_URL,
                        );
                    }
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 6,
                bottom: 4,
            }))
            .show(ctx, |ui| {
                if modal { ui.disable(); }
                if self.admin_page || self.settings_page {
                    let rect = ui.available_rect_before_wrap();
                    ui.painter().add(theme::panel_shape(&self.art, rect));
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(rect.shrink(PANEL_PAD)),
                        |ui| {
                            if self.admin_page {
                                let addr = self.local.as_ref().and_then(|realm| realm.admin_addr);
                                self.staff.show(ui, addr);
                            } else {
                                egui::ScrollArea::vertical().show(ui, |ui| self.settings_ui(ui));
                            }
                        },
                    );
                } else if self.servers_page {
                    self.servers_screen(ui);
                } else if self.modding.page {
                    self.mods_screen(ui);
                } else if self.problem.page {
                    self.report_screen(ui);
                } else if self.host_page {
                    self.host_screen(ui);
                } else {
                    self.play_screen(ui);
                }
            });
        if self.unprotected.is_some() {
            self.unprotected_window(ctx);
        } else if self.age.step.is_some() {
            self.age_window(ctx);
        } else if self.runner.asking() {
            self.wine_window(ctx);
        } else if self.runner.offering() {
            self.characters_window(ctx);
        } else if self.moving.open() {
            self.moving_window(ctx);
        } else if self.hosted_reports.open {
            self.reports_window(ctx);
        } else if modal {
            self.update_window(ctx);
        } else {
            // Asked before these windows take their Escape, which must not reach a question that comes after them.
            let free = self.news_open.is_none()
                && !self.join_open
                && self.removing.is_none()
                && !self.welcome_open
                && self.strangers.caution.is_none()
                && self.modding.offer.is_none();
            self.notes_window(ctx);
            self.join_window(ctx);
            self.remove_window(ctx);
            self.welcome_window(ctx);
            self.caution_window(ctx);
            self.offer_window(ctx);
            if free && self.host_internet && self.unlisted == Some(false) {
                self.unlisted_window(ctx);
            } else if free {
                self.count_window(ctx);
            }
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 96.0), egui::Sense::hover());
        self.art.piece(ui.painter(), Piece::TopBar, rect);
        let t = self.test_vine_growth.unwrap_or_else(|| (self.started.elapsed().as_secs_f32() / 1.5).min(1.0));
        self.art.canopy(ui.painter(), rect, 1.0 - (1.0 - t).powi(3));
        let inner = egui::Rect::from_min_max(
            rect.min + Vec2::new(26.0, 23.5),
            rect.max - Vec2::new(26.0, 9.0),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                let [w, h] = self.banner.size();
                let (logo, stamp) = ui.allocate_exact_size(
                    Vec2::new(52.0 * w as f32 / h as f32, 52.0),
                    egui::Sense::click(),
                );
                if stamp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.admin_page = false;
                    self.settings_page = false;
                    self.servers_page = false;
                    self.modding.page = false;
                    self.problem.page = false;
                    self.host_page = false;
                    self.parade = Some(ui.input(|i| i.time));
                }
                ui.painter()
                    .image(self.banner.id(), logo, theme::unit_uv(), Color32::WHITE);
                ui.add_space(14.0);
                let current = if self.admin_page {
                    4
                } else if self.settings_page {
                    2
                } else if self.servers_page {
                    3
                } else if self.modding.page {
                    5
                } else if self.problem.page {
                    6
                } else if self.host_page {
                    1
                } else {
                    0
                };
                // The row is as wide as the bar of a small window at most.
                let gaps = 4.0 * ui.spacing().item_spacing.x;
                let fit = ((ui.available_width() - gaps) / (3.0 * 104.0 + 2.0 * 142.0)).min(1.0);
                for (page, label) in [(0, "Play"), (1, "Host"), (3, "Servers"), (5, "Mods"), (2, "Settings")] {
                    let enabled = page != 1 || self.launcher_dir.is_some();
                    let tab = theme::button(
                        ui,
                        &self.art,
                        label,
                        Vec2::new(fit * if matches!(page, 2 | 3) { 142.0 } else { 104.0 }, 52.0),
                        enabled,
                        theme::ButtonSkin::Tab {
                            selected: current == page,
                        },
                    );
                    match page {
                        0 => self.record_focus(FocusTarget::RealmsTab, &tab),
                        2 => self.record_focus(FocusTarget::SettingsTab, &tab),
                        _ => {}
                    }
                    if tab.clicked() {
                        self.admin_page = false;
                        self.settings_page = page == 2;
                        self.host_page = page == 1;
                        self.servers_page = page == 3;
                        self.modding.page = page == 5;
                        self.problem.page = false;
                        if page == 5 {
                            self.open_mods();
                        }
                        if page == 3 {
                            self.refresh_servers(ui.ctx());
                        }
                    }
                }
            },
        );
    }

    fn play_screen(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, egui::Sense::hover());
        if full.width() >= 760.0 {
            let left = (full.width() * 0.33).clamp(280.0, 400.0);
            self.news_panel(
                ui,
                egui::Rect::from_min_size(full.min, Vec2::new(left, full.height())),
            );
            self.play_controls(
                ui,
                egui::Rect::from_min_max(
                    egui::pos2(full.min.x + left + 16.0, full.min.y),
                    full.max,
                ),
            );
        } else {
            self.play_controls(ui, full);
        }
    }

    fn news_panel(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        ui.painter().add(theme::panel_shape(&self.art, rect));
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(rect.shrink(PANEL_PAD)),
            |ui| {
                panel_title(ui, "News & updates");
                ui.add_space(6.0);
                if self.news.is_empty() {
                    ui.label(
                        RichText::new("News about new versions shows here when you are online.").color(Color32::WHITE),
                    );
                }
                // The cards scroll between the title and the GitHub bubble on the panel's own scroll bar.
                let list_h = ui.available_height() - 36.0 - 12.0;
                ui.scope(|ui| {
                    themed_scroll(ui);
                    egui::ScrollArea::vertical()
                        .max_height(list_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| self.news_cards(ui));
                });
                if self.patch_active() {
                    self.patch_progress_ui(ui);
                }
                self.github_bubble(ui);
            },
        );
    }

    /// Look up this PC's public IP in the background; the Host tab's field fills in when it answers.
    fn lookup_public_ip(&mut self, ctx: &egui::Context) {
        if self.ip_rx.is_some() || self.screenshot.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(osfr_launcher::release::public_ip().ok());
            ctx.request_repaint();
        });
        self.ip_rx = Some(rx);
    }

    /// v0.3.2: the choices players expect back next time, in `FreeRealmsExpanded/launcher.json` under
    /// `platform::config_home`.
    /// v0.3.4: through auth, so the folder is made private (and repaired) before launcher.json.
    pub(super) fn prefs_path() -> Option<std::path::PathBuf> {
        auth::ensure_app_directory()
            .ok()
            .map(|app| app.join("launcher.json"))
    }

    pub(super) fn prefs_json(&self) -> String {
        serde_json::json!({
            "client": self.client.trim(),
            "host": self.host,
            "host_internet": self.host_internet,
            "host_public": self.host_public.trim(),
            "list_realm": self.list_realm,
            "list_terms": if self.list_warned { osfr_launcher::directory::TERMS } else { "" },
            "unlisted": self.unlisted,
            "known_servers": self.strangers.known,
            osfr_launcher::age::FIELD: self.age.answer.map(|answer| answer.saved()),
            counting::FIELD: self.counting.asked,
            "server_mods": self.modding.saved(),
            "test_realm": self.test_realm,
            "realm_name": self.realm_name.trim(),
            "realm_description": self.realm_description.trim(),
            "kept_servers": self.book.saved(),
            "removed_servers": self.book.removed,
            "chosen_server": self.servers.get(self.selected).map_or("", |server| server.profile_id.trim()),
            "directory_url": self.directory_url.trim(),
            "download_pending": self.download_pending,
            "width": self.settings.width,
            "height": self.settings.height,
            "fill_screen": self.settings.fill,
            "window_fitted": !self.fit_window,
            "unknown_told": self.unknown_told,
            "original_files": self.original_files,
            "interface_size": self.interface_size.percent(),
            "controller": self.controller_on,
            "sandbox": self.sandbox,
            "wine": self.runner.choice.trim(),
        })
        .to_string()
    }

    pub(super) fn load_prefs(&mut self) {
        if self.screenshot.is_some() {
            return;
        }
        let prefs: serde_json::Value = Self::prefs_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        self.apply_prefs(&prefs);
        self.restore_servers(auth::profiles());
        self.restore_choice(&prefs["chosen_server"]);
    }

    /// The server chosen last, by its login: its place in the list changes with what was played.
    /// One that is not there any more leaves the own world chosen, and so does a "solo only" age answer.
    fn restore_choice(&mut self, saved: &serde_json::Value) {
        let chosen = saved.as_str().filter(|id| !id.is_empty() && !self.age.solo_only());
        if let Some(index) = chosen.and_then(|id| self.servers.iter().position(|s| s.profile_id == id)) {
            self.pick_server(index);
        }
        self.prefs_saved = self.prefs_json();
    }

    pub(super) fn apply_prefs(&mut self, prefs: &serde_json::Value) {
        self.fit_window = true;
        self.first_size = prefs["width"].is_null();
        self.unknown_told = prefs["unknown_told"].as_bool().unwrap_or(false);
        self.download_pending = prefs["download_pending"].as_bool().unwrap_or(false);
        if let (Some(width), Some(height)) = (
            prefs["width"].as_u64().and_then(|v| u32::try_from(v).ok()),
            prefs["height"].as_u64().and_then(|v| u32::try_from(v).ok()),
        ) {
            let settings = LaunchSettings { width, height, fill: prefs["fill_screen"].as_bool().unwrap_or(false) };
            if settings.validate().is_ok() {
                self.settings = settings;
                // The old default is fitted to the screen once; any other size is the player's.
                self.fit_window = settings == LaunchSettings::OLD_DEFAULT
                    && !prefs["window_fitted"].as_bool().unwrap_or(false);
            }
        }
        self.original_files = prefs["original_files"].as_bool().unwrap_or(false);
        self.interface_size = InterfaceSize::from_saved(prefs["interface_size"].as_u64());
        self.controller_on = prefs["controller"].as_bool().unwrap_or(self.controller_on);
        self.sandbox = prefs["sandbox"].as_bool().unwrap_or(true);
        let text_of = |key: &str| {
            prefs
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned()
        };
        self.client = text_of("client");
        self.runner.load(text_of("wine"));
        // v0.3.4: a moved launcher folder takes its own client/ when the saved one is gone.
        if let Some(beside) = self.launcher_dir.as_ref().map(|root| root.join("client")) {
            let beside = beside.display().to_string();
            if !self.download_pending && !client_folder_ok(&self.client) && client_folder_ok(&beside) {
                self.client = beside;
            }
        }
        self.host_public = text_of("host_public");
        // A host who ticked this before the warning, or before these terms, reads them first.
        self.list_warned = prefs["list_terms"] == osfr_launcher::directory::TERMS;
        self.list_realm = self.list_warned && prefs["list_realm"].as_bool().unwrap_or(false);
        // `list_realm` is saved as it is now, so what it was is kept apart.
        let was_listed = prefs["list_realm"] == true && prefs["host"] == true && prefs["host_internet"] == true;
        self.unlisted = prefs["unlisted"].as_bool().or(was_listed.then_some(false)).filter(|_| !self.list_warned);
        self.strangers.load(&prefs["known_servers"]);
        self.modding.load(&prefs["server_mods"]);
        self.test_realm = prefs
            .get("test_realm")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.realm_name = text_of("realm_name");
        self.realm_description = text_of("realm_description");
        self.directory_url = text_of("directory_url");
        self.book.load(&prefs["kept_servers"], &prefs["favorites"]);
        self.book.removed = serde_json::from_value(prefs["removed_servers"].clone()).unwrap_or_default();
        self.approved = self
            .launcher_dir
            .as_deref()
            .and_then(|root| LocalSettings::packaged(root).approved());
        self.host = prefs.get("host").and_then(|v| v.as_bool()).unwrap_or(false);
        self.host_internet = self.host
            && prefs
                .get("host_internet")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        if self.host && !self.host_internet {
            self.host_choices = osfr_launcher::local::host_addresses();
            self.host_address = self.host_choices.first().copied();
        }
        // Settings copied from the package later do not replace an answer given here.
        self.age.answer = self.age.answer.or_else(|| osfr_launcher::age::Answer::read(&prefs[osfr_launcher::age::FIELD]));
        self.counting.load(&prefs[counting::FIELD]);
        if self.age.solo_only() {
            self.solo_world();
        }
        self.prefs_saved = self.prefs_json();
    }

    /// Another launcher window may have asked for the age since: take its answer from `path`, launcher.json.
    pub(super) fn sync_age(&mut self, path: &Path) {
        use osfr_launcher::age::{self, Answer};
        let saved = std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        let saved = saved.and_then(|prefs| Answer::read(&prefs[age::FIELD]));
        let answer = Answer::of_two(self.age.answer, saved, age::today());
        if answer != self.age.answer {
            self.age.answer = answer;
            if self.age.solo_only() {
                self.solo_world();
            }
        }
    }

    fn solo_world(&mut self) {
        self.own_world();
        self.uncount_the_young();
    }

    /// Write the remembered choices when they change (a small file, replaced in one rename).
    pub(super) fn save_prefs(&mut self) {
        if self.screenshot.is_some() {
            return;
        }
        if self.prefs_json() == self.prefs_saved {
            return;
        }
        if let Some(path) = Self::prefs_path() {
            self.save_prefs_to(&path);
        }
        self.prefs_saved = self.prefs_json();
    }

    pub(super) fn save_prefs_to(&mut self, path: &Path) {
        self.sync_age(path);
        let temporary = path.with_extension("json.tmp");
        let _ = std::fs::write(&temporary, self.prefs_json()).and_then(|()| std::fs::rename(&temporary, path));
    }

    fn news_cards(&mut self, ui: &mut egui::Ui) {
        for item in self.news.clone() {
            let title = short_title(&item.title);
            let width = ui.available_width() - 68.0 - 16.0;
            let fit = |text: String, size: f32, ink: Color32, rows: usize| {
                let mut job = egui::text::LayoutJob::simple(text, egui::FontId::proportional(size), ink, width);
                job.wrap.max_rows = rows;
                ui.painter().layout_job(job)
            };
            // Every release has the project's name; the version and day are the news.
            let version = title.trim_start_matches("Free Realms Revival ");
            let tag = fit(format!("{} \u{b7} {}", version, item.date), 11.5, TEAL_INK, 1);
            let headline = if item.headline.is_empty() { title.clone() } else { item.headline.clone() };
            let line = fit(headline, 15.0, INK, 2);
            let height = 70.0_f32.max(14.0 + 18.0 + line.size().y + 14.0);
            let (card, response) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), height), egui::Sense::click());
            self.art.piece(ui.painter(), Piece::Card, card);
            let ring = egui::Rect::from_center_size(
                egui::pos2(card.left() + 36.0, card.center().y),
                Vec2::splat(46.0),
            );
            self.art.piece(ui.painter(), Piece::ThumbRing, ring);
            self.art.icon(ui.painter(), 2, ring.shrink(9.0));
            let text = egui::pos2(card.left() + 68.0, card.top() + 14.0);
            ui.painter().galley(text, tag, TEAL_INK);
            ui.painter().galley(text + Vec2::new(0.0, 18.0), line, INK);
            if response.clicked() {
                self.news_open = Some(item);
            }
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.add_space(6.0);
        }
    }

    /// A bubble sized to its contents, pinned to the bottom of the panel: the launcher's GitHub page.
    fn github_bubble(&mut self, ui: &mut egui::Ui) {
        let label = ui
            .painter()
            .layout_no_wrap("GitHub".into(), theme::display(17.0), INK);
        let size = Vec2::new(14.0 + 20.0 + 8.0 + label.size().x + 16.0, 36.0);
        let area = ui.max_rect();
        let pill = egui::Rect::from_min_size(
            egui::pos2(area.center().x - size.x / 2.0, area.bottom() - size.y),
            size,
        );
        let link = ui.interact(pill, ui.id().with("github-updates"), egui::Sense::click());
        let stroke = if link.hovered() || link.has_focus() {
            3.0_f32
        } else {
            2.0_f32
        };
        let painter = ui.painter();
        painter.rect(
            pill,
            size.y / 2.0,
            Color32::WHITE,
            egui::Stroke::new(stroke, TEAL_INK),
            egui::StrokeKind::Inside,
        );
        painter.image(
            self.art.github_mark().id(),
            egui::Rect::from_center_size(
                egui::pos2(pill.left() + 24.0, pill.center().y),
                Vec2::splat(20.0),
            ),
            theme::unit_uv(),
            INK,
        );
        painter.galley(
            egui::pos2(pill.left() + 42.0, pill.center().y - label.size().y / 2.0),
            label,
            INK,
        );
        if link.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(
                format!("https://github.com/{}", release::REPO),
            ));
        }
        link.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Take me to the GitHub page");
    }

    /// Join a friend's realm: paste the host's join details (or an address), check the fingerprint,
    /// pick a name. The same key-pair join as Settings, in one window.
    fn join_window(&mut self, ctx: &egui::Context) {
        if !self.join_open {
            return;
        }
        let screen = ctx.content_rect();
        // Only a server on ports of its own needs the account address.
        let own_ports = own_ports(&self.join_address, &self.join_broker);
        let width = (screen.width() - 80.0).min(640.0);
        // Why the last try did not work, right above the buttons. The window grows by it.
        let note = (!self.join_note.is_empty()).then(|| {
            let ink = Color32::from_rgb(255, 214, 120);
            let font = egui::FontId::proportional(15.0);
            ctx.fonts_mut(|f| f.layout(self.join_note.clone(), font, ink, width - 2.0 * PANEL_PAD))
        });
        let note_height = note.as_ref().map_or(0.0, |note| note.size().y + 10.0);
        let height = if own_ports { 560.0 } else { 496.0 } + note_height;
        // Escape on the warning above this window closes only the warning.
        let mut close = self.strangers.caution.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        egui::Area::new(egui::Id::new("rd-join"))
            .order(egui::Order::Foreground)
            .sense(egui::Sense::CLICK)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                // Tab stays in this window, and neither the shade nor the panel is a stop.
                ui.memory_mut(|memory| memory.set_modal_layer(ui.layer_id()));
                let scrim = ui.allocate_rect(screen, egui::Sense::CLICK);
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(170));
                close |= scrim.clicked();
                let panel = egui::Rect::from_center_size(
                    screen.center(),
                    Vec2::new(width, (screen.height() - 60.0).min(height)),
                );
                ui.allocate_rect(panel, egui::Sense::CLICK);
                ui.painter().add(theme::panel_shape(&self.art, panel));
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD)),
                    |ui| {
                        panel_title(ui, "Join a friend's realm");
                        let typed = self.join_fields();
                        // A small window scrolls the fields; the buttons below them stay in sight.
                        let style = ui.style().clone();
                        themed_scroll(ui);
                        let room = (ui.available_height() - 66.0 - note_height).max(60.0);
                        scrolled(ui, "join", egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(room), |ui| {
                        ui.set_style(style);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        let title = |ui: &mut egui::Ui, text: &str| {
                            ui.add_space(3.0);
                            ui.label(RichText::new(text).size(14.0).color(Color32::from_rgb(255, 236, 160))).id
                        };
                        ui.label(
                            RichText::new(
                                "Paste the join details your host copied, then pick your name there.",
                            )
                            .color(Color32::WHITE),
                        );
                        let size = Vec2::new(ui.available_width(), 34.0);
                        let name = title(ui, "Join details or realm address");
                        let address = theme::text_field(
                            ui,
                            &self.art,
                            &mut self.join_address,
                            "For example 203.0.113.7:20042",
                            size,
                            4096, // everything `freerealms-server invite` prints
                        ).labelled_by(name);
                        self.record_focus(FocusTarget::AddAddress, &address);
                        if address.changed() {
                            match split_join_details(&mut self.join_address, &mut self.join_identity) {
                                Pasted::Account(broker) => {
                                    self.join_broker = broker;
                                    self.join_broker_edited = true;
                                }
                                // Whole details without that line: the usual port, whatever stood here before.
                                Pasted::Details => self.join_broker_edited = false,
                                // Another computer's address: the account address before it is of no use.
                                Pasted::Address => {
                                    let other = self.join_address.trim().parse::<std::net::SocketAddr>().is_ok()
                                        && !same_host(&self.join_address, &self.join_broker);
                                    self.join_broker_edited &= !other;
                                }
                            }
                            if !self.join_broker_edited {
                                self.join_broker = default_broker(&self.join_address);
                            }
                            self.join_public_key = None;
                        }
                        let name = title(ui, "Server identity");
                        theme::text_field(
                            ui,
                            &self.art,
                            &mut self.join_identity,
                            "Comes with the join details, or Join asks the realm",
                            size,
                            64,
                        ).labelled_by(name);
                        let note = match parse_server_identity(&self.join_identity) {
                            Some(identity) => format!(
                                "Fingerprint {}: check it matches the one your host sees.",
                                short_fingerprint(&identity)
                            ),
                            None if cut_off(&self.join_identity) => CUT_OFF.into(),
                            None => "No identity yet: Join asks the realm for it.".into(),
                        };
                        ui.label(RichText::new(note).color(Color32::from_rgb(222, 222, 250)));
                        let name = title(ui, "Your name on that realm");
                        theme::text_field(
                            ui,
                            &self.art,
                            &mut self.join_handle,
                            "3-32 letters, digits, _ or -",
                            size,
                            32,
                        ).labelled_by(name);
                        let name = title(ui, "Name for this realm, if you like (only you see it)");
                        theme::text_field(
                            ui,
                            &self.art,
                            &mut self.join_own_name,
                            "For example Sam's realm",
                            size,
                            book::OWN_NAME,
                        ).labelled_by(name);
                        if own_ports {
                            let name = title(ui, "Account address");
                            let broker = theme::text_field(
                                ui,
                                &self.art,
                                &mut self.join_broker,
                                "Your host sees it with the join details",
                                size,
                                261,
                            ).labelled_by(name);
                            if broker.changed() {
                                self.join_broker_edited = !self.join_broker.trim().is_empty();
                            }
                        }
                        });
                        if let Some(note) = note {
                            ui.add_space(10.0);
                            let (rect, _) = ui.allocate_exact_size(note.size(), egui::Sense::hover());
                            ui.painter().galley(rect.min, note, Color32::WHITE);
                        }
                        if self.join_fields() != typed {
                            self.join_note.clear();
                        }
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            ui.add_space(((ui.available_width() - 160.0 - 12.0 - 130.0) / 2.0).max(0.0));
                            let ready = !self.join_address.trim().is_empty()
                                && self.join_handle.trim().len() >= 3
                                && self.screenshot.is_none();
                            if theme::button(
                                ui,
                                &self.art,
                                "Join",
                                Vec2::new(160.0, 50.0),
                                ready,
                                theme::ButtonSkin::Standard,
                            )
                            .clicked()
                                && self.join_realm()
                            {
                                close = true;
                            }
                            close |= theme::button(
                                ui,
                                &self.art,
                                "Cancel",
                                Vec2::new(130.0, 50.0),
                                true,
                                theme::ButtonSkin::Standard,
                            )
                            .clicked();
                        });
                    },
                );
            });
        if close {
            self.join_open = false;
            self.join_own_name.clear();
            self.join_note.clear();
        }
    }

    fn join_fields(&self) -> [String; 5] {
        [&self.join_address, &self.join_identity, &self.join_broker, &self.join_handle, &self.join_own_name].map(String::clone)
    }

    /// Join, and keep the reason for the Join window when it did not work. A question that opened
    /// instead (the age, a stranger's server) leaves no reason.
    pub(super) fn join_realm(&mut self) -> bool {
        self.join_note.clear();
        let before = std::mem::take(&mut self.message);
        let joined = self.try_join();
        if !joined && self.message.is_empty() {
            self.message = before;
        } else if !joined {
            self.join_note.clone_from(&self.message);
        }
        joined
    }

    /// Ask the realm for its identity when none was pasted, then make this PC's key for it. A bare
    /// address entry for the same realm (from older launchers) is replaced by the joined one.
    /// Nothing is sent to a stranger's server before the player has read the warning.
    fn try_join(&mut self) -> bool {
        if !self.age.allows(age_gate::Next::Join) {
            return false;
        }
        if cut_off(&self.join_identity) {
            self.message = CUT_OFF.into();
            return false;
        }
        if realm_address(&self.join_address).is_none() {
            self.message = BAD_ADDRESS.into();
            return false;
        }
        // Pasted details may name any account address: only the realm's own host may see the login.
        if !same_host(&self.join_address, &self.join_broker) {
            self.message = "The account address must be on the same computer as the realm address. Ask your host for the join details again.".into();
            return false;
        }
        let next = strangers::Next::Join;
        let pasted = parse_server_identity(&self.join_identity);
        if !self.strangers.may_connect(&self.join_broker, pasted, next) {
            return false;
        }
        if pasted.is_none() {
            // ponytail: one bounded exchange (2 s connect, 3 s reply) on the UI thread, as in Settings.
            match auth::fetch_identity(&self.join_broker) {
                Ok(identity) => {
                    self.join_identity = identity.iter().map(|b| format!("{b:02x}")).collect();
                }
                Err(error) => {
                    self.message = if matches!(error, auth::AuthError::ServerUnreachable | auth::AuthError::Timeout) && own_ports(&self.join_address, &self.join_broker) && !self.join_broker_edited {
                        format!("No answer at {}. This server uses ports of its own: ask your host for the whole join details, with the line \"Account address\", and paste them here.", self.join_broker)
                    } else {
                        auth_error_message(error)
                    };
                    return false;
                }
            }
        }
        let address = self.join_address.trim().to_owned();
        let identity = parse_server_identity(&self.join_identity);
        if !self.strangers.may_connect(&self.join_broker, identity, next)
            || !identity.is_some_and(|id| self.listing_proven(id))
        {
            return false;
        }
        let known = self.servers.iter().position(|s| {
            !s.profile_id.is_empty()
                && s.address == address
                && auth::load_profile(&s.profile_id)
                    .is_ok_and(|p| Some(p.server_identity) == identity && p.account_handle.eq_ignore_ascii_case(self.join_handle.trim()))
        });
        if let Some(index) = known {
            self.pick_server(index);
            // The details may name a new account address. One that was only guessed changes nothing:
            // the saved one may lead through a tunnel.
            let broker = self.join_broker.trim();
            let moved = self.join_broker_edited.then(|| auth::move_broker(&self.servers[index].profile_id, broker));
            if let Some(Err(error)) = moved {
                self.message = auth_error_message(error);
                return false;
            }
        } else {
            self.servers
                .retain(|s| !(s.profile_id.is_empty() && s.address == address));
            self.selected = self.selected.min(self.servers.len().saturating_sub(1));
            self.join_public_key = None;
            if !identity.is_some_and(|id| self.reuse_login(id)) {
                self.create_join_profile();
                if self.join_public_key.is_none() {
                    return false;
                }
            }
        }
        if let Some(identity) = identity {
            let own_name = std::mem::take(&mut self.join_own_name);
            let home = |index: usize| self.book.home(&self.servers[index].profile_id);
            let others = (0..self.servers.len()).filter(|index| home(*index) != home(self.selected));
            let taken: Vec<_> = others.map(|index| self.server_name(index).to_owned()).collect();
            self.book.call(&identity, &self.servers[self.selected].profile_id, &own_name, &taken);
        }
        // The next Join starts empty.
        for field in [&mut self.join_address, &mut self.join_identity, &mut self.join_broker, &mut self.join_handle] {
            field.clear();
        }
        self.join_broker_edited = false;
        self.realm_popup = false;
        // v0.3.4: Join goes straight in; the first login makes the account there.
        self.play();
        true
    }

    /// The name a server is listed under, or the one made when it was joined.
    fn server_name(&self, index: usize) -> &str {
        let server = &self.servers[index];
        self.book.name(&server.profile_id).unwrap_or(&server.name)
    }

    /// The player's name on a realm they joined: the login's label up to the server's code (`create_join_profile_with`).
    fn login_name(&self, profile_id: &str) -> Option<&str> {
        let (_, label) = self.profiles.iter().find(|(id, _)| id == profile_id && id != LOCAL_PROFILE)?;
        label.split(" (").next()
    }

    /// The code of the server a login is for, from the same label.
    fn login_code(&self, profile_id: &str) -> &str {
        let label = self.login_name(profile_id).map_or("", |handle| &profile_label(profile_id, &self.profiles)[handle.len()..]);
        label.strip_prefix(" (").and_then(|code| code.strip_suffix(')')).unwrap_or_default()
    }

    fn directory(&self) -> String {
        match self.directory_url.trim() {
            "" => osfr_launcher::directory::DIRECTORY_URL.to_owned(),
            url => url.to_owned(),
        }
    }

    /// A realm hosted here plays by the usual rules; a world that once had cheats on keeps its mark
    /// (`freerealms-server` and the gateway write it).
    fn hosted_rules(&self) -> osfr_launcher::rules::Rules {
        let mark = |root: &PathBuf| root.join("server").join("state").join("cheats-used.json").exists();
        osfr_launcher::rules::Rules::usual(self.launcher_dir.as_ref().is_some_and(mark))
    }

    /// Announce the hosted realm every minute while it runs (Internet hosting with List my realm on);
    /// the directory checks it through the realm's broker. Stopping takes it off the list.
    pub(super) fn start_announcer(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        self.stop_announcer();
        let Some(realm) = self
            .local
            .as_ref()
            .filter(|_| self.list_realm && self.host_internet && self.age.allows(age_gate::Next::List))
        else {
            return;
        };
        let Ok(public) = self.host_public.trim().parse::<std::net::IpAddr>() else {
            return;
        };
        let Some(seed) =
            listing_key_path().and_then(|path| osfr_launcher::local::server_identity(&path).ok())
        else {
            return;
        };
        let key = ed25519_dalek::SigningKey::from_bytes(&seed);
        let identity: String = realm.identity.iter().map(|b| format!("{b:02x}")).collect();
        let name = match self.realm_name.trim() {
            n if n.len() >= 3 => n.to_owned(),
            _ => "Free Realms realm".to_owned(),
        };
        let description = self.realm_description.trim().to_owned();
        let address =
            std::net::SocketAddr::new(public, osfr_launcher::local::LOGIN_PORT).to_string();
        let broker =
            std::net::SocketAddr::new(public, osfr_launcher::local::BROKER_PORT).to_string();
        let rules = self.hosted_rules();
        let base = self.directory();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let listing = osfr_launcher::directory::Announce {
                name: &name,
                description: &description,
                address: &address,
                broker: &broker,
                identity: &identity,
                rules,
            };
            let mut last = None;
            while !stopped.load(Ordering::SeqCst) {
                let now = osfr_launcher::directory::announce(&base, &key, &listing).err();
                if now != last {
                    let _ = tx.send(match &now {
                        None => "Your realm is listed in the Servers tab.".to_owned(),
                        Some(error) => format!("Server list: {error}"),
                    });
                    last = now;
                }
                for _ in 0..60 {
                    if stopped.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
            let _ = osfr_launcher::directory::delist(&base, &key, &identity);
        });
        self.announcer = Some(stop);
        self.announce_rx = Some(rx);
    }

    /// The lines for the "Add my server" form. The realm must run, so that GitHub can check it.
    fn copy_for_github(&mut self, ctx: &egui::Context) {
        if !self.age.allows(age_gate::Next::List) {
            return;
        }
        let public = self.host_public.trim().parse::<std::net::IpAddr>().ok();
        let seed = listing_key_path()
            .filter(|_| self.local.is_some())
            .and_then(|path| osfr_launcher::local::server_identity(&path).ok());
        self.message = match (&self.local, public, seed) {
            (Some(realm), Some(ip), Some(seed)) => {
                let at = |port| std::net::SocketAddr::new(ip, port).to_string();
                let identity: String = realm.identity.iter().map(|b| format!("{b:02x}")).collect();
                ctx.copy_text(osfr_launcher::directory::form_details(
                    &at(osfr_launcher::local::LOGIN_PORT),
                    &at(osfr_launcher::local::BROKER_PORT),
                    &identity,
                    &ed25519_dalek::SigningKey::from_bytes(&seed),
                    &self.hosted_rules(),
                ));
                "Copied. Press Add my server, paste it into the form, and leave your realm running."
            }
            _ => "Start hosting first (HOST & PLAY), then copy the details for GitHub.",
        }
        .into();
    }

    pub(super) fn stop_announcer(&mut self) {
        if let Some(stop) = self.announcer.take() {
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn refresh_servers(&mut self, ctx: &egui::Context) {
        if self.browser_rx.is_some() || self.screenshot.is_some() {
            return;
        }
        let (base, ctx) = (self.directory(), ctx.clone());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(osfr_launcher::directory::all_servers(&base));
            ctx.request_repaint();
        });
        self.browser_rx = Some(rx);
    }

    /// The Servers tab: listed realms, favorites and recently played ones, search, Join.
    fn servers_screen(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        ui.painter().add(theme::panel_shape(&self.art, rect));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(PANEL_PAD)), |ui| {
            panel_title(ui, "Servers");
            ui.label(RichText::new(strangers::NOTICE).size(14.0).color(Color32::from_rgb(255, 236, 160)));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 140.0).max(160.0);
                theme::text_field(ui, &self.art, &mut self.browser_search, "Search servers", Vec2::new(width, 40.0), 40);
                let refresh = theme::button(
                    ui,
                    &self.art,
                    "Refresh",
                    Vec2::new(124.0, 40.0),
                    self.browser_rx.is_none(),
                    theme::ButtonSkin::Standard,
                );
                if refresh.clicked() {
                    self.refresh_servers(ui.ctx());
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (tab, label, width) in [
                    (Tab::All, "All servers", 140.0),
                    (Tab::Favorites, "Favorites", 130.0),
                    (Tab::Recent, "Recently played", 180.0),
                ] {
                    let skin = theme::ButtonSkin::Tab { selected: self.book.tab == tab };
                    if theme::button(ui, &self.art, label, Vec2::new(width, 40.0), true, skin).clicked() {
                        self.book.tab = tab;
                    }
                }
                if self.book.tab == Tab::Recent && self.book.any_recent() {
                    let clear = theme::button(
                        ui,
                        &self.art,
                        "Clear",
                        Vec2::new(90.0, 40.0),
                        true,
                        theme::ButtonSkin::Standard,
                    );
                    if clear.on_hover_text("Forget which servers you played on. Favorites stay.").clicked() {
                        self.book.forget_recent();
                    }
                }
            });
            ui.add_space(8.0);
            let rows = self.book.rows(&self.browser, &self.browser_search);
            let now = book::now();
            for problem in &self.browser_problems {
                ui.label(RichText::new(problem).size(14.0).color(Color32::WHITE));
            }
            if rows.is_empty() {
                let note = if !self.browser_search.trim().is_empty() {
                    "No servers match your search."
                } else if self.book.tab == Tab::Recent {
                    "Servers you play on show up here, also the ones you join with a friend's details."
                } else if self.browser_rx.is_some() {
                    "Loading servers..."
                } else if self.book.tab == Tab::Favorites {
                    "No favorites yet. Press the star beside a server to keep it here."
                } else {
                    "No servers are listed right now. To add yours, see the Host tab."
                };
                ui.label(RichText::new(note).color(Color32::WHITE));
            }
            ui.scope(|ui| {
                themed_scroll(ui);
                egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                    for Row { listing, favorite, played, listed } in rows {
                        let (row, _) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width(), if listing.rules.is_some() { 84.0 } else { 64.0 }), egui::Sense::hover());
                        self.art.piece(ui.painter(), Piece::Card, row);
                        let dot = egui::Rect::from_center_size(
                            egui::pos2(row.left() + 32.0, row.center().y),
                            Vec2::splat(32.0),
                        );
                        let star = ui.interact(dot, ui.id().with(("favorite", &listing.identity)), egui::Sense::click());
                        let grown = if star.hovered() || star.has_focus() { 15.0 } else { 13.0 };
                        book::star(ui.painter(), dot.center(), grown, favorite);
                        if star.clicked() {
                            self.book.toggle(&listing);
                        }
                        let hint = if favorite { "Remove from favorites" } else { "Add to favorites" };
                        star.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, favorite, hint));
                        star.on_hover_text(hint);
                        // Two lines each side: name and description, then who listed it and whether it is up.
                        let line = |text: &str, font, color, width: f32| {
                            let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
                            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                            ui.painter().layout_job(job)
                        };
                        let (left, right) = (row.left() + 58.0, row.right() - 146.0);
                        let small = || egui::FontId::proportional(13.0);
                        let source = match listing.owner.as_str() {
                            _ if self.book.tab == Tab::Recent => book::when(played, now),
                            "" if !listed => "Saved by you".to_owned(),
                            "" => "Live list".to_owned(),
                            owner => format!("GitHub: {owner}"),
                        };
                        let status = match listing.online {
                            // The lists may still come in, or one of them did not.
                            _ if !listed && (self.browser_rx.is_some() || !self.browser_problems.is_empty()) => "Not checked lately",
                            _ if !listed => "Not on the public list",
                            _ if listing.stale => "Offline for weeks",
                            Some(true) => "Online",
                            Some(false) => "Offline",
                            None => "Not checked lately",
                        };
                        let status = match listing.region.as_str() {
                            "" => status.to_owned(),
                            region => format!("{region} \u{b7} {status}"),
                        };
                        let half = ((right - left) * 0.4).min(210.0);
                        let mut taken = 0.0_f32;
                        for (text, y) in [(source, 15.0), (status, 37.0)] {
                            let text = line(&text, small(), TEAL_INK, half);
                            taken = taken.max(text.size().x);
                            ui.painter().galley(egui::pos2(right - text.size().x, row.top() + y), text, INK);
                        }
                        let detail = if listing.description.is_empty() { &listing.address } else { &listing.description };
                        let room = right - left - taken - 16.0;
                        for (text, y) in [
                            (line(&listing.name, theme::display(17.0), INK, room), 12.0),
                            (line(detail, small(), TEAL_INK, room), 37.0),
                        ] {
                            ui.painter().galley(egui::pos2(left, row.top() + y), text, INK);
                        }
                        if let Some(rules) = &listing.rules {
                            let said = line(&format!("The host says: {}", rules.label()), small(), INK, right - left);
                            let at = egui::Rect::from_min_size(egui::pos2(left, row.top() + 58.0), said.size());
                            ui.painter().galley(at.min, said, INK);
                            ui.interact(at, ui.id().with(("rules", &listing.identity)), egui::Sense::hover())
                                .on_hover_text("Nobody checks this. A changed server can say anything about itself.");
                        }
                        let join_rect = egui::Rect::from_min_size(
                            egui::pos2(row.right() - 134.0, row.center().y - 21.0),
                            Vec2::new(116.0, 42.0),
                        );
                        let join = ui.put(join_rect, |ui: &mut egui::Ui| {
                            theme::button(ui, &self.art, "Join", Vec2::new(116.0, 42.0), true, theme::ButtonSkin::Standard)
                        });
                        // Played before at this address: the login is there, so go straight in.
                        let known = self.book.profile(&listing.identity).and_then(|id| {
                            self.servers.iter().position(|s| s.profile_id == id && s.address == listing.address)
                        });
                        if let (true, Some(index)) = (join.clicked(), known) {
                            self.selected = index;
                            self.servers_page = false;
                            self.play();
                        } else if join.clicked() {
                            self.join_address = listing.address.clone();
                            self.join_identity = listing.identity.clone();
                            self.join_broker = listing.broker.clone();
                            self.join_broker_edited = true;
                            self.join_proof = (!listing.listing_key.is_empty())
                                .then(|| (listing.identity.clone(), listing.listing_key.clone()));
                            self.open_join();
                        }
                        ui.add_space(6.0);
                    }
                });
            });
        });
    }

    /// The sandbox could not be set up for someone else's realm: the player decides, and nothing
    /// runs until they do.
    pub(super) fn unprotected_window(&mut self, ctx: &egui::Context) {
        let Some((realm, error)) = self.unprotected.clone() else { return };
        let size = (ctx.content_rect().size() - Vec2::splat(48.0)).min(Vec2::new(620.0, 360.0));
        let mut answer = None;
        egui::Modal::new(egui::Id::new("rd-unprotected"))
            .backdrop_color(Color32::from_black_alpha(170))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let (panel, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().add(theme::panel_shape(&self.art, panel));
                let inner = egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD));
                ui.scope_builder(inner, |ui| {
                    panel_title(ui, "Play without protection?");
                    ui.add_space(6.0);
                    let text = |t: String| RichText::new(t).color(Color32::WHITE);
                    ui.label(text(error));
                    ui.add_space(6.0);
                    ui.label(text(format!(
                        "Without it, whoever runs {realm} could use a flaw in this old game to read or change the files on your computer. Only continue if you know and trust the host."
                    )));
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        for (label, play) in [("Don't play", false), ("Play without protection", true)] {
                            let skin = theme::ButtonSkin::Standard;
                            if theme::button(ui, &self.art, label, Vec2::new(230.0, 44.0), true, skin).clicked() {
                                answer = Some(play);
                            }
                        }
                    });
                });
            });
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            answer = Some(false);
        }
        if let Some(play) = answer {
            self.unprotected = None;
            // Only for the realm the question named.
            if play && self.servers[self.selected].address == realm {
                self.play_with(true);
            }
        }
    }

    fn update_window(&mut self, ctx: &egui::Context) {
        let Some(offer) = self.launcher_update.as_ref() else { return };
        let installing = self.update_installing();
        let size = (ctx.content_rect().size() - Vec2::splat(48.0)).min(Vec2::new(660.0, 490.0));
        let mut update = false;
        let mut later = false;
        egui::Modal::new(egui::Id::new("rd-launcher-update"))
            .backdrop_color(Color32::from_black_alpha(170))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let (panel, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().add(theme::panel_shape(&self.art, panel));
                ui.scope_builder(egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD)), |ui| {
                    panel_title(ui, &format!("Launcher {} is available", offer.tag));
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!(
                        "You have v{}. We recommend updating. Update now downloads the signed release, verifies it, and restarts the launcher.",
                        env!("CARGO_PKG_VERSION")
                    )).color(Color32::WHITE));
                    ui.add_space(4.0);
                    let body_h = (ui.available_height() - 66.0).max(30.0);
                    ui.scope(|ui| {
                        themed_scroll(ui);
                        let salt = if matches!(offer.state, UpdateState::Failed(_)) { "launcher-failed" } else { "launcher-notes" };
                        let area = egui::ScrollArea::vertical().max_height(body_h).auto_shrink([false, false]);
                        scrolled(ui, salt, area, |ui| {
                                if let UpdateState::Failed(error) = &offer.state {
                                    ui.label(RichText::new(format!("Could not update: {error}")).strong().color(Color32::WHITE));
                                    ui.label("Try again, or download the launcher from its official release page into a writable folder.");
                                    let link = ui.hyperlink_to("Open official release page", format!(
                                        "https://github.com/{}/releases/tag/{}", release::LAUNCHER_REPO, offer.tag
                                    ));
                                    theme::focus_outline(ui, &link);
                                }
                                ui.label(RichText::new("Release notes").strong().color(Color32::WHITE));
                                if offer.notes.trim().is_empty() {
                                    ui.label("No release notes were posted for this version.");
                                } else {
                                    notes_text(ui, &offer.notes);
                                }
                            });
                    });
                    ui.add_space(8.0);
                    if installing {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Updating the launcher. It will restart automatically.").color(Color32::WHITE));
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.add_space(((ui.available_width() - 348.0) / 2.0).max(0.0));
                            let label = if matches!(offer.state, UpdateState::Failed(_)) { "Try again" } else { "Update now" };
                            update = theme::button(ui, &self.art, label, Vec2::new(190.0, 50.0), true, theme::ButtonSkin::Play).clicked();
                            later = theme::button(ui, &self.art, "Later", Vec2::new(150.0, 50.0), true, theme::ButtonSkin::Standard).clicked();
                        });
                    }
                });
            });
        if update {
            self.start_launcher_update(ctx);
        } else if !installing && (later || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))) {
            self.update_later = self.launcher_update.take().map(|offer| offer.tag);
        }
    }

    fn welcome_window(&mut self, ctx: &egui::Context) {
        if !self.welcome_open
            || self.news_open.is_some()
            || self.join_open
        {
            return;
        }
        let screen = ctx.content_rect();
        let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        egui::Area::new(egui::Id::new("rd-welcome"))
            .order(egui::Order::Foreground)
            .sense(egui::Sense::CLICK)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.memory_mut(|memory| memory.set_modal_layer(ui.layer_id())); // as in Join
                ui.allocate_rect(screen, egui::Sense::CLICK);
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(170));
                let panel = egui::Rect::from_center_size(
                    screen.center(),
                    Vec2::new(
                        (screen.width() - 80.0).min(660.0),
                        (screen.height() - 80.0).min(440.0),
                    ),
                );
                ui.allocate_rect(panel, egui::Sense::CLICK);
                ui.painter().add(theme::panel_shape(&self.art, panel));
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD)),
                    |ui| {
                        panel_title(ui, "Hello, Free Realmers!");
                        ui.add_space(8.0);
                        let body_h = ui.available_height() - 68.0;
                        ui.scope(|ui| {
                            themed_scroll(ui);
                            let area = egui::ScrollArea::vertical().max_height(body_h).auto_shrink([false, false]);
                            scrolled(ui, "welcome", area, |ui| notes_text(ui, WELCOME));
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            let width = 190.0 + 150.0 + 150.0 + 2.0 * 12.0;
                            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                            let button = |ui: &mut egui::Ui, art, label, w| {
                                theme::button(
                                    ui,
                                    art,
                                    label,
                                    Vec2::new(w, 50.0),
                                    true,
                                    theme::ButtonSkin::Standard,
                                )
                                .clicked()
                            };
                            if button(ui, &self.art, "Go to Settings", 190.0) {
                                self.admin_page = false;
                                self.settings_page = true;
                                self.modding.page = false;
                                self.problem.page = false;
                                self.host_page = false;
                                self.servers_page = false;
                                close = true;
                            }
                            if button(ui, &self.art, "Full guide", 150.0) {
                                self.news_open = Some(guide_item());
                                close = true;
                            }
                            close |= button(ui, &self.art, "Let's play!", 150.0);
                        });
                    },
                );
            });
        if close {
            self.welcome_open = false;
        }
    }

    fn notes_window(&mut self, ctx: &egui::Context) {
        let Some(item) = self.news_open.clone() else {
            return;
        };
        let screen = ctx.content_rect();
        let mut close = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        egui::Area::new(egui::Id::new("rd-notes"))
            .order(egui::Order::Foreground)
            .sense(egui::Sense::CLICK)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.memory_mut(|memory| memory.set_modal_layer(ui.layer_id())); // as in Join
                let scrim = ui.allocate_rect(screen, egui::Sense::CLICK);
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(170));
                close |= scrim.clicked();
                let panel = egui::Rect::from_center_size(
                    screen.center(),
                    Vec2::new(
                        (screen.width() - 80.0).min(760.0),
                        (screen.height() - 80.0).min(640.0),
                    ),
                );
                // The panel takes its own clicks so only the scrim closes the window.
                ui.allocate_rect(panel, egui::Sense::CLICK);
                ui.painter().add(theme::panel_shape(&self.art, panel));
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD)),
                    |ui| {
                        panel_title(ui, &short_title(&item.title));
                        if !item.date.is_empty() {
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(&item.date)
                                        .color(Color32::from_rgb(222, 222, 250)),
                                );
                            });
                        }
                        ui.add_space(8.0);
                        let body_h = ui.available_height() - 52.0 - 12.0;
                        ui.scope(|ui| {
                            themed_scroll(ui);
                            let area = egui::ScrollArea::vertical().max_height(body_h).auto_shrink([false, false]);
                            scrolled(ui, "notes", area, |ui| notes_text(ui, &item.body));
                        });
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            let github = !item.url.is_empty();
                            let width = if github { 190.0 + 12.0 + 130.0 } else { 130.0 };
                            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
                            if github
                                && theme::button(
                                    ui,
                                    &self.art,
                                    "Open on GitHub",
                                    Vec2::new(190.0, 50.0),
                                    true,
                                    theme::ButtonSkin::Standard,
                                )
                                .clicked()
                            {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(&item.url));
                            }
                            close |= theme::button(
                                ui,
                                &self.art,
                                "Close",
                                Vec2::new(130.0, 50.0),
                                true,
                                theme::ButtonSkin::Standard,
                            )
                            .clicked();
                        });
                    },
                );
            });
        if close {
            self.news_open = None;
        }
    }

    pub(crate) fn open_cheats(&mut self) {
        self.staff.open_cheats();
        self.admin_page = true;
        self.settings_page = false;
        self.servers_page = false;
        self.modding.page = false;
        self.problem.page = false;
        self.host_page = false;
        self.realm_popup = false;
    }

    /// Cheats belong to this PC's own world, so the button hides while another server is chosen.
    fn cheats_button(&mut self, ui: &mut egui::Ui, scene: egui::Rect) {
        let own = self.local.is_some()
            || self.servers.get(self.selected).is_some_and(Server::is_local);
        // In a small window the chooser reaches under it.
        if !own || self.realm_popup && scene.width() < 640.0 {
            return;
        }
        let size = Vec2::new(150.0, 50.0);
        let rect = egui::Rect::from_min_size(scene.right_top() + Vec2::new(-size.x - 12.0, 12.0), size);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            let cheats = theme::button(ui, &self.art, "Cheats", size, true, theme::ButtonSkin::Standard);
            self.record_focus(FocusTarget::Cheats, &cheats);
            if cheats.clicked() {
                self.open_cheats();
            }
        });
    }

    fn play_controls(&mut self, ui: &mut egui::Ui, scene: egui::Rect) {
        let dock_w = (scene.width() * 0.77).clamp(320.0, 440.0).min(scene.width());
        let bottom = scene.bottom() - 26.0;
        // Only the empty sky above the dock accepts magic. No input reaches through a chooser.
        if !self.realm_popup && self.client_job.is_none() && !self.download_preview {
            let sky = egui::Rect::from_min_max(scene.min, egui::pos2(scene.right(), bottom - DOCK_H));
            let time = ui.input(|i| i.time);
            let tap = ui.interact(sky, ui.id().with("fireflies"), egui::Sense::click());
            if tap.clicked() {
                self.sparkle = tap.interact_pointer_pos().map(|p| (p, time));
            }
            if let Some((point, start)) = self.sparkle {
                let t = (time - start) as f32;
                if t < 1.0 {
                    let p = ui.painter().with_clip_rect(sky);
                    for i in 0..15 {
                        let angle = i as f32 * 2.4;
                        let at = point + Vec2::angled(angle) * (t.sqrt() * (25 + 5 * i) as f32) - Vec2::Y * (24.0 * t);
                        let color = if i % 2 == 0 { Color32::from_rgb(255, 233, 105) } else { Color32::from_rgb(148, 248, 247) };
                        let r = (1.0 - t) * (5.0 + (angle + t * 18.0).sin() * 2.0);
                        p.circle_filled(at, r * 1.8, color.gamma_multiply(0.17));
                        for v in [Vec2::X * r, Vec2::Y * r] {
                            p.line_segment([at - v, at + v], egui::Stroke::new(1.8_f32, color));
                        }
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(33));
                } else {
                    self.sparkle = None;
                }
            }
            if let Some(start) = self.parade {
                if time - start < 9.0 && sky.height() >= 108.0 {
                    let rail = egui::Rect::from_min_size(sky.left_bottom() - Vec2::Y * 6.0, Vec2::new(sky.width(), 1.0));
                    for who in [1, 0] {
                        self.trail.run(ui, rail, who, time);
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(33));
                } else {
                    self.parade = None;
                }
            }
        }
        let dock = egui::Rect::from_min_max(
            egui::pos2(scene.center().x - dock_w / 2.0, bottom - DOCK_H),
            egui::pos2(scene.center().x + dock_w / 2.0, bottom),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(dock)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if self.client_job.is_some() || self.download_preview {
                    self.download_dock(ui, dock_w);
                } else if self.needs_client() && !self.patch_active() {
                    self.install_controls(ui, dock_w);
                } else {
                    self.play_dock_v2(ui, dock_w);
                }
            },
        );
        // In the strip under the dock, where nothing else stands.
        let version = concat!("Launcher ", env!("CARGO_PKG_VERSION"));
        let version = ui.painter().layout_no_wrap(version.into(), egui::FontId::proportional(13.0), Color32::WHITE);
        let pill = egui::Rect::from_min_size(scene.right_bottom() - version.size() - Vec2::new(24.0, 6.0), version.size() + Vec2::new(16.0, 4.0));
        ui.painter().rect_filled(pill, 8, Color32::from_rgb(13, 34, 56));
        ui.painter().galley(pill.min + Vec2::new(8.0, 2.0), version, Color32::WHITE);
        self.cheats_button(ui, scene);
        if self.realm_popup && self.client_job.is_none() && !self.needs_client() {
            self.realm_chooser(ui, scene);
        }
    }

    /// The game was here, and its folder was moved or deleted. The characters are in the own world, not in there.
    fn missing_game(&self) -> Option<String> {
        let folder = self.client.trim();
        if folder.is_empty() || self.download_pending || client_folder_ok(folder) {
            return None;
        }
        let safe = self.launcher_dir.as_ref().is_some_and(|root| osfr_launcher::bring::has_world(root));
        Some(format!(
            "The game is missing from its folder: {folder}. {}Move it back, or download the game again (about 3 GB).",
            if safe { "Your characters are safe. " } else { "" }
        ))
    }

    fn install_controls(&mut self, ui: &mut egui::Ui, width: f32) {
        let paused = self.download_pending;
        ui.add_space(CHIP_H + GAP);
        if let Some(text) = self.missing_game().or((!paused).then(|| DOWNLOAD_SIZE.to_owned())) {
            // Right above the button, up into the sky as far as the folder's name needs.
            let galley = ui.painter().layout(text, egui::FontId::proportional(15.0), Color32::WHITE, width - 32.0);
            let foot = egui::pos2(ui.max_rect().center().x, ui.cursor().top() - GAP);
            let half = galley.size().x / 2.0 + 16.0;
            let card = egui::Rect::from_min_max(foot - Vec2::new(half, galley.size().y + 20.0), foot + Vec2::X * half);
            ui.painter().rect_filled(card, 14, Color32::from_rgb(13, 34, 56));
            ui.painter().galley(card.min + Vec2::new(16.0, 10.0), galley, Color32::WHITE);
        }
        let label = if paused {
            "RESUME DOWNLOAD"
        } else {
            "DOWNLOAD CLIENT"
        };
        let ready = self.launcher_dir.is_some()
            && self.pending.is_none()
            && self.pending_local.is_none()
            && self.child.is_none()
            && !self.play_after_server;
        let button = theme::button(
            ui,
            &self.art,
            label,
            Vec2::new(width, PLAY_H),
            ready,
            theme::ButtonSkin::Play,
        );
        self.record_focus(FocusTarget::Play, &button);
        if self.focus_play_on_start && !self.focus_play_requested {
            button.request_focus();
            self.focus_play_requested = true;
        }
        if button.clicked() {
            self.start_client_download();
        }
        ui.add_space(GAP);
        let hint = "Already installed? Choose folder";
        let choose = ui.add(
            egui::Button::new(
                RichText::new(hint)
                    .font(theme::display(16.0))
                    .color(Color32::WHITE),
            )
            .fill(Color32::from_rgb(13, 34, 56))
            .corner_radius(16)
            .min_size(Vec2::new(268.0, NEWS_H)),
        );
        self.record_focus(FocusTarget::ClientFolder, &choose);
        if choose.clicked() {
            self.settings_page = true;
        }
    }

    fn play_dock_v2(&mut self, ui: &mut egui::Ui, width: f32) {
        let name = match self.servers.get(self.selected) {
            Some(_) => self.server_name(self.selected).to_owned(),
            None => String::new(),
        };
        // Realm chip: a white pill sized to its text, 14 points of side padding (contrast.py).
        let mut job = egui::text::LayoutJob::simple_singleline(name, theme::display(16.0), INK);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width - 130.0);
        let name = ui.painter().layout_job(job);
        let change = ui
            .painter()
            .layout_no_wrap("Change".into(), theme::display(16.0), TEAL_INK);
        let chip_w = 14.0 + 16.0 + 8.0 + name.size().x + 24.0 + change.size().x + 16.0;
        let (chip, _) = ui.allocate_exact_size(Vec2::new(chip_w, CHIP_H), egui::Sense::hover());
        let painter = ui.painter().clone();
        painter.rect(
            chip,
            CHIP_H / 2.0,
            Color32::WHITE,
            egui::Stroke::new(2.0_f32, TEAL_INK),
            egui::StrokeKind::Inside,
        );
        self.art.pip(
            &painter,
            0,
            egui::Rect::from_center_size(
                egui::pos2(chip.left() + 22.0, chip.center().y),
                Vec2::splat(16.0),
            ),
        );
        painter.galley(
            egui::pos2(chip.left() + 38.0, chip.center().y - name.size().y / 2.0),
            name,
            INK,
        );
        let link = egui::Rect::from_min_max(
            egui::pos2(chip.right() - change.size().x - 28.0, chip.top()),
            chip.right_bottom(),
        );
        let response = ui.interact(link, ui.id().with("realm-change"), egui::Sense::click());
        let at = egui::pos2(link.left() + 12.0, chip.center().y - change.size().y / 2.0);
        if response.hovered() || response.has_focus() {
            let y = at.y + change.size().y;
            painter.line_segment(
                [egui::pos2(at.x, y), egui::pos2(at.x + change.size().x, y)],
                egui::Stroke::new(2.0_f32, TEAL_INK),
            );
        }
        painter.galley(at, change, TEAL_INK);
        if response.clicked() {
            self.realm_popup = !self.realm_popup;
        }
        ui.add_space(GAP);
        let cancels = self.start_is_slow();
        // Only the player's own world waits for its files.
        let own = self.own_selected();
        let world = self.server_job.as_ref().filter(|_| own);
        let pausing = world.is_some_and(|job| job.cancel.load(Ordering::Relaxed));
        let pauses = !pausing && world.is_some_and(ServerJob::downloads);
        let label = if self.child.is_some() {
            "GAME RUNNING"
        } else if cancels {
            "CANCEL"
        } else if self.start_is_stopping() {
            "STOPPING..."
        } else if self.pending.is_some() || self.pending_local.is_some() {
            "PREPARING..."
        } else if self.patch_job.is_some() || self.patch_preview {
            "PATCHING..."
        } else if pausing {
            "PAUSING..."
        } else if pauses {
            "PAUSE DOWNLOAD"
        } else if let Some(job) = world {
            // A79: PLAY waits for the server job; say so on the button, not only in the status line.
            if job.had_server {
                "CHECKING..."
            } else {
                "DOWNLOADING..."
            }
        } else {
            "PLAY NOW!"
        };
        let ready = self.pending.is_none()
            && self.pending_local.is_none()
            && self.child.is_none()
            && world.is_none()
            && !self.moving.busy()
            && self.patch_allows_play()
            && (self.screenshot.is_none() || self.focus_play_on_start);
        let play = theme::button(
            ui,
            &self.art,
            label,
            Vec2::new(width, PLAY_H),
            ready || cancels || pauses,
            theme::ButtonSkin::Play,
        );
        self.record_focus(FocusTarget::Play, &play);
        if self.focus_play_on_start && !self.focus_play_requested {
            ui.ctx().memory_mut(|memory| memory.request_focus(play.id));
            self.focus_play_requested = true;
        }
        if play.clicked() {
            if cancels {
                self.cancel_start();
            } else if pauses {
                self.pause_world();
            } else {
                self.play_selected();
            }
        }
        ui.add_space(GAP);
        let news = self
            .news
            .first()
            .map(|n| {
                if n.headline.is_empty() {
                    n.title.clone()
                } else {
                    n.headline.clone()
                }
            })
            .unwrap_or_else(|| "Welcome to Free Realms Revival".into());
        let mut job = egui::text::LayoutJob::default();
        job.append(
            "Latest news:  ",
            0.0,
            egui::TextFormat::simple(theme::display(15.0), Color32::from_rgb(188, 221, 62)),
        );
        job.append(
            &news,
            0.0,
            egui::TextFormat::simple(egui::FontId::proportional(15.0), Color32::WHITE),
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width - 32.0);
        let galley = ui.painter().layout_job(job);
        let (pill, _) = ui.allocate_exact_size(
            Vec2::new(galley.size().x + 32.0, NEWS_H),
            egui::Sense::hover(),
        );
        ui.painter().rect(
            pill,
            NEWS_H / 2.0,
            Color32::from_rgb(13, 34, 56),
            egui::Stroke::new(2.0_f32, Color32::from_rgb(58, 107, 152)),
            egui::StrokeKind::Inside,
        );
        ui.painter()
            .galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }

    fn realm_chooser(&mut self, ui: &mut egui::Ui, scene: egui::Rect) {
        let rect = egui::Rect::from_min_size(
            scene.min + Vec2::new(16.0, 16.0),
            Vec2::new(scene.width().min(468.0) - 32.0, (scene.height() - 32.0).clamp(300.0, 350.0)),
        );
        // Just opened, the list shows the chosen realm.
        let pass = ui.ctx().cumulative_pass_nr();
        let last = ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Option<u64>>(egui::Id::new("rd-realms-pass")).replace(pass));
        let opened = last.is_none_or(|last| last + 1 < pass);
        // Escape belongs to a window or a menu above the list first.
        let below = ui.memory(|memory| memory.top_modal_layer().is_some()) || egui::Popup::is_any_open(ui.ctx());
        if !below && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.realm_popup = false;
        }
        egui::Area::new(egui::Id::new("rd-realms"))
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                ui.painter().add(theme::panel_shape(&self.art, rect));
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(rect.shrink(PANEL_PAD)),
                    |ui| {
                        panel_title(ui, "Choose a realm");
                        let style = ui.style().clone();
                        themed_scroll(ui);
                        egui::ScrollArea::vertical().id_salt("realms").auto_shrink([false, false]).max_height(rect.height() - 200.0).show(ui, |ui| {
                        ui.set_style(style);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let codes: Vec<&str> = self.servers.iter().map(|server| self.login_code(&server.profile_id)).collect();
                        let (mut picked, mut rows) = (None, Vec::new());
                        for index in 0..self.servers.len() {
                            let mut text = egui::text::LayoutJob::default();
                            let font = egui::TextStyle::Button.resolve(ui.style());
                            let small = egui::FontId::proportional(12.0);
                            let (whole, server) = (self.server_name(index), &self.servers[index]);
                            let handle = &self.login_name(&server.profile_id).map(|handle| format!("as {handle}")).unwrap_or_default();
                            // As much of the code as tells the servers apart. All of it is in the box below.
                            let bare = whole.strip_suffix(&format!(" ({})", codes[index])).filter(|_| !codes[index].is_empty());
                            let code = &bare.map(|_| format!(" ({})", short_code(codes[index], &codes))).unwrap_or_default();
                            let name = bare.unwrap_or(whole);
                            // The name gets shorter first, before the code and the player's name.
                            let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x - 10.0;
                            let name = ui.fonts_mut(|fonts| {
                                let room = room - text_width(fonts, code, &font) - text_width(fonts, handle, &small);
                                shortened(fonts, name, &font, room.max(24.0))
                            });
                            text.append(&(name + code), 0.0, egui::TextFormat::simple(font, Color32::WHITE));
                            if !handle.is_empty() {
                                text.append(handle, 8.0, egui::TextFormat::simple(small, Color32::from_rgb(222, 222, 250)));
                            }
                            let row = ui.selectable_label(index == self.selected, text);
                            if opened && index == self.selected {
                                row.scroll_to_me(None);
                            }
                            let row = row.on_hover_text(format!("{}\n{}", format!("{whole} {handle}").trim_end(), server.address));
                            if row.clicked() {
                                picked = Some(index);
                            }
                            rows.push(row);
                        }
                        for (index, row) in rows.iter().enumerate() {
                            self.record_focus(FocusTarget::RealmRow(index), row);
                        }
                        if let Some(index) = picked {
                            self.pick_server(index);
                        }
                        });
                        ui.horizontal(|ui| {
                        ui.spacing_mut().button_padding.x = 6.0;
                        // The rest is for Done and Remove.
                        let join = theme::button(
                            ui,
                            &self.art,
                            "Join a friend's realm",
                            Vec2::new((ui.available_width() - 148.0).min(280.0), 44.0),
                            true,
                            theme::ButtonSkin::Standard,
                        );
                        self.record_focus(FocusTarget::AddRealm, &join);
                        if join.clicked() {
                            self.open_join();
                        }
                        if ui.button("Done").clicked() {
                            self.realm_popup = false;
                        }
                        if self.removable(self.selected) && ui.button("Remove").clicked() {
                            self.removing = Some((self.selected, self.servers[self.selected].profile_id.clone()));
                        }
                        });
                        if let Some(server) = self.servers.get_mut(self.selected) {
                            let label =
                                profile_label(&server.profile_id, &self.profiles).to_owned();
                            let profile = egui::ComboBox::from_id_salt("login-profile")
                                .width(ui.available_width())
                                .truncate()
                                .selected_text(label)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut server.profile_id,
                                        String::new(),
                                        "Local login",
                                    );
                                    for (value, name) in &self.profiles {
                                        ui.selectable_value(
                                            &mut server.profile_id,
                                            value.clone(),
                                            name,
                                        );
                                    }
                                });
                            self.record_focus(FocusTarget::LoginProfile, &profile.response);
                        }
                    },
                );
            });
    }

    fn remove_window(&mut self, ctx: &egui::Context) {
        const REMOVE: &str = "Remove";
        const KEEP: &str = "Keep it";
        let Some((index, id)) = self.removing.clone() else { return };
        if self.servers.get(index).is_none_or(|server| server.profile_id != id) {
            self.removing = None;
            return;
        }
        let login = self.login_name(&id).unwrap_or_default();
        let again = format!("To play there again, press Join a friend's realm and use the host's join details with the same name: {login}");
        let name = self.server_name(index);
        let buttons = [(KEEP, 150.0, true), (REMOVE, 150.0, true)];
        let pressed = self.dialog(ctx, "rd-remove", Vec2::new(560.0, 340.0), "Remove this realm?", &buttons, |ui| {
            ui.label(RichText::new(name).size(18.0).strong().color(Color32::WHITE));
            ui.add_space(6.0);
            for text in [
                "This only takes it off your list. Your character on that server stays.",
                &again,
            ] {
                ui.label(RichText::new(text).color(Color32::WHITE));
                ui.add_space(6.0);
            }
        });
        if pressed == Some(REMOVE) {
            self.remove_server(index, &id);
        }
        if pressed.is_some() || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.removing = None;
        }
    }

    fn host_screen(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, egui::Sense::hover());
        let wide = full.width() >= 760.0;
        let (left, right) = if wide {
            let half = (full.width() - 16.0) / 2.0;
            (
                egui::Rect::from_min_size(full.min, Vec2::new(half, full.height())),
                egui::Rect::from_min_max(
                    egui::pos2(full.min.x + half + 16.0, full.min.y),
                    full.max,
                ),
            )
        } else {
            let top = full.height() * 0.55;
            (
                egui::Rect::from_min_size(full.min, Vec2::new(full.width(), top)),
                egui::Rect::from_min_max(egui::pos2(full.min.x, full.min.y + top + 12.0), full.max),
            )
        };
        ui.painter().add(theme::panel_shape(&self.art, left));
        ui.painter().add(theme::panel_shape(&self.art, right));
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(left.shrink(PANEL_PAD)),
            |ui| {
                // Internet hosting with a listed realm is taller than the panel.
                let style = ui.style().clone();
                themed_scroll(ui);
                egui::ScrollArea::vertical().id_salt("host_setup").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_style(style); // the bar's colours would hide the tick in a checkbox
                    self.host_setup(ui);
                });
            },
        );
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(right.shrink(PANEL_PAD)),
            |ui| {
                let style = ui.style().clone();
                themed_scroll(ui);
                egui::ScrollArea::vertical().id_salt("host_check").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_style(style); // as above
                    self.host_check(ui);
                });
            },
        );
    }

    /// The cards on the Host tab: 0 just me, 1 friends nearby, 2 the internet.
    pub(super) fn host_for(&mut self, ctx: &egui::Context, card: usize) {
        if card > 0 && !self.age.allows(age_gate::Next::Host(card)) {
            return;
        }
        self.host = card > 0;
        self.host_internet = card == 2;
        if card == 2 && self.host_public.trim().is_empty() {
            self.lookup_public_ip(ctx);
        }
        if card == 1 && self.host_choices.is_empty() {
            self.host_choices = osfr_launcher::local::host_addresses();
            self.host_address = self.host_choices.first().copied();
        }
    }

    pub(super) fn list_my_realm(&mut self) {
        if !self.age.allows(age_gate::Next::List) {
            return;
        }
        if self.list_warned {
            self.list_realm = true;
        } else {
            self.strangers.ask(strangers::Caution::ListRealm);
        }
    }

    fn host_setup(&mut self, ui: &mut egui::Ui) {
        panel_title(ui, "Host a realm");
        ui.add_space(8.0);
        self.unlisted_line(ui);
        let mode = if !self.host {
            0
        } else if self.host_internet {
            2
        } else {
            1
        };
        for (index, title, detail) in [
            (0, "Just me", "Play on this computer."),
            (1, "Friends nearby", "Same Wi-Fi or Tailscale."),
            (2, "Internet", "Port forwarding or a server host."),
        ] {
            let (card, response) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), egui::Sense::click());
            let on = mode == index;
            self.art.piece(
                ui.painter(),
                if on {
                    Piece::ModeCardOn
                } else {
                    Piece::ModeCard
                },
                card,
            );
            let color = if on {
                Color32::from_rgb(0, 99, 46)
            } else {
                INK
            };
            let text = ui.painter().with_clip_rect(card.shrink(8.0));
            text.text(
                card.left_top() + Vec2::new(20.0, 11.0),
                egui::Align2::LEFT_TOP,
                title,
                theme::display(18.0),
                color,
            );
            text.text(
                card.left_top() + Vec2::new(20.0, 36.0),
                egui::Align2::LEFT_TOP,
                detail,
                egui::FontId::proportional(14.0),
                color,
            );
            if response.clicked() {
                self.host_for(ui.ctx(), index);
            }
            ui.add_space(6.0);
        }
        ui.add_space(10.0);
        if mode == 0 {
            self.moving_buttons(ui);
        }
        if self.host_internet {
            ui.label(RichText::new("Everyone who joins (and everyone, if you list it) sees your home's IP address. For friends, \"Friends nearby\" with Tailscale is safer: nothing is open to the internet.").strong().color(Color32::WHITE));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Public IP").strong().color(Color32::WHITE));
                let (art, value) = (&self.art, &mut self.host_public);
                ui.scope_builder(egui::UiBuilder::new().id("host-public-ip"), |ui| {
                    theme::text_field(
                        ui,
                        art,
                        value,
                        "e.g. 203.0.113.7",
                        Vec2::new((ui.available_width() - 112.0).clamp(110.0, 320.0), 42.0),
                        45,
                    )
                });
                if theme::button(
                    ui,
                    &self.art,
                    "Find it",
                    Vec2::new(96.0, 40.0),
                    true,
                    theme::ButtonSkin::Standard,
                )
                .clicked()
                {
                    self.lookup_public_ip(ui.ctx());
                }
            });
            let ports = format!(
                "UDP {g}, {l} · TCP {b}, {c}",
                g = osfr_launcher::local::GATEWAY_PORT,
                l = osfr_launcher::local::LOGIN_PORT,
                b = osfr_launcher::local::BROKER_PORT,
                c = osfr_launcher::CARD_PORT
            );
            ui.horizontal(|ui| {
                if theme::button(
                    ui,
                    &self.art,
                    "Copy",
                    Vec2::new(86.0, 40.0),
                    true,
                    theme::ButtonSkin::Standard,
                )
                .clicked()
                {
                    ui.ctx().copy_text(ports.clone());
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new("Forward these ports").strong().color(Color32::WHITE));
                    ui.label(RichText::new(&ports).size(13.0).color(Color32::WHITE));
                });
            });
            ui.label(RichText::new("Your router sends these ports to this computer, and only these. Never open the admin page's port. Not sure how? Search your router's name + \"port forwarding\".").color(Color32::WHITE));
            ui.add_space(8.0);
            let mut list = self.list_realm;
            ui.checkbox(
                &mut list,
                RichText::new("List my realm in the Servers tab").color(Color32::WHITE),
            );
            if list && !self.list_realm {
                self.list_my_realm();
            } else {
                self.list_realm = list;
            }
            if self.list_realm {
                ui.label(
                    RichText::new("Everyone can see your home's IP address while it is listed. Only for friends? Untick this and use Tailscale with Friends nearby.")
                        .color(Color32::from_rgb(255, 236, 160)),
                );
                let width = ui.available_width().min(440.0);
                theme::text_field(
                    ui,
                    &self.art,
                    &mut self.realm_name,
                    "Realm name, e.g. Housing Party",
                    Vec2::new(width, 40.0),
                    32,
                );
                theme::text_field(
                    ui,
                    &self.art,
                    &mut self.realm_description,
                    "Short description (optional)",
                    Vec2::new(width, 40.0),
                    100,
                );
                ui.horizontal(|ui| {
                    let copy = theme::button(
                        ui,
                        &self.art,
                        "Copy for GitHub",
                        Vec2::new(180.0, 40.0),
                        true,
                        theme::ButtonSkin::Standard,
                    );
                    if copy.clicked() {
                        self.copy_for_github(ui.ctx());
                    }
                    ui.hyperlink_to("Add my server", osfr_launcher::directory::ADD_URL)
                        .on_hover_text("Opens the form on GitHub that puts your server on the lasting list");
                });
            }
        } else if self.host {
            match self.host_address {
                Some(ip) => ui.label(
                    RichText::new(format!(
                        "Friends join at {ip}:{}.",
                        osfr_launcher::local::LOGIN_PORT
                    ))
                    .color(Color32::WHITE),
                ),
                None => ui.label(
                    RichText::new(
                        "No LAN or VPN address found. Join a network or start Tailscale.",
                    )
                    .color(Color32::WHITE),
                ),
            };
        }
    }

    fn host_check(&mut self, ui: &mut egui::Ui) {
        panel_title(ui, "Setup check");
        ui.add_space(8.0);
        let server_ok = self
            .launcher_dir
            .as_ref()
            .is_some_and(|root| LocalSettings::packaged(root).missing().is_empty());
        let ip = self.host_public.trim().to_owned();
        let ip_ok = ip.parse::<std::net::IpAddr>().is_ok();
        let client_ok = !self.needs_client();
        // Each row: passed, what it checks, and what it found (or what to do).
        let rows = [
            (
                server_ok,
                "Server installed",
                if server_ok {
                    "ready"
                } else {
                    "first play downloads it"
                }
                .to_owned(),
            ),
            (
                client_ok,
                "Client folder chosen",
                if client_ok {
                    "ready"
                } else {
                    "see Settings"
                }
                .to_owned(),
            ),
            (
                self.host,
                "Hosting chosen",
                match (self.host, self.host_internet) {
                    (false, _) => "pick who can join",
                    (true, true) => "Internet",
                    (true, false) => "Friends nearby",
                }
                .to_owned(),
            ),
            (
                !self.host_internet || ip_ok,
                "Public IP entered",
                match (self.host_internet, ip_ok) {
                    (false, _) => "not needed".to_owned(),
                    (true, true) => ip,
                    (true, false) => "needed".to_owned(),
                },
            ),
        ];
        for (ok, text, note) in rows {
            let (row, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), egui::Sense::hover());
            self.art.piece(ui.painter(), Piece::Card, row);
            let dot = egui::pos2(row.left() + 24.0, row.center().y);
            self.art.pip(
                ui.painter(),
                if ok { 0 } else { 1 },
                egui::Rect::from_center_size(dot, Vec2::splat(18.0)),
            );
            if ok {
                // A tick in the green ring: passed checks read at a glance.
                ui.painter().line(
                    vec![
                        dot + Vec2::new(-4.5, 0.0),
                        dot + Vec2::new(-1.0, 3.5),
                        dot + Vec2::new(5.0, -4.0),
                    ],
                    egui::Stroke::new(2.5_f32, Color32::from_rgb(0, 120, 60)),
                );
            }
            let left = ui.painter().text(
                egui::pos2(row.left() + 42.0, row.center().y),
                egui::Align2::LEFT_CENTER,
                text,
                egui::FontId::proportional(14.0),
                INK,
            );
            let ink = Color32::from_rgb(74, 90, 112);
            let mut job = egui::text::LayoutJob::simple_singleline(note, egui::FontId::proportional(12.0), ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width(row.right() - 16.0 - left.right() - 8.0);
            let note = ui.painter().layout_job(job);
            let at = egui::pos2(row.right() - 16.0 - note.size().x, row.center().y - note.size().y / 2.0);
            ui.painter().galley(at, note, ink);
            ui.add_space(6.0);
        }
        ui.add_space(6.0);
        let idle = self.pending.is_none()
            && self.pending_local.is_none()
            && self.child.is_none()
            && self.server_job.is_none()
            && !self.moving.busy();
        // A79: the same wait PLAY NOW! shows, so a greyed button says why.
        let host_label = match &self.server_job {
            Some(job) if job.had_server => "CHECKING...",
            Some(_) => "DOWNLOADING...",
            None => "HOST & PLAY",
        };
        let go = theme::button(
            ui,
            &self.art,
            host_label,
            Vec2::new(250.0, 70.0),
            idle && self.host,
            theme::ButtonSkin::Play,
        );
        if go.clicked() {
            self.play_locally();
        }
        // The two small buttons fit side by side in the panel of the smallest window.
        ui.horizontal(|ui| {
            let details = self.local.as_ref().map(|realm| {
                let address = match self.host_public.trim().parse::<std::net::IpAddr>() {
                    Ok(ip) if self.host_internet => {
                        std::net::SocketAddr::new(ip, osfr_launcher::local::LOGIN_PORT)
                    }
                    _ => realm.login,
                };
                let identity: String = realm.identity.iter().map(|b| format!("{b:02x}")).collect();
                format!("Realm address: {address}\nServer identity: {identity}")
            });
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(170.0, 44.0), egui::Sense::click());
            self.art.piece(ui.painter(), Piece::Teal, rect);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Copy join details",
                theme::display(15.0),
                Color32::from_rgb(4, 30, 42),
            );
            if response.clicked() {
                match details {
                    Some(text) => {
                        ui.ctx().copy_text(text);
                        self.message = "Join details copied. Send them to your players.".into();
                    }
                    None => {
                        self.message =
                            "Start hosting first (HOST & PLAY), then copy the join details.".into()
                    }
                }
            }
            let cheats = theme::button(
                ui, &self.art, "Cheats", Vec2::new(120.0, 44.0), true, theme::ButtonSkin::Standard,
            );
            if cheats.clicked() {
                self.open_cheats();
            }
        });
        ui.label(RichText::new("Cheats: coins, items, travel and more.").color(Color32::WHITE));
        self.reports_button(ui);
        if self.host {
            ui.add_space(4.0);
            panel_title(ui, "Realm options");
            if let Some(root) = self.launcher_dir.clone() {
                let local = LocalSettings::packaged(&root);
                let mut only = self.approved.is_some();
                let mut changed = ui
                    .checkbox(
                        &mut only,
                        RichText::new("Only people I approve can join").color(Color32::WHITE),
                    )
                    .changed();
                if changed {
                    self.approved = only.then(|| local.approved_before());
                }
                if let Some(names) = &mut self.approved {
                    let width = ui.available_width().min(440.0);
                    let size = Vec2::new(width, 40.0);
                    let hint = "Their player names, e.g. sam_1 kit22";
                    changed |= theme::text_field(ui, &self.art, names, hint, size, 2048).changed();
                    if names.trim().is_empty() {
                        // Also how a world with friends in it arrives from the phone.
                        ui.label(RichText::new(NOBODY_NEW).color(Color32::from_rgb(255, 236, 160)));
                    }
                    ui.label(RichText::new("Used from the next time you host. People who already\njoined stay, even if you remove their name.").color(Color32::WHITE));
                } else {
                    ui.label(RichText::new("Anyone who has your join details can join, as a plain player.").color(Color32::WHITE));
                }
                if changed && self.screenshot.is_none() {
                    if let Err(error) = local.approve(self.approved.as_deref()) {
                        // The page must not claim a list the server will not see.
                        self.approved = local.approved();
                        self.message = format!("Could not save who may join: {error}");
                    }
                }
                ui.add_space(8.0);
            }
            // A fixed break keeps the label inside the panel's rim at every window size.
            ui.checkbox(
                &mut self.test_realm,
                RichText::new("Test realm (only for one you can throw away): everyone\nwho joins can give themselves items, coins and cash").color(Color32::WHITE),
            );
        }
    }
}

/// Under the empty list of names. Fixed breaks, as the texts around it.
const NOBODY_NEW: &str = "Nobody new can join until you add names here. People who\nalready joined still can.";

/// The first group of a server's code, or more of them while another server's starts alike.
fn short_code<'a>(code: &'a str, all: &[&str]) -> &'a str {
    let alone = |part: &&str| !all.iter().any(|other| *other != code && other.starts_with(part));
    [4, 9, 14].into_iter().filter_map(|end| code.get(..end)).find(alone).unwrap_or(code)
}

fn text_width(fonts: &mut egui::epaint::text::FontsView<'_>, text: &str, font: &egui::FontId) -> f32 {
    text.chars().map(|c| fonts.glyph_width(font, c)).sum()
}

/// The text, or as much of its beginning as fits, with "…".
fn shortened(fonts: &mut egui::epaint::text::FontsView<'_>, text: &str, font: &egui::FontId, room: f32) -> String {
    if text_width(fonts, text, font) <= room {
        return text.to_owned();
    }
    let mut left = room - fonts.glyph_width(font, '…');
    let fits = |c: &char| {
        left -= fonts.glyph_width(font, *c);
        left >= 0.0
    };
    let start: String = text.chars().take_while(fits).collect();
    format!("{}…", start.trim_end())
}

/// A purple panel's title, centred below its corner ornaments.
pub(super) fn panel_title(ui: &mut egui::Ui, text: &str) {
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(text)
                .font(theme::display(21.0))
                .color(Color32::WHITE),
        );
    });
}

/// A release name for cards and the notes title: "Server v0.1.4", no "(early preview)" or subtitle.
fn short_title(title: &str) -> String {
    title
        .split(':')
        .next()
        .unwrap_or_default()
        .replace(" (early preview)", "")
}

/// Scrolled content of a window. egui makes its background and its bar stops for Tab with nothing to
/// see; here Tab and Shift+Tab pass over them. `salt` must be its only one in this `ui`.
pub(super) fn scrolled<R>(ui: &mut egui::Ui, salt: &str, area: egui::ScrollArea, content: impl FnOnce(&mut egui::Ui) -> R) -> egui::scroll_area::ScrollAreaOutput<R> {
    let id = ui.make_persistent_id(egui::Id::new(salt));
    let (background, bar) = (id.with("area"), id.with(1_usize));
    let direction = |ui: &egui::Ui, to| ui.memory_mut(|memory| memory.move_focus(to));
    // Focus that is there before egui adds the stop came with Shift+Tab, and goes on backwards.
    let back = |ui: &egui::Ui, stop| {
        if ui.memory(|memory| memory.has_focus(stop)) {
            direction(ui, egui::FocusDirection::Previous);
        }
    };
    // Focus that is there right after came with Tab, and the next one that asks gets it.
    let on = |ui: &egui::Ui, stop| {
        if ui.memory(|memory| memory.has_focus(stop)) {
            ui.memory_mut(|memory| memory.surrender_focus(stop));
            direction(ui, egui::FocusDirection::Next);
        }
    };
    let stops = |ui: &egui::Ui| ui.ctx().viewport(|view| view.this_pass.widgets.get_layer(ui.layer_id()).filter(|widget| widget.sense.is_focusable()).count());
    let mut only_text = true;
    back(ui, background);
    let shown = area.id_salt(salt).show(ui, |ui| {
        on(ui, background);
        let before = stops(ui);
        let result = content(ui);
        only_text = stops(ui) == before;
        back(ui, bar);
        result
    });
    on(ui, bar);
    debug_assert_eq!(shown.id, id);
    let end = (shown.content_size.y - shown.inner_rect.height()).max(0.0);
    if let Some(offset) = scroll_keys(ui, only_text, shown.inner_rect.height(), shown.state.offset.y, end) {
        // What is returned stays what was drawn: the new place shows from the next frame on.
        let mut next = shown.state;
        next.offset.y = offset;
        next.store(ui.ctx(), id);
        ui.ctx().request_repaint();
    }
    shown
}

/// Where the keyboard scrolls a text to that is at `now` of `end`. A key that cannot move it any
/// further is left for the next text in the window. In a text field the keys belong to the field, and
/// among fields and buttons the arrows go from one to the next, which then scrolls into view.
fn scroll_keys(ui: &egui::Ui, only_text: bool, height: f32, now: f32, end: f32) -> Option<f32> {
    const LINE: f32 = 40.0; // (R)
    let ctx = ui.ctx();
    let focus = ctx.memory(|memory| memory.focused());
    let typing = focus.is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
    if end < 0.5 || typing || egui::Popup::is_any_open(ctx) || !ctx.memory(|memory| memory.allows_interaction(ui.layer_id())) {
        return None;
    }
    let arrows = only_text || focus.is_none();
    let up_or_down = |i: &egui::InputState| i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::ArrowUp);
    if arrows && ctx.input(up_or_down) {
        ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None)); // the focus stays
    }
    let page = (height - LINE).max(LINE);
    let keys = [
        (egui::Key::ArrowDown, now + LINE),
        (egui::Key::ArrowUp, now - LINE),
        (egui::Key::PageDown, now + page),
        (egui::Key::PageUp, now - page),
        (egui::Key::End, end),
        (egui::Key::Home, 0.0),
    ];
    for (key, to) in keys {
        let to = to.clamp(0.0, end);
        let mine = arrows || !matches!(key, egui::Key::ArrowDown | egui::Key::ArrowUp);
        if mine && (to - now).abs() > 0.5 && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) {
            return Some(to);
        }
    }
    None
}

/// The purple panels' scroll bar: always-solid, a dark purple track and a lavender handle.
pub(super) fn themed_scroll(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    style.spacing.scroll = egui::style::ScrollStyle::solid();
    style.spacing.scroll.bar_width = 10.0;
    style.spacing.scroll.dormant_background_opacity = 1.0;
    style.spacing.scroll.active_background_opacity = 1.0;
    style.spacing.scroll.interact_background_opacity = 1.0;
    style.spacing.scroll.dormant_handle_opacity = 1.0;
    style.spacing.scroll.active_handle_opacity = 1.0;
    style.visuals.extreme_bg_color = Color32::from_rgb(52, 44, 92);
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(186, 180, 240);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(214, 210, 250);
    style.visuals.widgets.active.bg_fill = Color32::WHITE;
}

/// Release notes as the launcher shows them: `#` headings, `-` bullets and paragraphs, in white on the
/// purple panel (7:1), with 6 points between lines.
pub(super) fn notes_text(ui: &mut egui::Ui, body: &str) {
    ui.spacing_mut().item_spacing.y = 6.0;
    for line in body.lines() {
        let line = plain(line.trim());
        let heading = ["### ", "## ", "# "]
            .iter()
            .find_map(|h| line.strip_prefix(*h));
        let bullet = ["- ", "* "].iter().find_map(|b| line.strip_prefix(*b));
        if line.is_empty() {
            ui.add_space(4.0);
        } else if let Some(heading) = heading {
            ui.add_space(4.0);
            ui.label(
                RichText::new(heading)
                    .font(theme::display(18.0))
                    .color(Color32::WHITE),
            );
        } else if let Some(bullet) = bullet {
            ui.label(
                RichText::new(format!("\u{2022}  {bullet}"))
                    .size(15.0)
                    .color(Color32::WHITE),
            );
        } else {
            ui.label(RichText::new(line).size(15.0).color(Color32::WHITE));
        }
    }
}

/// Markdown marks dropped: `[text](url)` keeps its text, `**` and backticks go.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let Some(mid) = rest[open..].find("](").map(|m| open + m) else {
            break;
        };
        let Some(close) = rest[mid..].find(')').map(|c| mid + c) else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..mid]);
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

#[cfg(test)]
mod notes_tests {
    use super::plain;

    #[test]
    fn plain_keeps_link_text_and_drops_markdown_marks() {
        assert_eq!(
            plain("See [v0.2.2](https://github.com/x) **now**, run `osfr-gateway`."),
            "See v0.2.2 now, run osfr-gateway."
        );
        assert_eq!(plain("a [b] c"), "a [b] c");
    }
}

/// The Get started guide, shown in the notes window from the button in the status bar.
pub(super) fn guide_item() -> osfr_launcher::release::NewsItem {
    osfr_launcher::release::NewsItem {
        title: "Getting started".into(),
        headline: String::new(),
        body: GUIDE.into(),
        date: String::new(),
        url: format!("https://github.com/{}#readme", release::REPO),
    }
}

/// v0.3.12: the welcome popup's text (`welcome_window`); the full guide is [`GUIDE`].
const WELCOME: &str = concat!("\
Welcome back to the Realms! Free Realms Revival brings the game back on your own computer, and your friends can join you.

### Here's where we're at
It's an early preview. Hundreds of quests, the combat jobs, battles, dungeons and minigames are in, and every update brings more. Some things are still rough, so you will find bugs.

### Get playing in three steps
**1.** Press **Download Client** on the Play tab (about 3 GB to download, ", on_disk!(), " on your disk). Already have the Free Realms client? Choose the folder with FreeRealms.exe instead.

**2.** Come back to **Play** and press **PLAY NOW!** If your own world is not here yet, the launcher downloads it first (under 1 GB). The first start can take a minute, and it makes your account.

**3.** Want company? The **Host** tab sets up a realm for your friends, and the **Servers** tab lists realms you can join.

### Here's how you can help
Tell us what breaks! Press **Report a problem** at the bottom of the launcher and write what you did and what happened. Old screenshots, videos and memories of where things stood help us put the world back together too.

The **Get started** button at the bottom of the launcher has the full guide any time. Have fun!
");

const GUIDE: &str = "\
## 1. Your game client
Free Realms Revival runs on your own copy of the original Free Realms client (version 1.910.1.530630). On **Play**, press **Download Client**. You can pause and resume the download. Already installed? Paste the folder containing FreeRealms.exe in **Settings**.

## 2. Play on this computer
Press **Change** above PLAY NOW!, pick **Your own world** and press **PLAY NOW!**. If your own world is not here yet, the launcher downloads it first. The first start makes your account.

## 3. Host a realm for friends
Open the **Host** tab and pick who can join:
- **Just me**: only this computer.
- **Friends nearby**: friends on the same Wi-Fi or on Tailscale join at the address the Host tab shows.
- **Internet**: forward UDP 20041 and 20042 and TCP 20043 and 17782 on your router to this computer, then enter your public IP (**Find it** looks it up). If your router's internet address differs from it or starts with 100.64 to 100.127, your provider shares one address between homes and forwarding will not work: use Tailscale instead.
Press **HOST & PLAY**. If your firewall asks, allow it for private networks. Then press **Copy join details** and send the realm address and server identity to your players. The realm runs while your game is open. To choose who can join, tick **Only people I approve can join** on the Host tab and write their names.

## 4. Join a friend's realm
Press **Change** above PLAY NOW!, then **Join a friend's realm**. Paste the join details your host copied (realm address and server identity), check the fingerprint matches theirs, pick your name and press **Join**. Your key stays on this computer and no password is ever sent. Then press **PLAY NOW!**; your first login makes your account there.

## Controllers and handhelds
The launcher scales to any window. A controller moves between the tabs, PLAY NOW! and the Settings fields; the Host tab is touch or mouse for now.

## Need more help?
Click any news card for its full release notes, or open the launcher's GitHub page for guides and bug reports.
";

/// Whether a realm listens on ports of its own, so that its account address cannot be guessed.
fn own_ports(address: &str, broker: &str) -> bool {
    address
        .trim()
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|realm| realm.port() != 20042 || broker.trim() != default_broker(address))
}

/// Whether the account address is on the realm's own computer. Only the port may differ.
fn same_host(address: &str, broker: &str) -> bool {
    let host = |text: &str| text.trim().parse::<std::net::SocketAddr>().ok().map(|a| a.ip());
    host(address).is_some_and(|ip| host(broker) == Some(ip))
}

/// What stood in the address field.
#[derive(Debug, PartialEq)]
enum Pasted {
    /// An address, or a part of one.
    Address,
    /// The host's join details.
    Details,
    /// Join details that name the account address too.
    Account(String),
}

const CUT_OFF: &str = "The server identity is incomplete. Copy the join details again.";

/// An identity that is there, but not whole. Without any, Join asks the realm.
fn cut_off(identity: &str) -> bool {
    !identity.trim().is_empty() && parse_server_identity(identity).is_none()
}

/// The first word, as far as it can be an address: a single-line field drops line breaks, so the
/// next sentence may follow the port directly.
fn first_address(text: &str) -> &str {
    let word = text.split_whitespace().next().unwrap_or_default();
    let port = word.find("]:").map(|at| at + 2).or_else(|| word.find(':').map(|at| at + 1)).unwrap_or(word.len());
    let digits = word[port..].bytes().take_while(u8::is_ascii_digit).count();
    &word[..port + digits]
}

/// The host's join details ("Realm address: A" then "Server identity: H", on two lines or run
/// together when a single-line field drops the newline) pasted into the address field: split them.
/// A server on ports of its own adds "Account address: B". `freerealms-server invite` prints
/// sentences before and after, which a friend may paste too.
fn split_join_details(address: &mut String, identity: &mut String) -> Pasted {
    const REALM: &str = "Realm address:";
    let text = address.clone();
    let named = text.rfind(REALM).map(|at| &text[at + REALM.len()..]);
    let Some((realm, rest)) = named.unwrap_or(&text).split_once("Server identity:") else {
        if let Some(realm) = named {
            *address = first_address(realm).to_owned();
        }
        return Pasted::Address;
    };
    // The account line goes first: its first letters would pass for digits of a cut identity.
    let (key, account) = match rest.split_once("Account address:") {
        Some((key, account)) => (key, Some(first_address(account)).filter(|a| !a.is_empty())),
        None => (rest, None),
    };
    // A mail program or a narrow window breaks the identity's line: it is longer than 80 columns.
    // A quoted mail puts "> " before it.
    let key = key.trim_start_matches(|c: char| !c.is_ascii_hexdigit());
    *identity = key.chars().filter(|c| !c.is_whitespace()).take_while(char::is_ascii_hexdigit).take(64).collect();
    // Never empty after its label: without any identity, Join trusts the one the realm sends.
    if identity.is_empty() {
        *identity = "incomplete".into();
    }
    *address = first_address(realm).to_owned();
    account.map_or(Pasted::Details, |broker| Pasted::Account(broker.to_owned()))
}

#[cfg(test)]
mod join_tests {
    use super::{CUT_OFF, Pasted, cut_off, own_ports, split_join_details};

    #[test]
    fn pasted_join_details_fill_address_and_identity() {
        let hex = "ab".repeat(32);
        for pasted in [
            format!("Realm address: 203.0.113.7:20042\nServer identity: {hex}"),
            format!("Realm address: 203.0.113.7:20042Server identity: {hex}"),
        ] {
            let (mut address, mut identity) = (pasted, String::new());
            assert_eq!(split_join_details(&mut address, &mut identity), Pasted::Details);
            assert_eq!(address, "203.0.113.7:20042");
            assert_eq!(identity, hex);
            assert!(!own_ports(&address, "203.0.113.7:20043"));
        }
        // A server on ports of its own, as `freerealms-server invite` prints it.
        for line in ["\n", ""] {
            let (mut address, mut identity) = (
                format!("Realm address: 203.0.113.7:30042{line}Server identity: {hex}{line}Account address: 203.0.113.7:30043{line}"),
                String::new(),
            );
            let account = split_join_details(&mut address, &mut identity);
            assert_eq!(account, Pasted::Account("203.0.113.7:30043".into()));
            assert_eq!((address.as_str(), &identity), ("203.0.113.7:30042", &hex));
            assert!(own_ports(&address, "203.0.113.7:30043"));
        }
        // All that `freerealms-server invite Rowan` prints there; the field drops the line breaks.
        let whole = |key: &str| format!("Rowan may now make an account. Whoever joins first with that name gets it, so ask them to join soon.\n\nSend this to your friend. In the launcher they press Change, then Join a friend's realm, and paste it:\n\nRealm address: 203.0.113.7:30042\nServer identity: {key}\nAccount address: 203.0.113.7:30043\n\nThe launcher then shows this fingerprint. It must be the same: ABAB-ABAB\n\nThis server uses another account port. A launcher older than this server does not read the third line: there your friend types the account address in Settings, under Advanced.\n");
        for key in [&hex[..], &hex[..62]] {
            for text in [whole(key), whole(key).replace('\n', "")] {
                let (mut address, mut identity) = (text, String::new());
                let account = split_join_details(&mut address, &mut identity);
                assert_eq!(account, Pasted::Account("203.0.113.7:30043".into()));
                assert_eq!((address.as_str(), identity.as_str()), ("203.0.113.7:30042", key));
                assert_eq!(cut_off(&identity), key.len() < 64);
            }
        }
        // The identity's line was wrapped on its way.
        for gap in ["\n", " "] {
            let (mut address, mut identity) = (whole(&format!("{}{gap}{}", &hex[..63], &hex[63..])), String::new());
            split_join_details(&mut address, &mut identity);
            assert_eq!((address.as_str(), &identity), ("203.0.113.7:30042", &hex));
        }
        // Quoted in a mail, and wrapped after the label.
        let (mut address, mut identity) = (whole(&format!("\n{hex}")).replace('\n', "\n> "), String::new());
        split_join_details(&mut address, &mut identity);
        assert_eq!((address.as_str(), &identity), ("203.0.113.7:30042", &hex));
        // The same without the account line: the sentence follows the identity directly.
        let (mut address, mut identity) = (format!("paste it:Realm address: [2606:db8::1]:20042Server identity: {hex}The launcher then"), String::new());
        assert_eq!(split_join_details(&mut address, &mut identity), Pasted::Details);
        assert_eq!((address.as_str(), &identity), ("[2606:db8::1]:20042", &hex));
        assert!(!cut_off(""), "without one, Join asks the realm");

        // Join stops at a cut identity, before anything is sent.
        let cc = eframe::CreationContext::_new_kittest(Default::default());
        let mut app = super::Launcher::new(&cc, None, false, Default::default(), false, Some(1.0)).unwrap();
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: osfr_launcher::age::today() });
        (app.join_address, app.join_broker) = ("203.0.113.7:30042".into(), "203.0.113.7:30043".into());
        app.join_identity = hex[..62].into();
        assert!(!app.join_realm() && app.message == CUT_OFF && app.strangers.caution.is_none());
        // So does one whose label has nothing usable behind it.
        for nothing in ["", "\n> "] {
            app.message.clear();
            (app.join_address, app.join_identity) = (whole(nothing), String::new());
            split_join_details(&mut app.join_address, &mut app.join_identity);
            assert!(!app.join_realm() && app.message == CUT_OFF && app.strangers.caution.is_none(), "{nothing:?}");
        }

        let (mut address, mut identity) = ("198.51.100.2:20042".to_owned(), String::new());
        assert_eq!(split_join_details(&mut address, &mut identity), Pasted::Address);
        assert_eq!(
            (address.as_str(), identity.as_str()),
            ("198.51.100.2:20042", "")
        );
    }
}

#[cfg(test)]
pub(super) mod update_popup_tests {
    use super::*;

    /// The smallest window, 640 x 480, holds 800 x 600 points: `update` zooms it to 0.8.
    pub(crate) fn frame(ctx: &egui::Context, app: &mut Launcher, events: Vec<egui::Event>) -> egui::FullOutput {
        frame_at(ctx, app, events, Vec2::new(800.0, 600.0))
    }

    pub(crate) fn frame_at(ctx: &egui::Context, app: &mut Launcher, events: Vec<egui::Event>, size: Vec2) -> egui::FullOutput {
        ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            events,
            ..Default::default()
        }, |ctx| {
            app.poll_launcher_update(ctx);
            app.redesigned_ui(ctx);
        })
    }

    /// Locate painted, unclipped text, not a widget that might be hidden below the fold.
    pub(crate) fn caption(frame: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        fn find(shape: &egui::Shape, clip: egui::Rect, label: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let rect = text.visual_bounding_rect();
                    clip.contains_rect(rect).then_some(rect)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, clip, label)),
                _ => None,
            }
        }
        frame.shapes.iter().find_map(|s| find(&s.shape, s.clip_rect, label))
    }

    pub(crate) fn click(ctx: &egui::Context, app: &mut Launcher, pos: egui::Pos2) -> egui::FullOutput {
        let button = |pressed| egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, app, vec![egui::Event::PointerMoved(pos), button(true)]);
        frame(ctx, app, vec![button(false)])
    }

    #[test]
    fn first_run_shows_download_then_resume_until_all_game_files_are_ready() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let folder = std::env::temp_dir().join(format!("grove-flow-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        app.launcher_dir = Some(folder.clone());
        assert!(caption(&frame(&ctx, &mut app, vec![]), "DOWNLOAD CLIENT").is_some());
        let enqueue = |app: &mut Launcher| {
            let (tx, result) = mpsc::channel();
            app.download_pending = true;
            app.client_job = Some(ClientJob { folder: folder.clone(), cancel: Arc::default(), result, progress: Arc::default() });
            tx
        };
        let tx = enqueue(&mut app);
        let shown = frame(&ctx, &mut app, vec![]);
        let pause = caption(&shown, "Pause").unwrap().center();
        click(&ctx, &mut app, pause);
        assert!(app.client_job.as_ref().unwrap().cancel.load(Ordering::Relaxed));
        let finish = |tx: mpsc::Sender<ClientOutcome>, assets| {
            tx.send(Ok((PatchReport::default(), assets))).unwrap();
        };
        finish(tx, Ok(PatchReport::default()));
        app.poll_client();
        assert!(caption(&frame(&ctx, &mut app, vec![]), "RESUME DOWNLOAD").is_some());
        finish(enqueue(&mut app), Ok(PatchReport::default()));
        app.poll_client();
        assert!(app.needs_client());
        std::fs::write(folder.join("FreeRealms.exe"), b"").unwrap();
        finish(enqueue(&mut app), Err("offline".into()));
        app.poll_client();
        assert!(app.needs_client());
        assert_eq!(app.message, "offline");
        finish(enqueue(&mut app), Ok(PatchReport::default()));
        app.poll_client();
        assert!(caption(&frame(&ctx, &mut app, vec![]), "PLAY NOW!").is_some());
        assert_eq!(Path::new(&app.client), folder);
        assert!(app.message.contains("Your own world is not yet"), "{}", app.message);
        // The own world still comes in: it can be paused, and nobody else's server waits for it.
        let (tx, result) = mpsc::channel();
        let progress = Arc::new(Mutex::new(Progress { phase: "Downloading", ..Default::default() }));
        app.server_job = Some(ServerJob { cancel: Arc::default(), result, progress, had_server: false, shown: String::new(), before: String::new(), pace: Default::default() });
        let own = std::mem::replace(&mut app.servers[app.selected].address, "203.0.113.7:20042".into());
        assert!(caption(&frame(&ctx, &mut app, vec![]), "PLAY NOW!").is_some());
        app.servers[app.selected].address = own;
        let pause = caption(&frame(&ctx, &mut app, vec![]), "PAUSE DOWNLOAD").unwrap().center();
        click(&ctx, &mut app, pause);
        assert!(app.server_job.as_ref().unwrap().cancel.load(Ordering::Relaxed));
        tx.send(Err("cancelled".into())).unwrap();
        app.poll_server();
        assert!(app.server_job.is_none() && app.message.starts_with("Download paused"), "{}", app.message);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn pending_repair_keeps_the_external_client_playable_after_pause_failure_and_reload() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let root = std::env::temp_dir().join(format!("grove-repair-{}", std::process::id()));
        let managed = root.join("client");
        let external = root.join("external");
        for folder in [&managed, &external] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("FreeRealms.exe"), b"").unwrap();
        }
        app.launcher_dir = Some(root.clone());
        app.client = external.to_string_lossy().into_owned();
        for paused in [true, false] {
            let (tx, result) = mpsc::channel();
            app.download_pending = true;
            app.client_job = Some(ClientJob {
                folder: managed.clone(),
                cancel: Arc::new(AtomicBool::new(paused)),
                result,
                progress: Arc::default(),
            });
            tx.send(Err("offline".into())).unwrap();
            app.poll_client();
            assert!(caption(&frame(&ctx, &mut app, vec![]), "PLAY NOW!").is_some());
        }
        let saved = serde_json::from_str(&app.prefs_json()).unwrap();
        app.client.clear();
        app.download_pending = false;
        app.apply_prefs(&saved);
        assert_eq!(Path::new(&app.client), external);
        assert!(!app.needs_client());
        for path in [managed.clone(), external.join("..").join("client"), root.join("missing")] {
            app.client = path.to_string_lossy().into_owned();
            assert!(caption(&frame(&ctx, &mut app, vec![]), "RESUME DOWNLOAD").is_some());
        }
        // The folder of a whole game is gone: that is said, and nothing about characters that are not here.
        app.download_pending = false;
        app.client = external.join("moved").to_string_lossy().into_owned();
        for safe in [false, true] {
            if safe {
                std::fs::create_dir_all(root.join("server/state")).unwrap();
                std::fs::write(root.join("server/state/a.json"), b"{}").unwrap();
            }
            let text = app.missing_game().unwrap();
            assert!(text.contains(&app.client) && text.contains("Your characters are safe") == safe, "{text}");
            let small = frame_at(&ctx, &mut app, vec![], Vec2::new(640.0, 480.0));
            assert!(caption(&small, &text).is_some() && caption(&small, "DOWNLOAD CLIENT").is_some());
        }
        // A download counts what is there already.
        let whole = patch::client_needs(&managed, 0).unwrap();
        std::fs::write(managed.join("part.osfr-part"), [1; 1000]).unwrap();
        assert_eq!(patch::client_needs(&managed, 7), Some(whole - 1000 + 7));
        // Too little room is said once, and the next press goes on. What came of the own world is not asked for again.
        let stage = root.join("server").join(osfr_launcher::release::STAGE);
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("a"), [1; 1000]).unwrap();
        let wine = osfr_launcher::wine::room_to_come();
        assert!(if platform::USES_WINE { wine <= 2_000_000_000 } else { wine == 0 });
        let needs = whole - 1000 + 1_000_000_000 - 1000 + wine;
        assert!(!app.warns_of_room(&root, None) && !app.warns_of_room(&root, Some(needs)));
        assert!(app.warns_of_room(&root, Some(needs - 1)) && app.message.ends_with("Press again to download anyway."), "{}", app.message);
        assert!(!app.warns_of_room(&root, Some(needs - 1)), "the second press");
        app.client.clear();
        let small = frame_at(&ctx, &mut app, vec![], Vec2::new(640.0, 480.0));
        assert!(caption(&small, DOWNLOAD_SIZE).is_some() && caption(&small, "Already installed? Choose folder").is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A small window and the smallest, with long numbers: the page stays where it was, and nothing is cut.
    #[test]
    fn the_server_download_moves_nothing() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, None, false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.message = INTRO.into();
        app.launcher_update = None;
        frame(&ctx, &mut app, vec![]);
        let smallest = Vec2::new(640.0, 480.0);
        let place = |app: &mut Launcher, size| caption(&frame_at(&ctx, app, vec![], size), "Get started").unwrap();
        let progress = Progress { phase: "Downloading", files_total: 23_456, files_done: 12_345, bytes_done: 1_999 << 20, bytes_total: 1_999 << 20, ..Default::default() };
        for (had_server, size) in [(false, Vec2::new(800.0, 600.0)), (true, Vec2::new(800.0, 600.0)), (false, smallest), (true, smallest)] {
            app.server_job = None;
            app.message = INTRO.into();
            place(&mut app, size); // the panels settle
            let before = place(&mut app, size);
            let mut pace = download::Pace::default();
            pace.note(0.0, 0);
            pace.note(10.0, 987_000_000);
            let text = server_message(had_server, &progress, None, &pace).unwrap();
            app.message.clone_from(&text);
            let (_, waiting) = mpsc::channel();
            app.server_job = Some(ServerJob { cancel: Arc::default(), result: waiting, progress: Arc::default(), had_server, shown: text.clone(), before: String::new(), pace });
            assert_eq!(place(&mut app, size), before);
            let drawn = frame_at(&ctx, &mut app, vec![], size);
            let shown = if size == smallest { "100%" } else { text.as_str() };
            assert!(caption(&drawn, shown).is_some(), "{text}");
            let cut = |shape: &egui::epaint::ClippedShape| matches!(&shape.shape, egui::Shape::Text(drawn) if drawn.galley.elided && drawn.galley.text() == shown);
            assert!(!drawn.shapes.iter().any(cut), "{text}");
        }
    }

    #[test]
    fn compact_play_logo_and_sky_run_the_surprises_without_activating_the_dock() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        frame(&ctx, &mut app, vec![]);
        let chase = click(&ctx, &mut app, egui::pos2(105.0, 61.0));
        // Both sprites are visible, not merely scheduled for a larger window.
        let sprites = chase.shapes.iter().filter(|shape| {
            matches!(&shape.shape, egui::Shape::Mesh(m) if (m.calc_bounds().size() - Vec2::splat(64.0)).length() < 0.01)
        });
        assert_eq!(sprites.count(), 2);
        let magic = click(&ctx, &mut app, egui::pos2(310.0, 152.0));
        assert!(magic.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Circle(c) if c.center == egui::pos2(310.0, 152.0)
        )));
        assert!(caption(&magic, "DOWNLOAD CLIENT").is_some());
        assert!(app.client_job.is_none());
    }

    /// Every painted text must be whole from left to right: inside the window and its clip, clear
    /// of the panels' rims, and not over other text.
    fn sideways(frame: &egui::FullOutput, size: Vec2) -> Vec<String> {
        fn texts(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect, egui::Rect)>) {
            match shape {
                egui::Shape::Text(text) if !text.galley.text().trim().is_empty() => {
                    out.push((text.galley.text().to_owned(), text.visual_bounding_rect(), clip));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, clip, out)),
                _ => (),
            }
        }
        let mut all = Vec::new();
        frame.shapes.iter().for_each(|s| texts(&s.shape, s.clip_rect, &mut all));
        all.retain(|(_, rect, clip)| rect.intersect(*clip).height() > 2.0 && rect.is_positive());
        let mut bad = Vec::new();
        for (i, (text, rect, clip)) in all.iter().enumerate() {
            // A field scrolls to its cursor, so a long value in one may be cut.
            if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let room = clip.expand(1.0).intersect(egui::Rect::from_min_size(egui::Pos2::ZERO, size).shrink(24.0));
            if rect.left() < room.left() || rect.right() > room.right() {
                bad.push(format!("cut: {text:?} {:.0}..{:.0} of {:.0}..{:.0}", rect.left(), rect.right(), room.left(), room.right()));
            }
            for (other, at, under) in &all[..i] {
                let both = rect.intersect(*clip).intersect(at.intersect(*under));
                // A button paints its caption's outline under it; a window covers the page.
                if other != text && both.width() > 2.0 && both.height() > 4.0 {
                    bad.push(format!("over: {text:?} and {other:?}"));
                }
            }
        }
        bad.dedup();
        bad
    }

    #[test]
    fn nothing_runs_off_the_side_of_any_page() {
        type Page = fn(&mut Launcher);
        let hosting: Page = |app| {
            (app.host_page, app.host, app.host_internet, app.list_realm, app.list_warned) = (true, true, true, true, true);
            app.host_public = "203.0.113.200".into();
        };
        let pages: [(&str, Page); 17] = [
            ("play", |_| ()),
            ("phone code", |_| ()),
            ("phone question", |_| ()),
            ("earlier worlds", |_| ()),
            ("play installed", |app| app.client = "C:\\Games\\Free Realms\\client".into()),
            ("realms", |app| {
                let profile = auth::Profile::new("realm-1", "a_long_name_here (AB12-CD34-EF56-7890)", "203.0.113.200:20043", [1; 32], "a_long_name_here").unwrap();
                app.add_server(&JoinedRealm { profile, address: "203.0.113.200:20042".into(), public_key: String::new() });
                app.realm_popup = true;
            }),
            ("settings", |app| app.settings_page = true),
            ("advanced", |app| (app.settings_page, app.advanced_open) = (true, true)),
            ("admin", |app| app.admin_page = true),
            ("host", |app| app.host_page = true),
            ("host nearby", |app| (app.host_page, app.host) = (true, true)),
            ("host internet", hosting),
            ("servers", |app| {
                app.servers_page = true;
                app.browser = vec![osfr_launcher::directory::Listing {
                    name: "A name of thirty-two characters!".into(),
                    description: "This description uses all of the one hundred characters that the list allows a host to write in here.".into(),
                    owner: "a-github-name-of-thirty-nine-characters".into(),
                    address: "203.0.113.200:20042".into(),
                    identity: "ab".repeat(32),
                    region: "South America".into(),
                    rules: osfr_launcher::rules::Rules::read(&serde_json::json!({
                        "cheats": false, "cheats_used": true, "starting_coins": 1_000_000, "starting_station_cash": 1_000_000, "coin_rate": 999, "xp_rate": 999,
                    })),
                    ..Default::default()
                }];
            }),
            ("mods", |app| app.preview_mods(false)),
            ("report", |app| app.preview_report(false)),
            ("report text", |app| app.preview_report(true)),
            ("download", |app| app.download_preview = true),
        ];
        let mut bad = Vec::new();
        for (name, open) in pages {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
            app.launcher_dir = Some(std::env::temp_dir().join("osfr-no-server-here"));
            app.news = vec![osfr_launcher::release::NewsItem {
                title: "Free Realms Revival v0.5.0 (early preview)".into(),
                date: "2026-12-23".into(),
                headline: "Download the game in about 3 GB with prebuilt asset packs and more".into(),
                body: String::new(),
                url: String::new(),
            }];
            open(&mut app);
            let window = ["phone code", "phone question", "earlier worlds"].iter().position(|page| *page == name);
            if let Some(which) = window {
                app.preview_moving(&ctx, which);
            }
            // The game's own font, used once the client is there, is wider than the built-in one.
            let mut fonts = egui::FontDefinitions::default();
            for font in fonts.font_data.values_mut() {
                Arc::make_mut(font).tweak.scale *= 1.15;
            }
            let lilita = egui::FontData::from_static(include_bytes!("../assets/fonts/LilitaOne-Regular.ttf"));
            fonts.font_data.insert("Lilita One".into(), lilita.into());
            fonts.families.insert(egui::FontFamily::Name("Lilita One".into()), vec!["Lilita One".into()]);
            ctx.set_fonts(fonts);
            for size in [Vec2::new(800.0, 600.0), Vec2::new(940.0, 790.0), Vec2::new(1280.0, 720.0)] {
                for _ in 0..3 {
                    frame_at(&ctx, &mut app, vec![], size);
                }
                let view = frame_at(&ctx, &mut app, vec![], size);
                let wrong = sideways(&view, size).into_iter();
                // A window lies over the page on purpose.
                bad.extend(wrong.filter(|b| window.is_none() || b.starts_with("cut")).map(|b| format!("{name} {:.0}: {b}", size.x)));
            }
        }
        assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    }

    #[test]
    fn a_starred_server_is_on_the_favorites_tab_without_the_list() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 23) });
        app.servers_page = true;
        app.browser = vec![osfr_launcher::directory::Listing {
            name: "Kart Night".into(),
            address: "203.0.113.7:20042".into(),
            identity: "ab".repeat(32),
            ..Default::default()
        }];
        let view = frame(&ctx, &mut app, vec![]);
        // Nothing was said about its rules, so nothing is shown.
        assert!(caption(&view, "The host says: No cheats \u{b7} Fresh start").is_none());
        app.browser[0].rules = Some(osfr_launcher::rules::Rules::usual(false));
        let view = frame(&ctx, &mut app, vec![]);
        assert!(caption(&view, "The host says: No cheats \u{b7} Fresh start").is_some());
        let name = caption(&view, "Kart Night").unwrap();
        click(&ctx, &mut app, egui::pos2(name.left() - 26.0, name.center().y + 8.0));
        app.browser.clear();
        let tab = caption(&frame(&ctx, &mut app, vec![]), "Favorites").unwrap().center();
        click(&ctx, &mut app, tab);
        let view = frame(&ctx, &mut app, vec![]);
        assert!(caption(&view, "Kart Night").is_some() && caption(&view, "Not on the public list").is_some());
        // Joining it goes through the Join window, and so past the warning about strangers.
        let join = caption(&view, "Join").unwrap().center();
        click(&ctx, &mut app, join);
        assert!(app.join_open && app.join_identity == "ab".repeat(32));
        app.join_open = false;
        frame(&ctx, &mut app, vec![]);
        let tab = caption(&view, "Recently played").unwrap().center();
        click(&ctx, &mut app, tab);
        assert!(caption(&frame(&ctx, &mut app, vec![]), "Kart Night").is_none());
    }

    #[test]
    fn a_strangers_server_is_contacted_only_after_the_ticked_warning() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 23) });
        app.servers_page = true;
        assert!(caption(&frame(&ctx, &mut app, vec![]), strangers::NOTICE).is_some());
        app.join_open = true;
        app.join_address = "192.0.2.1:20042".into();
        app.join_broker = "192.0.2.1:20043".into();
        let began = Instant::now();
        // Pasted details that send the login to another computer are refused outright.
        app.join_broker = "198.51.100.9:20043".into();
        assert!(!app.join_realm() && app.strangers.caution.is_none());
        assert!(app.message.contains("same computer"));
        app.join_broker = "192.0.2.1:20043".into();
        assert!(!app.join_realm());
        app.ask_identity();
        assert!(began.elapsed() < Duration::from_millis(500), "nothing was contacted");
        // Escape closes the warning and leaves the Join window open.
        frame(&ctx, &mut app, vec![]);
        let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&ctx, &mut app, vec![escape]);
        assert!(app.strangers.caution.is_none() && app.join_open);
        // PLAY is what goes on here: a screenshot run stops it before anything starts.
        app.strangers.may_connect("192.0.2.1:20043", Some([7; 32]), strangers::Next::Play);
        let view = frame(&ctx, &mut app, vec![]);
        let go = caption(&view, "Connect").unwrap().center();
        click(&ctx, &mut app, go);
        assert!(app.strangers.caution.is_some(), "the box is not ticked yet");
        click(&ctx, &mut app, caption(&view, "I have read this").unwrap().center());
        click(&ctx, &mut app, go);
        assert!(app.strangers.caution.is_none());
        assert!(app.strangers.may_connect("192.0.2.1:20043", Some([7; 32]), strangers::Next::Play));
        // Remembered for this identity; another one at the same address is stopped, with a way back.
        let saved = serde_json::from_str(&app.prefs_json()).unwrap();
        app.strangers = strangers::Strangers::default();
        app.apply_prefs(&saved);
        assert!(app.strangers.may_connect("192.0.2.1:20043", Some([7; 32]), strangers::Next::Play));
        app.join_identity = "09".repeat(32);
        assert!(!app.join_realm());
        let view = frame(&ctx, &mut app, vec![]);
        assert!(caption(&view, "Stopped: this is not the server you knew").is_some());
        click(&ctx, &mut app, caption(&view, "Go back").unwrap().center());
        assert!(app.strangers.caution.is_none());
        assert!(!app.join_realm(), "going back does not forget the old identity");
    }

    #[test]
    fn joining_checks_the_address_before_it_asks_or_saves_anything() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 23) });
        (app.join_open, app.join_handle) = (true, "rowan".into());
        let rows = app.servers.len();
        // An own world that answers here must never stand in for the friend's.
        let own = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        own.set_nonblocking(true).unwrap();
        let broker = own.local_addr().unwrap();
        for address in ["203.0.113.7", "friend.example.org:20042", "203.0.113.7:0"] {
            for identity in [String::new(), "07".repeat(32)] {
                (app.join_address, app.join_identity) = (address.into(), identity);
                app.join_broker = broker.to_string();
                app.message.clear();
                assert!(!app.join_realm() && app.message == BAD_ADDRESS, "{address}: {}", app.message);
                assert!(app.strangers.caution.is_none() && app.join_public_key.is_none() && app.servers.len() == rows);
            }
        }
        assert!(own.accept().is_err(), "nothing was asked");
        let small = Vec2::new(640.0, 480.0);
        frame_at(&ctx, &mut app, vec![], small);
        let view = frame_at(&ctx, &mut app, vec![], small);
        let shown = view.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == BAD_ADDRESS && t.galley.rows.len() == 1
                && egui::Rect::from_min_size(egui::Pos2::ZERO, small).shrink(40.0).contains_rect(t.visual_bounding_rect())));
        assert!(shown, "the join window says it");
        // The own world, typed on purpose, is asked at once; a stranger's only after the warning.
        app.join_identity.clear();
        app.join_address = format!("127.0.0.1:{}", broker.port() - 1);
        app.join_broker = default_broker(&app.join_address);
        assert!(!app.join_realm() && app.message != BAD_ADDRESS);
        assert!(own.accept().is_ok(), "the own world was asked");
        app.join_address = "203.0.113.7:20042".into();
        app.join_broker = default_broker(&app.join_address);
        assert!(!app.join_realm() && app.message != BAD_ADDRESS);
        assert!(matches!(&app.strangers.caution, Some(strangers::Caution::Stranger { broker, .. }) if broker == "203.0.113.7:20043"));
    }

    /// The login folder is the process's own, so this runs in a child process with a home of its own.
    #[test]
    fn new_join_details_repair_the_account_address_of_a_saved_server() {
        if std::env::var_os("JOIN_AGAIN_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!("osfr-join-again-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let name = std::thread::current().name().unwrap().to_owned();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", &name, "--nocapture"]).env("JOIN_AGAIN_CHILD", "1");
            let run = child.env("APPDATA", &root).env("HOME", &root).env("XDG_CONFIG_HOME", &root).output().unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
            assert!(String::from_utf8_lossy(&run.stdout).contains("1 passed"));
            return;
        }
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 23) });
        auth::save_profile(&auth::Profile::new("realm-9", "Test", "203.0.113.7:20043", [7; 32], "acct_001").unwrap()).unwrap();
        let key = auth::print_public_key("realm-9").unwrap();
        let address = "203.0.113.7:30042".to_owned();
        app.servers.push(Server { name: "Test".into(), address: address.clone(), profile_id: "realm-9".into(), patch: PatchSource::default() });
        let broker = || auth::load_profile("realm-9").unwrap().broker_endpoint;
        let mut join = |account: &str, edited: bool| {
            (app.join_address, app.join_identity, app.join_handle) = (address.clone(), "07".repeat(32), "acct_001".into());
            (app.join_broker, app.join_broker_edited) = (account.into(), edited);
            app.strangers.known.insert(account.into(), "07".repeat(32));
            let went = app.join_realm();
            assert!(went, "{}", app.message);
        };
        join("203.0.113.7:30043", true);
        assert_eq!(broker(), "203.0.113.7:30043");
        assert_eq!(auth::print_public_key("realm-9").unwrap(), key, "the same character");
        auth::move_broker("realm-9", "127.0.0.1:20043").unwrap();
        join("203.0.113.7:20043", false);
        assert_eq!(broker(), "127.0.0.1:20043", "a tunnel stays when the account address is only a guess");
    }

    /// Reads and writes the real launcher.json, so this runs in a child process with a home of its own.
    #[test]
    fn the_chosen_server_is_chosen_again_after_a_restart() {
        if std::env::var_os("CHOSEN_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!("osfr-chosen-{}", std::process::id()));
            std::fs::create_dir_all(&root).unwrap();
            let name = std::thread::current().name().unwrap().to_owned();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", &name, "--nocapture"]).env("CHOSEN_CHILD", "1");
            let run = child.env("APPDATA", &root).env("HOME", &root).env("XDG_CONFIG_HOME", &root).output().unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
            assert!(String::from_utf8_lossy(&run.stdout).contains("1 passed"));
            return;
        }
        use osfr_launcher::age::{Answer, today};
        let start = || {
            let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
            let mut app = Launcher::new(&cc, None, false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
            app.load_prefs();
            app
        };
        let chosen = |app: &Launcher| app.servers[app.selected].profile_id.clone();
        for (id, n) in [("realm-1", 1), ("realm-2", 2)] {
            auth::save_profile(&auth::Profile::new(id, "Test", &format!("203.0.113.{n}:20043"), [n; 32], "rowan").unwrap()).unwrap();
        }
        let path = Launcher::prefs_path().unwrap();
        // A launcher.json from before, or one that cannot be read there: the own world, as always.
        for old in [r#"{"realm_name":"Mine"}"#, r#"{"realm_name":"Mine","chosen_server":7}"#, r#"{"realm_name":"Mine","chosen_server":"realm-9"}"#] {
            std::fs::write(&path, old).unwrap();
            let app = start();
            assert!(app.servers[app.selected].is_local() && app.realm_name == "Mine" && app.servers.len() == 3, "{old}");
        }
        let mut app = start();
        app.age.answer = Some(Answer { allowed: true, day: today() });
        app.pick_server(app.servers.iter().position(|s| s.profile_id == "realm-2").unwrap());
        let place = app.selected;
        app.save_prefs();
        let mut app = start();
        assert_eq!(chosen(&app), "realm-2");
        // Played since, so it stands elsewhere in the list.
        app.note_played();
        app.save_prefs();
        let mut app = start();
        assert!(chosen(&app) == "realm-2" && app.selected != place);
        // Back to the own world, which is remembered as well.
        app.pick_server(0);
        app.save_prefs();
        let mut app = start();
        assert!(app.servers[app.selected].is_local());
        // The player's own names, given by joining again. Without one it stays the code; a second equal one gets it, too.
        let code = |n: u8| short_fingerprint(&[n; 32]);
        let mut join = |n: u8, own_name: &str| {
            (app.join_address, app.join_identity) = (format!("203.0.113.{n}:20042"), format!("{n:02x}").repeat(32));
            (app.join_broker, app.join_handle, app.join_own_name) = (format!("203.0.113.{n}:20043"), "rowan".into(), own_name.into());
            app.age.answer = Some(Answer { allowed: true, day: today() });
            app.strangers.known.insert(app.join_broker.clone(), app.join_identity.clone());
            assert!(app.join_realm(), "{}", app.message);
            app.save_prefs();
            let app = start();
            [2, 1].map(|n| app.server_name(app.servers.iter().position(|s| s.profile_id == format!("realm-{n}")).unwrap()).to_owned())
        };
        assert_eq!(join(2, " "), [2, 1].map(|n| format!("Realm ({})", code(n))));
        assert_eq!(join(2, " Sam's\n realm "), ["Sam's realm".into(), format!("Realm ({})", code(1))]);
        assert_eq!(join(1, "Sam's realm"), ["Sam's realm".into(), format!("Sam's realm ({})", code(1))]);
        assert_eq!(join(1, "Pip's"), ["Sam's realm", "Pip's"]);
        assert_eq!(join(1, ""), ["Sam's realm", "Pip's"], "no new name keeps the old one");
        let mut app = start();
        // Off the list, also after a restart; the login stays, and the own world cannot go.
        // An older login with the same name on that server does not come up in its place.
        auth::save_profile(&auth::Profile::new("realm-1b", "Test", "203.0.113.1:20043", [1; 32], "rowan").unwrap()).unwrap();
        let place = app.servers.iter().position(|s| s.profile_id == "realm-1").unwrap();
        app.remove_server(place, "realm-1");
        app.remove_server(0, "");
        assert!(!app.removable(0) && app.removable(1));
        app.save_prefs();
        let mut app = start();
        assert!(app.servers.len() == 2 && app.servers[0].is_local() && auth::profiles().len() == 3);
        // Two characters on one server: the typed name decides, not the row that is still there.
        auth::save_profile(&auth::Profile::new("realm-2p", "pip (0202-0202-0202-0202)", "203.0.113.2:20043", [2; 32], "pip").unwrap()).unwrap();
        app.remove_server(1, "realm-2");
        for (typed, login) in [("pip", "realm-2p"), ("Rowan", "realm-2"), ("PIP", "realm-2p"), ("rowan", "realm-2")] {
            (app.join_address, app.join_identity) = ("203.0.113.2:20042".into(), "02".repeat(32));
            (app.join_broker, app.join_handle) = ("203.0.113.2:20043".into(), typed.into());
            app.age.answer = Some(Answer { allowed: true, day: today() });
            app.strangers.known.insert(app.join_broker.clone(), app.join_identity.clone());
            assert!(app.join_realm(), "{}", app.message);
            assert_eq!(chosen(&app), login, "{typed}");
        }
        // One server, one name: for both characters, after a restart, and for the one that is left.
        let names = |app: &Launcher| (1..app.servers.len()).map(|index| app.server_name(index).to_owned()).collect::<Vec<_>>();
        assert_eq!(names(&app), ["Sam's realm"; 2], "each of them has one row");
        for own_name in ["Kart night", "Kart night", ""] {
            (app.join_address, app.join_identity) = ("203.0.113.2:20042".into(), "02".repeat(32));
            (app.join_broker, app.join_handle, app.join_own_name) = ("203.0.113.2:20043".into(), "pip".into(), own_name.into());
            assert!(app.join_realm(), "{}", app.message);
            assert_eq!(names(&app), ["Kart night"; 2]);
            assert!(app.join_address.is_empty() && app.join_identity.is_empty() && app.join_handle.is_empty() && app.join_own_name.is_empty());
        }
        app.save_prefs();
        let mut app = start();
        assert_eq!(names(&app), ["Kart night"; 2]);
        app.remove_server(app.servers.iter().position(|s| s.profile_id == "realm-2p").unwrap(), "realm-2p");
        assert_eq!(names(&app), ["Kart night"]);
        app.save_prefs();
        let mut app = start();
        assert_eq!(names(&app), ["Kart night"]);
        // The answer "solo only" wins over a friend's server that was saved.
        app.pick_server(1);
        app.save_prefs();
        let mut saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["chosen_server"], "realm-2");
        saved[osfr_launcher::age::FIELD] = Answer { allowed: false, day: today() }.saved();
        std::fs::write(&path, saved.to_string()).unwrap();
        let app = start();
        assert!(app.servers[app.selected].is_local());
    }

    #[test]
    fn a_code_is_as_long_as_it_takes_to_tell_two_servers_apart() {
        let all = ["0AD5-1111-2222-3333", "0AD5-1199-2222-3333", "77AA-1111-2222-3333", "77AA-1111-2222-3333", ""];
        assert_eq!(all.map(|code| short_code(code, &all)), ["0AD5-1111", "0AD5-1199", "77AA", "77AA", ""]);
    }

    #[test]
    fn escape_in_join_keeps_the_list_and_tab_goes_through_the_remove_question() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.launcher_update = None;
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 23) });
        let folder = std::env::temp_dir().join(format!("osfr-chooser-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("FreeRealms.exe"), "").unwrap();
        app.client = folder.display().to_string();
        let long = "a_name_of_thirty_two_characters_";
        for (n, handle) in [(1, "pip"), (2, long)] {
            let label = format!("{handle} ({})", short_fingerprint(&[n; 32]));
            let profile = auth::Profile::new(&format!("realm-{n}"), &label, &format!("203.0.113.{n}:20043"), [n; 32], handle).unwrap();
            app.add_server(&JoinedRealm { profile, address: format!("203.0.113.{n}:20042"), public_key: String::new() });
        }
        // The longest question there is: if it scrolled, Tab would stop at the scroll bar first.
        app.book.call(&[2; 32], "realm-2", &"W".repeat(32), &[]);
        app.pick_server(2);
        app.realm_popup = true;
        let look = |app: &mut Launcher| {
            (0..3).for_each(|_| drop(frame(&ctx, app, vec![])));
            frame(&ctx, app, vec![])
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let view = look(&mut app);
        assert!(caption(&view, "Realm (0101)as pip").is_some());
        click(&ctx, &mut app, caption(&view, "Join a friend's realm").unwrap().center());
        assert!(app.join_open && app.realm_popup);
        for label in ["Join details or realm address", "Server identity", "Your name on that realm"] {
            assert!(caption(&look(&mut app), label).is_some(), "{label}");
        }
        frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert!(!app.join_open && app.realm_popup);
        let view = look(&mut app);
        click(&ctx, &mut app, caption(&view, "Remove").unwrap().center());
        for label in ["Keep it", "Remove"] {
            let mut view = look(&mut app);
            view.shapes.reverse(); // the question is above the list, which has a Remove, too
            let at = caption(&view, label).unwrap();
            frame(&ctx, &mut app, vec![key(egui::Key::Tab)]);
            look(&mut app);
            let focus = ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id)).map(|response| response.rect);
            assert!(focus.is_some_and(|rect| rect.contains_rect(at)), "{label}: {focus:?}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_failed_join_says_why_above_its_buttons_and_tab_stays_in_the_window() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.screenshot = None; // Join is off in a picture
        app.launcher_update = None;
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 26) });
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let look = |app: &mut Launcher| {
            (0..3).for_each(|_| drop(frame(&ctx, app, vec![])));
            frame(&ctx, app, vec![])
        };
        // Nobody listens on a port that was just given back. The account address shows for these ports.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let fill = |app: &mut Launcher| {
            (app.join_open, app.join_handle) = (true, "mina".into());
            (app.join_address, app.join_broker) = (format!("127.0.0.1:{port}"), format!("127.0.0.1:{port}"));
        };
        fill(&mut app);
        let view = look(&mut app);
        assert!(caption(&view, "Account address").is_some());
        click(&ctx, &mut app, caption(&view, "Join").unwrap().center());
        assert!(app.join_open && !app.join_note.is_empty() && app.join_note == app.message);
        // Every reason fits between the fields and the buttons, with and without the account address.
        let long = [app.join_note.clone(), BAD_ADDRESS.into(), CUT_OFF.into(), auth_error_message(auth::AuthError::Refused),
            auth_error_message(auth::AuthError::WrongServerIdentity), auth_error_message(auth::AuthError::TooManyNew(19))];
        for reason in long {
            for own_ports in [true, false] {
                if !own_ports {
                    (app.join_address, app.join_broker) = ("127.0.0.1:20042".into(), "127.0.0.1:20043".into());
                }
                app.join_note.clone_from(&reason);
                let mut view = look(&mut app);
                view.shapes.reverse(); // the window is above the line with the messages
                let (note, join) = (caption(&view, &reason).expect(&reason), caption(&view, "Join").expect(&reason));
                assert!(note.bottom() < join.top() && join.top() - note.bottom() < 60.0, "{reason}: {note:?} {join:?}");
                assert!(join.bottom() < 570.0 && app.join_note == reason);
                fill(&mut app);
            }
        }
        // Tab goes round in the window, from its first field, also after Enter in a field.
        app.join_note.clear();
        let focus = || ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id));
        let first = |view: &egui::FullOutput| caption(view, "Join details or realm address").unwrap().bottom();
        for round in 0..2 {
            for stop in 0..12 {
                frame(&ctx, &mut app, vec![key(egui::Key::Tab)]);
                let view = look(&mut app);
                let at = focus().unwrap_or_else(|| panic!("{round} {stop}: no focus"));
                assert_eq!(at.layer_id.id, egui::Id::new("rd-join"), "{round} {stop}");
                assert!(at.rect.height() < 100.0, "{round} {stop}: the shade or the panel");
                assert!(stop > 0 || (0.0..20.0).contains(&(at.rect.top() - first(&view))), "{round}: {:?}", at.rect);
            }
            // Into the first field and out of it with Enter.
            let view = look(&mut app);
            click(&ctx, &mut app, egui::pos2(400.0, first(&view) + 20.0));
            assert!(focus().is_some());
            frame(&ctx, &mut app, vec![key(egui::Key::Enter)]);
            assert!(app.join_open && focus().is_none());
        }
        // A changed field takes the reason away, and so does the next try.
        let view = look(&mut app);
        click(&ctx, &mut app, egui::pos2(400.0, first(&view) + 20.0));
        app.join_note = BAD_ADDRESS.into();
        look(&mut app);
        assert_eq!(app.join_note, BAD_ADDRESS);
        frame(&ctx, &mut app, vec![egui::Event::Text("1".into())]);
        assert!(app.join_note.is_empty() && app.join_open);
        app.join_note = BAD_ADDRESS.into();
        (app.join_address, app.join_broker) = ("203.0.113.7:20042".into(), "203.0.113.7:20043".into());
        assert!(!app.join_realm() && app.strangers.caution.is_some() && app.join_note.is_empty(), "a question is no reason");
    }

    /// Presses Tab, or Shift+Tab, `stops` times and waits each time until nothing scrolls any more. Returns
    /// where the focus was, after checking that it was in the window `layer` and in sight.
    pub(crate) fn tab_round(ctx: &egui::Context, app: &mut Launcher, layer: &str, shift: bool, stops: usize) -> Vec<egui::Id> {
        let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers };
        (0..stops).map(|stop| {
            frame(ctx, app, vec![tab.clone()]);
            (0..40).for_each(|_| drop(frame(ctx, app, vec![])));
            let focus = ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id));
            let at = focus.unwrap_or_else(|| panic!("{layer}: stop {stop}, back: {shift}: no focus"));
            assert_eq!(at.layer_id.id, egui::Id::new(layer), "stop {stop}, back: {shift}");
            assert!(at.interact_rect.height() > at.rect.height() - 1.0 && at.rect.width() > 40.0, "{layer}: stop {stop}, back: {shift}: {:?} of {:?}", at.interact_rect, at.rect);
            at.id
        }).collect()
    }

    #[test]
    fn tab_shows_every_field_of_a_scrolled_join_and_skips_the_scroll_bar() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.launcher_update = None;
        app.screenshot = None; // Join is off in a picture
        (app.join_open, app.join_handle) = (true, "mina".into());
        (app.join_address, app.join_broker) = ("127.0.0.1:31999".into(), "127.0.0.1:32000".into());
        app.join_note = auth_error_message(auth::AuthError::WrongServerIdentity);
        (0..4).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
        // Five fields, Join and Cancel, and round again.
        let there = tab_round(&ctx, &mut app, "rd-join", false, 14);
        assert_eq!(there[..7], there[7..]);
        assert_eq!(there[..7].iter().collect::<std::collections::HashSet<_>>().len(), 7);
        let mut back = tab_round(&ctx, &mut app, "rd-join", true, 13);
        back.reverse();
        assert_eq!(back, there[..13]);
        // The arrow keys, too, show the field they go to: from Join up to the last one.
        tab_round(&ctx, &mut app, "rd-join", false, 5);
        let up = egui::Event::Key { key: egui::Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, 500.0), modifiers: egui::Modifiers::NONE };
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(egui::pos2(400.0, 300.0)), wheel]);
        (0..40).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
        let hidden = ctx.read_response(there[4]).unwrap();
        assert!(hidden.interact_rect.height() < hidden.rect.height() - 1.0, "scrolled up again");
        let button = ctx.memory(|memory| memory.focused()).unwrap();
        frame(&ctx, &mut app, vec![up]);
        (0..40).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
        let field = ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id)).unwrap();
        assert!(field.id != button && field.interact_rect.height() > field.rect.height() - 1.0, "{:?} of {:?}", field.interact_rect, field.rect);
    }

    #[test]
    fn tab_stays_in_every_window_and_escape_is_its_harmless_answer() {
        for layer in ["rd-unprotected", "rd-caution", "rd-welcome", "rd-notes", "rd-server-mods", "rd-wine"] {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
            app.launcher_update = None;
            app.welcome_open = false;
            let realm = app.servers[app.selected].address.clone();
            match layer {
                "rd-unprotected" => app.unprotected = Some((realm, UNPROTECTED.into())),
                "rd-caution" => app.strangers.ask(strangers::Caution::Stranger { broker: "203.0.113.7:20043".into(), next: strangers::Next::Join }),
                "rd-welcome" => app.welcome_open = true,
                "rd-notes" => app.news_open = Some(osfr_launcher::release::NewsItem { body: "- A long line of news.\n".repeat(80), url: String::new(), ..guide_item() }),
                "rd-server-mods" => app.preview_mods(true),
                _ => app.runner = runner::Runner::preview(),
            }
            (0..4).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
            let there = tab_round(&ctx, &mut app, layer, false, 6);
            assert!(there[1..].contains(&there[0]), "{layer}: round again");
            tab_round(&ctx, &mut app, layer, true, 6);
            let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            frame(&ctx, &mut app, vec![escape]);
            let closed = app.unprotected.is_none() && app.strangers.caution.is_none() && !app.welcome_open
                && app.news_open.is_none() && app.modding.offer.is_none() && !app.runner.asking();
            assert!(closed && app.pending.is_none() && app.pending_local.is_none(), "{layer}");
        }
    }

    /// Controller buttons and keys for one frame, as `update` passes them on, then a few quiet ones.
    pub(crate) fn steer(ctx: &egui::Context, app: &mut Launcher, actions: Vec<Navigation>, events: Vec<egui::Event>) {
        let input = |events| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 600.0))),
            focused: true,
            events,
            ..Default::default()
        };
        let mut first = Some((actions, events));
        for _ in 0..4 {
            let (actions, events) = first.take().unwrap_or_default();
            drop(ctx.run(input(events), |ctx| {
                app.navigate(ctx, actions.clone());
                app.focus_targets.clear();
                app.redesigned_ui(ctx);
            }));
        }
    }

    #[test]
    fn a_controller_and_escape_reach_the_window_and_not_the_page_behind_it() {
        for (layer, keyboard) in ["rd-welcome", "rd-notes", "rd-join", "rd-caution"].into_iter().flat_map(|layer| [(layer, false), (layer, true)]) {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
            app.launcher_update = None;
            (app.welcome_open, app.settings_page) = (false, true);
            steer(&ctx, &mut app, vec![], vec![]);
            // The focus is on a button of the page when the window opens.
            app.focus_target(&ctx, FocusTarget::RealmsTab);
            match layer {
                "rd-welcome" => app.welcome_open = true,
                "rd-notes" => app.news_open = Some(guide_item()),
                "rd-join" => app.join_open = true,
                _ => app.strangers.ask(strangers::Caution::Stranger { broker: "203.0.113.7:20043".into(), next: strangers::Next::Join }),
            }
            let open = |app: &Launcher| app.welcome_open || app.news_open.is_some() || app.join_open || app.strangers.caution.is_some();
            steer(&ctx, &mut app, vec![], vec![]);
            steer(&ctx, &mut app, vec![Navigation::Confirm], vec![]);
            steer(&ctx, &mut app, vec![Navigation::Settings], vec![]);
            assert!(open(&app) && app.settings_page, "{layer}: the page behind got a button");
            for action in [Navigation::Next, Navigation::Next, Navigation::Previous, Navigation::Right] {
                steer(&ctx, &mut app, vec![action], vec![]);
                let at = ctx.memory(|memory| memory.focused()).and_then(|id| ctx.read_response(id)).expect(layer);
                assert_eq!(at.layer_id.id, egui::Id::new(layer));
            }
            let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            let (actions, events) = if keyboard { (vec![], vec![escape.clone()]) } else { (vec![Navigation::Back], vec![]) };
            steer(&ctx, &mut app, actions, events);
            assert!(!open(&app) && app.settings_page, "{layer}, keyboard: {keyboard}");
            // The next one is for the page.
            let (actions, events) = if keyboard { (vec![], vec![escape]) } else { (vec![Navigation::Back], vec![]) };
            steer(&ctx, &mut app, actions, events);
            assert!(!app.settings_page, "{layer}, keyboard: {keyboard}");
            // Without a window the left shoulder button goes to the next button, and the right one does nothing.
            let focus = || ctx.memory(|memory| memory.focused());
            let before = focus();
            steer(&ctx, &mut app, vec![Navigation::PageDown], vec![]);
            assert_eq!(focus(), before);
            steer(&ctx, &mut app, vec![Navigation::PageUp], vec![]);
            assert!(focus().is_some() && focus() != before);
        }
    }

    #[test]
    fn a_long_text_is_read_to_its_end_with_the_keyboard() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.launcher_update = None;
        app.welcome_open = false;
        let body = format!("First words.\n{}Last words.", "A line of news.\n".repeat(80));
        app.news_open = Some(osfr_launcher::release::NewsItem { body, url: String::new(), ..guide_item() });
        let mut press = |key, times: usize| {
            let key = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
            (0..times).for_each(|_| drop(frame(&ctx, &mut app, vec![key.clone()])));
            let view = (0..4).map(|_| frame(&ctx, &mut app, vec![])).last().unwrap();
            (caption(&view, "First words.").is_some(), caption(&view, "Last words.").is_some())
        };
        assert_eq!(press(egui::Key::F1, 1), (true, false));
        // Without a focus, then with the focus on Close.
        for focused in [false, true] {
            if focused {
                press(egui::Key::Tab, 1);
            }
            for (down, up, times) in [(egui::Key::End, egui::Key::Home, 1), (egui::Key::PageDown, egui::Key::PageUp, 20), (egui::Key::ArrowDown, egui::Key::ArrowUp, 80)] {
                assert_eq!(press(down, times), (false, true), "{down:?}, focus: {focused}");
                assert_eq!(press(up, times), (true, false), "{up:?}, focus: {focused}");
            }
            assert_eq!(press(egui::Key::ArrowDown, 1), (false, false));
            press(egui::Key::Home, 1);
            assert_eq!(ctx.memory(|memory| memory.focused()).is_some(), focused);
        }
    }

    #[test]
    fn listing_a_realm_needs_the_warning_once_even_when_it_was_ticked_before() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        for old in [serde_json::json!({"list_realm": true}), serde_json::json!({"list_realm": true, "list_warned": true}), serde_json::json!({"list_realm": true, "list_terms": "2020-01-01"})] {
            app.apply_prefs(&old);
            assert!(!app.list_realm, "{old}");
        }
        app.strangers.ask(strangers::Caution::ListRealm);
        frame(&ctx, &mut app, vec![]); // a new window measures itself first
        let view = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, caption(&view, "I have read this and accept the terms").unwrap().center());
        click(&ctx, &mut app, caption(&view, "List my realm").unwrap().center());
        assert!(app.list_realm);
        let saved = serde_json::from_str(&app.prefs_json()).unwrap();
        app.list_realm = false;
        app.apply_prefs(&saved);
        assert!(app.list_realm);
    }

    /// From 0.5.1: told once at a start and on the Host page until they accept, also after a restart.
    #[test]
    fn a_host_who_was_listed_is_told_that_the_terms_are_new() {
        const LINE: &str = "Your server is not on the public list until you accept the new terms.";
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, None, false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.launcher_update = None;
        app.age.answer = Some(osfr_launcher::age::Answer { allowed: true, day: (2026, 12, 23) });
        let look = |app: &mut Launcher| {
            (0..3).for_each(|_| drop(frame(&ctx, app, vec![])));
            frame(&ctx, app, vec![])
        };
        let press = |app: &mut Launcher, label: &str| {
            let at = caption(&look(app), label).unwrap_or_else(|| panic!("{label} is not on screen")).center();
            click(&ctx, app, at);
        };
        let restart = |app: &mut Launcher| {
            let saved = serde_json::from_str(&app.prefs_json()).unwrap();
            app.host_page = false;
            app.apply_prefs(&saved);
        };
        for (listed, internet) in [(false, true), (true, false)] {
            app.apply_prefs(&serde_json::json!({"host": true, "host_internet": internet, "list_realm": listed}));
            assert!(caption(&look(&mut app), LINE).is_none());
        }
        app.apply_prefs(&serde_json::json!({"host": true, "host_internet": true, "list_realm": true}));
        restart(&mut app); // before the player saw it
        press(&mut app, "Not now");
        restart(&mut app);
        assert!(caption(&look(&mut app), LINE).is_none(), "told twice");
        app.host_page = true;
        assert!(caption(&look(&mut app), LINE).is_some());
        press(&mut app, "Read the new terms");
        press(&mut app, "I have read this and accept the terms");
        press(&mut app, "List my realm");
        assert!(app.list_realm && caption(&look(&mut app), LINE).is_none());
        restart(&mut app);
        assert!(app.list_realm && app.unlisted.is_none());
    }

    #[test]
    fn admin_is_discoverable_before_install_and_never_opens_a_remote_realm() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let view = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, caption(&view, "Admin").unwrap().center());
        let staff = frame(&ctx, &mut app, vec![]);
        assert!(caption(&staff, "Start your local realm").is_some());
        assert!(caption(&staff, "Connect").is_none());
        click(&ctx, &mut app, caption(&staff, "Back to Play").unwrap().center());
        assert!(caption(&frame(&ctx, &mut app, vec![]), "DOWNLOAD CLIENT").is_some());
    }

    #[test]
    fn the_host_page_opens_cheats_and_says_when_no_realm_runs() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.host_page = true;
        let size = Vec2::new(940.0, 790.0);
        let pos = caption(&frame_at(&ctx, &mut app, vec![], size), "Cheats").unwrap().center();
        for pressed in [true, false] {
            frame_at(&ctx, &mut app, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }], size);
        }
        assert!(app.admin_page && !app.host_page);
        assert!(caption(&frame(&ctx, &mut app, vec![]), "Start your local realm").is_some());
        // Made-up rows; every section draws without a realm.
        for (section, shown) in [("quick", "Station Cash"), ("items", "Hightops"), ("travel", "Cooking Table (2)"),
            ("events", "Bixie Hive"), ("type", "Run"), ("away", "Cheats")]
        {
            app.staff = admin::Panel::preview(section);
            let view = frame_at(&ctx, &mut app, vec![], size);
            assert!(caption(&view, shown).is_some(), "{section}");
        }
    }

    #[test]
    fn the_play_screen_opens_cheats_in_one_click_but_not_for_another_server() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let home = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, caption(&home, "Cheats").unwrap().center());
        let page = frame(&ctx, &mut app, vec![]);
        assert!(app.admin_page && caption(&page, "Press Play and enter the world first.").is_some());
        app.admin_page = false;
        app.servers[app.selected].address = "203.0.113.7:20042".into();
        assert!(caption(&frame(&ctx, &mut app, vec![]), "Cheats").is_none());
    }

    #[test]
    fn controller_can_open_admin_and_the_guide_can_leave_it_for_settings() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        frame(&ctx, &mut app, vec![]);
        app.focus_target(&ctx, FocusTarget::Play);
        let admin = app.focus_targets.iter().find(|(t, _)| *t == FocusTarget::Admin).unwrap().1;
        for _ in 0..app.focus_targets.len() {
            app.move_controller_focus(&ctx, false);
            if ctx.memory(|m| m.has_focus(admin)) { break; }
        }
        let staff = frame(&ctx, &mut app, vec![egui::Event::Key {
            key: egui::Key::Space, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(caption(&staff, "Start your local realm").is_some());
        click(&ctx, &mut app, caption(&staff, "Get started").unwrap().center());
        let welcome = frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, caption(&welcome, "Go to Settings").unwrap().center());
        let settings = frame(&ctx, &mut app, vec![]);
        assert!(caption(&settings, "Window size").is_some());
        assert!(!app.welcome_open && !app.admin_page);
    }

    /// At the default window size the Host page shows its warnings and who may join, unscrolled.
    #[test]
    fn hosting_shows_what_it_exposes_and_who_may_join() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let root = std::env::temp_dir().join(format!("osfr-host-page-{}", std::process::id()));
        app.launcher_dir = Some(root.clone());
        (app.host_page, app.host, app.host_internet, app.test_realm) = (true, true, true, true);
        let shown = (0..2).map(|_| ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(940.0, 790.0))),
            ..Default::default()
        }, |ctx| app.redesigned_ui(ctx))).last().unwrap();
        fn texts(shape: &egui::Shape, clip: egui::Rect, out: &mut String) {
            match shape {
                egui::Shape::Text(text) if clip.contains_rect(text.visual_bounding_rect()) => {
                    out.push_str(text.galley.text());
                    out.push('\n');
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, clip, out)),
                _ => (),
            }
        }
        let mut all = String::new();
        shown.shapes.iter().for_each(|s| texts(&s.shape, s.clip_rect, &mut all));
        for needed in ["your home's IP address", "Tailscale is safer", "Never open the admin page's port", "Only people I approve can join", "Anyone who has your join details"] {
            assert!(all.contains(needed), "{needed} not shown in:\n{all}");
        }
        assert!(!root.exists(), "looking at the page writes nothing");
    }

    /// No sandbox against a stranger's realm: nothing runs until the player answers.
    #[test]
    fn a_failed_sandbox_asks_before_playing_someone_elses_realm() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, None, false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        for label in ["Don't play", "Play without protection"] {
            app.unprotected = Some(("realm.example:20042".into(), UNPROTECTED.into()));
            frame(&ctx, &mut app, vec![]); // Let egui center its newly measured modal.
            let asked = frame(&ctx, &mut app, vec![]);
            assert!(app.unprotected.is_some() && app.pending.is_none());
            assert!(caption(&asked, "Play without protection?").is_some());
            click(&ctx, &mut app, caption(&asked, label).expect(label).center());
            // The second answer is for a realm that is not the selected one, so it starts nothing.
            assert!(app.unprotected.is_none() && app.pending.is_none());
        }
    }

    #[test]
    fn advanced_settings_toggle_opens_and_closes_the_actual_fields() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), true, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        for (expanded, label) in [(false, "+   Advanced settings"), (true, "−   Advanced settings")] {
            let view = frame(&ctx, &mut app, vec![]);
            assert_eq!(app.advanced_open, expanded);
            let button = caption(&view, label).expect("disclosure must be visible");
            click(&ctx, &mut app, button.center());
        }
        assert!(!app.advanced_open);
    }

    #[test]
    fn only_a_default_window_size_is_fitted_to_the_screen_and_only_once() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let fits = |app: &mut Launcher, prefs: serde_json::Value| {
            app.apply_prefs(&prefs);
            app.fit_window
        };
        assert!(fits(&mut app, serde_json::Value::Null) && app.first_size, "a new install");
        assert!(fits(&mut app, serde_json::json!({"width": 1024, "height": 768})), "the old default");
        assert!(!app.first_size, "a size that was saved never becomes the whole screen");
        assert!(!fits(&mut app, serde_json::json!({"width": 1280, "height": 720})));
        assert!(!fits(&mut app, serde_json::json!({"width": 1024, "height": 768, "window_fitted": true})));
        app.original_files = true;
        let saved = serde_json::from_str(&app.prefs_json()).unwrap();
        app.original_files = false;
        assert!(!fits(&mut app, saved));
        assert!(app.original_files);
        app.original_files = false;
        app.settings.fill = true;
        let saved = serde_json::from_str(&app.prefs_json()).unwrap();
        app.settings.fill = false;
        assert!(!fits(&mut app, saved));
        assert!(app.settings.fill, "the whole screen is remembered");
        // The screen in the desktop's units, its display scale, and the window asked for.
        for (screen, scale, size) in [
            ((3840.0, 2160.0), 1.0, (1600, 1000, true)),
            ((1920.0, 1080.0), 2.0, (1600, 992, true)),
            ((1920.0, 1080.0), 1.0, (1600, 992, false)),
            ((1366.0, 768.0), 1.0, (1350, 680, false)),
            ((320.0, 200.0), 1.0, (640, 480, false)),
        ] {
            let settings = LaunchSettings::first(LaunchSettings::room(screen.0, screen.1), (screen.0 * scale, screen.1 * scale));
            assert_eq!((settings.width, settings.height, settings.fill), size);
            settings.validate().unwrap();
        }
    }

    #[test]
    fn a_window_too_large_for_the_screen_is_made_to_fit_it() {
        let size = |width, height| LaunchSettings { width, height, fill: false };
        assert_eq!(size(1024, 768).within(1920.0, 748.0), size(1024, 748));
        assert_eq!(size(1600, 992).within(1920.0, 959.0), size(1600, 959));
        assert_eq!(size(1280, 720).within(1920.0, 959.0), size(1280, 720));
        assert_eq!(size(3840, 2160).within(200.0, 200.0), size(640, 480));
    }

    #[test]
    fn update_popup_waits_for_idle_and_keeps_its_recovery_actions_after_failure() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, None, false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.launcher_update = Some(LauncherOffer {
            tag: "v7.8.9".into(),
            notes: format!("## Realm selection fix\n{}", "Long release notes.\n".repeat(100)),
            state: UpdateState::Offered,
        });
        // Delayed discovery must not interrupt a queued or already-starting realm.
        app.play_after_server = true;
        assert!(caption(&frame(&ctx, &mut app, vec![]), "Update now").is_none());
        app.play_after_server = false;
        app.pending_local = Some(mpsc::channel().1);
        assert!(caption(&frame(&ctx, &mut app, vec![]), "Update now").is_none());
        app.pending_local = None;
        frame(&ctx, &mut app, vec![]); // Let egui center its newly measured modal.
        let shown = frame(&ctx, &mut app, vec![]);
        for label in ["Launcher v7.8.9 is available", "Realm selection fix", "Update now", "Later"] {
            assert!(caption(&shown, label).is_some(), "not visible: {label}");
        }

        // Stand in for a worker without downloading or spawning anything.
        let (tx, rx) = mpsc::channel();
        app.launcher_update.as_mut().unwrap().state = UpdateState::Installing(rx);
        app.play();
        app.play_locally();
        assert!(!app.settings_page && app.message == INTRO, "neither play path can start");
        let waiting = frame(&ctx, &mut app, vec![]);
        assert!(caption(&waiting, "Later").is_none());
        tx.send(Err("Folder is read-only.".into())).unwrap();
        let failed = frame(&ctx, &mut app, vec![]);
        for label in ["Could not update: Folder is read-only.", "Try again", "Later"] {
            assert!(caption(&failed, label).is_some(), "not visible: {label}");
        }
        let link = caption(&failed, "Open official release page").unwrap().center();
        let clicked = click(&ctx, &mut app, link);
        assert!(clicked.platform_output.commands.iter().any(|cmd| matches!(cmd,
            egui::OutputCommand::OpenUrl(url) if url.url == "https://github.com/Thomasc33/free-realms-revival/releases/tag/v7.8.9"
        )));
        let later = caption(&clicked, "Later").unwrap().center();
        click(&ctx, &mut app, later);
        assert!(app.launcher_update.is_none());
    }
}
