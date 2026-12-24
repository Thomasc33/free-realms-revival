//! What players of the realm on this PC reported about others: the count on the Host page and the list behind it.
//! It comes from the server's own file, so the host can read it while no realm runs.
use super::*;
use osfr_launcher::player_reports::{Found, LIMITS, Owned, Report, characters, plain, read};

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
    /// The files as they were read last: when each was written, and how long it is.
    seen: [Option<(SystemTime, u64)>; 2],
    found: Found,
    /// Who has which character now, if that can be read.
    now: Option<Vec<Owned>>,
    problem: Option<String>,
}

impl HostedReports {
    /// Every few seconds while the Host page is on screen. The files are read only after a change.
    fn look(&mut self, local: &LocalSettings) {
        if self.looked.is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.looked = Some(Instant::now());
        let files = [local.player_reports(), local.account_store()];
        let seen = files.each_ref().map(|file| {
            let found = std::fs::metadata(file).ok()?;
            Some((found.modified().ok()?, found.len()))
        });
        // What could not be read is tried again.
        if seen[0] != self.seen[0] || self.problem.is_some() {
            let found = read(&files[0]);
            self.problem = found.as_ref().err().map(ToString::to_string);
            self.found = found.unwrap_or_default();
        }
        if seen[1] != self.seen[1] || self.now.is_none() {
            self.now = characters(&files[1]).ok();
        }
        self.seen = seen;
    }
}

fn count(reports: usize) -> String {
    if reports == 1 { "1 player report".into() } else { format!("{reports} player reports") }
}

fn say(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).color(color));
}

/// Words of a player, as plain text. The bar runs along every line, also where a long one wraps, so that none of
/// it can look like ours.
fn quoted(ui: &mut egui::Ui, text: &str) {
    let margin = egui::Margin { left: 14, ..Default::default() };
    let all = egui::Frame::new().inner_margin(margin).show(ui, |ui| say(ui, &plain(text), Color32::WHITE)).response.rect;
    ui.painter().vline(all.left() + 5.0, all.y_range(), egui::Stroke::new(3.0_f32, GOLD));
}

fn row(ui: &mut egui::Ui, report: &Report, today: &str, now: u64) {
    let (from, about) = (&report.from, &report.about);
    let name = plain(&about.name);
    say(ui, &format!("{name}  #{}  ·  {}  ·  {}", about.character, report.kind.words(), admin::ago(now, report.time)), GOLD);
    say(ui, today, Color32::WHITE);
    say(ui, &format!("Reported by {}  #{}  ·  account {}", plain(&from.name), from.character, report.account), SOFT);
    if !report.words.is_empty() {
        say(ui, "In their words:", SOFT);
        quoted(ui, &report.words);
    }
    if report.lines.is_empty() {
        say(ui, &format!("The server remembers no lines from {name}."), SOFT);
    }
    for line in &report.lines {
        say(ui, &format!("{} min before  [{}]", report.time.saturating_sub(line.time) / 60, plain(&line.channel)), SOFT);
        quoted(ui, &line.text);
    }
}

