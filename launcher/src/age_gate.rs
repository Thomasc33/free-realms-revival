//! The one gate in front of everything that involves other players (`osfr_launcher::age` has the rule).
//! The question comes at the first try, never at the start and never for the player's own world.
use super::*;
use osfr_launcher::age::{self, Answer};

/// What the player pressed, to go on with after the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// Play on the selected server.
    Play,
    /// Start the player's own realm, open to others.
    HostAndPlay,
    /// The window for a server's join details.
    OpenJoin,
    Join,
    AskIdentity,
    CreateKey,
    SignIn { add: bool },
    /// The card on the Host tab.
    Host(usize),
    List,
    /// The switch of the player count in Settings.
    Count,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Question(Next),
    Check(Next, i32),
    SoloOnly,
}

#[derive(Default)]
pub(crate) struct Age {
    pub answer: Option<Answer>,
    pub step: Option<Step>,
    /// As typed; gone as soon as the window closes.
    month: u32,
    year: String,
}

impl Age {
    /// The gate: may the player do this now? If not, the question or the reason is put on screen.
    pub fn allows(&mut self, next: Next) -> bool {
        let answer = self.answer.filter(|answer| answer.stands(age::today()));
        self.step = match answer {
            Some(answer) if answer.allowed => return true,
            Some(_) => Some(Step::SoloOnly),
            None => Some(Step::Question(next)),
        };
        false
    }

    pub fn solo_only(&self) -> bool {
        self.answer.is_some_and(|answer| !answer.allowed && answer.stands(age::today()))
    }

    pub fn allowed(&self) -> bool {
        self.answer.is_some_and(|answer| answer.allowed)
    }

    fn close(&mut self) {
        self.step = None;
        self.month = 0;
        self.year.clear();
    }
}

impl Launcher {
    /// Solo only: back to the player's own world, open to nobody else.
    pub(crate) fn own_world(&mut self) {
        self.host = false;
        self.host_internet = false;
        self.list_realm = false;
        self.join_open = false;
        self.selected = self.servers.iter().position(Server::is_local).unwrap_or(self.selected);
    }

    pub(crate) fn open_join(&mut self) {
        if self.age.allows(Next::OpenJoin) {
            self.join_open = true;
            self.realm_popup = false;
        }
    }

