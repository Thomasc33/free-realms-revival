//! Listed words in free text are starred out, and nothing else changes. Names follow stricter rules
//! (`NameFilter::refuses`): here a word counts only within one written word, or with its letters
//! spaced out, so ordinary words next to each other never make one.
use super::{Kind, NameFilter, Runs, SHIPPED, push_plain};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// How often a new message looks whether the host changed the file.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

static REALM: Mutex<Realm> = Mutex::new(Realm { store: None, stamp: None, looked: None, filter: None });

/// The realm whose own word list [`star`] and [`refuses`] use; the shipped list alone before this.
pub fn set_realm(account_store: &Path) {
    let mut realm = REALM.lock().unwrap_or_else(PoisonError::into_inner);
    if realm.store.as_deref() != Some(account_store) {
        *realm = Realm { store: Some(account_store.to_owned()), stamp: None, looked: None, filter: None };
    }
}

fn realm() -> Arc<NameFilter> {
    REALM.lock().unwrap_or_else(PoisonError::into_inner).filter(Instant::now())
}

/// `text` with every listed word starred out, letter for letter. Never longer than `text`.
pub fn star(text: &str) -> String {
    realm().star(text).into_owned()
}

/// [`NameFilter::refuses`] for a name of one part, such as a guild's, with the realm's list.
pub fn refuses(name: &str) -> bool {
    realm().refuses(name, "")
}

/// The shipped list and the host's, read again only when the host's file changed.
struct Realm {
    store: Option<PathBuf>,
    stamp: Option<(SystemTime, u64)>,
    looked: Option<Instant>,
    filter: Option<Arc<NameFilter>>,
}

impl Realm {
    fn filter(&mut self, now: Instant) -> Arc<NameFilter> {
        if let Some(filter) = &self.filter
            && self.looked.is_some_and(|looked| now.saturating_duration_since(looked) < LOOK_AGAIN)
        {
            return filter.clone();
        }
        self.looked = Some(now);
        let file = self.store.as_ref().and_then(|store| fs::metadata(store.with_file_name(super::HOST_FILE)).ok());
        let stamp = file.and_then(|file| Some((file.modified().ok()?, file.len())));
        match &self.filter {
            Some(filter) if stamp == self.stamp => filter.clone(),
            _ => {
                let filter = Arc::new(self.store.as_deref().map_or_else(|| SHIPPED.clone(), NameFilter::of_realm));
                (self.stamp, self.filter) = (stamp, Some(filter.clone()));
                filter
            }
        }
    }
}

/// The rules by their first letter.
type Rules<'a> = HashMap<char, Vec<(Kind, &'a Runs)>>;

/// A plain letter, and the character of the text that it stands for.
#[derive(Clone, Copy)]
struct Letter {
    plain: char,
    at: usize,
    was: char,
}

/// Letters that belong together: one written word, or single letters in a row.
struct Word {
    letters: Vec<Letter>,
    spaced: bool,
}

impl NameFilter {
    /// `text` with every listed word starred out, letter for letter. Everything else stays.
    pub fn star<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let chars: Vec<char> = text.chars().collect();
        let mut starred = vec![false; chars.len()];
        let mut rules = Rules::new();
        for (kind, runs) in &self.0 {
            rules.entry(runs[0].0).or_default().push((*kind, runs));
        }
        // A 1 may stand for either letter, and a ! for a letter or for itself.
        let several = chars.iter().any(|c| matches!(c, '1' | '!' | '|'));
        for (one, marks) in [('i', true), ('l', true), ('i', false)].into_iter().take(if several { 3 } else { 1 }) {
            for word in words(&chars, one, marks) {
                for place in word.places(&rules) {
                    for letter in &word.letters[place] {
                        starred[letter.at] = true;
                    }
                }
            }
        }
        if !starred.contains(&true) {
            return Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(text.len());
        let mut after_star = false;
        for (c, star) in chars.into_iter().zip(starred) {
            // The accent of a starred letter goes with it.
            if !(after_star && unseen(c)) {
                out.push(if star { '*' } else { c });
                after_star = star;
            }
        }
        Cow::Owned(out)
    }

}

