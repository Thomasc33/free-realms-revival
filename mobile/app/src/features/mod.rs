//! The parts of the game, one file or folder each. To add one, write `features/<name>.rs` with a
//! `pub struct` that is `Default` and implements `Feature`, and add its line here.
//!
//! The order is the order in which they are asked about a tap and the action button; `talk` is always
//! the last of those, and `sound` comes after it.
use crate::feature::Feature;

mod finger;
mod note;

/// (R) Far more of anything than one game has at a time: ships, balls, players, schools of fish. A
/// server that tells of ever more of them cannot fill the memory.
const MOST: usize = 256;

/// Whether `all` may take this one: it is known already, or there is room.
fn room<K: Eq + std::hash::Hash, V>(all: &std::collections::HashMap<K, V>, key: &K) -> bool {
    all.len() < MOST || all.contains_key(key)
}

macro_rules! features {
    ($($file:ident :: $feature:ident,)*) => {
        $(mod $file;)*

        pub fn all() -> Vec<Box<dyn Feature>> {
            let mut all: Vec<Box<dyn Feature>> = vec![$(Box::new($file::$feature::default())),*];
            // Everybody can be talked to, so who has something better to do with an actor comes first.
            // The sound is the very last: it plays what the others asked for.
            all.sort_by_key(|feature| match feature.name() {
                "talk" => 1,
                "sound" => 2,
                _ => 0,
            });
            all
        }
    };
}

features! {
    drive::Drive,
    combat::Combat,
    encounter::Encounter,
    knockout::Knockout,
    fishing::Fishing,
    soccer::Soccer,
    challenge::Challenge,
    // Before `talk`, which answers for everybody: a player is met, not talked to.
    social::Social,
    pets::Pets,
    talk::Talk,
    mounts::Mounts,
    way_back::WayBack,
    // Before the lists at the right edge, which begin under it.
    map::Map,
    quests::Quests,
    games::Games,
    rewards::Rewards,
    bag::Bag,
    shop::Shop,
    market::Market,
    bank::Bank,
    jobs::Jobs,
    recipes::Recipes,
    movie::Movie,
    cards::Cards,
    ships::Ships,
    characters::Characters,
    gallery::Gallery,
    housing::Housing,
    effects::Shown,
    licences::Licences,
    // After whatever else takes a place on the screen.
    hints::Hints,
    sound::Sound,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_list_takes_only_whom_it_knows() {
        let mut all: std::collections::HashMap<_, _> = (1..MOST).map(|key| (key, ())).collect();
        assert!(room(&all, &0));
        all.insert(0, ());
        assert!(room(&all, &0) && !room(&all, &MOST));
    }
}
