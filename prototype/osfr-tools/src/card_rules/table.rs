//! The things on the table of one match and their numbers. The client's copy of the game makes the
//! same things in the same order and numbers them itself, so this order is part of the protocol:
//! a thing's number is its owner's number times 1,000,000 plus that owner's own counter
//! (`101a9190`, `101a9240`). Owner 0 is the game.
//!
//! What a card is stays here until its owner, or everybody, may know it. The client numbers a
//! deck's blank cards in the order of the list it is sent (`104c2020`), so a true list would give
//! away every card that is drawn. [`Table::deck_list`] never sends one.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The client's fixed cards (`104662f0`, `104c1e60`, `104f5fb0`).
const GAME_CARD: i32 = 100_008_457;
const PLAYER_CARD: i32 = 100_008_456;
const AVATAR: i32 = 100_008_458;
const FLIP_AREA: i32 = 100_008_471;
/// The three hunt places, by column (`106fb54c`).
const HUNT_AREAS: [i32; 3] = [100_008_463, 100_010_720, 100_010_721];

const OWNER_RANGE: i32 = 1_000_000;

/// Whose a thing is: 0 for the game, else the player's number, 1 or 2.
pub type Owner = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Card,
    Place,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thing {
    pub owner: Owner,
    pub kind: Kind,
    /// The card's archetype; 0 for a place.
    archetype: i32,
    /// The number of the thing it lies in; 0 for none.
    pub inside: i32,
    /// Counts up as things are put somewhere: what lies in one place keeps the order it came in.
    since: u32,
}

/// The numbers of one player's fixed things, in the order they are made (`104c1e60`, `104c7e90`,
/// `101a4cd0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Places {
    pub player_card: i32,
    pub field: i32,
    pub flip: i32,
    pub area: i32,
    pub deck: i32,
    pub discard: i32,
    pub hand: i32,
    pub avatar_place: i32,
    pub avatar: i32,
    pub flip_card: i32,
}

/// The match's randomness: the hash of its secret seed and a count, so that what a player sees of
/// earlier results says nothing about later ones.
#[derive(Clone)]
pub struct Dice {
    seed: [u8; 32],
    count: u64,
}

impl Dice {
    pub fn new(seed: [u8; 32]) -> Self {
        Self { seed, count: 0 }
    }

    /// Evenly one of `0..below`; 0 if there is nothing to choose from.
    pub fn below(&mut self, below: usize) -> usize {
        let below = below.max(1) as u64;
        // Numbers past the last whole round would make the first results likelier.
        let whole = u64::MAX - u64::MAX % below;
        loop {
            let mut hash = Sha256::new();
            hash.update(self.seed);
            hash.update(self.count.to_le_bytes());
            self.count += 1;
            let hash = hash.finalize();
            let number = hash.iter().take(8).fold(0, |number, byte| number << 8 | u64::from(*byte));
            if number < whole {
                return (number % below) as usize;
            }
        }
    }

    pub fn shuffle<T>(&mut self, all: &mut [T]) {
        for last in (1..all.len()).rev() {
            let other = self.below(last + 1);
            all.swap(last, other);
        }
    }
}

#[derive(Clone)]
pub struct Table {
    things: BTreeMap<i32, Thing>,
    /// How often something was put somewhere.
    moves: u32,
    /// The last number given out, by owner.
    counters: [i32; 3],
    pub game_card: i32,
    pub columns: [i32; 3],
    /// Each column's hunt place; they belong to the player who goes first.
    pub hunt: [i32; 3],
    places: [Places; 2],
    /// Each draw pile, the next card last.
    piles: [Vec<i32>; 2],
    /// The order cards came in when a game was watched, with what they were.
    #[cfg(test)]
    pub watched: [std::collections::VecDeque<(i32, i32)>; 2],
}

/// (R) More than cards ever lie on each other.
const DEEPEST: usize = 6;