impl Word {
    /// Every place to star.
    fn places(&self, rules: &Rules) -> Vec<Range<usize>> {
        let letters = &self.letters;
        // How often each letter still follows itself, so a long row of one letter costs no more.
        let mut row = vec![1; letters.len()];
        for at in (1..letters.len()).rev() {
            if letters[at - 1].plain == letters[at].plain {
                row[at - 1] = row[at] + 1;
            }
        }
        let starts: Vec<usize> =
            (0..letters.len()).filter(|&at| at == 0 || letters[at - 1].plain != letters[at].plain).collect();
        let find = |runs: &Runs, start: usize| {
            let mut end = start;
            for (letter, least) in runs {
                if letters.get(end).is_none_or(|l| l.plain != *letter) || row[end] < *least {
                    return None;
                }
                end += row[end];
            }
            Some(start..end)
        };
        let places = |allowed: bool| {
            let begin = starts.iter().filter_map(|&start| Some((start, rules.get(&letters[start].plain)?)));
            let rules = begin.flat_map(|(start, rules)| rules.iter().map(move |rule| (start, rule)));
            rules.filter(move |(_, (kind, _))| (*kind == Kind::Allowed) == allowed)
                .filter_map(|(start, (kind, runs))| Some((*kind, find(runs, start)?)))
        };
        let mut found: Vec<_> = (places(false))
            .filter(|(kind, place)| (*kind == Kind::Inside || self.is_whole(place)) && self.is_written(place))
            .map(|(_, place)| place)
            .collect();
        if !found.is_empty() {
            let allowed: Vec<_> = places(true).map(|(_, place)| place).collect();
            found.retain(|place| !allowed.iter().any(|a| a.start <= place.start && place.end <= a.end));
        }
        found
    }

    /// Whether nothing but digits and marks stands around this place in the word. Before spaced
    /// letters there may also be the words that are one letter long ("u ...").
    fn is_whole(&self, place: &Range<usize>) -> bool {
        let short = |l: &Letter| self.spaced && matches!(l.plain, 'a' | 'i' | 'r' | 'u');
        self.letters[..place.start].iter().all(|l| !l.was.is_alphabetic() || short(l))
            && self.letters[place.end..].iter().all(|l| !l.was.is_alphabetic())
    }

    /// Numbers are no words: at least one real letter, and no more digits than other characters.
    fn is_written(&self, place: &Range<usize>) -> bool {
        let place = &self.letters[place.clone()];
        let digits = place.iter().filter(|l| l.was.is_ascii_digit()).count();
        digits * 2 <= place.len() && place.iter().any(|l| l.was.is_alphabetic())
    }
}

/// Accents of their own, and characters that nobody sees: they do not part a word.
fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{300}'..='\u{36f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// `marks`: whether a ! or | is a letter; otherwise it parts words like any other mark.
fn words(chars: &[char], one: char, marks: bool) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut open: Vec<Letter> = Vec::new();
    let mut plain = Vec::new();
    // "it's a": letters beside an apostrophe are no spaced ones.
    let apostrophe = |at: Option<usize>| at.and_then(|at| chars.get(at)).is_some_and(|c| matches!(c, '\'' | '\u{2019}'));
    for at in 0..=chars.len() {
        plain.clear();
        if let Some(&c) = chars.get(at) {
            if unseen(c) {
                continue;
            }
            if marks || !matches!(c, '!' | '|') {
                // Wide letters lie at a fixed distance from the plain ones.
                let c = if ('\u{ff01}'..='\u{ff5e}').contains(&c) { char::from((c as u32 - 0xfee0) as u8) } else { c };
                for lower in c.to_lowercase() {
                    push_plain(lower, one, &mut plain);
                }
                open.extend(plain.iter().map(|&plain| Letter { plain, at, was: c }));
            }
        }
        if !plain.is_empty() {
            continue;
        }
        let mut letters = std::mem::take(&mut open);
        let (Some(first), Some(last)) = (letters.first().map(|l| l.at), letters.last().map(|l| l.at)) else { continue };
        if !letters.iter().any(|l| l.was.is_alphanumeric()) {
            continue;
        }
        if letters.iter().any(|l| l.was.is_ascii_alphabetic()) {
            letters.iter_mut().for_each(|l| l.plain = lookalike(l.plain));
        }
        let single = letters.iter().filter(|l| l.was.is_alphanumeric()).count() == 1
            && !apostrophe(first.checked_sub(1))
            && !apostrophe(Some(last + 1));
        match words.last_mut() {
            Some(word) if single && word.spaced => word.letters.extend(letters),
            _ => words.push(Word { letters, spaced: single }),
        }
    }
    words
}

