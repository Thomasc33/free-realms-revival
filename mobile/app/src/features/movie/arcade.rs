//! What single arcade movies need beyond [`super::host`]: larger buttons in place of some that are
//! too small for a finger, and the end of a round in words.
use glam::Vec2;

pub const SPOT: &str = "forceperception";
pub const TOWERS: &str = "towerdefense";

/// (movie, what the button says, a point on the movie's own in its units).
const BUTTONS: &[(&str, &str, Vec2)] = &[
    (SPOT, "Hint", Vec2::new(641.0, 571.0)),
    (TOWERS, "Next wave", Vec2::new(168.0, 630.0)),
    (TOWERS, "Upgrade", Vec2::new(591.0, 793.0)),
    (TOWERS, "Sell", Vec2::new(643.0, 793.0)),
    (TOWERS, "Slow", Vec2::new(143.0, 375.0)),
    (TOWERS, "Fast", Vec2::new(190.0, 375.0)),
];

pub fn is(movie: &str, name: &str) -> bool {
    movie.rsplit(['/', '\\']).next().and_then(|file| file.split('.').next()).is_some_and(|file| file.eq_ignore_ascii_case(name))
}

pub fn buttons(movie: &str) -> impl Iterator<Item = (&'static str, Vec2)> {
    BUTTONS.iter().filter(move |row| is(movie, row.0)).map(|row| (row.1, row.2))
}

pub fn button(movie: &str, label: &str) -> Option<Vec2> {
    buttons(movie).find(|button| button.0 == label).map(|button| button.1)
}

/// The end of a round comes as names and values in turn, apart by `^`.
pub fn rows(text: &str) -> String {
    if !text.contains('^') {
        return text.into();
    }
    let words: Vec<_> = text.split('^').map(str::trim).collect();
    words.chunks_exact(2).map(|row| format!("{} {}\n", row[0], row[1])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_ends_in_lines_a_player_can_read() {
        assert_eq!(rows("Time:^1:30^Score:^300^"), "Time: 1:30\nScore: 300\n");
        assert_eq!(rows("Well done"), "Well done");
        assert_eq!(buttons("ui/ForcePerception.swf").count(), 1);
    }
}
