//! Takes personal details out of a problem report before anybody sees it. The rules are in
//! `relay/rules.json`; `relay/scrub.js` applies the same file, and `relay/vectors.json` holds the examples
//! that both must agree on. Only this side also knows the player's own names.
use crate::pattern::Pattern;
use std::sync::LazyLock;

pub const MAX_TEXT: usize = 6000;
pub const MAX_TITLE: usize = 100;
const MAX_INPUT: usize = 20_000;
const PASSES: usize = 8;
const PICTURE: u32 = 0xe000;
/// Account names that say nothing about anybody, and would take ordinary words out of a report.
const COMMON: [&str; 21] = [
    "admin", "administrator", "crash", "default", "desktop", "game", "games", "guest", "home", "host", "laptop",
    "launcher", "local", "owner", "player", "public", "realm", "server", "test", "user", "windows",
];

/// Words that reports and logs are full of. A realm called one of them says nothing about the player. (R)
const ORDINARY: [&str; 40] = [
    "account", "address", "auth", "battle", "character", "client", "closed", "connection", "download", "error", "exit",
    "failed", "file", "folder", "free", "friend", "friends", "house", "login", "map", "message", "my", "name", "network",
    "ok", "online", "open", "play", "port", "quest", "realms", "revival", "save", "start", "the", "update", "version",
    "warning", "window", "world",
];

#[derive(serde::Deserialize)]
struct Rule {
    name: String,
    find: String,
    with: String,
    keep: Option<String>,
}

#[derive(serde::Deserialize)]
struct List {
    pictures: String,
    rules: Vec<Rule>,
}

struct Rules {
    pictures: Pattern,
    /// What to find, what to put there, and what to leave alone after all.
    rules: Vec<(Pattern, String, Option<Pattern>)>,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let list: List = serde_json::from_str(include_str!("../../relay/rules.json")).expect("relay/rules.json");
    let read = |name: &str, text: &str| Pattern::new(text).unwrap_or_else(|error| panic!("rule {name}: {error}"));
    Rules {
        pictures: read("pictures", &list.pictures),
        rules: list
            .rules
            .iter()
            .map(|r| (read(&r.name, &r.find), r.with.clone(), r.keep.as_deref().map(|k| read(&r.name, k))))
            .collect(),
    }
});

/// What this PC knows about the player and must not appear in a report.
#[derive(Clone, Debug, Default)]
pub struct Known {
    names: Vec<String>,
    /// Names that go only as a whole.
    phrases: Vec<String>,
    addresses: Vec<String>,
}

impl Known {
    /// The player's account and this computer.
    pub fn from_this_pc() -> Self {
        let mut known = Self::default();
        for key in ["USERNAME", "USERDOMAIN", "COMPUTERNAME", "USERDNSDOMAIN", "LOGNAME", "USER"] {
            known.name(&std::env::var(key).unwrap_or_default());
        }
        #[cfg(unix)]
        if let Some((_, computer)) = crate::platform::uname() {
            known.name(&computer);
        }
        for key in ["USERPROFILE", "HOME"] {
            let home = std::env::var(key).unwrap_or_default();
            known.name(home.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or_default());
        }
        known
    }

    /// A name, and each longer word of it.
    pub fn name(&mut self, name: &str) {
        let words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2);
        for part in std::iter::once(name.trim()).chain(words) {
            let part = part.to_lowercase();
            let short = part.chars().count() < 2 || part.chars().all(|c| c.is_ascii_digit());
            if !short && !COMMON.contains(&part.as_str()) && !self.names.contains(&part) {
                self.names.push(part);
            }
        }
        // The whole name before its words.
        self.names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    }

    /// The player's own name for a realm, with and without the code behind it. It is made of any words, so only the
    /// whole of it goes, and one ordinary word stays.
    pub fn phrase(&mut self, name: &str) {
        for part in [name, name.rsplit_once(" (").map_or(name, |(name, _)| name)] {
            let part = part.trim().to_lowercase();
            let short = part.chars().count() < 2 || part.chars().all(|c| c.is_ascii_digit());
            let ordinary = [&COMMON[..], &ORDINARY[..]].iter().any(|words| words.contains(&part.as_str()));
            if !short && !ordinary && !self.phrases.contains(&part) {
                self.phrases.push(part);
            }
        }
        self.phrases.sort_by_key(|n| std::cmp::Reverse(n.len()));
    }

    /// A server's address, and its host without the port.
    pub fn address(&mut self, address: &str) {
        let host = address.rsplit_once(':').map_or(address, |(host, _)| host).trim_matches(['[', ']']);
        for part in [address, host] {
            let part = part.trim().to_lowercase();
            if part.len() > 3 && !part.starts_with("127.") && part != "localhost" && !self.addresses.contains(&part) {
                self.addresses.push(part);
            }
        }
    }

    fn remove(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for address in &self.addresses {
            text = replace(&text, address, "[address]", true);
        }
        for phrase in &self.phrases {
            text = replace(&text, phrase, "[name]", false);
        }
        for name in &self.names {
            // A short name can be a part of an ordinary word.
            text = replace(&text, name, "[name]", name.chars().count() > 4);
        }
        text
    }
}

