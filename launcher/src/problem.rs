//! The Report a problem page: the player writes, reads exactly what will be public, and only then sends it.
use super::*;
use osfr_launcher::reports::{self, Kind, REPORTS_URL};
use osfr_launcher::scrub::{Known, MAX_TEXT, MAX_TITLE, public_text, public_title};
use redesign::{PANEL_PAD, panel_title, themed_scroll};

const MOST_WORDS: usize = 2000;
const SOFT: Color32 = Color32::from_rgb(214, 210, 250);
const WARN: Color32 = Color32::from_rgb(255, 236, 160);

#[derive(Default)]
pub(crate) struct Problem {
    pub page: bool,
    kind: Kind,
    words: String,
    details: bool,
    /// On screen to be read: the title and text as they will be public.
    ready: Option<(String, String)>,
    sending: Option<mpsc::Receiver<Result<String, String>>>,
    /// The issue it became.
    sent: Option<String>,
    note: String,
    /// For the technical details.
    graphics: String,
    pub last_exit: Option<u32>,
}

impl Problem {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        use eframe::glow::{HasContext, RENDERER};
        // SAFETY: eframe made this context current on this thread before it calls the app's creator.
        let graphics = cc.gl.as_ref().map(|gl| unsafe { gl.get_parameter_string(RENDERER) });
        Self { graphics: graphics.unwrap_or_default(), ..Self::default() }
    }
}

/// The character names in the local realm's save.
fn character_names(root: &Path, known: &mut Known) {
    fn walk(value: &serde_json::Value, known: &mut Known) {
        match value {
            serde_json::Value::Object(rows) => {
                for (key, value) in rows {
                    let name = ["first_name", "last_name", "handle", "display_name", "username"].contains(&key.as_str());
                    match value.as_str().filter(|_| name) {
                        Some(text) => known.name(text),
                        None => walk(value, known),
                    }
                }
            }
            serde_json::Value::Array(rows) => rows.iter().for_each(|row| walk(row, known)),
            _ => (),
        }
    }
    for file in ["identity.json", "identity.accounts.json"] {
        let path = root.join("server").join("state").join(file);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() < 16 << 20)
            && let Ok(bytes) = std::fs::read(&path)
            && let Ok(value) = serde_json::from_slice(&bytes)
        {
            walk(&value, known);
        }
    }
}

/// Dark text on a light box that grows with it.
fn editor(ui: &mut egui::Ui, text: &mut String, hint: &str, rows: usize, limit: usize) {
    egui::Frame::new().fill(Color32::from_rgb(250, 249, 255)).corner_radius(8).inner_margin(10).show(ui, |ui| {
        ui.visuals_mut().override_text_color = Some(theme::DARK_INK);
        // One line of text still wraps: the player must see all of what becomes public.
        let mut edit = egui::TextEdit::multiline(text);
        if rows == 1 {
            edit = edit.return_key(None);
        }
        ui.add(edit.hint_text(hint).desired_rows(rows).desired_width(f32::INFINITY).char_limit(limit).frame(false));
        if rows == 1 && text.contains(['\n', '\r']) {
            *text = text.replace(['\n', '\r'], " ");
        }
    });
}

fn say(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).size(15.0).color(color));
}

impl Launcher {
    /// What this PC knows about the player: names and servers that must not be in a report.
    fn known_to_us(&self) -> Known {
        let mut known = Known::from_this_pc();
        for (id, label) in self.profiles.iter().filter(|(id, _)| id != LOCAL_PROFILE) {
            known.name(id);
            known.name(label);
        }
        for server in self.servers.iter().filter(|server| !strangers::on_this_pc(&server.address)) {
            known.address(&server.name);
            known.address(&server.address);
        }
        // Also those of realms on this PC or off the list. A public name is no secret.
        let own_names = self.book.own_names().chain([self.join_own_name.as_str(), self.realm_name.as_str()]);
        own_names.for_each(|name| known.phrase(name));
        for address in [&self.join_address, &self.join_broker, &self.host_public] {
            known.address(address);
        }
        if let Some(address) = self.host_address {
            known.address(&address.to_string());
        }
        known.name(&self.join_handle);
        self.approved.iter().flat_map(|names| names.lines()).for_each(|name| known.name(name));
        if let Some(root) = &self.launcher_dir {
            character_names(root, &mut known);
        }
        known
    }

