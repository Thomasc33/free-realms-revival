//! A battle of two sides in one column, in the client's order (`10432540`).
use super::{
    run::{Done, Run, event, lasts, player},
    script::Node,
    world::{ATTACKER, DEFENDER, Modifier, WITHDRAWN, kind, prop},
};
use crate::card_match::wire;
use std::cmp::Ordering;

const FLIPPING: i32 = 90_027;

impl Run {
    fn alive(&self, side: &[i32]) -> Vec<i32> {
        let in_play = self.world.in_play();
        let alive = |card: &i32| {
            in_play.contains(card)
                && self.world.number(*card, prop::DEAD) == 0
                && !self.world.has_keyword(*card, WITHDRAWN)
        };
        side.iter().copied().filter(alive).collect()
    }

    /// The two sides anew: a rule may have put another creature in (`10431940`).
    fn sides(&self) -> [Vec<i32>; 2] {
        let has = |card: &i32, role| {
            self.world.number(*card, prop::KIND) == kind::CREATURE
                && self.world.number(*card, prop::ROLE) == role
        };
        let in_play = self.world.in_play();
        [ATTACKER, DEFENDER].map(|role| in_play.iter().copied().filter(|card| has(card, role)).collect())
    }

    /// Creatures still in the battle.
    pub(super) fn fighting(&self) -> usize {
        let stays = |card: &&i32| !self.world.has_keyword(**card, WITHDRAWN);
        self.sides().iter().flatten().filter(stays).count()
    }

    pub(super) fn battle(&mut self, sides: [Vec<i32>; 2]) -> Done {
        let [attackers, defenders] = &sides;
        let (Some(attacker), Some(defender)) = (attackers.first(), defenders.first()) else {
            return Ok(());
        };
        let (attacker, defender) = (*attacker, *defender);
        let column = self.world.number(attacker, prop::ON);
        let seats = [attacker, defender].map(|card| self.world.owner(card).max(1) - 1);
        for (side, role) in sides.iter().zip([ATTACKER, DEFENDER]) {
            for card in side {
                self.world.set.insert((*card, prop::ROLE), role);
            }
        }
        for (seat, role) in seats.into_iter().zip([ATTACKER, DEFENDER]) {
            self.world.set.insert((self.world.avatar(seat), prop::ROLE), role);
        }
        self.first = seats[0];
        self.happens(event::BATTLE_OPENS, attacker, defender, None)?;
        let first = |side: &[i32], before| side.first().copied().unwrap_or(before);
        let sides = self.sides();
        let (attacker, defender) = (first(&sides[0], attacker), first(&sides[1], defender));
        for seat in 0..2 {
            let stars = self.stars(seat);
            self.world.set.insert((self.world.avatar(seat), prop::STARS), stars);
        }
        self.happens(event::BATTLE_STARTED, attacker, defender, None)?;
        let mut flips = [Vec::new(), Vec::new()];
        if self.sides().iter().all(|side| !self.alive(side).is_empty()) {
            self.happens(event::BATTLE_TRICKS, attacker, defender, None)?;
            if self.fighting() > 1 {
                flips = self.flip(seats)?;
                for seat in seats {
                    self.happens(event::BATTLE_ZAPS, attacker, defender, Some(seat))?;
                    self.first = seat;
                }
            }
        }
        let left = self.sides().map(|side| self.alive(&side));
        if left.iter().any(|side| !side.is_empty()) {
            self.settle(&left, &flips, seats, column)?;
        }
        self.happens(event::BATTLE_DONE, attacker, defender, None)?;
        self.expire(&[lasts::BATTLE]);
        for card in flips.into_iter().flatten().chain(self.tricks()) {
            self.leave(card)?;
        }
        self.world.set.retain(|(_, key), _| !matches!(*key, prop::ROLE | prop::STARS));
        self.world.grants.retain(|one| (one.prop, one.value) != (prop::KEYWORDS, WITHDRAWN));
        self.happens(event::BATTLE_OVER, attacker, defender, None)?;
        self.first = self.world.active;
        Ok(())
    }