/// Replaces `wanted` (lower case) wherever it is, ignoring case.
fn replace(text: &str, wanted: &str, with: &str, inside_words: bool) -> String {
    let (chars, wanted): (Vec<char>, Vec<char>) = (text.chars().collect(), wanted.chars().collect());
    let same = |a: &char, b: &char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mark: Vec<char> = with.chars().collect();
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    while at < chars.len() {
        let end = at + wanted.len();
        let edge = |c: Option<&char>| inside_words || c.is_none_or(|c| !c.is_alphanumeric());
        if chars[at..].starts_with(&mark) {
            out.push_str(with); // a player called Name
            at += mark.len();
        } else if end <= chars.len()
            && chars[at..end].iter().zip(&wanted).all(|(a, b)| same(a, b))
            && edge(at.checked_sub(1).map(|i| &chars[i]))
            && edge(chars.get(end))
        {
            out.push_str(with);
            at = end;
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out
}

/// One rule over the whole text; `None` when it takes too long.
fn apply(text: &[char], (find, with, keep): &(Pattern, String, Option<Pattern>)) -> Option<Vec<char>> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    for found in find.all(text)? {
        out.extend(&text[at..found.start]);
        let whole = &text[found.start..found.end];
        if keep.as_ref().is_some_and(|keep| keep.is_in(whole)) {
            out.extend(whole);
        } else {
            let group = found.group.map_or(&[][..], |(from, to)| &text[from..to]);
            match with.split_once("$1") {
                Some((before, after)) => out.extend(before.chars().chain(group.iter().copied()).chain(after.chars())),
                None => out.extend(with.chars()),
            }
        }
        at = found.end;
    }
    out.extend(&text[at..]);
    Some(out)
}

fn settle(text: &str) -> Option<String> {
    let letter = |c: char| matches!(c, '\u{e000}'..='\u{f8ff}');
    let text: Vec<char> = text.chars().filter(|c| !letter(*c)).collect();
    // Pictures uploaded to GitHub keep their address: each is one private-use letter while the rules run.
    let mut pictures: Vec<String> = Vec::new();
    let (mut now, mut at) = (Vec::new(), 0);
    for found in RULES.pictures.all(&text)? {
        now.extend(&text[at..found.start]);
        if pictures.len() < 100 {
            now.extend(char::from_u32(PICTURE + pictures.len() as u32));
            pictures.push(text[found.start..found.end].iter().collect());
        }
        at = found.end;
    }
    now.extend(&text[at..]);
    for _ in 0..PASSES {
        let mut next = now.clone();
        for rule in &RULES.rules {
            next = apply(&next, rule)?;
        }
        if next == now {
            break;
        }
        now = next;
    }
    let shown = now.iter().map(|&c| match letter(c) {
        true => pictures.get((u32::from(c) - PICTURE) as usize).cloned().unwrap_or_default(),
        false => c.to_string(),
    });
    Some(shown.collect())
}

fn clean(text: &str, known: &Known, limit: usize) -> String {
    let text = text.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n");
    let text: String = text
        .chars()
        .take(MAX_INPUT)
        .map(|c| match c {
            // Full-width letters and signs look like the plain ones.
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(' '),
            '\u{3000}' => ' ',
            c => c,
        })
        .collect();
    // Invisible letters inside a name are gone after the first round.
    let done = settle(&known.remove(&text)).and_then(|text| settle(&known.remove(&text)));
    let text = done.unwrap_or_else(|| "[removed]".into());
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.into();
    }
    text.chars().take(limit - 5).chain("[cut]".chars()).collect()
}

