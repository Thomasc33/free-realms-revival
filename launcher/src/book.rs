//! The servers a player keeps: favorites, and the ones played lately. Their details are saved in
//! launcher.json, so a server stays here when it leaves the public list or was never on it.
use super::*;
use osfr_launcher::directory::Listing;
use serde::{Deserialize, Serialize};

/// Servers that are not favorites are forgotten after this many newer ones.
const RECENT: usize = 12;
/// Characters that show nothing or turn the text around: a name of them alone would be an empty row.
const UNSEEN: [std::ops::RangeInclusive<char>; 9] = [
    '\u{ad}'..='\u{ad}', '\u{61c}'..='\u{61c}', '\u{115f}'..='\u{1160}', '\u{180e}'..='\u{180e}', '\u{200b}'..='\u{200f}',
    '\u{2028}'..='\u{202e}', '\u{2060}'..='\u{2069}', '\u{3164}'..='\u{3164}', '\u{feff}'..='\u{feff}',
];
/// The characters of a player's own name for a server.
pub(crate) const OWN_NAME: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    All,
    Favorites,
    Recent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The server identity (hex).
    identity: String,
    name: String,
    /// What the player calls it. Only on this PC, and stronger than the public name.
    own_name: String,
    description: String,
    address: String,
    broker: String,
    owner: String,
    region: String,
    /// The login this PC made there, once it was played.
    profile: String,
    favorite: bool,
    /// When it was last played (Unix seconds); 0 = never, or taken off the recent ones.
    played: u64,
}