/// The Latin letter that a Cyrillic or Greek one looks like. Only for words that mix the scripts:
/// a word in one of them is left as it is.
fn lookalike(c: char) -> char {
    const LOOKS: &str = "аaαaвbβbсcеeεeнhіiιiкkκkмmпnоoοoрpρpѕsтtτtуyυuиuхxχx";
    let mut looks = LOOKS.chars();
    while let (Some(from), Some(to)) = (looks.next(), looks.next()) {
        if from == c {
            return to;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A listed word that stands alone, and one refused inside others; none is written here.
    fn listed() -> (&'static str, &'static str) {
        let lines = || include_str!("../../data/name_filter.txt").lines();
        let plain = |word: &str| word.len() == 4 && word.bytes().all(|b| b.is_ascii_lowercase() && !b"il".contains(&b));
        (lines().find(|l| plain(l)).unwrap(), lines().filter_map(|l| l.strip_prefix('*')).find(|l| plain(l)).unwrap())
    }

    #[test]
    fn listed_words_are_starred_in_place_and_nothing_else_changes() {
        let (alone, inside) = listed();
        let spaced = |word: &str, by: &str| word.chars().map(String::from).collect::<Vec<_>>().join(by);
        for (text, starred) in [
            (format!("Hi {alone}, see  you!"), "Hi ****, see  you!".to_owned()),
            (format!("oh {}!!", alone.to_uppercase()), "oh ****!!".into()),
            (format!("{alone}{alone}"), format!("{alone}{alone}")),
            (format!("über{inside}y 漢字 {alone}\n🙂"), "über****y 漢字 ****\n🙂".into()),
            (format!("u {} now", spaced(alone, " ")), "u * * * * now".into()),
            (format!("so {}.", spaced(inside, " . ")), "so * . * . * . *.".into()),
            (spaced(inside, "\u{200b}"), "****".into()),
            (spaced(inside, "\u{301}") + "\u{301} é", "**** é".into()),
            (inside.chars().map(|c| char::from_u32(c as u32 + 0xfee0).unwrap()).collect(), "****".into()),
            // Two ordinary words never make a listed one.
            (format!("{} {}", &inside[..2], &inside[2..]), format!("{} {}", &inside[..2], &inside[2..])),
        ] {
            assert_eq!(SHIPPED.star(&text), starred);
        }
        let host = NameFilter::parse("turnip\n*слово\n!turnipseed");
        assert_eq!(host.star("тurn1p turnipseed Turnips слова СЛОВО!"), "****** turnipseed Turnips слова *****!");
    }

    #[test]
    fn normal_sentences_stay() {
        for text in [
            "I passed the class, as she said.", "Is it a rapper or a trapper?", "The 455 bus and the T17 leave at 8:08",
            "Dad is hit by a snowball! That's hot", "push it, then pull it", "He'll assess it", "Mas Hitchens, Scunthorpe",
            "a b c d e f g", "e s s e x", "It's a s, not a z", "5+1+1 = 7", "", " ", "\u{301}", "'", "Привет, как дела? Хор",
            "今日は 🙂🙂", "Ça va, œuvre naïve", "grape drapes; Sussex cocktails, a peacock", "wrapping, scraping",
        ] {
            assert!(matches!(SHIPPED.star(text), Cow::Borrowed(same) if same == text), "{text}: {}", SHIPPED.star(text));
        }
    }

    #[test]
    fn long_and_odd_text_is_quick_and_never_panics() {
        let (alone, _) = listed();
        let row = |unit: &str| unit.repeat(crate::social_chat::MAX_MESSAGE_BYTES / unit.len());
        let started = Instant::now();
        for text in [row("a"), row("a "), row("ß1!"), row("İ\u{307}"), row("🙂a"), row("\u{202e}"), row(&format!("{alone} "))] {
            let starred = SHIPPED.star(&text);
            assert!(starred.len() <= text.len());
        }
        assert_eq!(SHIPPED.star(&row(&format!("{alone} "))), row("**** "));
        // Unoptimised, on a busy machine; a release build needs far less than a millisecond each.
        assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    }

    #[test]
    fn the_hosts_file_is_read_again_only_when_it_changed() {
        let folder = std::env::temp_dir().join(format!("osfr-chat-filter-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let mut realm = Realm { store: Some(folder.join("accounts.json")), stamp: None, looked: None, filter: None };
        let start = Instant::now();
        let first = realm.filter(start);
        assert_eq!(first.star("a turnip"), "a turnip");
        fs::write(folder.join(super::super::HOST_FILE), "turnip").unwrap();
        assert!(Arc::ptr_eq(&first, &realm.filter(start)));
        let second = realm.filter(start + LOOK_AGAIN);
        assert_eq!(second.star("a turnip"), "a ******");
        assert!(Arc::ptr_eq(&second, &realm.filter(start + LOOK_AGAIN * 2)));
        fs::remove_dir_all(folder).unwrap();
        assert_eq!(realm.filter(start + LOOK_AGAIN * 3).star("a turnip"), "a turnip");
    }
}