/// A report as it may be shown to everyone: no personal details, no mentions, links or hidden text.
pub fn public_text(text: &str, known: &Known) -> String {
    clean(text, known, MAX_TEXT)
}

pub fn public_title(text: &str, known: &Known) -> String {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line(&clean(&one_line(text), known, MAX_TITLE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_examples_come_out_as_they_do_in_the_relay() {
        let shared: serde_json::Value =
            serde_json::from_str(include_str!("../../relay/vectors.json")).unwrap();
        let rows = shared["public"].as_array().unwrap();
        assert!(rows.len() > 60);
        for row in rows {
            let (from, to) = (row["in"].as_str().unwrap(), row["out"].as_str().unwrap());
            let done = public_text(from, &Known::default());
            assert_eq!(done, to, "from {from}");
            assert_eq!(public_text(&done, &Known::default()), done, "a second time changes nothing");
        }
    }

    #[test]
    fn the_players_own_names_and_servers_go_wherever_they_are() {
        let mut known = Known::default();
        known.name("Rowan Smith");
        known.name("Al");
        known.name("ROWAN-PC");
        known.name("User");
        known.name("42");
        known.address("play.example.org:20042");
        known.address("127.0.0.1:20042");
        for (from, to) in [
            ("rowan smith, ROWAN, rowan2015 and Smith_backup", "[name], [name], [name]2015 and [name]_backup"),
            ("Al also saw it, al!", "[name] also saw it, [name]!"),
            ("ro\u{200b}wan on \\\\Rowan-PC\\share", "[name] on \\\\[name]\\share"),
            ("a user has 42 coins", "a user has 42 coins"),
            ("PLAY.example.org is slow, 127.0.0.1 is not", "[address] is slow, 127.0.0.1 is not"),
        ] {
            assert_eq!(public_text(from, &known), to);
        }
        let mut odd = Known::default();
        odd.name("name");
        assert_eq!(public_text("name", &odd), "[name]");
        assert_eq!(public_text("[name]", &odd), "[name]");
        assert!(!Known::from_this_pc().names.is_empty());
    }

    #[test]
    fn a_realms_own_name_goes_only_as_a_whole() {
        let mut known = Known::default();
        for name in ["Free Realms Revival", "Error", "world", "Sam's realm (1111-2222-3333-4444)", "Ann", "", "7"] {
            known.phrase(name);
        }
        for (from, to) in [
            ("FREE realms revival is up", "[name] is up"),
            ("Free Realms runs, the revival too", "Free Realms runs, the revival too"),
            ("auth_error: Error 7 in the world", "auth_error: Error 7 in the world"),
            ("sam's realm, Sam's realm (1111-2222-3333-4444)", "[name], [name]"),
            ("Ann planned it", "[name] planned it"),
        ] {
            assert_eq!(public_text(from, &known), to);
        }
    }

    #[test]
    fn long_and_nasty_text_is_cut_and_never_hangs() {
        let long = public_text(&"word ".repeat(9000), &Known::default());
        assert_eq!(long.chars().count(), MAX_TEXT);
        assert!(long.ends_with("[cut]"));
        assert_eq!(public_text(&long, &Known::default()), long);
        assert_eq!(public_title(" a\n b ", &Known::default()), "a b");
        assert_eq!(public_title(&"x y ".repeat(99), &Known::default()).chars().count(), MAX_TITLE);
        for part in ["a", "1", "1.", "a@", "\\", "users/", "users\\\\\\\\", "12 ", "1234-", " \n", "password", "<img ", "[", "1-", "ab ", ":", "\n"] {
            let clock = std::time::Instant::now();
            public_text(&part.repeat(MAX_TEXT / part.len()), &Known::default());
            assert!(clock.elapsed().as_secs() < 20, "{part}");
        }
    }
}
