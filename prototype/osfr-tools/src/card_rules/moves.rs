//! Cards on their way: drawn, turned up as points or flips, moved, and gone to the discards.
use super::{
    run::{DRAWING, Done, Run, SCORING, Stop, event, key, lasts, player, slot},
    world::{
        CANNOT_BE_DESTROYED, Env, PLAYER_CANNOT_SCORE, READY, SAVED, SAVED_FROM_CHASE, SCORES_ITSELF,
        pile, prop, setting,
    },
};
use crate::card_match::wire::{self, Place};
use std::sync::Arc;

/// "First to score 12" (`104ef7a0`).
const POINTS_TO_WIN: usize = 12;
/// Where a card can be moved to, beside the targets.
pub const OWN_DECK: i32 = 6;
pub const OWN_HAND: i32 = 11;
/// The hand of the player `SetEnv` chose.
pub const CHOSEN_HAND: i32 = 30;

impl Run {
    /// Takes from the draw pile. What comes back to it from the discards is hidden again.
    fn take(&mut self, seat: usize, to: i32) -> Option<i32> {
        let card = self.world.table.take(seat, to, &mut self.dice);
        for back in self.world.table.inside(self.world.table.places(seat).deck) {
            self.open.remove(&back);
        }
        card
    }

    pub(super) fn draw(&mut self, seat: usize, count: usize) -> Done {
        for card in self.deal(seat, count, self.place(DRAWING)) {
            self.happens(event::DRAWN, card, card, None)?;
        }
        Ok(())
    }

    /// Tells the drawer the cards, the other window only that there are some, and both
    /// their numbers.
    pub fn deal(&mut self, seat: usize, count: usize, place: Place) -> Vec<i32> {
        let hand = self.world.table.places(seat).hand;
        let cards: Vec<i32> = (0..count).map_while(|_| self.take(seat, hand)).collect();
        for card in &cards {
            self.introduce(seat, *card);
            self.name_to(1 - seat, *card);
        }
        self.keep_stand_ins();
        self.say_all(wire::drawn(player(seat), self.game, count as i32, &cards, place));
        cards
    }

    /// The top card for all to see: a point (`104ef7a0`) or a battle's flip.
    pub(super) fn turn_up(&mut self, seat: usize, to: i32, mark: i32) -> Option<i32> {
        let card = self.take(seat, to)?;
        self.world.set.insert((card, mark), 1);
        self.open.insert(card);
        self.introduce(0, card);
        self.introduce(1, card);
        Some(card)
    }

    /// Both windows may go on from the cards turned up.
    pub(super) fn go_on(&mut self, state: i32) {
        self.keep_stand_ins();
        self.say_all(wire::go_on(self.game, self.world.turn as i32, self.place(state)));
    }

    /// `source`'s owner scores (`104ef7a0`).
    pub(super) fn score_for(&mut self, source: i32, column: i32, count: i32) -> Done {
        let Some(seat) = self.world.owner(source).checked_sub(1) else {
            return Ok(());
        };
        if self.world.has_keyword(self.world.avatar(seat), PLAYER_CANNOT_SCORE) {
            return Ok(());
        }
        let cards = if self.world.has_keyword(source, SCORES_ITSELF) {
            self.world.table.put(source, column);
            self.world.set.insert((source, prop::POINT), 1);
            vec![source]
        } else {
            let cards: Vec<i32> =
                (0..count).map_while(|_| self.turn_up(seat, column, prop::POINT)).collect();
            let turned = wire::turned_up(player(seat), self.game, &cards, self.place(SCORING));
            self.say_all(turned);
            cards
        };
        self.go_on(SCORING);
        for card in &cards {
            self.world.set.insert((*card, prop::STATE), READY);
            self.happens(event::MOVED, *card, column, None)?;
        }
        if self.world.points(seat) >= POINTS_TO_WIN {
            return Err(Stop::Won(seat));
        }
        match cards.first() {
            Some(card) => self.happens(event::SCORED, *card, column, None),
            None => Ok(()),
        }
    }

    pub(super) fn hunt(&mut self, card: i32) -> Done {
        let column = self.world.number(card, prop::ON);
        self.happens(event::HUNTING, card, column, None)?;
        self.score_for(card, column, self.world.number(card, prop::HUNT_POINTS))?;
        self.happens(event::HUNTED, card, column, None)
    }

    /// The card is spared once, or always (`1007d500`, `1043b020`).
    fn spared(&mut self, card: i32) -> bool {
        let saved = self.world.has_keyword(card, SAVED);
        let safe = self.world.has_keyword(card, CANNOT_BE_DESTROYED);
        if saved || safe {
            self.world.take_keyword(card, SAVED);
            self.world.set.remove(&(card, prop::DEAD));
        }
        saved || safe
    }

