//! The player's say in the player count (`osfr_launcher::player_count`): a question with two equal answers,
//! and a switch in Settings. Nobody is counted without a yes, and only players old enough to play with others
//! (`age_gate.rs`) are asked or counted. The choice is kept beside the last counted day, not in launcher.json:
//! each launcher window writes the whole of that from its own memory.
use super::*;
use age_gate::Next;
use osfr_launcher::player_count;
use serde_json::Value;

/// The field in launcher.json: how often the question was on screen.
pub(crate) const FIELD: &str = "count_asked";
/// Somebody who closes the question this often does not want it.
const ASK: u64 = 3;
const TITLE: &str = "May we count you?";
const YES: &str = "Count me";
const NO: &str = "Don't count me";
const ADDRESS: &str = "GitHub sees your internet address, as it already does when the launcher looks for updates. This computer remembers your \
    answer and the last day that was counted.";
const QUESTION: [&str; 5] = [
    "We would like to know how many people play Free Realms Revival. You decide. The game is the same if you say no.",
    "If you say yes: on a day you play, the launcher asks GitHub for one tiny file. The file's name tells which system you \
     use, like Windows or Mac. It also tells if this is the first day we count you, your first day this week or this month, or just \
     another day.",
    "We see how often each file was asked for, and so can everybody. There is no name and no ID.",
    ADDRESS,
    "You can change your answer in Settings at any time.",
];
const SWITCH: &str = "Count me as a player";
const SHORT: &str = "On a day you play, the launcher asks GitHub for one tiny file. Its name tells your system and if it is \
    the first day we count you, or your first this week or this month. Everybody can see the totals. No name, no ID.";
const PARENTS: &str = "For parents: only players who gave an age of 16 or more are asked or counted.";
const YOUNG: &str = "Player count: you are not counted.";
const UNSAVED: &str = "Your \"no\" could not be saved yet. It holds until you close the launcher, and the launcher keeps trying to save it. If this \
    stays here, check that your disk is not full.";
const HOW: &str = "How we count";
const GUIDE: &str = "https://github.com/Thomasc33/free-realms-revival/blob/main/docs/Player-Count.md";

pub(crate) struct Counting {
    /// Where the choice is kept; `None` in a build that counts nobody.
    file: Option<PathBuf>,
    pub asked: u64,
    /// At this start.
    stage: Stage,
    /// A "no" that is not on the disk yet, and when that was last tried.
    unsaved: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    NotAsked,
    OnScreen,
    Done,
}

impl Default for Counting {
    fn default() -> Self {
        // The release workflow runs this program's tests with a release's settings.
        let available = player_count::BASE.is_some() && !cfg!(test);
        Self { file: available.then(player_count::file).flatten(), asked: 0, stage: Stage::NotAsked, unsaved: None }
    }
}

impl Counting {
    pub fn load(&mut self, saved: &Value) {
        self.asked = self.asked.max(saved.as_u64().unwrap_or(0));
    }

    /// Read from the file each time, for another launcher window may have changed it.
    fn choice(&self) -> Option<bool> {
        player_count::choice(self.file.as_ref()?).filter(|on| !(*on && self.unsaved.is_some()))
    }

    /// Once more, for a "no" that could not be saved.
    pub fn save_off(&mut self) {
        if let (Some(_), Some(file)) = (self.unsaved, &self.file) {
            self.unsaved = player_count::choose(file, false).is_err().then(Instant::now);
        }
    }
}

impl Launcher {
    /// The game has started.
    pub(crate) fn count_start(&mut self) {
        if let Some(file) = self.counted_in() {
            player_count::played(file);
        }
    }

    /// The file of the choice, if this player may be counted now.
    fn counted_in(&mut self) -> Option<PathBuf> {
        self.fresh_age();
        self.counting.file.clone().filter(|_| self.age.allowed() && self.counting.choice() == Some(true))
    }

