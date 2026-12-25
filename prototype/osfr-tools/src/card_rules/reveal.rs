//! Looking at cards, and what the other window is told a hidden card is.
//!
//! The original told both windows every card. Ours never tells one what the other player holds, and
//! still must keep its copy of the rules in step: where a rule asks "is there such a card in my
//! hand?", one hidden card goes by a neutral name with the same answer. That the answer is yes is
//! all the other window learns, and the original's bubbles say as much.
use super::{
    moves::OWN_DECK,
    run::{Done, Run},
    world::{Env, kind, prop},
};
use crate::card_match::wire;

/// The state of the client's copy that shows cards.
const REVEALING: i32 = 255;
/// Where the cards are (`101c3610`), beside [`OWN_DECK`]: the first target, or all of a pile.
pub const CHOSEN_CARD: i32 = 1;
pub const OWN_DISCARDS: i32 = 7;
pub const HAND: i32 = 11;
/// The deck of the player `SetEnv` chose.
pub const CHOSEN_DECK: i32 = 35;

/// What cards on the table ask about their owner's hand, and a card of the game itself that answers
/// it and has nothing to it that counts in a hand: "Creature", "Gloam Agent" and "Resource".
pub struct HandQuestion {
    pub asked_by: &'static [i32],
    pub wanted: &'static [(i32, i32)],
    pub stand_in: i32,
}

pub const HAND_QUESTIONS: [HandQuestion; 3] = [
    HandQuestion {
        asked_by: &[100_009_997, 100_010_099],
        wanted: &[(prop::KIND, kind::CREATURE), (prop::COST, 1)],
        stand_in: 100_008_460,
    },
    HandQuestion {
        asked_by: &[100_010_000],
        wanted: &[(prop::KIND, kind::CREATURE), (prop::COST, 2)],
        stand_in: 100_010_075,
    },
    HandQuestion {
        asked_by: &[100_011_566],
        wanted: &[(prop::KIND, kind::EVENT)],
        stand_in: 100_008_459,
    },
];

impl Run {
    /// Tells `seat`'s window what it may know of a card: all, or only that there is one.
    pub(super) fn name_to(&mut self, seat: usize, card: i32) {
        if self.open.contains(&card) || self.world.owner(card) == seat + 1 {
            return self.introduce(seat, card);
        }
        let name = self.stand_ins.get(&card).copied().unwrap_or(wire::UNKNOWN_CARD);
        self.said.push((seat, wire::introduce(self.world.owner(card) as i32, self.game, card, name)));
    }

    /// Must come before any message after which a window may ask a [`HandQuestion`].
    pub(super) fn keep_stand_ins(&mut self) {
        for (seat, question) in [0, 1].into_iter().flat_map(|seat| HAND_QUESTIONS.iter().map(move |one| (seat, one))) {
            let hidden: Vec<i32> =
                self.world.hand(seat).into_iter().filter(|card| !self.open.contains(card)).collect();
            let asks = |card: &i32| {
                self.world.owner(*card) == seat + 1
                    && self.world.table.archetype(*card).is_some_and(|name| question.asked_by.contains(&name))
                    && self.world.can_act(*card)
            };
            let fits = |card: &i32| {
                question.wanted.iter().all(|(key, value)| self.world.number(*card, *key) == *value)
            };
            let wanted = self.world.in_play().iter().any(asks) && hidden.iter().any(fits);
            let stands = |card: &i32| self.stand_ins.get(card) == Some(&question.stand_in);
            let now = hidden.iter().copied().find(stands);
            let of_seat = |card: i32| self.world.owner(card) == seat + 1;
            let gone: Vec<i32> = self
                .stand_ins
                .iter()
                .filter(|(card, name)| **name == question.stand_in && of_seat(**card) && (Some(**card) != now || !wanted))
                .map(|(card, _)| *card)
                .collect();
            for card in gone {
                self.stand_ins.remove(&card);
                if hidden.contains(&card) {
                    self.name_to(1 - seat, card);
                }
            }
            if wanted
                && now.is_none()
                // Which one says nothing: the numbers are dealt out by chance.
                && let Some(card) = hidden.into_iter().find(|card| !self.stand_ins.contains_key(card))
            {
                self.stand_ins.insert(card, question.stand_in);
                self.name_to(1 - seat, card);
            }
        }
    }

    /// `101c3610`: cards are looked at, by both players if `open`, else by the one whose card does it.
    /// A rule then finds them as [`super::world::pile::REVEALED`]. `count` 0 is the whole pile.
    pub(super) fn reveal(&mut self, from: i32, count: i32, open: bool, env: &Env) -> Done<bool> {
        let Some(looks) = self.world.owner(env.this).checked_sub(1) else {
            return Ok(false);
        };
        let whose = if from == CHOSEN_DECK { env.selected.clamp(1, 2) - 1 } else { looks };
        let discards = self.world.table.places(whose).discard;
        let cards = match from {
            OWN_DECK | CHOSEN_DECK => self.world.table.top(whose, usize::try_from(count).unwrap_or(0)),
            CHOSEN_CARD => env.targets[..1].iter().copied().filter(|card| *card != 0).collect(),
            OWN_DISCARDS => self.world.table.inside(discards),
            HAND => self.world.hand(whose),
            _ => return Ok(false),
        };
        #[cfg(test)]
        if ![OWN_DECK, CHOSEN_DECK].contains(&from) {
            self.world.table.watched_now(whose, cards.len());
        }
        if open {
            self.open.extend(&cards);
        }
        for card in &cards {
            self.introduce(looks, *card);
            // The owner of a deck someone looks into does not see the card either.
            if self.open.contains(card) {
                self.introduce(1 - looks, *card);
            } else if whose == looks {
                self.name_to(1 - looks, *card);
            } else {
                let blank = wire::introduce(whose as i32 + 1, self.game, *card, wire::UNKNOWN_CARD);
                self.said.push((1 - looks, blank));
            }
        }
        self.say_all(wire::reveal(self.game, &cards));
        self.world.revealed = cards;
        self.go_on(REVEALING);
        Ok(true)
    }
}