impl Table {
    /// Everything up to the first hand, in the client's order: setup (`104662f0`), the decks
    /// (`104c2020`), the avatars, the hunt places and the flip areas (`104f5fb0`). `first` is the
    /// seat that goes first.
    pub fn new(decks: [Vec<i32>; 2], first: usize, dice: &mut Dice) -> Self {
        let mut table = Self {
            things: BTreeMap::new(),
            moves: 0,
            counters: [0; 3],
            game_card: 0,
            columns: [0; 3],
            hunt: [0; 3],
            places: [Places::default(); 2],
            piles: [Vec::new(), Vec::new()],
            #[cfg(test)]
            watched: Default::default(),
        };
        for seat in 0..2 {
            let owner = seat + 1;
            let player_card = table.card(owner, PLAYER_CARD, 0);
            let [field, flip, area, deck, discard, hand, avatar_place] =
                [(); 7].map(|()| table.place(owner));
            table.places[seat] = Places {
                player_card,
                field,
                flip,
                area,
                deck,
                discard,
                hand,
                avatar_place,
                ..Places::default()
            };
        }
        table.game_card = table.card(0, GAME_CARD, 0);
        table.columns = [(); 3].map(|()| table.place(0));
        for (seat, mut deck) in decks.into_iter().enumerate() {
            // Which number is which card is the secret; the numbers themselves are in order.
            dice.shuffle(&mut deck);
            let pile = table.places[seat].deck;
            table.piles[seat] = deck.into_iter().map(|card| table.card(seat + 1, card, pile)).collect();
            table.piles[seat].reverse();
        }
        for seat in 0..2 {
            table.places[seat].avatar = table.card(seat + 1, AVATAR, table.places[seat].avatar_place);
        }
        for (column, area) in HUNT_AREAS.into_iter().enumerate() {
            table.hunt[column] = table.card(first.min(1) + 1, area, table.columns[column]);
        }
        for seat in [first.min(1), 1 - first.min(1)] {
            table.places[seat].flip_card = table.card(seat + 1, FLIP_AREA, table.places[seat].flip);
        }
        table
    }

    fn add(&mut self, thing: Thing) -> i32 {
        let counter = &mut self.counters[thing.owner];
        *counter += 1;
        let number = thing.owner as i32 * OWNER_RANGE + *counter;
        self.things.insert(number, thing);
        number
    }

    fn card(&mut self, owner: Owner, archetype: i32, inside: i32) -> i32 {
        self.add(Thing { owner, kind: Kind::Card, archetype, inside, since: 0 })
    }

    fn place(&mut self, owner: Owner) -> i32 {
        self.add(Thing { owner, kind: Kind::Place, archetype: 0, inside: 0, since: 0 })
    }

    pub fn places(&self, seat: usize) -> &Places {
        &self.places[seat.min(1)]
    }

    /// The counters every game message carries (`10109130`), by owner number.
    pub fn counters(&self) -> [(i32, i32); 3] {
        [0, 1, 2].map(|owner| (owner as i32, self.counters[owner]))
    }

    pub fn thing(&self, number: i32) -> Option<&Thing> {
        self.things.get(&number)
    }

    /// What a card is, for the rules and for messages to those who may know it.
    pub(super) fn archetype(&self, number: i32) -> Option<i32> {
        self.things.get(&number).filter(|thing| thing.kind == Kind::Card).map(|thing| thing.archetype)
    }

    pub fn left_in_deck(&self, seat: usize) -> usize {
        self.piles[seat.min(1)].len()
    }

    /// The list for message 58 about `seat`'s deck. Its owner gets the cards sorted, which says
    /// nothing about their order; anybody else only learns how many there are. (R) A blank entry
    /// is 0: the client's copy only counts the list (`104c2020`), not yet seen running.
    pub fn deck_list(&self, seat: usize, to: usize) -> Vec<i32> {
        let seat = seat.min(1);
        let pile = &self.piles[seat];
        if seat != to {
            return vec![0; pile.len()];
        }
        let mut cards: Vec<i32> = pile.iter().filter_map(|card| self.archetype(*card)).collect();
        cards.sort_unstable();
        cards
    }

