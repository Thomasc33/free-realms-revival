//! The ways into a game that do not lead through the Games list: the rows of an NPC's menu, and the
//! places where a game is played. One rule holds for all: what [`DRAWN`] does not name is not entered,
//! and who got into it all the same is let out.
use crate::library::Library;
use freerealms_net::wire::{mail, minigame::kind, talk::Choice};
use std::collections::HashMap;

/// The types of `MiniGameData.txt` that a part of this app draws. Whoever draws another one adds it
/// here; a type that is missing can be looked at in the list and not entered.
const DRAWN: &[i32] = &[
    kind::WHEEL,
    kind::CHESS,
    kind::CHECKERS,
    kind::MATCH_THREE,
    kind::MIMIC,
    kind::TREASURE_WAR,
    kind::RACING,
    kind::DERBY,
    kind::CARD_GAME,
    kind::TOWER_DEFENSE,
    kind::SPOT,
    kind::FISHING,
    kind::SOCCER,
    kind::TASK,
    kind::CHALLENGE,
    kind::SHIPS,
];
/// The same for activities that are no minigame, by row of `ActivityCategories.txt`: battles are 10,
/// the garage is the only one of 16, and the ships have 20.
const DRAWN_CATEGORIES: &[i32] = &[10, 16, 20];
/// Whether a part of this app draws the lists in which players wait for each other.
const LOBBIES: bool = false;

/// What must be drawn before a game can be played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Kind(i32),
    Category(i32),
    Lobby,
}

impl Way {
    pub fn drawn(self) -> bool {
        match self {
            Self::Kind(kind) => DRAWN.contains(&kind),
            Self::Category(category) => DRAWN_CATEGORIES.contains(&category),
            Self::Lobby => LOBBIES,
        }
    }
}

const KART: Way = Way::Kind(10);
const DERBY: Way = Way::Kind(11);
const SOCCER: Way = Way::Kind(12);
const FISHING: Way = Way::Kind(21);
const GARAGE: Way = Way::Category(16);
const PIRATES: Way = Way::Kind(13);

/// The type of each game of `MiniGameData.txt`, by the id of its name and by its row.
#[derive(Default)]
pub struct Names {
    by_name: HashMap<i32, i32>,
    by_row: HashMap<i32, i32>,
}

impl Names {
    pub fn load(library: &Library) -> Self {
        let bytes = library.read_loose("Resources/MiniGameData.txt").unwrap_or_default();
        Self::parse(&String::from_utf8_lossy(&bytes))
    }

    fn parse(table: &str) -> Self {
        let mut names = Self::default();
        for line in table.lines() {
            let mut cells = line.split('^').map(|cell| cell.parse::<i32>().ok());
            if let (Some(Some(row)), Some(Some(kind)), Some(Some(name))) = (cells.next(), cells.next(), cells.next()) {
                names.by_row.insert(row, kind);
                names.by_name.insert(name, kind);
            }
        }
        names
    }

    /// The game behind a row of a menu or an answer; `None` for a talk, a shop, a quest or a lesson. The row says it
    /// only by its picture (R: `data/content/npc_menu_icons.json`) and its name.
    pub fn way(&self, row: &Choice) -> Option<Way> {
        // "Checkers", "Chess" and "Soccer" with others.
        const LOBBY: [i32; 3] = [3210, 3211, 3212];
        if let Some(game) = mail::sorts(row.id) {
            return Some(Way::Kind(self.by_row.get(&game).copied().unwrap_or(1)));
        }
        Some(match row.icon {
            _ if LOBBY.contains(&row.text) => Way::Lobby,
            11622 => Way::Lobby,
            7567 => KART,
            7549 => DERBY,
            1317 => SOCCER,
            20740 => FISHING,
            140 => GARAGE,
            // A duel, a tower defense, a board; then challenges, digs and ships.
            7591 => Way::Kind(16),
            1320 => Way::Kind(14),
            1311 => Way::Kind(if row.text == 103_185 { 7 } else { 6 }),
            1114 => Way::Kind(self.by_name.get(&row.text).copied().unwrap_or(1)),
            _ => return None,
        })
    }
}

/// The game that is played in a place, by the name of its zone. Battles have places of their own, and
/// whoever draws them leads out again.
pub fn place(zone: &str) -> Option<Way> {
    const PLACES: [(&str, Way); 7] = [
        ("_kt_track", KART),
        ("_racetrack", KART),
        ("_dm_arena", DERBY),
        ("_racing_garage", GARAGE),
        ("_soccer", SOCCER),
        ("_fishing_", FISHING),
        ("_pir_arena", PIRATES),
    ];
    let zone = zone.to_lowercase();
    PLACES.iter().find(|(part, _)| zone.contains(part)).map(|(_, way)| *way)
}

/// The name of the race or derby that goes on in a place. The server brings nobody to safety out of one.
pub fn race(zone: &str) -> Option<&'static str> {
    match place(zone)? {
        KART => Some("race"),
        DERBY => Some("derby"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_and_a_place_tell_their_game() {
        let names = Names::parse("#ID^TYPE^NAME_ID^\n301^1^5100^0^\n57^8^35604^\n5^9^0^\nx\n");
        let way = |icon, text| names.way(&Choice { id: 1, icon, text });
        assert_eq!((way(7567, 17958), way(7549, 3053), way(11622, 1)), (Some(KART), Some(DERBY), Some(Way::Lobby)));
        assert_eq!((way(1114, 5100), way(1114, 35604)), (Some(Way::Kind(1)), Some(Way::Kind(8))));
        assert_eq!((way(1317, 37944), way(1317, 3212)), (Some(SOCCER), Some(Way::Lobby)));
        // A talk, a quest with the name of a game, a shop, and a server without pictures.
        for icon in [138, 20, 453, 8062, 0] {
            assert_eq!(way(icon, 5100), None);
        }
        assert_eq!((place("sg_kt_track2"), place("SG_dm_arena"), place("FabledRealms")), (Some(KART), Some(DERBY), None));
        assert_eq!((race("sg_kt_track2"), race("sg_racing_garage"), race("FabledRealms")), (Some("race"), None, None));
        assert!(Way::Kind(22).drawn());
    }
}