    fn technical_details(&self) -> String {
        let server = self.launcher_dir.as_deref().map(osfr_launcher::local::server_release).unwrap_or_default();
        let ended = self.problem.last_exit.map_or("not known".into(), |code| format!("0x{code:08X}"));
        let or_none = |text: &str| if text.is_empty() { "none".to_owned() } else { text.to_owned() };
        let mut text = format!(
            "### Technical details\n- Launcher: {}\n- Server: {}\n- System: {}\n- Graphics card: {}\n- The last game ended with: {ended}\n",
            env!("CARGO_PKG_VERSION"),
            or_none(&server),
            reports::system(),
            or_none(&self.problem.graphics),
        );
        let folder = match &self.local {
            Some(realm) => Some(realm.log_dir.clone()),
            None => auth::profile_directory(LOCAL_PROFILE).ok().map(|profile| profile.join("realm").join("logs")),
        };
        let mut lines = diagnostics::recent();
        lines.extend(folder.iter().flat_map(|folder| reports::server_lines(folder)));
        if !lines.is_empty() {
            text += &format!("\n```\n{}\n```\n", lines.join("\n"));
        }
        text
    }

    fn prepare_report(&mut self) {
        let words = self.problem.words.trim();
        let known = self.known_to_us();
        // Cleaned before it is cut: half an address is not recognised any more.
        let first = public_text(words, &known).lines().next().unwrap_or_default().to_owned();
        let kind = self.problem.kind.label();
        let mut text = format!("### What happened\n{words}\n\nKind: {kind}\n");
        if self.problem.details {
            text += &format!("\n{}", self.technical_details());
        }
        let title = public_title(&format!("{kind}: {first}"), &known);
        self.problem.ready = Some((title, public_text(&text, &known)));
        self.problem.note.clear();
    }

    /// Whether the text on screen may leave as it is: the player may have typed something private into it.
    fn still_public(&mut self) -> bool {
        let known = self.known_to_us();
        let Some((title, text)) = &mut self.problem.ready else {
            return false;
        };
        let clean = (public_title(title, &known), public_text(text, &known));
        if (title.trim(), text.trim()) == (clean.0.as_str(), clean.1.as_str()) {
            return true;
        }
        (*title, *text) = clean;
        self.problem.note = "The launcher changed something in your text. Please read it again, then press the button once more.".into();
        false
    }

    pub(crate) fn poll_report(&mut self, ctx: &egui::Context) {
        if self.problem.sending.is_none() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let reply = take_reply(&mut self.problem.sending);
        if self.problem.sending.is_some() {
            return;
        }
        match reply.unwrap_or_else(|| Err("Sending stopped.".into())) {
            Ok(link) => {
                self.problem.sent = Some(link);
                self.problem.ready = None;
                self.problem.words.clear();
                self.problem.note.clear();
            }
            Err(error) => {
                self.problem.note = format!("{error} Try again later, or use Open on GitHub.");
            }
        }
    }

