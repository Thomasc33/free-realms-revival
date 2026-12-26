//! Letters. The original has no mail: this server prints a letter as lines of chat and then opens a
//! dialogue whose answers carry the letter's own number (`osfr_tools::mail::chat`). A server without
//! mail ignores the requests, and no other player ever sees them.
use super::talk::{self, Dialogue};
use osfr_tools::mail::{
    READ_HINT,
    chat::{Action, MAIL_TEXT_ID, decode_response, response, sorting_game},
};

/// What can be done with the letter just shown; each is a choice for [`talk::answer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Letter {
    /// Take what is in it.
    pub claim: Option<i32>,
    /// Throw it away. The server offers it only when nothing is left in it.
    pub delete: Option<i32>,
    /// Show the one after it.
    pub next: Option<i32>,
}

/// Show the newest letter.
pub fn read() -> Vec<u8> {
    talk::answer(response(Action::Read, 0))
}

/// The answers of a letter's dialogue; `None` for any other.
pub fn letter(said: &Dialogue) -> Option<Letter> {
    if said.text != MAIL_TEXT_ID as i32 {
        return None;
    }
    let find = |wanted: Action| {
        let is = |id: &i32| decode_response(*id).is_some_and(|(action, _)| action == wanted);
        said.choices.iter().map(|choice| choice.id).find(is)
    };
    Some(Letter { claim: find(Action::Claim), delete: find(Action::Delete), next: find(Action::Next) })
}

/// A line of the server as a player should read it. Its lines are written for a chat window, in
/// which one types `realm mail claim 1` and in which items have only numbers.
pub fn plain(line: &str) -> String {
    if line == READ_HINT {
        return "Read it under Rewards, Mail, or at a postbox.".into();
    }
    /// What the server says of the original's windows and of typed commands.
    const HERE: [(&str, &str); 7] = [
        (" using the native Jobs menu.", ""),
        (" in the native Jobs menu.", ""),
        ("in the Claim window (Marketplace)", "under Rewards, Gifts"),
        ("in your Claim window (Marketplace)", "under Rewards, Gifts"),
        (" Open your Pets window to meet it.", ""),
        (", or type realm help in chat", ""),
        ("You are the host: realm party end ends the party.", "You are the host."),
    ];
    if let Some((from, to)) = HERE.iter().find(|(from, _)| line.contains(from)) {
        return line.replace(from, to);
    }
    let Some(inside) = line.strip_prefix("Attached: ") else {
        return line.strip_prefix("You claimed ").map_or_else(|| line.into(), |got| format!("You claimed {}", things(got)));
    };
    match inside.rsplit_once(" (") {
        Some((inside, "claimed).")) => format!("There was in it: {}. You took it.", things(inside)),
        Some((inside, _)) => format!("In it: {}.", things(inside)),
        None => line.into(),
    }
}

/// The server's line at every arrival, with the number of gifts that wait.
pub fn gifts_wait(line: &str) -> bool {
    line.ends_with(" waiting in your Claim window (Marketplace).")
}

/// "50 coins, 5 x item 2173" without the numbers of items.
fn things(list: &str) -> String {
    let one = |part: &str| match part.split_once(" x item ") {
        Some(("1", item)) => format!("one thing{}", item.trim_start_matches(|c: char| c.is_ascii_digit())),
        Some((count, item)) => format!("{count} things{}", item.trim_start_matches(|c: char| c.is_ascii_digit())),
        None => part.into(),
    };
    list.split(", ").map(one).collect::<Vec<_>>().join(", ")
}

/// The row of `MiniGameData.txt` that this choice at a postbox starts.
pub fn sorts(choice: i32) -> Option<i32> {
    sorting_game(choice)
}

/// Whether this choice throws a letter away.
pub fn deletes(choice: i32) -> bool {
    decode_response(choice).is_some_and(|(action, _)| action == Action::Delete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::talk::Choice;
    use osfr_tools::mail::Attachments;

    #[test]
    fn a_letter_is_named_by_its_number_and_told_in_plain_words() {
        let choice = |action, id| Choice { id: response(action, id), icon: 0, text: 1 };
        let choices = vec![choice(Action::Delete, 12), choice(Action::Next, 12)];
        let said = Dialogue { text: MAIL_TEXT_ID as i32, choices };
        let shown = letter(&said).unwrap();
        assert_eq!((shown.claim, shown.delete), (None, Some(response(Action::Delete, 12))));
        assert!(deletes(shown.delete.unwrap()) && !deletes(shown.next.unwrap()) && !deletes(300));
        assert_eq!(letter(&Dialogue { text: 1, ..said }), None);

        let inside = Attachments { coins: 50, items: vec![(2173, 5), (9, 1)] }.describe();
        let told = "50 coins, 5 things, one thing";
        assert_eq!(plain(&format!("Attached: {inside} (claim it with realm mail claim 1).")), format!("In it: {told}."));
        assert_eq!(plain(&format!("Attached: {inside} (claimed).")), format!("There was in it: {told}. You took it."));
        assert_eq!(plain(&format!("You claimed {inside}.")), format!("You claimed {told}."));
        assert!(!plain(READ_HINT).contains("realm"));
        assert_eq!(plain("Hello (you)."), "Hello (you).");
    }
}