    /// The age as the last window to ask for it saved it: launcher.json is beside the choice.
    fn fresh_age(&mut self) {
        if let Some(file) = &self.counting.file {
            self.sync_age(&file.with_file_name("launcher.json"));
        }
    }

    pub(crate) fn choose_count(&mut self, on: bool) {
        self.counting.stage = Stage::Done;
        if on {
            self.fresh_age();
        }
        let Some(file) = self.counting.file.as_ref().filter(|_| !on || self.age.allowed()) else { return };
        match player_count::choose(file, on) {
            Ok(()) => self.counting.unsaved = None,
            Err(error) => {
                log::warn!("player count: the choice was not saved: {error}");
                if on {
                    self.message = "Your answer could not be saved, so you are not counted. You can try again in Settings.".into();
                } else {
                    self.counting.unsaved = Some(Instant::now());
                    self.message = UNSAVED.into();
                }
            }
        }
    }

    /// A yes from before the age was known, or from another window, does not outlive an age under 16.
    pub(crate) fn uncount_the_young(&mut self) {
        if self.counting.choice() == Some(true) {
            self.choose_count(false);
        }
    }

    /// Every second while a "no" is not saved.
    pub(crate) fn retry_count(&mut self, ctx: &egui::Context) {
        const PAUSE: Duration = Duration::from_secs(1);
        let Some(tried) = self.counting.unsaved else { return };
        if tried.elapsed() >= PAUSE {
            self.counting.save_off();
            if self.counting.unsaved.is_none() {
                self.message = "Your \"no\" to the player count is saved now.".into();
                return;
            }
        }
        ctx.request_repaint_after(PAUSE);
    }