impl Launcher {
    /// On the Host page, for whoever hosts or once did.
    pub(crate) fn reports_button(&mut self, ui: &mut egui::Ui) {
        let Some(local) = self.launcher_dir.as_deref().map(LocalSettings::packaged) else { return };
        if self.age.solo_only() || !local.takes_reports() {
            return;
        }
        self.hosted_reports.look(&local);
        ui.ctx().request_repaint_after(Duration::from_secs(3));
        let unreadable = self.hosted_reports.problem.is_some() || self.hosted_reports.found.unreadable > 0;
        let label = match self.hosted_reports.found.reports.len() {
            0 if unreadable => "Player reports".into(),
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
        let (mut older, mut ban) = (false, None);
        let shown = STEP * (self.hosted_reports.older + 1);
        let running = self.local.as_ref().and_then(|realm| realm.admin_addr);
        let pressed = self.dialog(ctx, "rd-player-reports", Vec2::new(720.0, 640.0), "Player reports", &[(CLOSE, 150.0, true)], |ui| {
            ui.set_min_width(ui.available_width());
            let HostedReports { found, now: owned, problem, .. } = &self.hosted_reports;
            say(ui, &format!(
                "Only you see this list, on this computer. It is in no backup and is sent to nobody. A report is deleted after {} days, \
                 when your realm runs.",
                LIMITS.keep_days
            ), Color32::WHITE);
            if running.is_none() && owned.is_some() && !found.reports.is_empty() {
                say(ui, "To ban somebody, start your realm first.", Color32::WHITE);
            }
            if let Some(line) = found.unreadable_line(&LIMITS) {
                say(ui, &line, GOLD);
            }
            ui.separator();
            if let Some(error) = problem {
                say(ui, &format!("The reports cannot be read: {error}"), GOLD);
                return;
            }
            if found.reports.is_empty() && found.unreadable == 0 {
                say(ui, "Nobody has reported anything.", Color32::WHITE);
            }
            let now = book::now();
            for report in found.reports.iter().take(shown) {
                let today = report.today(owned.as_deref());
                row(ui, report, &today, now);
                let account = report.about_account;
                if account != 0 && owned.is_some() {
                    let label = format!("Ban account {account}");
                    if theme::button(ui, &self.art, &label, Vec2::new(220.0, 36.0), running.is_some(), theme::ButtonSkin::Standard).clicked() {
                        ban = Some((account, today));
                    }
                }
                ui.separator();
            }
            if found.reports.len() > shown {
                older = theme::button(ui, &self.art, OLDER, Vec2::new(200.0, 40.0), true, theme::ButtonSkin::Standard).clicked();
            }
        });
        self.hosted_reports.older += usize::from(older);
        if let (Some((account, today)), Some(addr)) = (ban, running) {
            self.open_cheats(); // the Admin page
            self.staff.ask_to_ban(addr, account, today);
            self.hosted_reports.open = false;
        }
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
            serde_json::json!({"time": time, "account": 1, "from": person(1, "Mina Oak"), "about": person(2, "Theo Ash"), "about_account": 5,
                "kind": "bullying", "words": words, "lines": lines}).to_string()
        };
        let now = book::now();
        let rows = ["no report".into(), report(now - 7200, "[first](http://x)"), report(now - 300, &format!("second{}Theo Ash", " ".repeat(90)))];
        std::fs::write(&file, rows.join("\n")).unwrap();
        // The name went to somebody else since; the account has another character.
        let owned = |account, first: &str| serde_json::json!({"owner_account_id": account, "identity": {"first_name": first, "last_name": "Ash"}});
        let accounts = serde_json::json!({"store": {"characters": {"3": owned(6, "Theo"), "4": owned(5, "Tim")}}});
        std::fs::create_dir_all(root.join("server/state")).unwrap();
        std::fs::write(LocalSettings::packaged(&root).account_store(), accounts.to_string()).unwrap();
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
        assert!(top("second Theo Ash") < top("[first](http://x)"), "the newest first");
        assert!(top("2 min before  [say]") < top("<b>go away</b>"));
        top("That character is deleted. Account 5 has now: Tim Ash (number 4).");
        top("Ban account 5");
        top("1 report cannot be read. It is still in the file.");
        // Without the accounts the reports are still there, and nobody is called deleted.
        std::fs::remove_file(LocalSettings::packaged(&root).account_store()).unwrap();
        app.hosted_reports.looked = None;
        frame_at(&ctx, &mut app, vec![], size);
        let list = frame_at(&ctx, &mut app, vec![], size);
        assert!(caption(&list, "[first](http://x)").is_some() && caption(&list, "Ban account 5").is_none());
        assert!(caption(&list, "Account 5. The accounts of this world cannot be read, so its characters are not known.").is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}
