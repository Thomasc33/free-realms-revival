//! Servers run by strangers: the warning before the launcher first contacts one, the stop when a known
//! one shows another identity, and the same plain warning for hosts who list their own realm.
use super::*;
use redesign::{PANEL_PAD, notes_text, panel_title, themed_scroll};

/// Always on the Servers tab.
pub(crate) const NOTICE: &str = "Strangers run these servers, and this project has not checked them. Never type a real password, your real name, your address or anything private.";

const STRANGER: &str = "\
- Unless you know the host yourself, a stranger runs this server. The people who made this launcher did not check it and do not vouch for it.
- Free Realms is a game from 2014 and what it sends is **not encrypted**. The person who runs the server, and others on the network, can see your chat and everything you do.
- Never type a real password, your real name, your address or anything else that is private.
- Nobody from this project will ever ask you for files or passwords. If someone does, leave.
- Not an adult? Ask a parent or guardian before you go on.
";

const LISTING: &str = "\
- Listing your realm shows **your home's internet address (IP)** to everyone. Strangers can see roughly where you live and can attack your connection.
- Strangers can join your realm. You do not know who they are, and this project does not check them.
- The game is from 2014 and what it sends is not encrypted. Others on the network can see it.
- An address that was public once cannot be made secret again. If you add it to the list on GitHub, it stays in the public history for good.
- Not an adult? Ask a parent or guardian before you go on.
### Terms for listed servers
- You sell nothing: no access, items, coins, ranks, cosmetics or advertising.
- Donations only towards real hosting costs, with no benefit in the game, not even a cosmetic one.
- What your listing says about cheats and rules is true.
- The full text is behind the link below.
### Only playing with friends?
Do not list your realm. Put your computers on a VPN such as **Tailscale**, choose **Friends nearby**, and send your friends the join details. Then nobody else sees your address.
";

const UNLISTED: &str = "Your server is not on the public list until you accept the new terms.";
const TERMS: &str = "Read the new terms";

/// What the player pressed, to go on with once they have read the warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Play,
    Join,
    AskIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Caution {
    /// First contact with this login broker.
    Stranger { broker: String, next: Next },
    /// This broker used to show another identity.
    Changed {
        broker: String,
        old: String,
        new: String,
    },
    /// The host wants to list this PC's realm.
    ListRealm,
}

/// Which servers the player has said yes to.
#[derive(Debug, Default)]
pub(crate) struct Strangers {
    /// Login broker -> the server identity (hex) it had then. Saved in launcher.json.
    pub known: std::collections::BTreeMap<String, String>,
    /// The broker the player said yes to before its identity was known; this run only.
    agreed: String,
    /// The warning on screen, and whether its box is ticked.
    pub caution: Option<Caution>,
    pub read: bool,
}

fn hex(identity: &[u8; 32]) -> String {
    identity.iter().map(|b| format!("{b:02x}")).collect()
}

/// This PC itself: a literal loopback address, never a name that only looks like one.
pub(crate) fn on_this_pc(address: &str) -> bool {
    address
        .trim()
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback())
}

impl Strangers {
    /// May the launcher contact this broker now? If not, the reason is put on screen.
    pub fn may_connect(&mut self, broker: &str, identity: Option<[u8; 32]>, next: Next) -> bool {
        if on_this_pc(broker) {
            return true;
        }
        // One spelling per address, so `[2606:0::1]` is not a new server.
        let broker = broker
            .trim()
            .parse::<std::net::SocketAddr>()
            .map_or_else(|_| broker.trim().to_owned(), |a| a.to_string());
        let new = identity.map(|id| hex(&id));
        let caution = match (self.known.get(&broker), new) {
            (Some(old), Some(new)) if *old != new => Caution::Changed {
                broker,
                old: old.clone(),
                new,
            },
            (Some(_), _) => return true,
            (None, new) if self.agreed == broker => {
                if let Some(new) = new {
                    self.known.insert(broker, new);
                }
                return true;
            }
            (None, _) => Caution::Stranger { broker, next },
        };
        self.ask(caution);
        false
    }

    pub fn ask(&mut self, caution: Caution) {
        self.read = false;
        self.caution = Some(caution);
    }

    fn agree(&mut self, broker: String) {
        self.agreed = broker;
    }

    fn forget(&mut self, broker: &str) {
        self.known.remove(broker);
        self.agreed.clear();
    }