    /// The question, when the game is ready to play and nothing else is on screen or going on.
    pub(crate) fn count_window(&mut self, ctx: &egui::Context) {
        let waits = self.screenshot.is_some()
            || self.child.is_some()
            || self.pending.is_some()
            || self.pending_local.is_some()
            || self.counting.stage == Stage::Done
            || self.counting.file.is_none()
            || !self.age.allowed();
        if waits || self.needs_client() {
            return;
        }
        if self.counting.stage == Stage::NotAsked {
            self.fresh_age();
            if !self.age.allowed() {
                return;
            }
            if self.counting.asked >= ASK || self.counting.choice().is_some() {
                self.counting.stage = Stage::Done;
                return;
            }
            self.counting.asked += 1;
            self.counting.stage = Stage::OnScreen;
        }
        let buttons = [(YES, 190.0, true), (NO, 190.0, true)];
        let pressed = self.dialog(ctx, "rd-count", Vec2::new(680.0, 520.0), TITLE, &buttons, |ui| {
            for text in QUESTION {
                ui.label(RichText::new(text).color(Color32::WHITE));
                ui.add_space(6.0);
            }
            let link = ui.hyperlink_to(HOW, GUIDE);
            theme::focus_outline(ui, &link);
        });
        match pressed {
            Some(answer) => self.choose_count(answer == YES),
            None if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) => self.counting.stage = Stage::Done,
            None => (),
        }
    }

    pub(crate) fn count_settings(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, gap: f32) {
        if self.counting.file.is_none() {
            return;
        }
        if self.age.solo_only() {
            ui.small(format!("{YOUNG} {PARENTS}"));
            ui.add_space(gap);
            return;
        }
        let mut on = self.age.allowed() && self.counting.choice() == Some(true);
        let switch = ui.checkbox(&mut on, SWITCH);
        theme::focus_outline(ui, &switch);
        if self.counting.unsaved.is_some() {
            ui.label(RichText::new(UNSAVED).color(Color32::from_rgb(255, 236, 160)));
        }
        ui.small(format!("{SHORT} {ADDRESS}"));
        ui.small(PARENTS);
        let last = ui.hyperlink_to(HOW, GUIDE);
        if switch.gained_focus() {
            ui.scroll_to_rect(switch.rect.union(last.rect), None); // below the fold for a keyboard player
        }
        if switch.changed() {
            if !on {
                self.choose_count(false);
            } else if self.age.allows(Next::Count) {
                self.go_on(ctx, Next::Count);
            }
        }
        ui.add_space(gap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osfr_launcher::age::{self, Answer};
    use redesign::update_popup_tests::{caption, click, frame};

    const ALLOWED: Option<Answer> = Some(Answer { allowed: true, day: (2026, 12, 24) });

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("osfr-count-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("FreeRealms.exe"), "").unwrap();
        folder
    }

    /// A launcher window with its game files, that keeps its choice in `folder`.
    fn window(ctx: &egui::Context, folder: &Path, answer: Option<Answer>) -> Launcher {
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        app.screenshot = None; // not a preview; `update`, which writes files, never runs here
        app.client = folder.display().to_string();
        app.age.answer = answer;
        app.counting.file = Some(folder.join("player-count.txt"));
        app
    }

    fn asks(ctx: &egui::Context, app: &mut Launcher) -> bool {
        frame(ctx, app, vec![]);
        caption(&frame(ctx, app, vec![]), TITLE).is_some()
    }

    fn press(ctx: &egui::Context, app: &mut Launcher, label: &str) {
        let at = caption(&frame(ctx, app, vec![]), label).unwrap_or_else(|| panic!("{label} is not on screen"));
        click(ctx, app, at.center());
    }

    fn key(ctx: &egui::Context, app: &mut Launcher, key: egui::Key) {
        frame(ctx, app, vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
    }

    #[test]
    fn only_a_pressed_button_is_an_answer_and_the_question_comes_three_times() {
        let folder = folder("ask");
        let ctx = egui::Context::default();
        let mut app = window(&ctx, &folder, ALLOWED);
        for time in 1..=4 {
            assert_eq!(asks(&ctx, &mut app), time <= 3, "start {time}");
            // Nothing is preselected: neither key answers, and Escape is no answer.
            for pressed in [egui::Key::Space, egui::Key::Enter, egui::Key::Escape] {
                key(&ctx, &mut app, pressed);
                assert_eq!(app.counting.choice(), None);
            }
            assert!(!asks(&ctx, &mut app));
            let saved: Value = serde_json::from_str(&app.prefs_json()).unwrap();
            app = window(&ctx, &folder, ALLOWED);
            app.counting.load(&saved[FIELD]);
        }
        for (label, choice) in [(YES, true), (NO, false)] {
            app = window(&ctx, &folder, ALLOWED);
            assert!(asks(&ctx, &mut app));
            press(&ctx, &mut app, label);
            assert_eq!(app.counting.choice(), Some(choice));
            app = window(&ctx, &folder, ALLOWED);
            assert!(!asks(&ctx, &mut app), "asked again after an answer");
            std::fs::remove_file(folder.join("player-count.txt")).unwrap();
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_age_question_comes_first_and_the_young_are_not_asked() {
        let folder = folder("age");
        let ctx = egui::Context::default();
        let young = Some(Answer { allowed: false, day: age::today() });
        for answer in [None, young] {
            let mut app = window(&ctx, &folder, answer);
            assert!(!asks(&ctx, &mut app));
            assert_eq!(app.counting.asked, 0);
        }
        // The switch in Settings asks for the age too, and goes on after it.
        let mut app = window(&ctx, &folder, None);
        assert!(!app.age.allows(Next::Count) && app.age.step.is_some());
        (app.age.step, app.age.answer) = (None, ALLOWED);
        app.go_on(&ctx, Next::Count);
        assert_eq!(app.counting.choice(), Some(true));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn off_in_one_window_is_off_in_the_other() {
        let folder = folder("two");
        let ctx = egui::Context::default();
        let (mut one, mut other) = (window(&ctx, &folder, ALLOWED), window(&ctx, &folder, ALLOWED));
        other.choose_count(true);
        one.choose_count(false);
        other.realm_name = "New name".into(); // any other setting that is saved
        other.apply_prefs(&serde_json::from_str(&other.prefs_json()).unwrap());
        assert_eq!((one.counting.choice(), other.counting.choice()), (Some(false), Some(false)));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_age_under_16_ends_a_yes_in_every_window() {
        let folder = folder("young");
        let (file, prefs) = (folder.join("player-count.txt"), folder.join("launcher.json"));
        let ctx = egui::Context::default();
        let (mut one, mut other) = (window(&ctx, &folder, ALLOWED), window(&ctx, &folder, None));
        one.choose_count(true);
        assert!(one.counted_in().is_some());
        other.age.step = Some(age_gate::Step::Check(Next::Join, age::today().0 - 10));
        frame(&ctx, &mut other, vec![]);
        press(&ctx, &mut other, "Yes");
        assert_eq!((player_count::choice(&file), one.counted_in()), (Some(false), None));
        // Also when only launcher.json knows: before a start, and when the first window saves something else.
        other.save_prefs_to(&prefs);
        for save in [false, true] {
            let mut one = window(&ctx, &folder, ALLOWED);
            player_count::choose(&file, true).unwrap();
            if save {
                one.realm_name = "New name".into();
                one.save_prefs_to(&prefs);
            }
            assert_eq!((one.counted_in(), player_count::choice(&file)), (None, Some(false)));
        }
        let saved: Value = serde_json::from_slice(&std::fs::read(&prefs).unwrap()).unwrap();
        assert_eq!((&saved["realm_name"], &saved[age::FIELD]["allowed"]), (&"New name".into(), &false.into()));
        // And at a start of the launcher.
        player_count::choose(&file, true).unwrap();
        window(&ctx, &folder, None).apply_prefs(&saved);
        assert_eq!(player_count::choice(&file), Some(false));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_no_that_cannot_be_saved_holds_is_shown_and_is_tried_again() {
        let folder = folder("unsaved");
        let file = folder.join("player-count.txt");
        let ctx = egui::Context::default();
        let mut app = window(&ctx, &folder, ALLOWED);
        app.choose_count(true);
        let in_the_way = folder.join("player-count.new"); // where the file is written first
        std::fs::create_dir(&in_the_way).unwrap();
        app.choose_count(false);
        assert_eq!((player_count::choice(&file), app.counted_in()), (Some(true), None));
        app.settings_page = true;
        let tall = |app: &mut Launcher| redesign::update_popup_tests::frame_at(&ctx, app, vec![], Vec2::new(1000.0, 1400.0));
        tall(&mut app);
        let shown = tall(&mut app);
        assert!([SWITCH, UNSAVED, HOW].iter().all(|text| caption(&shown, text).is_some()));
        std::fs::remove_dir(&in_the_way).unwrap();
        app.counting.unsaved = Instant::now().checked_sub(Duration::from_secs(2));
        app.retry_count(&ctx);
        assert_eq!((player_count::choice(&file), app.counting.unsaved), (Some(false), None));
        assert!(caption(&tall(&mut app), UNSAVED).is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_escape_for_another_window_does_not_reach_the_question() {
        let folder = folder("escape");
        let ctx = egui::Context::default();
        for open in [
            (|app| app.welcome_open = true) as fn(&mut Launcher),
            |app| app.news_open = Some(redesign::guide_item()),
            |app| app.join_open = true,
        ] {
            let mut app = window(&ctx, &folder, ALLOWED);
            open(&mut app);
            assert!(!asks(&ctx, &mut app));
            key(&ctx, &mut app, egui::Key::Escape);
            assert!(!app.welcome_open && app.news_open.is_none() && !app.join_open);
            assert_eq!(app.counting.stage, Stage::NotAsked);
            assert!(asks(&ctx, &mut app));
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