    /// The next card of the draw pile, moved to `to`. The discards become the new pile as soon as
    /// there is none (`10464600`), so `None` means that the player has no card left to take.
    pub fn take(&mut self, seat: usize, to: i32, dice: &mut Dice) -> Option<i32> {
        let seat = seat.min(1);
        if self.piles[seat].is_empty() {
            self.discards_to_deck(seat, dice);
        }
        let card = self.piles[seat].pop()?;
        #[cfg(test)]
        let card = match self.watched[seat].pop_front() {
            None => card,
            Some((watched, archetype)) => {
                self.piles[seat].push(card);
                let there = self.piles[seat].len();
                self.piles[seat].retain(|one| *one != watched);
                assert_eq!(self.piles[seat].len() + 1, there, "{watched} is not in the deck");
                self.things.get_mut(&watched).unwrap().archetype = archetype;
                watched
            }
        };
        self.put(card, to);
        if self.piles[seat].is_empty() {
            self.discards_to_deck(seat, dice);
        }
        Some(card)
    }

    /// The next `count` cards of the draw pile, which stay there.
    pub fn top(&mut self, seat: usize, count: usize) -> Vec<i32> {
        let seat = seat.min(1);
        #[cfg(test)]
        for (watched, archetype) in self.watched_now(seat, count.min(self.piles[seat].len())).into_iter().rev() {
            self.things.get_mut(&watched).unwrap().archetype = archetype;
            self.put(watched, self.places[seat].deck);
        }
        self.piles[seat].iter().rev().take(count).copied().collect()
    }

    /// The next `count` cards the original told of in a watched game.
    #[cfg(test)]
    pub fn watched_now(&mut self, seat: usize, count: usize) -> Vec<(i32, i32)> {
        let watched = &mut self.watched[seat.min(1)];
        watched.drain(..count.min(watched.len())).collect()
    }

    /// Shuffles a draw pile anew; both players may have known a card in it by its number.
    pub fn shuffle(&mut self, seat: usize, dice: &mut Dice) {
        let pile = std::mem::take(&mut self.piles[seat.min(1)]);
        let mut cards: Vec<i32> = pile.iter().filter_map(|card| self.archetype(*card)).collect();
        dice.shuffle(&mut cards);
        for (number, archetype) in pile.iter().zip(cards) {
            if let Some(thing) = self.things.get_mut(number) {
                thing.archetype = archetype;
            }
        }
        self.piles[seat.min(1)] = pile;
    }

    /// Where a card goes; into a deck, on top.
    pub fn put(&mut self, card: i32, to: i32) {
        let Some(thing) = self.things.get_mut(&card) else { return };
        self.moves += 1;
        thing.inside = to;
        thing.since = self.moves;
        for (seat, pile) in self.piles.iter_mut().enumerate() {
            pile.retain(|other| *other != card);
            if to == self.places[seat].deck {
                pile.push(card);
            }
        }
    }

    pub fn inside(&self, place: i32) -> Vec<i32> {
        let there = self.things.iter().filter(|(_, thing)| place != 0 && thing.inside == place);
        let mut there: Vec<(u32, i32)> = there.map(|(number, thing)| (thing.since, *number)).collect();
        there.sort_unstable();
        there.into_iter().map(|(_, number)| number).collect()
    }

    pub fn since(&self, card: i32) -> u32 {
        self.things.get(&card).map_or(0, |thing| thing.since)
    }

    /// Every card on the table itself: not in a deck, a hand or the discards. In the client's
    /// order, column by column, then each player's own places.
    pub fn in_play(&self) -> Vec<i32> {
        let away: Vec<i32> =
            self.places.iter().flat_map(|own| [0, own.deck, own.hand, own.discard]).collect();
        let on_table = |thing: &Thing| thing.kind == Kind::Card && !away.contains(&thing.inside);
        let all = self.things.iter().filter(|(_, thing)| on_table(thing));
        let mut all: Vec<i32> = all.map(|(number, _)| *number).collect();
        all.sort_by_cached_key(|card| self.way_to(*card));
        all
    }