    /// The saved servers; anything malformed is dropped, so the warning simply shows again.
    pub fn load(&mut self, saved: &serde_json::Value) {
        self.known = saved
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(broker, identity)| {
                let identity = parse_server_identity(identity.as_str()?)?;
                Some((broker.clone(), hex(&identity)))
            })
            .collect();
    }
}

impl Launcher {
    /// The realm on the Servers tab signs a fresh number before the first login: its identity is public,
    /// so a copycat could show it. Realms joined by hand have no listing key to check.
    pub(crate) fn listing_proven(&mut self, identity: [u8; 32]) -> bool {
        let Some((listed, key)) = &self.join_proof else {
            return true;
        };
        if parse_server_identity(listed) != Some(identity) {
            return true;
        }
        match osfr_launcher::directory::prove(&self.join_broker, &identity, key) {
            Ok(()) => true,
            Err(error) => {
                self.message = error;
                false
            }
        }
    }

    /// Once, at the first start after the terms changed. The line on the Host page stays.
    pub(crate) fn unlisted_window(&mut self, ctx: &egui::Context) {
        if !self.host_internet || self.unlisted != Some(false) {
            return;
        }
        let buttons = [(TERMS, 220.0, true), ("Not now", 150.0, true)];
        let pressed = self.dialog(ctx, "rd-unlisted", Vec2::new(620.0, 270.0), "The public server list has new terms", &buttons, |ui| {
            for text in [UNLISTED, "Friends who have your address can still join."] {
                ui.label(RichText::new(text).color(Color32::WHITE));
                ui.add_space(6.0);
            }
        });
        if pressed.is_some() || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.unlisted = Some(true);
        }
        if pressed == Some(TERMS) {
            self.host_page = true;
            self.list_my_realm();
        }
    }

    pub(crate) fn unlisted_line(&mut self, ui: &mut egui::Ui) {
        if !self.host_internet || self.unlisted.is_none() {
            return;
        }
        ui.label(RichText::new(UNLISTED).strong().color(Color32::from_rgb(255, 236, 160)));
        ui.horizontal(|ui| {
            let mut button = |label, width| theme::button(ui, &self.art, label, Vec2::new(width, 40.0), true, theme::ButtonSkin::Standard).clicked();
            let (terms, off) = (button(TERMS, 210.0), button("Stay off it", 130.0));
            if off {
                self.unlisted = None;
            } else if terms {
                self.list_my_realm();
            }
        });
        ui.add_space(8.0);
    }

    /// The warning, over everything else. Escape and "Go back" never connect.
    pub(crate) fn caution_window(&mut self, ctx: &egui::Context) {
        let Some(caution) = self.strangers.caution.clone() else {
            return;
        };
        let (title, body, tick, go) = match &caution {
            Caution::Stranger { broker, .. } => (
                "Wait! Someone else runs this server",
                format!("{STRANGER}Server: {broker}\n"),
                "I have read this",
                "Connect",
            ),
            Caution::ListRealm => (
                "Wait! This shows your home's internet address",
                LISTING.to_owned(),
                "I have read this and accept the terms",
                "List my realm",
            ),
            Caution::Changed { broker, old, new } => {
                let short = |id: &str| {
                    parse_server_identity(id).map_or_else(String::new, |id| short_fingerprint(&id))
                };
                (
                    "Stopped: this is not the server you knew",
                    format!(
                        "The server at {broker} now shows a different identity than before. Someone else may be pretending to be it, so the launcher did **not** connect.\n\
                         - Before: {}\n- Now: {}\n\
                         Ask the person who runs it whether they set it up again. Ask in a way you already trust, not in the game.\n\
                         If they say no, or you cannot ask them, stay away from this server.\n\
                         If they say yes, press **Forget the old one**, then join again.\n",
                        short(old),
                        short(new)
                    ),
                    "The person who runs it told me they set it up again",
                    "Forget the old one",
                )
            }
        };
        let (mut yes, mut no) = (false, false);
        let screen = ctx.content_rect().size() - Vec2::splat(40.0);
        egui::Modal::new(egui::Id::new("rd-caution"))
            .backdrop_color(Color32::from_black_alpha(190))
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let height = if caution == Caution::ListRealm { 500.0 } else { 440.0 };
                let size = screen.min(Vec2::new(680.0, height));
                let (panel, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().add(theme::panel_shape(&self.art, panel));
                let inner = egui::UiBuilder::new().max_rect(panel.shrink(PANEL_PAD));
                ui.scope_builder(inner, |ui| {
                    panel_title(ui, title);
                    ui.add_space(6.0);
                    let height = (ui.available_height() - if caution == Caution::ListRealm { 120.0 } else { 96.0 }).max(60.0);
                    ui.scope(|ui| {
                        themed_scroll(ui);
                        let area = egui::ScrollArea::vertical().max_height(height).auto_shrink([false, false]);
                        redesign::scrolled(ui, "caution", area, |ui| notes_text(ui, &body));
                    });
                    ui.add_space(6.0);
                    if caution == Caution::ListRealm {
                        let link = ui.hyperlink_to("Server operator terms", osfr_launcher::directory::TERMS_URL);
                        theme::focus_outline(ui, &link);
                    }
                    let tick = RichText::new(tick).strong().color(Color32::WHITE);
                    let tick = ui.checkbox(&mut self.strangers.read, tick);
                    theme::focus_outline(ui, &tick);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(((ui.available_width() - 402.0) / 2.0).max(0.0));
                        let standard = theme::ButtonSkin::Standard;
                        let size = Vec2::new(190.0, 50.0);
                        no = theme::button(ui, &self.art, "Go back", size, true, standard).clicked();
                        let ready = self.strangers.read;
                        yes = theme::button(ui, &self.art, go, size, ready, standard).clicked();
                    });
                });
            });
        no |= ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if yes && self.strangers.read && !no {
            self.strangers.caution = None;
            match caution {
                Caution::Stranger { broker, next } => {
                    self.strangers.agree(broker);
                    match next {
                        Next::Play => self.play(),
                        Next::Join => self.join_open = !self.join_realm(),
                        Next::AskIdentity => self.ask_identity(),
                    }
                }
                Caution::Changed { broker, .. } => {
                    self.strangers.forget(&broker);
                    self.message = "The old server is forgotten. Join again to go on.".into();
                }
                Caution::ListRealm => {
                    self.list_warned = true;
                    self.list_realm = true;
                    self.unlisted = None;
                }
            }
        } else if no {
            self.strangers.caution = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BROKER: &str = "8.8.4.1:20043";

    #[test]
    fn a_stranger_needs_a_yes_once_and_only_for_the_same_server() {
        let mut strangers = Strangers::default();
        assert!(strangers.may_connect("127.0.0.1:20043", Some([1; 32]), Next::Play));
        assert!(strangers.may_connect("[::1]:20043", None, Next::Play));
        for not_here in ["127.evil.example:20043", "localhost:20043", "192.168.1.5:20043", BROKER] {
            assert!(!strangers.may_connect(not_here, Some([1; 32]), Next::Play), "{not_here}");
        }
        assert!(matches!(strangers.caution, Some(Caution::Stranger { .. })));
        assert!(strangers.known.is_empty());
        // Yes, first without the identity (it is asked next), then with it.
        strangers.agree(BROKER.into());
        assert!(strangers.may_connect(BROKER, None, Next::Join));
        assert!(strangers.may_connect(BROKER, Some([1; 32]), Next::Join));
        let saved = serde_json::json!(strangers.known);
        let mut later = Strangers::default();
        later.load(&saved);
        assert!(later.may_connect(BROKER, Some([1; 32]), Next::Play));
        assert!(!later.may_connect("8.8.4.2:20043", Some([1; 32]), Next::Play));
        later.load(&serde_json::json!({BROKER: "junk", "x": 3}));
        assert!(!later.may_connect(BROKER, Some([1; 32]), Next::Play));
    }

    #[test]
    fn a_changed_identity_stops_until_the_old_one_is_forgotten_and_then_asks_again() {
        let mut strangers = Strangers::default();
        strangers.agree(BROKER.into());
        assert!(strangers.may_connect(BROKER, Some([1; 32]), Next::Join));
        for _ in 0..2 {
            assert!(!strangers.may_connect(BROKER, Some([2; 32]), Next::Join));
            assert!(matches!(strangers.caution, Some(Caution::Changed { .. })));
        }
        strangers.forget(BROKER);
        assert!(!strangers.may_connect(BROKER, Some([2; 32]), Next::Join));
        assert!(matches!(strangers.caution, Some(Caution::Stranger { .. })));
    }
}
