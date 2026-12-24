//! Words that a new character's name may not have. The list is data, `data/name_filter.txt`, whose
//! head explains its lines; a host's own [`HOST_FILE`] beside the account store adds to it.
//!
//! (R) The original server's list and rules are not recovered. The client only knows the answer:
//! check-name result 3, `Char_Name_Profane_PS3` (switch 0x00710e20).
use std::{fs, io, ops::Range, path::Path, sync::LazyLock};

mod chat;
pub use chat::{refuses, set_realm, star};

/// A host's own lines, in the folder of the account store.
pub const HOST_FILE: &str = "name-filter.txt";

static SHIPPED: LazyLock<NameFilter> =
    LazyLock::new(|| NameFilter::parse(include_str!("../data/name_filter.txt")));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Alone,
    Inside,
    Allowed,
}

/// Letters in a row, each with how often it stands there at least.
type Runs = Vec<(char, usize)>;

#[derive(Clone, Debug, Default)]
pub struct NameFilter(Vec<(Kind, Runs)>);

/// A name as its bare letters, and where its words begin.
struct Letters {
    letters: Vec<char>,
    /// The index of every word's first letter, and the end of the last word.
    edges: Vec<usize>,
}

impl NameFilter {
    pub fn parse(text: &str) -> Self {
        let rule = |line: &str| {
            let (kind, word) = match line.chars().next()? {
                '#' => return None,
                '*' => (Kind::Inside, &line[1..]),
                '!' => (Kind::Allowed, &line[1..]),
                _ => (Kind::Alone, line),
            };
            let mut runs = Runs::new();
            for letter in Letters::of(&[word], 'i').letters {
                match runs.last_mut() {
                    Some((last, count)) if *last == letter => *count += 1,
                    _ => runs.push((letter, 1)),
                }
            }
            (!runs.is_empty()).then_some((kind, runs))
        };
        // Notepad may begin a file with a byte order mark.
        Self(text.trim_start_matches('\u{feff}').lines().filter_map(|line| rule(line.trim())).collect())
    }

    /// The shipped list with the host's lines, for the realm with this account store.
    pub fn of_realm(account_store: &Path) -> Self {
        let mut filter = SHIPPED.clone();
        let file = account_store.with_file_name(HOST_FILE);
        match fs::read(&file) {
            Ok(bytes) => filter.0.extend(Self::parse(&String::from_utf8_lossy(&bytes)).0),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => eprintln!("osfr-login: {HOST_FILE} is not used: {error}"),
        }
        filter
    }

    /// Whether a first and last name have a refused word, also one that runs across both.
    pub fn refuses(&self, first: &str, last: &str) -> bool {
        // A 1 may stand for either letter.
        ['i', 'l'].into_iter().any(|one| self.finds(&Letters::of(&[first, last], one)))
    }

    fn finds(&self, name: &Letters) -> bool {
        let places = |allowed: bool| {
            let rules = self.0.iter().filter(move |(kind, _)| (*kind == Kind::Allowed) == allowed);
            rules.flat_map(|(kind, runs)| name.places(runs).map(move |place| (*kind, place)))
        };
        let allowed: Vec<_> = places(true).map(|(_, place)| place).collect();
        places(false).any(|(kind, place)| {
            // Across words only whole ones count: "Mas Hitchens" is a name.
            let whole = name.edges.contains(&place.start) && name.edges.contains(&place.end);
            let within = !name.edges.iter().any(|edge| place.start < *edge && *edge < place.end);
            (whole || kind == Kind::Inside && within)
                && !allowed.iter().any(|a| a.start <= place.start && place.end <= a.end)
        })
    }
}

impl Letters {
    /// `one` is the letter that a 1 stands for.
    fn of(parts: &[&str], one: char) -> Self {
        let (mut letters, mut edges) = (Vec::new(), Vec::new());
        for word in parts.iter().flat_map(|part| part.split([' ', '-', '\'', '.', '_'])) {
            edges.push(letters.len());
            for letter in word.chars().flat_map(char::to_lowercase) {
                push_plain(letter, one, &mut letters);
            }
        }
        edges.push(letters.len());
        Self { letters, edges }
    }

    /// Every place with these runs, each at least as long: "aass" has "as", "as" has no "ass". The
    /// last run may end early, because the next word may go on with its letter.
    fn places(&self, runs: &Runs) -> impl Iterator<Item = Range<usize>> {
        (0..self.letters.len()).flat_map(move |start| {
            let (mut end, mut ends) = (start, 0..0);
            for (letter, least) in runs {
                let count = self.letters[end..].iter().take_while(|l| *l == letter).count();
                if count < *least {
                    ends = 0..0;
                    break;
                }
                ends = end + least..end + count + 1;
                end += count;
            }
            ends.map(move |end| start..end)
        })
    }
}