    /// The places a card lies in, the outermost first.
    fn way_to(&self, card: i32) -> [i32; DEEPEST] {
        let mut way = [0; DEEPEST];
        let mut next = card;
        for at in 0..DEEPEST {
            if next == 0 {
                way[..at].reverse();
                return way;
            }
            way[at] = next;
            next = self.things.get(&next).map_or(0, |thing| thing.inside);
        }
        way.reverse();
        way
    }

    /// Both players have seen which number is which discarded card, so the numbers get their cards
    /// anew: a window that is told a number is drawn must not know what it is.
    fn discards_to_deck(&mut self, seat: usize, dice: &mut Dice) {
        let Places { discard, deck, .. } = self.places[seat];
        let mut pile = self.inside(discard);
        let mut cards: Vec<i32> = pile.iter().filter_map(|card| self.archetype(*card)).collect();
        dice.shuffle(&mut cards);
        for (number, archetype) in pile.iter().zip(cards) {
            if let Some(thing) = self.things.get_mut(number) {
                (thing.archetype, thing.inside) = (archetype, deck);
            }
        }
        dice.shuffle(&mut pile);
        self.piles[seat] = pile;
    }

    /// Puts the whole hand back and shuffles. A card keeps its number, as in the original.
    pub fn hand_to_deck(&mut self, seat: usize, dice: &mut Dice) {
        let seat = seat.min(1);
        let Places { hand, deck, .. } = self.places[seat];
        for (number, thing) in &mut self.things {
            if thing.inside == hand {
                thing.inside = deck;
                self.piles[seat].push(*number);
            }
        }
        dice.shuffle(&mut self.piles[seat]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(seed: u8) -> Table {
        Table::new([(100..130).collect(), (200..240).collect()], 1, &mut Dice::new([seed; 32]))
    }

    #[test]
    fn card_things_are_numbered_as_the_client_numbers_them() {
        let table = table(1);
        assert_eq!((table.game_card, table.columns), (1, [2, 3, 4]));
        let first = table.places(0);
        assert_eq!([first.player_card, first.field, first.flip, first.area], [1_000_001, 1_000_002, 1_000_003, 1_000_004]);
        assert_eq!([first.deck, first.discard, first.hand, first.avatar_place], [1_000_005, 1_000_006, 1_000_007, 1_000_008]);
        // 30 cards from 9 on, then the avatar and the flip area.
        assert_eq!([first.avatar, first.flip_card], [1_000_039, 1_000_040]);
        // Seat 1 goes first, so the hunt places are its own, before its flip area.
        assert_eq!(table.places(1).avatar, 2_000_049);
        assert_eq!(table.hunt, [2_000_050, 2_000_051, 2_000_052]);
        assert_eq!(table.places(1).flip_card, 2_000_053);
        assert_eq!(table.counters(), [(0, 4), (1, 40), (2, 53)]);
    }

    #[test]
    fn a_card_deck_list_never_tells_which_card_is_where() {
        let (one, other) = (table(1), table(2));
        assert_eq!(one.deck_list(0, 1), vec![0; 30]);
        // Another shuffle gives its owner the very same list.
        assert_eq!(one.deck_list(0, 0), other.deck_list(0, 0));
        let cards = |table: &Table| (9..39).map(|n| table.archetype(1_000_000 + n).unwrap()).collect::<Vec<_>>();
        assert_ne!(cards(&one), cards(&other));
        assert_ne!(cards(&one), one.deck_list(0, 0));
    }

    #[test]
    fn a_card_pile_gives_every_card_once_and_then_nothing() {
        let mut table = table(3);
        let dice = &mut Dice::new([9; 32]);
        let place = table.places(0).hand;
        let mut draw = |table: &mut Table, count: usize| -> Vec<i32> {
            (0..count).map_while(|_| table.take(0, place, dice)).collect()
        };
        let hand = draw(&mut table, 6);
        assert_eq!(hand, (9..15).map(|n| 1_000_000 + n).collect::<Vec<_>>());
        assert!(hand.iter().all(|card| table.thing(*card).unwrap().inside == table.places(0).hand));
        assert_eq!(draw(&mut table, 100).len(), 24);
        assert_eq!((draw(&mut table, 1).len(), table.left_in_deck(0), table.left_in_deck(1)), (0, 0, 40));
    }
}