    pub(crate) fn age_window(&mut self, ctx: &egui::Context) {
        const NEXT: &str = "Next";
        const LATER: &str = "Not now";
        const YES: &str = "Yes";
        const CHANGE: &str = "Change it";
        const OK: &str = "OK";
        let Some(step) = self.age.step else { return };
        let today = age::today();
        let (mut month, mut year) = (self.age.month, self.age.year.clone());
        let white = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).color(Color32::WHITE));
            ui.add_space(6.0);
        };
        let pressed = match step {
            Step::Question(_) => {
                let ready = age::birth_year(month, &year, today).is_some();
                let buttons = [(NEXT, 150.0, ready), (LATER, 150.0, true)];
                self.dialog(ctx, "rd-age", Vec2::new(600.0, 480.0), age::QUESTION_TITLE, &buttons, |ui| {
                    white(ui, age::QUESTION);
                    for row in 0..3 {
                        ui.horizontal(|ui| {
                            for at in row * 4..row * 4 + 4 {
                                let skin = theme::ButtonSkin::Tab { selected: month as usize == at + 1 };
                                let size = Vec2::new(118.0, 38.0);
                                if theme::button(ui, &self.art, age::MONTHS[at], size, true, skin).clicked() {
                                    month = at as u32 + 1;
                                }
                            }
                        });
                    }
                    ui.add_space(6.0);
                    theme::text_field(ui, &self.art, &mut year, "Year", Vec2::new(118.0, 42.0), 4);
                    ui.add_space(6.0);
                    white(ui, age::QUESTION_NOTE);
                })
            }
            Step::Check(_, year) => {
                let buttons = [(YES, 150.0, true), (CHANGE, 150.0, true)];
                self.dialog(ctx, "rd-age", Vec2::new(600.0, 220.0), age::CHECK_TITLE, &buttons, |ui| {
                    white(ui, &age::check(month, year));
                })
            }
            Step::SoloOnly => {
                self.own_world();
                self.dialog(ctx, "rd-age", Vec2::new(600.0, 290.0), age::SOLO_TITLE, &[(OK, 150.0, true)], |ui| {
                    age::SOLO.iter().for_each(|text| white(ui, text));
                })
            }
        };
        (self.age.month, self.age.year) = (month, year);
        let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        match (step, pressed) {
            (step, pressed) if escape || pressed == Some(LATER) => {
                self.age.close();
                // Hosting saved from last time would ask again at every PLAY of the player's own world.
                if let Step::Question(Next::HostAndPlay) | Step::Check(Next::HostAndPlay, _) = step {
                    (self.host, self.host_internet) = (false, false);
                    self.message = "Hosting is off. PLAY starts your own world, for you alone.".into();
                }
            }
            (Step::Question(next), Some(NEXT)) => {
                self.age.step = age::birth_year(month, &self.age.year, today).map(|year| Step::Check(next, year));
            }
            (Step::Check(next, _), Some(CHANGE)) => self.age.step = Some(Step::Question(next)),
            (Step::Check(next, year), Some(YES)) => {
                self.age.close();
                let answer = Answer::new(month, year, today);
                self.age.answer = Some(answer);
                if answer.allowed {
                    self.go_on(ctx, next);
                } else {
                    self.choose_count(false); // here and in every other window
                    self.age.step = Some(Step::SoloOnly);
                }
            }
            (_, Some(_)) => self.age.close(),
            (_, None) => (),
        }
    }

    pub(crate) fn go_on(&mut self, ctx: &egui::Context, next: Next) {
        match next {
            Next::Play => self.play(),
            Next::HostAndPlay => self.play_locally(),
            Next::OpenJoin => self.open_join(),
            Next::Join => self.join_open = !self.join_realm(),
            Next::AskIdentity => self.ask_identity(),
            Next::CreateKey => self.create_join_profile(),
            Next::SignIn { add } => self.shared_id.browser(ctx, osfr_launcher::account_link::ISSUER_URL, add, &mut self.age),
            Next::Host(card) => self.host_for(ctx, card),
            Next::List => self.list_my_realm(),
            Next::Count => self.choose_count(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use redesign::update_popup_tests::{caption, click, frame};

    type Route = (&'static str, Next, fn(&mut Launcher, &egui::Context));

    fn press(app: &mut Launcher, ctx: &egui::Context, label: &str) {
        frame(ctx, app, vec![]);
        let at = caption(&frame(ctx, app, vec![]), label).unwrap_or_else(|| panic!("{label} is not on screen"));
        click(ctx, app, at.center());
    }

    /// Everything that involves other players; the ones with a button are pressed on the screen.
    const ROUTES: [Route; 13] = [
        ("play on a server", Next::Play, |app, _| app.play()),
        ("play without the sandbox", Next::Play, |app, _| app.play_with(true)),
        ("PLAY NOW! on the last server", Next::Play, |app, ctx| press(app, ctx, "PLAY NOW!")),
        ("a tunnel on this PC", Next::Play, |app, _| {
            app.servers[1].address = "127.0.0.1:20042".into();
            app.play();
        }),
        ("Join in the Servers tab", Next::OpenJoin, |app, ctx| {
            app.servers_page = true;
            app.browser = vec![osfr_launcher::directory::Listing { name: "Kart Night".into(), ..Default::default() }];
            press(app, ctx, "Join");
        }),
        ("Join a friend's realm", Next::OpenJoin, |app, ctx| {
            app.realm_popup = true;
            press(app, ctx, "Join a friend's realm");
        }),
        ("Join with pasted details", Next::Join, |app, _| assert!(!app.join_realm())),
        ("ask for the identity", Next::AskIdentity, |app, _| app.ask_identity()),
        ("make a key", Next::CreateKey, |app, _| app.create_join_profile()),
        ("sign in", Next::SignIn { add: false }, |app, ctx| {
            app.shared_id.browser(ctx, "https://id.example", false, &mut app.age);
        }),
        ("host for friends", Next::Host(1), |app, ctx| {
            app.host_page = true;
            press(app, ctx, "Friends nearby");
        }),
        ("host as last time", Next::HostAndPlay, |app, _| {
            app.host = true;
            app.play_locally();
        }),
        ("list the realm", Next::List, |app, _| app.list_my_realm()),
    ];

    /// `client`: a folder with something that passes for the game.
    fn launcher(ctx: &egui::Context, client: &Path) -> Launcher {
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = Launcher::new(&cc, Some("preview.png".into()), false, Rc::new(Cell::new(false)), false, Some(1.0)).unwrap();
        // Not a preview, so that every button works. `update`, which writes files, never runs here.
        app.screenshot = None;
        app.client = client.display().to_string();
        app.servers.push(Server {
            name: "Someone's realm".into(),
            address: "203.0.113.7:20042".into(),
            profile_id: "realm-1".into(),
            patch: PatchSource::default(),
        });
        app.selected = 1;
        app.join_address = "203.0.113.7:20042".into();
        app.join_broker = "203.0.113.7:20043".into();
        app.join_handle = "Rowan".into();
        app
    }

    fn client(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("osfr-age-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("FreeRealms.exe"), "").unwrap();
        folder
    }

    #[test]
    fn every_way_to_other_players_goes_through_the_gate() {
        let client = client("routes");
        let solo = Answer { allowed: false, day: age::today() };
        for (name, next, go) in ROUTES {
            for (answer, step) in [(None, Step::Question(next)), (Some(solo), Step::SoloOnly)] {
                let ctx = egui::Context::default();
                let mut app = launcher(&ctx, &client);
                app.age.answer = answer;
                go(&mut app, &ctx);
                assert_eq!(app.age.step, Some(step), "{name}");
                let quiet = app.pending.is_none() && app.pending_local.is_none() && app.strangers.caution.is_none();
                assert!(quiet && !app.join_open && !app.list_realm && app.join_public_key.is_none(), "{name}");
                assert_eq!(app.message, INTRO, "{name}");
                if answer.is_some() {
                    frame(&ctx, &mut app, vec![]);
                    assert!(!app.host && app.servers[app.selected].is_local(), "{name}");
                }
            }
        }
        // The player's own world never asks.
        for answer in [None, Some(solo)] {
            let ctx = egui::Context::default();
            let mut app = launcher(&ctx, &client);
            (app.age.answer, app.selected) = (answer, 0);
            app.client.clear();
            app.play_locally();
            app.play();
            app.host_for(&ctx, 0);
            assert_eq!(app.age.step, None);
        }
        std::fs::remove_dir_all(client).unwrap();
    }

    #[test]
    fn not_now_to_saved_hosting_leaves_the_own_world_playable() {
        let client = client("later");
        for escape in [false, true] {
            let ctx = egui::Context::default();
            let mut app = launcher(&ctx, &client);
            (app.host, app.host_internet, app.selected) = (true, true, 0);
            app.play_locally();
            if escape {
                let key = egui::Key::Escape;
                frame(&ctx, &mut app, vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            } else {
                press(&mut app, &ctx, "Not now");
            }
            assert!(!app.host && !app.host_internet && app.age.answer.is_none());
            app.play_locally();
            assert_eq!(app.age.step, None);
        }
        std::fs::remove_dir_all(client).unwrap();
    }

    #[test]
    fn an_answer_goes_on_with_what_was_pressed_and_leaves_no_birth_date() {
        let client = client("answers");
        for (born, allowed) in [("1990", true), (&age::today().0.to_string()[..], false)] {
            let ctx = egui::Context::default();
            let mut app = launcher(&ctx, &client);
            app.host_for(&ctx, 1);
            press(&mut app, &ctx, "January");
            press(&mut app, &ctx, "Year");
            frame(&ctx, &mut app, vec![egui::Event::Text(born.into())]);
            press(&mut app, &ctx, "Next");
            press(&mut app, &ctx, "Change it");
            press(&mut app, &ctx, "Next");
            assert!(caption(&frame(&ctx, &mut app, vec![]), &age::check(1, born.parse().unwrap())).is_some());
            press(&mut app, &ctx, "Yes");
            assert_eq!(app.host, allowed);
            assert_eq!(app.age.step, (!allowed).then_some(Step::SoloOnly));
            assert!(app.age.month == 0 && app.age.year.is_empty());
            let saved: serde_json::Value = serde_json::from_str(&app.prefs_json()).unwrap();
            assert_eq!(saved[age::FIELD], Answer { allowed, day: age::today() }.saved());

            // At the next start, and after settings from another folder.
            let mut later = launcher(&ctx, &client);
            later.apply_prefs(&serde_json::json!({ "host": true, age::FIELD: saved[age::FIELD] }));
            assert_eq!((later.age.answer, later.host), (app.age.answer, allowed));
            later.apply_prefs(&serde_json::json!({ "host": true, age::FIELD: { "allowed": !allowed, "day": "2026-12-23" } }));
            assert_eq!((later.age.answer, later.host), (app.age.answer, allowed));
        }
        std::fs::remove_dir_all(client).unwrap();
    }
}