/// One row of the Servers page.
pub(crate) struct Row {
    pub listing: Listing,
    pub favorite: bool,
    pub played: u64,
    /// Whether a public list has it right now.
    pub listed: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Book {
    kept: Vec<Kept>,
    /// The server (its identity) behind each login on the list. Two logins on one server share its name.
    homes: std::collections::HashMap<String, String>,
    /// Logins whose server the player took off the list. They stay on this PC: joining there again, under the
    /// same name, leads back to the same character.
    pub removed: std::collections::BTreeSet<String>,
    pub tab: Tab,
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// "Played today", in the player's words rather than a date.
pub(crate) fn when(played: u64, now: u64) -> String {
    match now.saturating_sub(played) / 86_400 {
        0 => "Played in the last day".into(),
        1 => "Played yesterday".into(),
        days @ 2..=59 => format!("Played {days} days ago"),
        days => format!("Played {} months ago", days / 30),
    }
}

impl Kept {
    fn shown(&self) -> &str {
        if self.own_name.is_empty() { &self.name } else { &self.own_name }
    }

    fn learn(&mut self, listing: &Listing) {
        self.name.clone_from(&listing.name);
        self.description.clone_from(&listing.description);
        self.address.clone_from(&listing.address);
        self.broker.clone_from(&listing.broker);
        self.owner.clone_from(&listing.owner);
        self.region.clone_from(&listing.region);
    }

    fn listing(&self) -> Listing {
        Listing {
            identity: self.identity.clone(),
            name: self.shown().to_owned(),
            description: self.description.clone(),
            address: self.address.clone(),
            broker: self.broker.clone(),
            owner: self.owner.clone(),
            region: self.region.clone(),
            ..Default::default()
        }
    }
}

impl Book {
    /// `old`: the favorites of launchers before 0.5, which were identities without any details.
    pub fn load(&mut self, saved: &serde_json::Value, old: &serde_json::Value) {
        self.kept = serde_json::from_value(saved.clone()).unwrap_or_default();
        self.kept.retain(|k| parse_server_identity(&k.identity).is_some());
        for identity in old.as_array().into_iter().flatten().filter_map(|v| v.as_str()) {
            if parse_server_identity(identity).is_some() {
                self.entry(identity).favorite = true;
            }
        }
    }

    pub fn saved(&self) -> serde_json::Value {
        serde_json::to_value(&self.kept).unwrap_or_default()
    }

    fn entry(&mut self, identity: &str) -> &mut Kept {
        let at = self.kept.iter().position(|k| k.identity == identity).unwrap_or_else(|| {
            self.kept.push(Kept { identity: identity.to_owned(), ..Default::default() });
            self.kept.len() - 1
        });
        &mut self.kept[at]
    }

    fn tidy(&mut self) {
        self.kept.sort_by_key(|k| std::cmp::Reverse(k.played));
        let mut recent = 0;
        for kept in &mut self.kept {
            recent += usize::from(kept.played > 0 && !kept.favorite);
            if recent > RECENT && !kept.favorite {
                kept.played = 0;
            }
        }
        // Where the player has a login is always worth knowing.
        self.kept.retain(|k| k.favorite || k.played > 0 || !k.profile.is_empty());
    }

    /// The public lists came in: take over new names and addresses.
    pub fn learn(&mut self, listings: &[Listing]) {
        for kept in &mut self.kept {
            if let Some(listing) = listings.iter().find(|l| l.identity == kept.identity) {
                kept.learn(listing);
            }
        }
    }

    pub fn toggle(&mut self, listing: &Listing) {
        let kept = self.entry(&listing.identity);
        kept.favorite = !kept.favorite;
        kept.learn(listing);
        self.tidy();
    }

    /// The player has a login there now. The server is recent once the game starts on it.
    pub fn joined(&mut self, profile: &auth::Profile, address: &str, name: &str) {
        self.removed.remove(&profile.id);
        self.know(profile);
        let identity = hex(&profile.server_identity);
        let kept = self.entry(&identity);
        if kept.name.is_empty() {
            kept.name = name.to_owned();
        }
        kept.address = address.to_owned();
        kept.broker.clone_from(&profile.broker_endpoint);
        kept.profile.clone_from(&profile.id);
    }

    pub fn know(&mut self, profile: &auth::Profile) {
        self.homes.insert(profile.id.clone(), hex(&profile.server_identity));
    }

    /// The server a login is for.
    pub fn home(&self, profile: &str) -> Option<&str> {
        self.homes.get(profile).map(String::as_str)
    }

    /// The game started on this server.
    pub fn played(&mut self, profile: &auth::Profile, address: &str, name: &str, at: u64) {
        self.joined(profile, address, name);
        let identity = hex(&profile.server_identity);
        self.entry(&identity).played = at;
        self.tidy();
    }

    /// The player's own name for a server, whichever login they use there. If another server on the list has it
    /// (`taken`), the code of this one follows.
    pub fn call(&mut self, identity: &[u8; 32], profile: &str, own_name: &str, taken: &[String]) {
        let seen = |c: &char| !c.is_control() && !UNSEEN.iter().any(|range| range.contains(c));
        let plain: String = own_name.chars().filter(seen).skip_while(|c| c.is_whitespace()).take(OWN_NAME).collect();
        let mut name = plain.trim().to_owned();
        if name.is_empty() {
            return;
        }
        if taken.contains(&name) {
            name = format!("{name} ({})", short_fingerprint(identity));
        }
        let kept = self.entry(&hex(identity));
        kept.own_name = name;
        kept.profile = profile.to_owned();
    }

    /// Off the player's list, and off the recently played ones. A favorite stays one.
    pub fn remove(&mut self, profile: &str) {
        self.removed.insert(profile.to_owned());
        for kept in self.kept.iter_mut().filter(|kept| kept.profile == profile) {
            kept.played = 0;
        }
        self.tidy();
    }

    /// Where each login of this PC goes, last played first. Launchers up to 0.4 did not save the
    /// address: it is the broker's, on the usual login port.
    pub fn logins(&self, mut profiles: Vec<auth::Profile>) -> Vec<(auth::Profile, String)> {
        let kept = |p: &auth::Profile| self.kept.iter().find(|k| k.identity == hex(&p.server_identity));
        let played = |p: &auth::Profile| kept(p).filter(|k| k.profile == p.id).map(|k| k.played + 1);
        // Of two logins with one name on one server, the played one works, else the older one.
        profiles.sort_by_key(|p| (std::cmp::Reverse(played(p)), p.id.clone()));
        let mut seen = std::collections::HashSet::new();
        // A removed one still hides its older twin, or that would come up in its place.
        profiles.retain(|p| {
            p.id != LOCAL_PROFILE && seen.insert((p.server_identity, p.account_handle.to_lowercase())) && !self.removed.contains(&p.id)
        });
        profiles
            .into_iter()
            .filter_map(|profile| {
                let address = match kept(&profile) {
                    Some(kept) if !kept.address.is_empty() => kept.address.clone(),
                    _ => {
                        let host = profile.broker_endpoint.strip_suffix(&format!(":{AUTH_BROKER_PORT}"))?;
                        format!("{host}:{}", osfr_launcher::local::LOGIN_PORT)
                    }
                };
                Some((profile, address))
            })
            .take(RECENT)
            .collect()
    }

    pub fn forget_recent(&mut self) {
        for kept in &mut self.kept {
            kept.played = 0;
        }
        self.tidy();
    }

    pub fn any_recent(&self) -> bool {
        self.kept.iter().any(|k| k.played > 0)
    }

    /// The login made on a server, and the name a server goes by.
    pub fn profile(&self, identity: &str) -> Option<&str> {
        let kept = self.kept.iter().find(|k| k.identity == identity)?;
        (!kept.profile.is_empty()).then_some(kept.profile.as_str())
    }

    pub fn name(&self, profile: &str) -> Option<&str> {
        let home = self.home(profile);
        let kept = self.kept.iter().find(|k| home.map_or(!profile.is_empty() && k.profile == profile, |home| k.identity == home))?;
        Some(kept.shown()).filter(|name| !name.is_empty())
    }

    /// What the player calls their servers, also those off the list.
    pub fn own_names(&self) -> impl Iterator<Item = &str> {
        self.kept.iter().map(|k| k.own_name.as_str())
    }

    /// The rows of the open tab: the public lists, and what the player keeps beside them.
    pub fn rows(&self, listings: &[Listing], search: &str) -> Vec<Row> {
        let needle = search.trim().to_lowercase();
        let found = |l: &Listing| {
            l.name.to_lowercase().contains(&needle) || l.description.to_lowercase().contains(&needle)
        };
        let listed = listings.iter().map(|l| {
            let kept = self.kept.iter().find(|k| k.identity == l.identity);
            Row {
                listing: l.clone(),
                favorite: kept.is_some_and(|k| k.favorite),
                played: kept.map_or(0, |k| k.played),
                listed: true,
            }
        });
        // An old favorite without details waits until a list names it.
        let own = self
            .kept
            .iter()
            .filter(|k| !k.address.is_empty() && !listings.iter().any(|l| l.identity == k.identity))
            .map(|k| Row { listing: k.listing(), favorite: k.favorite, played: k.played, listed: false });
        let mut rows: Vec<_> = listed
            .chain(own)
            .filter(|row| match self.tab {
                Tab::All => row.listed || row.favorite,
                Tab::Favorites => row.favorite,
                Tab::Recent => row.played > 0,
            })
            .filter(|row| found(&row.listing))
            .collect();
        rows.sort_by_key(|row| {
            let l = &row.listing;
            let recent = if self.tab == Tab::Recent { u64::MAX - row.played } else { 0 };
            (recent, !row.favorite, l.stale, l.online == Some(false), l.name.to_lowercase())
        });
        rows
    }
}

fn hex(identity: &[u8; 32]) -> String {
    identity.iter().map(|b| format!("{b:02x}")).collect()
}

/// The login this PC already has for that name on that server.
pub(crate) fn login(profiles: Vec<auth::Profile>, book: &Book, identity: [u8; 32], handle: &str) -> Option<auth::Profile> {
    let mut mine: Vec<_> = profiles
        .into_iter()
        .filter(|p| p.server_identity == identity && p.account_handle.eq_ignore_ascii_case(handle))
        .collect();
    let used = book.profile(&hex(&identity));
    mine.sort_by_key(|p| (used != Some(p.id.as_str()), p.id.clone()));
    mine.into_iter().find(|p| p.id != LOCAL_PROFILE)
}

/// A star with its points out: gold when on, an outline when off.
pub(crate) fn star(painter: &egui::Painter, center: egui::Pos2, radius: f32, on: bool) {
    let points: Vec<_> = (0..10)
        .map(|i| {
            let turn = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
            center + Vec2::angled(turn) * if i % 2 == 0 { radius } else { radius * 0.48 }
        })
        .collect();
    let gold = Color32::from_rgb(196, 132, 0);
    if on {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(center, Color32::from_rgb(255, 196, 40));
        for point in &points {
            mesh.colored_vertex(*point, Color32::from_rgb(255, 196, 40));
        }
        for i in 0..10 {
            mesh.add_triangle(0, i + 1, (i + 1) % 10 + 1);
        }
        painter.add(mesh);
    }
    painter.add(egui::Shape::closed_line(points, egui::Stroke::new(2.0_f32, gold)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(n: u8, name: &str) -> Listing {
        Listing {
            name: name.into(),
            address: format!("203.0.113.{n}:20042"),
            broker: format!("203.0.113.{n}:20043"),
            identity: format!("{n:02x}").repeat(32),
            online: Some(true),
            ..Default::default()
        }
    }

    fn profile(n: u8) -> auth::Profile {
        auth::Profile::new(&format!("realm-{n}"), "Realm", &format!("203.0.113.{n}:20043"), [n; 32], "rowan").unwrap()
    }

    fn names(book: &Book, lists: &[Listing]) -> Vec<String> {
        book.rows(lists, "").into_iter().map(|r| r.listing.name).collect()
    }

    #[test]
    fn a_favorite_stays_when_the_server_leaves_the_list_and_after_a_restart() {
        let lists = [listing(1, "Alpha"), listing(2, "Beta")];
        let mut book = Book::default();
        book.toggle(&lists[1]);
        assert_eq!(names(&book, &lists), ["Beta", "Alpha"], "favorites come first");
        let mut again = Book::default();
        again.load(&book.saved(), &serde_json::Value::Null);
        again.tab = Tab::Favorites;
        let rows = again.rows(&[], "");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].favorite && !rows[0].listed);
        assert_eq!(rows[0].listing.address, lists[1].address);
        again.toggle(&rows[0].listing);
        assert!(again.rows(&[], "").is_empty() && again.saved() == serde_json::json!([]));
    }

    #[test]
    fn played_servers_come_newest_first_and_old_ones_drop_off() {
        let mut book = Book::default();
        book.toggle(&listing(1, "Kept"));
        for n in 1..=20 {
            book.played(&profile(n), &format!("203.0.113.{n}:20042"), &format!("Realm {n}"), u64::from(n));
        }
        book.tab = Tab::Recent;
        let rows = names(&book, &[]);
        assert_eq!(rows.len(), RECENT + 1, "twelve and the favorite");
        assert_eq!((rows[0].as_str(), rows.last().unwrap().as_str()), ("Realm 20", "Kept"));
        assert_eq!(book.profile(&"14".repeat(32)), Some("realm-20"));
        assert_eq!(book.name("realm-20"), Some("Realm 20"));
        // The list's name and address win over what was typed.
        book.learn(&[listing(20, "Kart Night")]);
        assert_eq!(book.name("realm-20"), Some("Kart Night"));
        // Someone else's recent servers do not fill the public list.
        book.tab = Tab::All;
        assert_eq!(names(&book, &[]), ["Kept"]);
        book.forget_recent();
        assert!(!book.any_recent());
        assert_eq!(names(&book, &[]), ["Kept"], "a favorite outlives the recent list");
    }

    #[test]
    fn favorites_of_older_launchers_come_along() {
        let mut book = Book::default();
        book.load(&serde_json::Value::Null, &serde_json::json!(["02".repeat(32), "nonsense"]));
        assert!(names(&book, &[]).is_empty(), "nothing is known about it yet");
        let lists = [listing(1, "Alpha"), listing(2, "Beta")];
        assert_eq!(names(&book, &lists), ["Beta", "Alpha"]);
        book.learn(&lists);
        assert_eq!(names(&book, &[]), ["Beta"]);
        book.load(&serde_json::json!("broken"), &serde_json::Value::Null);
        assert!(names(&book, &[]).is_empty());
    }

    #[test]
    fn joined_servers_come_back_and_a_name_keeps_its_first_login() {
        let mut book = Book::default();
        let at = |p: &auth::Profile| p.id.clone();
        // Joined twice with a launcher that forgot the first time: the older key is the enrolled one.
        let mut twice = profile(3);
        twice.id = "realm-30".into();
        let all = vec![twice.clone(), profile(3), profile(4), auth::Profile::new(LOCAL_PROFILE, "Mine", "127.0.0.1:20043", [9; 32], "local").unwrap()];
        let logins = book.logins(all.clone());
        assert_eq!(logins.iter().map(|(p, a)| (at(p), a.as_str())).collect::<Vec<_>>(), [
            ("realm-3".into(), "203.0.113.3:20042"),
            ("realm-4".into(), "203.0.113.4:20042"),
        ]);
        assert_eq!(login(all.clone(), &book, [3; 32], "ROWAN").map(|p| p.id).as_deref(), Some("realm-3"));
        assert!(login(all.clone(), &book, [3; 32], "pip").is_none() && login(all.clone(), &book, [5; 32], "rowan").is_none());
        // The one the game really started with wins, at the address it was joined at.
        book.played(&twice, "198.51.100.1:20042", "Friend", 5);
        assert_eq!(login(all.clone(), &book, [3; 32], "rowan").map(|p| p.id).as_deref(), Some("realm-30"));
        let first = &book.logins(all)[0];
        assert_eq!((at(&first.0), first.1.as_str()), ("realm-30".into(), "198.51.100.1:20042"));
        // Forgetting the recent list does not forget the login.
        book.forget_recent();
        assert!(!book.any_recent() && book.profile(&"03".repeat(32)) == Some("realm-30"));
    }

    #[test]
    fn an_own_name_has_no_unseen_characters() {
        let mut book = Book::default();
        for (typed, kept) in [
            ("\u{200b}\u{202e} \u{2066}\u{feff}", None),
            (" \u{200f} Sam's\u{202e} realm\u{200d}\n", Some("Sam's realm")),
            ("\u{2060}\u{3164}", Some("Sam's realm")),
        ] {
            book.call(&[1; 32], "realm-1", typed, &[]);
            assert_eq!(book.name("realm-1"), kept, "{typed:?}");
        }
        book.call(&[1; 32], "realm-1", &"\u{200b}W".repeat(40), &[]);
        assert_eq!(book.own_names().collect::<Vec<_>>(), ["W".repeat(OWN_NAME)]);
    }

    #[test]
    fn days_are_told_in_words() {
        let day = 86_400;
        assert_eq!(when(100, 200), "Played in the last day");
        assert_eq!(when(0, day), "Played yesterday");
        assert_eq!(when(0, 12 * day), "Played 12 days ago");
        assert_eq!(when(0, 90 * day), "Played 3 months ago");
    }
}