    /// `1043aec0`: marked first, so that nothing destroys it twice; its abilities still answer.
    pub(super) fn destroy(&mut self, card: i32) -> Done {
        if self.world.number(card, prop::DEAD) != 0 || !self.world.in_play().contains(&card) {
            return Ok(());
        }
        self.world.set.insert((card, prop::DEAD), 1);
        self.happens(event::DESTROYING, card, card, None)?;
        if self.spared(card) {
            return Ok(());
        }
        self.happens(event::DESTROYED, card, card, None)?;
        self.discard(card)
    }

    /// `1043a4e0`: the creature a new one takes the column from.
    pub(super) fn chase(&mut self, card: i32) -> Done {
        self.happens(event::CHASING, card, card, None)?;
        if self.world.has_keyword(card, SAVED_FROM_CHASE) {
            self.world.take_keyword(card, SAVED_FROM_CHASE);
            return Ok(());
        }
        self.world.set.insert((card, prop::DEAD), 1);
        self.happens(event::DISCARDING, card, card, None)?;
        self.leave(card)?;
        self.happens(event::CHASED, card, card, None)
    }

    pub(super) fn discard(&mut self, card: i32) -> Done {
        self.happens(event::DISCARDING, card, card, None)?;
        if self.spared(card) {
            return Ok(());
        }
        self.leave(card)
    }

    /// To the discards, with everything on the card; what it brought about ends with it.
    pub(super) fn leave(&mut self, card: i32) -> Done {
        let owner = self.world.owner(card);
        if owner == 0 {
            return Ok(());
        }
        for on_it in self.world.table.inside(card) {
            self.leave(on_it)?;
        }
        self.show(card);
        self.world.table.put(card, self.world.table.places(owner - 1).discard);
        self.as_new(card);
        self.happens(event::DISCARDED, card, card, None)
    }

    /// Out of play a card is as it is printed, and what it brought about ends.
    fn as_new(&mut self, card: i32) {
        self.world.set.retain(|(of, _), _| *of != card);
        let stays = |of: i32, source: i32, duration: i32| {
            of != card && (source != card || lasts::PAST_THEIR_SOURCE.contains(&duration))
        };
        self.world.modifiers.retain(|one| stays(one.card, one.source, one.duration));
        self.world.grants.retain(|one| stays(one.card, one.source, one.duration));
        self.world.taken.retain(|one| stays(one.card, one.source, one.duration));
    }

    /// `10184aa0`: a card goes to a column, a hand or on top of a deck.
    pub(super) fn move_card(&mut self, from: i32, to: i32, env: &Env) -> Done<bool> {
        let target = |number| slot(number).map_or(0, |at| env.targets[at]);
        let card = if from == pile::THIS { env.this } else { target(from) };
        let Some(seat) = self.world.owner(env.this).checked_sub(1) else {
            return Ok(false);
        };
        let hand = |seat: usize| self.world.table.places(seat).hand;
        let (place, stays) = match to {
            OWN_DECK => (self.world.table.places(seat).deck, false),
            OWN_HAND => (hand(seat), false),
            CHOSEN_HAND => (hand(env.selected.max(1) - 1), false),
            to => (target(to), true),
        };
        if card == 0 || place == 0 {
            return Ok(false);
        }
        if !stays {
            for on_it in self.world.table.inside(card) {
                self.discard(on_it)?;
            }
            self.as_new(card);
        }
        self.world.table.put(card, place);
        if to != OWN_DECK {
            self.happens(event::MOVED, card, place, None)?;
        }
        Ok(true)
    }

    /// `103f8a30`: the first target is played onto the second, at no cost.
    pub(super) fn play_free(&mut self, env: &Env) -> Done<bool> {
        let [card, on, ..] = env.targets;
        let Some(action) = self.world.actions(card, prop::PLAYS).first().copied() else {
            return Ok(false);
        };
        let scripts = Arc::clone(&self.world.scripts);
        let Some(script) = scripts.actions.get(&action) else {
            return Ok(false);
        };
        let mut env = Env {
            this: card,
            chosen: on,
            duration: setting(script, key::DURATION),
            changing: setting(script, key::CHANGING) == 2,
            ..Env::default()
        };
        self.world.ask(setting(script, key::CONDITION), &mut env);
        env.targets[0] = on;
        self.show(card);
        self.play_for(card, action, env, prop::COINS, 0)?;
        Ok(true)
    }
}
