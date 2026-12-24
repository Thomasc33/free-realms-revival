//! What players of the realm on this PC reported about others: the count on the Host page and the list behind it.
//! It comes from the server's own file, so the host can read it while no realm runs.
use super::*;
use osfr_launcher::player_reports::{LIMITS, Report, read};

/// Rows drawn at first, and with each press of [`OLDER`].
const STEP: usize = 30;
const OLDER: &str = "Show older ones";
const CLOSE: &str = "Close";
const SOFT: Color32 = Color32::from_rgb(214, 210, 250);
const GOLD: Color32 = Color32::from_rgb(255, 236, 160);

#[derive(Default)]
pub(crate) struct HostedReports {
    pub open: bool,
    older: usize,
    looked: Option<Instant>,
    /// The file as it was read last: when it was written, and how long it is.
    seen: Option<(SystemTime, u64)>,
    list: Vec<Report>,
    problem: Option<String>,
}

impl HostedReports {
    /// Every few seconds while the Host page is on screen. The file is read only after a change.
    fn look(&mut self, file: &Path) {
        if self.looked.is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.looked = Some(Instant::now());
        let now = std::fs::metadata(file).ok().and_then(|found| Some((found.modified().ok()?, found.len())));
        if now.is_none() || now != self.seen {
            let found = read(file, book::now());
            self.problem = found.as_ref().err().map(ToString::to_string);
            self.seen = now.filter(|_| found.is_ok());
            self.list = found.unwrap_or_default();
        }
    }
}

fn count(reports: usize) -> String {
    if reports == 1 { "1 player report".into() } else { format!("{reports} player reports") }
}

/// Labels only: they show what players typed as it is, with no links and no formatting.
fn row(ui: &mut egui::Ui, report: &Report, now: u64) {
    let say = |ui: &mut egui::Ui, text: String, color| ui.label(RichText::new(text).color(color));
    let (from, about) = (&report.from, &report.about);
    say(ui, format!("{}  #{}  ·  {}  ·  {}", about.name, about.character, report.kind.words(), admin::ago(now, report.time)), GOLD);
    say(ui, format!("Reported by {}  #{}", from.name, from.character), Color32::WHITE);
    if !report.words.is_empty() {
        say(ui, format!("In their words: {}", report.words), Color32::WHITE);
    }
    if report.lines.is_empty() {
        say(ui, format!("{} wrote nothing to them in the hour before.", about.name), SOFT);
    }
    for line in &report.lines {
        say(ui, format!("{} min before  [{}]  {}", report.time.saturating_sub(line.time) / 60, line.channel, line.text), SOFT);
    }
    ui.separator();
}

impl Launcher {
    /// On the Host page, for whoever hosts or once did.
    pub(crate) fn reports_button(&mut self, ui: &mut egui::Ui) {
        let Some(local) = self.launcher_dir.as_deref().map(LocalSettings::packaged) else { return };
        if self.age.solo_only() || !local.takes_reports() {
            return;
        }
        self.hosted_reports.look(&local.player_reports());
        ui.ctx().request_repaint_after(Duration::from_secs(3));
        let label = match self.hosted_reports.list.len() {
            0 if self.hosted_reports.problem.is_some() => "Player reports".into(),
            0 if !self.host => return,
            reports => count(reports),
        };
        if theme::button(ui, &self.art, &label, Vec2::new(220.0, 40.0), true, theme::ButtonSkin::Standard).clicked() {
            self.hosted_reports.open = true;
            self.hosted_reports.older = 0;
        }
    }

    pub(crate) fn reports_window(&mut self, ctx: &egui::Context) {
        if !self.hosted_reports.open {
            return;
        }
        let mut older = false;
        let shown = STEP * (self.hosted_reports.older + 1);
        let pressed = self.dialog(ctx, "rd-player-reports", Vec2::new(720.0, 640.0), "Player reports", &[(CLOSE, 150.0, true)], |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(format!(
                "Only you see this list, on this computer. It is in no backup and is sent to nobody. A report is deleted after {} days. \
                 To mute or ban somebody, press Admin while your realm runs, then Players.",
                LIMITS.keep_days
            )).color(Color32::WHITE));
            ui.separator();
            let list = &self.hosted_reports.list;
            if let Some(error) = &self.hosted_reports.problem {
                ui.label(RichText::new(format!("The reports cannot be read: {error}")).color(GOLD));
                return;
            }
            if list.is_empty() {
                ui.label(RichText::new("Nobody has reported anything.").color(Color32::WHITE));
            }
            let now = book::now();
            list.iter().take(shown).for_each(|report| row(ui, report, now));
            if list.len() > shown {
                older = theme::button(ui, &self.art, OLDER, Vec2::new(200.0, 40.0), true, theme::ButtonSkin::Standard).clicked();
            }
        });
        self.hosted_reports.older += usize::from(older);
        if pressed == Some(CLOSE) || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.hosted_reports.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use redesign::update_popup_tests::{caption, frame_at};

    #[test]
    fn the_host_page_counts_reports_and_shows_them_as_plain_text() {
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        let root = std::env::temp_dir().join(format!("osfr-hosted-reports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = LocalSettings::packaged(&root).player_reports();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(root.join("server/.osfr-release.json"), r#"{"tag":"v0.5.2"}"#).unwrap();
        let report = |time, words: &str| {
            let person = |character, name: &str| serde_json::json!({"character": character, "name": name});
            let lines = [serde_json::json!({"time": time - 120, "channel": "say", "text": "<b>go away</b>"})];
            serde_json::json!({"time": time, "account": 1, "from": person(1, "Mina Oak"), "about": person(2, "Theo Ash"),
                "kind": "bullying", "words": words, "lines": lines}).to_string()
        };
        let now = book::now();
        let rows = [report(now - 91 * 86_400, "too old"), report(now - 7200, "[first](http://x)"), report(now - 300, "second")];
        std::fs::write(&file, rows.join("\n")).unwrap();
        app.launcher_dir = Some(root.clone());
        (app.host_page, app.host) = (true, true);
        let size = Vec2::new(940.0, 790.0);
        let page = frame_at(&ctx, &mut app, vec![], size);
        let at = caption(&page, "2 player reports").expect("the count").center();
        for pressed in [true, false] {
            let button = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame_at(&ctx, &mut app, vec![egui::Event::PointerMoved(at), button], size);
        }
        frame_at(&ctx, &mut app, vec![], size); // egui centres its newly measured window
        let list = frame_at(&ctx, &mut app, vec![], size);
        let top = |text: &str| caption(&list, text).unwrap_or_else(|| panic!("{text}")).top();
        assert!(top("In their words: second") < top("In their words: [first](http://x)"), "the newest first");
        assert!(caption(&list, "2 min before  [say]  <b>go away</b>").is_some());
        assert!(caption(&list, "In their words: too old").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