/// Adds the plain letters of one lowercase character: without its accent, or what a digit is used for
/// (`one` for a 1). Covers the letters a name may have (`account::new_name_part`) that look like a
/// plain one. Any other letter stays itself: a host's word loses no letter that is not known here.
fn push_plain(letter: char, one: char, letters: &mut Vec<char>) {
    const LOOKS: [(&str, &str); 29] = [
        ("a", "a4@àáâãäåāăąǎǟǡǻȁȃȧ"),
        ("b", "b8ƀƃɓ"),
        ("c", "cçćĉċčƈȼ"),
        ("d", "dðďđƌȡ"),
        ("e", "e3èéêëēĕėęěȅȇȩɇǝ"),
        ("f", "fƒ"),
        ("g", "g9ĝğġģǥǧǵ"),
        ("h", "hĥħȟ"),
        ("i", "iìíîïĩīĭįıǐȉȋ"),
        ("j", "jĵǰɉ"),
        ("k", "kķĸƙǩ"),
        ("l", "lĺļľŀłƚȴ"),
        ("m", "m"),
        ("n", "nñńņňŉŋƞǹȵ"),
        ("o", "o0òóôõöøōŏőơǒǫǭǿȍȏȫȭȯȱ"),
        ("p", "pƥ"),
        ("q", "qɋ"),
        ("r", "rŕŗřȑȓɍ"),
        ("s", "s5$śŝşšſșȿ"),
        ("t", "t7+ţťŧƫƭțȶ"),
        ("u", "uùúûüũūŭůűųưǔǖǘǚǜȕȗ"),
        ("v", "v"),
        ("w", "wŵ"),
        ("x", "x"),
        ("y", "yýÿŷƴȳɏ"),
        ("z", "zźżžƶȥɀ"),
        ("ae", "æǣǽ"),
        ("oe", "œ"),
        ("ss", "ß"),
    ];
    match letter {
        'a'..='z' => letters.push(letter),
        '1' | '!' | '|' => letters.push(one),
        // "İ" becomes an i and a dot of its own, which is no second i.
        '\u{0307}' => {}
        _ => match LOOKS.iter().find(|(_, all)| all.contains(letter)) {
            Some((plain, _)) => letters.extend(plain.chars()),
            None if letter.is_alphabetic() => letters.push(letter),
            None => {}
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refused words themselves are in the list only, not here.
    #[test]
    fn every_listed_word_is_refused_with_its_simple_disguises() {
        let shipped = include_str!("../data/name_filter.txt").lines();
        let words: Vec<&str> = shipped.filter(|l| !l.is_empty() && !l.starts_with(['#', '!'])).collect();
        assert!(words.len() > 150);
        let mut ordinary = 0;
        for line in words {
            let word = line.trim_start_matches('*');
            // Unless a doubled letter makes an ordinary word of it, which the list then allows.
            let twice: String = word.chars().flat_map(|c| [c, c]).collect();
            let doubled = if SHIPPED.refuses(&twice, "") { twice } else { word.to_owned() };
            ordinary += usize::from(doubled == word);
            let spaced: String = word.chars().flat_map(|c| [c, '-']).collect();
            let digit = |c| ["a4", "b8", "e3", "i1", "l1", "o0", "s5", "t7"].iter().find(|pair| pair.starts_with(c)).map_or(c, |pair| char::from(pair.as_bytes()[1]));
            let digits: String = word.chars().map(digit).collect();
            let (one, two) = word.split_at(word.len() / 2);
            for (first, last) in [
                (word, "Tester"),
                ("Tester", word),
                (&word.to_uppercase(), "Tester"),
                (&doubled, "Tester"),
                ("Tester", spaced.trim_end_matches('-')),
                (one, two),
            ] {
                assert!(SHIPPED.refuses(first, last), "line {line}: {first} {last}");
            }
            // A word with both an i and an l would need both readings of a 1 at once.
            if !(word.contains('i') && word.contains('l')) {
                assert!(SHIPPED.refuses(&digits, "Tester"), "line {line}: {digits}");
            }
            if line.starts_with('*') {
                assert!(SHIPPED.refuses(&format!("Xy{word}xy"), "Tester"), "line {line} inside a word");
            }
        }
        assert!(ordinary <= 4, "{ordinary}");
    }

    #[test]
    fn ordinary_names_with_a_short_bad_word_in_them_stay() {
        for (first, last) in [
            ("Cassandra", "Bass"), ("Mas", "Hitchens"), ("Alfred", "Hitchcock"), ("Herbie", "Hancock"),
            ("Charles", "Dickens"), ("Emily", "Dickinson"), ("Naoko", "Takeshita"), ("Ishita", "Sharma"),
            ("Bill", "Scunthorpe"), ("Titus", "Sussex"), ("Essex", "Middlesex"), ("Analise", "Torpedo"),
            ("Hoshi", "Tanaka"), ("Kenji", "Fukuda"), ("Dominique", "Putnam"), ("Grape", "Drapes"),
            ("Heroine", "Thorny"), ("Ann", "Slutsky"), ("Ben", "Atwater"), ("Sage", "Lake"),
            ("As", "Is"), ("Arsenio", "Cumming"), ("Rosé", "Müller"), ("Nigel", "Niger"), ("Jo", "O'Shea"),
            ("Bunny", "Rabbitcharm"), ("Rapper", "Whittler"),
        ] {
            assert!(!SHIPPED.refuses(first, last), "{first} {last}");
        }
    }

    #[test]
    fn a_host_adds_and_allows_words() {
        let folder = std::env::temp_dir().join(format!("osfr-name-filter-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let store = folder.join("accounts.json");
        let refuses = |first| NameFilter::of_realm(&store).refuses(first, "Tester");
        assert!(!refuses("Turnip") && refuses("Damn"));
        fs::write(folder.join(HOST_FILE), "\u{feff}# ours\r\n*turnip\r\n!damn\r\n!turnipseed\r\n*\r\n*þorn\r\n").unwrap();
        assert!(refuses("Bigtúrn1p") && !refuses("Damn") && !refuses("Turnipseed"));
        assert!(refuses("Þorny") && !refuses("Acorn"), "a letter that is not known here still counts");
        fs::remove_dir_all(folder).unwrap();
    }
}