    /// What tricks may cost: a star for each open event and each face-down card.
    fn stars(&self, seat: usize) -> i32 {
        let world = &self.world;
        let counts = |card: &i32| {
            world.owner(*card) == seat + 1
                && world.number(*card, prop::POINT) == 0
                && (world.number(*card, prop::KIND) == kind::EVENT || world.number(*card, prop::FACE_DOWN) == 1)
        };
        let all = world.in_play().into_iter().filter(counts);
        all.map(|card| world.number(card, prop::STAR_VALUE)).fold(0, i32::saturating_add)
    }

    fn tricks(&self) -> Vec<i32> {
        let used = |card: &i32| {
            self.world.number(*card, prop::KIND) == kind::TRICK
                && self.world.number(self.world.number(*card, prop::ON), prop::KIND) == kind::CREATURE
        };
        self.world.in_play().into_iter().filter(used).collect()
    }

    /// Each side's top card is turned up and "played".
    fn flip(&mut self, seats: [usize; 2]) -> Done<[Vec<i32>; 2]> {
        let flips = seats.map(|seat| {
            let place = self.world.table.places(seat).flip_card;
            self.turn_up(seat, place, prop::FLIP).into_iter().collect::<Vec<_>>()
        });
        for (seat, cards) in seats.into_iter().zip(&flips) {
            let turned = wire::turned_up(player(seat), self.game, cards, self.place(FLIPPING));
            self.say_all(turned);
        }
        self.go_on(FLIPPING);
        for card in flips.iter().flatten() {
            let place = self.world.number(*card, prop::ON);
            for id in [event::PLAYING, event::PAID, event::MOVED, event::FACE_DOWN_PLAYED] {
                self.happens(id, *card, place, None)?;
            }
        }
        Ok(flips)
    }

    /// The signs on a seat's flipped cards count towards its avatar until the battle ends.
    fn strength(&mut self, seat: usize, key: i32, flips: &[i32]) -> i32 {
        let signs = flips.iter().flat_map(|card| prop::SYMBOLS.map(|key| self.world.number(*card, key)));
        let amount = Node::number(signs.fold(0, i32::saturating_add));
        let card = self.world.avatar(seat);
        self.world.modifiers.push(Modifier { card, prop: key, amount, source: card, duration: lasts::BATTLE });
        self.world.number(card, key)
    }

    fn settle(&mut self, left: &[Vec<i32>; 2], flips: &[Vec<i32>; 2], seats: [usize; 2], column: i32) -> Done {
        let [attackers, defenders] = left;
        let attack = self.strength(seats[0], prop::ATTACK, &flips[0]);
        let defence = self.strength(seats[1], prop::DEFENCE, &flips[1]);
        let by = |side: &[i32]| side.first().copied().unwrap_or(0);
        let outcome = match (attackers.is_empty(), defenders.is_empty()) {
            (false, true) => Ordering::Greater,
            (true, _) => Ordering::Less,
            _ => attack.cmp(&defence),
        };
        let (id, lost) = match outcome {
            Ordering::Greater => (event::ATTACKER_WON, vec![defenders]),
            Ordering::Less => (event::DEFENDER_WON, vec![attackers]),
            Ordering::Equal => (event::TIE, vec![attackers, defenders]),
        };
        self.happens(id, by(attackers), by(defenders), None)?;
        let scores = defenders.iter().any(|card| self.world.number(*card, prop::SCORES_IN_DEFENCE) == 1);
        for card in lost.into_iter().flatten() {
            self.destroy(*card)?;
        }
        match outcome {
            Ordering::Greater => {
                let count = self.world.number(by(attackers), prop::WON_POINTS);
                self.score_for(by(attackers), column, count)
            }
            Ordering::Less if scores => self.score_for(by(defenders), column, 1),
            _ => Ok(()),
        }
    }
}