    pub(crate) fn report_screen(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, egui::Sense::hover());
        ui.painter().add(theme::panel_shape(&self.art, rect));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(PANEL_PAD)), |ui| {
            panel_title(ui, "Report a problem");
            themed_scroll(ui);
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
                state.fg_stroke = egui::Stroke::new(2.5_f32, theme::DARK_INK); // ticks and dots
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if let Some(link) = self.problem.sent.clone() {
                    self.report_sent(ui, &link);
                } else if self.problem.ready.is_some() {
                    self.report_preview(ui);
                } else {
                    self.report_form(ui);
                }
            });
        });
    }

    fn report_button(&self, ui: &mut egui::Ui, label: &str, width: f32, enabled: bool) -> bool {
        theme::button(ui, &self.art, label, Vec2::new(width, 46.0), enabled, theme::ButtonSkin::Standard).clicked()
    }

    fn report_form(&mut self, ui: &mut egui::Ui) {
        say(ui, "Tell us what went wrong. Everyone can read reports, so leave out names (your character's too), your age, where you live, passwords and ways to contact you.", Color32::WHITE);
        ui.horizontal_wrapped(|ui| {
            for kind in Kind::ALL {
                ui.radio_value(&mut self.problem.kind, kind, RichText::new(kind.label()).size(15.0).color(Color32::WHITE));
            }
        });
        editor(ui, &mut self.problem.words, "What did you do? What happened? What did you expect?", 7, MOST_WORDS);
        ui.checkbox(&mut self.problem.details, RichText::new("Add technical details").size(15.0).color(Color32::WHITE));
        say(ui, "Versions of the launcher, server and system, the graphics card, how the last game ended, and a few log lines without names or chat.", SOFT);
        let ready = self.problem.words.trim().chars().count() >= 10;
        if self.report_button(ui, "See what will be public", 270.0, ready) {
            self.prepare_report();
        }
        say(ui, "Nothing is sent yet: you read it first.", SOFT);
        say(ui, "Found a way to harm players or hosts? Do not report it here. On our GitHub page, choose Security, then Report a vulnerability.", SOFT);
    }

    fn report_preview(&mut self, ui: &mut egui::Ui) {
        say(ui, "This is exactly what everyone on the internet will be able to read, for ever. The launcher took out private details it recognised, but it can miss some. Read it and change what you like.", WARN);
        let sending = self.problem.sending.is_some();
        if let Some((title, text)) = &mut self.problem.ready {
            ui.add_enabled_ui(!sending, |ui| {
                editor(ui, title, "Title", 1, MAX_TITLE);
                editor(ui, text, "", 9, MAX_TEXT);
            });
        }
        if !self.problem.note.is_empty() {
            say(ui, &self.problem.note, WARN);
        }
        let filled = self.problem.ready.as_ref().is_some_and(|(title, text)| !title.trim().is_empty() && !text.trim().is_empty());
        let can = !sending && filled && self.screenshot.is_none();
        ui.horizontal_wrapped(|ui| {
            if self.report_button(ui, "Back", 100.0, !sending) {
                self.problem.ready = None;
                self.problem.note.clear();
            }
            if !REPORTS_URL.is_empty() {
                let label = if sending { "Sending..." } else { "Make it public" };
                if self.report_button(ui, label, 190.0, can) && self.still_public() {
                    self.send_report(ui.ctx());
                }
            }
            if self.report_button(ui, "Open on GitHub", 190.0, can) && self.still_public() {
                self.open_on_github(ui.ctx());
            }
            if self.report_button(ui, "Copy", 100.0, can)
                && self.still_public()
                && let Some((title, text)) = &self.problem.ready
            {
                ui.ctx().copy_text(format!("{title}\n\n{text}"));
                self.problem.note = "Copied.".into();
            }
        });
        say(ui, "Open on GitHub needs a GitHub account, and shows its name. The report is public once you send it there.", SOFT);
    }

    fn send_report(&mut self, ctx: &egui::Context) {
        let Some((title, text)) = self.problem.ready.clone() else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        self.problem.sending = Some(receiver);
        self.problem.note.clear();
        let (ctx, kind) = (ctx.clone(), self.problem.kind);
        std::thread::spawn(move || {
            let _ = sender.send(reports::send(REPORTS_URL, kind, title.trim(), text.trim()));
            ctx.request_repaint();
        });
    }

    fn open_on_github(&mut self, ctx: &egui::Context) {
        let Some((title, text)) = &self.problem.ready else {
            return;
        };
        let (link, whole) = reports::form_link(title.trim(), text.trim());
        if !whole {
            ctx.copy_text(text.trim().to_owned());
        }
        self.problem.note = if whole {
            "Your browser opens GitHub with the report filled in."
        } else {
            "The report is too long for a link, so it is copied. Paste it into the big box on GitHub."
        }
        .into();
        ctx.open_url(egui::OpenUrl::new_tab(link));
    }

    fn report_sent(&mut self, ui: &mut egui::Ui, link: &str) {
        say(ui, "Thank you! Your report is public now. You can follow it here:", Color32::WHITE);
        ui.hyperlink_to(RichText::new(link).size(15.0).color(WARN), link);
        if self.report_button(ui, "Report something else", 260.0, true) {
            self.problem.sent = None;
        }
    }

    /// For `--screenshot`.
    pub(crate) fn preview_report(&mut self, read: bool) {
        self.problem.page = true;
        self.problem.kind = Kind::Quest;
        self.problem.words = "The quest marker is gone after I talk to the baker. I looked in C:\\Users\\Rowan\\AppData and asked @rowan at 203.0.113.7.".into();
        self.problem.details = true;
        if read {
            self.prepare_report();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Launcher {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        Launcher::new(&cc, None, false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap()
    }

    #[test]
    fn a_report_holds_nothing_private_and_details_only_when_ticked() {
        let mut app = app();
        app.join_handle = "Willow Brook".into();
        app.servers.push(Server {
            name: "Housing Party".into(),
            address: "play.example.org:20042".into(),
            profile_id: String::new(),
            patch: PatchSource::default(),
        });
        app.problem.words = "Willow fell through the floor\non housing party at play.example.org, see #4 @octocat".into();
        app.prepare_report();
        let (title, text) = app.problem.ready.clone().unwrap();
        assert_eq!(title, "Something else: [name] fell through the floor");
        assert!(text.contains("on [address] at [address], see No. 4 [name]"), "{text}");
        assert!(!text.contains("Technical details"));
        app.problem.details = true;
        app.problem.graphics = "NVIDIA GeForce RTX 4070/PCIe/SSE2".into();
        app.problem.last_exit = Some(0xC000_0005);
        app.prepare_report();
        let (_, text) = app.problem.ready.clone().unwrap();
        for line in [
            concat!("- Launcher: ", env!("CARGO_PKG_VERSION")),
            if cfg!(windows) { "- System: Windows 1" } else { "- System: " },
            "- Graphics card: NVIDIA GeForce RTX 4070/PCIe/SSE2",
            "- The last game ended with: 0xC0000005",
        ] {
            assert!(text.contains(line), "{line} in {text}");
        }
        assert!(app.still_public(), "what is shown is what goes out");

        app.problem.words = format!("{} rowan@example.com", "x ".repeat(25));
        for filler in 0..40 {
            app.problem.words.insert(0, if filler % 2 == 0 { 'y' } else { ' ' });
            app.prepare_report();
            let title = &app.problem.ready.as_ref().unwrap().0;
            assert!(!title.contains("rowan"), "{title}");
        }
    }

    #[test]
    fn the_players_own_realm_names_stay_out_of_a_report_and_public_ones_may_stay() {
        let mut app = app();
        let public = osfr_launcher::directory::Listing { identity: "02".repeat(32), name: "Kart Error".into(), ..Default::default() };
        app.book.toggle(&public);
        for (n, address, own_name) in [(1, "127.0.0.1", "Attic Box"), (2, "203.0.113.2", ""), (3, "203.0.113.3", "Sam's realm")] {
            let id = format!("realm-{n}");
            let profile = auth::Profile::new(&id, "zed", &format!("{address}:20043"), [n; 32], "zed").unwrap();
            app.add_server(&JoinedRealm { profile, address: format!("{address}:20042"), public_key: String::new() });
            app.book.call(&[n; 32], &id, own_name, &[]);
        }
        app.realm_name = "Pine Lodge".into();
        app.problem.words = "attic box, Sam's realm and Pine Lodge show auth_error, Kart Error too".into();
        app.prepare_report();
        let (_, text) = app.problem.ready.clone().unwrap();
        assert!(text.contains("[name], [name] and [name] show auth_error, Kart Error too"), "{text}");
    }

    #[test]
    fn something_private_typed_into_the_last_text_stops_the_report_once() {
        let mut app = app();
        app.problem.words = "The door does not open".into();
        app.prepare_report();
        app.problem.ready.as_mut().unwrap().1 += "\nwrite to rowan@example.com";
        assert!(!app.still_public());
        assert!(app.problem.ready.as_ref().unwrap().1.ends_with("write to [email]"));
        assert!(!app.problem.note.is_empty());
        assert!(app.still_public());
    }

    #[test]
    fn a_failed_report_stays_on_screen_and_a_sent_one_shows_its_link() {
        let (ctx, mut app) = (egui::Context::default(), app());
        for (reply, sent) in [(Err("offline".to_owned()), false), (Ok("https://github.com/x".to_owned()), true)] {
            app.problem.words = "The door does not open".into();
            app.prepare_report();
            let (sender, receiver) = mpsc::channel();
            app.problem.sending = Some(receiver);
            app.poll_report(&ctx);
            assert!(app.problem.sending.is_some(), "still waiting");
            sender.send(reply).unwrap();
            app.poll_report(&ctx);
            assert!(app.problem.sending.is_none());
            assert_eq!((app.problem.sent.is_some(), app.problem.ready.is_none()), (sent, sent));
        }
    }
}
