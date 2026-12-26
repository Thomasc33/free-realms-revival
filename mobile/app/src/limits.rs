//! The most the client keeps of what a server sends, in one place. The solo server stays far below
//! all of it; a hostile one must not slow the phone down or fill its memory.
use freerealms_net::{Actor, Event};

/// (R) Letters of a chat or system line. The interface breaks it into lines again every frame.
const LINE: usize = 400;
/// (R) Letters of a name: of an actor, a place, a file or a colour.
const NAME: usize = 128;
/// (R) Things an actor wears or carries.
const WORN: usize = 64;
/// (R) Actors around the player; about fifty of them stand near the start of the solo world.
pub const ACTORS: usize = 500;
/// (R) Events taken in one frame; the rest waits for the next.
pub const EVENTS: usize = 2000;
/// (R) Bodies and clips on their way from the disk at once. More wait with their actors, so what is
/// gone again costs nothing.
pub const LOADS: usize = 64;
/// (R) Seconds from one zone to the next: opening one takes a file and some threads.
pub const ZONE_S: f32 = 1.0;

/// Whether a server's word for a zone or a sky is the plain name of a file.
pub fn plain(name: &str) -> bool {
    let letter = |c: char| c.is_ascii_alphanumeric() || "_-. ".contains(c);
    !name.is_empty() && !name.starts_with('.') && name.chars().all(letter)
}

fn cut(text: &mut String, most: usize) {
    if let Some((end, _)) = text.char_indices().nth(most) {
        text.truncate(end);
        text.shrink_to_fit();
    }
}

fn actor(actor: &mut Actor) {
    let Actor { name, texture, tint, head, hair, skin_tone, face_paint, customization, attachments, .. } = actor;
    for word in [name, texture, tint, head, hair, skin_tone, face_paint, customization] {
        cut(word, NAME);
    }
    attachments.truncate(WORN);
    for worn in attachments {
        for word in [&mut worn.model_name, &mut worn.texture_alias, &mut worn.tint_alias] {
            cut(word, NAME);
        }
    }
}

/// Every event passes here before anything keeps or shows it.
pub fn bound(event: &mut Event) {
    match event {
        Event::Zone(zone) => {
            cut(&mut zone.name, NAME);
            cut(&mut zone.sky, NAME);
        }
        Event::Own(who) | Event::Added(who) => actor(who),
        Event::Chat { name, text, .. } => {
            cut(name, NAME);
            cut(text, LINE);
        }
        Event::System(text) => cut(text, LINE),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_name_a_file() {
        assert!(["FabledRealms", "sky_wilds24", "sky_briarwood_spiderLair"].into_iter().all(plain));
        assert!(!["", "..", "../Models", "a/b", "a\\b", "C:sky", "sky\0"].into_iter().any(plain));
    }

    #[test]
    fn long_text_is_cut_between_letters_and_short_text_stays() {
        let line = |text: &str| {
            let mut event = Event::Chat { speaker: 1, name: "\u{e9}".repeat(100_000), text: text.into() };
            bound(&mut event);
            let Event::Chat { name, text, .. } = event else { unreachable!() };
            (name.chars().count(), text)
        };
        assert_eq!(line("Hello there"), (NAME, "Hello there".into()));
        assert_eq!(line(&"\u{1f41f}".repeat(1_000_000)).1.chars().count(), LINE);
    }
}
