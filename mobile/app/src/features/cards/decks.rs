//! What cards do with the cards of the decks, hands and piles, for [`super::effects`]; [`super::deck_words`]
//! reads the texts.
use super::{
    rules::{Ask, COLUMNS, Duel, Id, Job, pile},
    laws::Law,
    words::{Do, Free, Out, Space, THAT, Who},
};
use fr_assets::tcg::Kind;

impl Duel {
    /// How many cards are flipped for a creature in a battle.
    pub fn flips(&self, id: Id) -> i32 {
        let extra = self.battle.as_ref().map_or(0, |battle| battle.extra[self.things[id].owner]);
        let always = self.always().filter(|(source, does)| matches!(does, Do::FlipFor(who) if self.meant(who, *source, id)));
        1 + (extra + always.count() as i32).clamp(0, 10)
    }

    /// Shuffles the decks, so that whoever tries moves on a copy learns nothing from them; but not the cards
    /// that are just looked at.
    pub fn blind(&mut self) {
        let known = self.ask.as_ref().map_or([0; 2], Ask::known);
        for side in [0, 1] {
            let deck = &mut self.sides[side].deck;
            let seen = deck.split_off(deck.len().saturating_sub(known[side]));
            self.shuffle(side);
            self.sides[side].deck.extend(seen);
        }
    }

    /// The columns a creature may be played into for free.
    fn doors(&self, id: Id, space: Space) -> Vec<usize> {
        let field = &self.sides[self.things[id].owner].field;
        let fits = |at: &usize| {
            let empty = field[*at].is_none();
            let right = match space {
                Space::Any => true,
                Space::Empty => empty,
                Space::Other => empty && self.stood != Some(*at),
                Space::Same => empty && self.place == Some(*at),
            };
            right && !self.twin(id, *at)
        };
        (0..COLUMNS).filter(fits).collect()
    }

    /// The creatures that can be.
    pub(super) fn players(&self, free: &Free, side: usize) -> Vec<Id> {
        let from = match free.out {
            Out::Hand => &self.sides[side].hand,
            Out::Discard => &self.sides[side].discard,
            Out::Turned => &self.turned,
        };
        let fits = |id: &Id| {
            free.cards.holds(&self.known(*id).card)
                && (free.out == Out::Hand || self.sides[side].discard.contains(id))
                && (free.space == Space::Same && self.place.is_none() || !self.doors(*id, free.space).is_empty())
        };
        from.iter().copied().filter(fits).collect()
    }

    /// Those of the first kind that have somebody of the second to change places with.
    pub(super) fn swappers(&self, one: &Who, other: &Who, source: Id) -> Vec<Id> {
        let others = self.all_meant(other, source);
        let mut from = self.all_meant(one, source);
        from.retain(|id| {
            self.column(*id).is_some() && others.iter().any(|other| other != id && self.things[*other].owner == self.things[*id].owner)
        });
        from
    }

    /// The score piles with a card in them: of both sides, or only of this one.
    pub(super) fn filled(&self, side: usize, own: bool) -> Vec<Id> {
        let of = |side: usize| (0..COLUMNS).filter(move |at| !self.sides[side].piles[*at].is_empty()).map(move |at| pile(side, at));
        of(side).chain(of(1 - side).filter(|_| !own)).collect()
    }

    /// Whether this was one of those here, and is done.
    pub(super) fn decks(&mut self, job: &Job) -> bool {
        let side = job.side;
        match &job.does {
            Do::TurnUp(count) => {
                // All are taken before any is discarded: none of them comes twice.
                let cards: Vec<Id> = (0..*count).map_while(|_| self.top(side)).collect();
                for id in &cards {
                    self.say(side, "flip", "flips", self.known(*id).card.title.clone());
                }
                self.sides[side].discard.extend(&cards);
                self.turned = cards;
            }
            Do::TakeTurned(cards) => {
                for id in self.turned.clone() {
                    let mine = &mut self.sides[side];
                    if cards.holds(&self.things[id].known.card)
                        && let Some(at) = mine.discard.iter().position(|one| *one == id)
                    {
                        mine.hand.push(mine.discard.remove(at));
                    }
                }
            }
            Do::IfTurned(cards, does) => {
                let one = self.turned.iter().copied().find(|id| cards.holds(&self.known(*id).card));
                if one.is_some() {
                    self.first(does, &Job { about: one, ..job.clone() });
                }
            }
            Do::IfSpace(does, other) => {
                self.first(if self.sides[side].field.contains(&None) { does } else { other }, job);
            }
            Do::Swap(one, other) => match job.done.first() {
                None => self.pick(self.swappers(one, other, job.source), "Who changes places?", false, job),
                Some(first) => {
                    let mut others = self.all_meant(other, job.source);
                    others.retain(|id| id != first && self.things[*id].owner == self.things[*first].owner);
                    self.pick(others, format!("With whom does {} change places?", self.known(*first).card.title), false, job);
                }
            },
            Do::PlayFree(free) => {
                let from = self.players(free, side);
                let what = "Which creature do you play for free?";
                if free.may && !from.is_empty() {
                    self.ask = Some(Ask { side, from, what: what.into(), optional: true, job: job.clone() });
                } else {
                    self.pick(from, what, false, job);
                }
            }
            Do::Enter(id, free) => self.pick(self.doors(*id, free.space), "Where do you play it?", false, job),
            Do::Repile(own) => self.pick(self.filled(side, *own), "From which pile do you move a scored card?", false, job),
            Do::PileFrom(from) => {
                let others = (0..COLUMNS).map(|at| pile(from / COLUMNS, at)).filter(|at| at != from).collect();
                self.pick(others, "To which pile does it go?", false, job);
            }
            Do::RepileThat => {
                let Some(from) = self.about.and_then(|id| self.piled(side, id)) else { return true };
                let others = (0..COLUMNS).filter(|at| *at != from).map(|at| pile(side, at)).collect();
                let what = "To which other pile does the scored card go?";
                self.ask = Some(Ask { side, from: others, what: what.into(), optional: true, job: job.clone() });
            }
            Do::Weigh | Do::Seen(_) => {
                let of = if let Do::Seen(of) = job.does { of } else { side };
                let from: Vec<Id> = self.sides[of].deck.last().copied().into_iter().collect();
                if !from.is_empty() {
                    let what = if of == side { "The top card of your deck" } else { "The top card of your opponent's deck" };
                    self.ask = Some(Ask { side, from, what: what.into(), optional: job.does == Do::Weigh, job: job.clone() });
                }
            }
            Do::Arrange(count) => {
                let deck = &mut self.sides[side].deck;
                let top = deck.len().saturating_sub(*count as usize);
                let from: Vec<Id> = deck[top..].iter().rev().copied().filter(|id| !job.done.contains(id)).collect();
                if from.len() > 1 {
                    let what = if job.done.is_empty() { "Which card is on top?" } else { "Which card comes next?" };
                    self.ask = Some(Ask { side, from, what: what.into(), optional: false, job: job.clone() });
                } else {
                    deck.truncate(top);
                    deck.extend(job.done.iter().chain(&from).rev());
                }
            }
            Do::Peek => {
                let from = [side, 1 - side].into_iter().filter(|side| !self.sides[*side].deck.is_empty()).collect();
                self.pick(from, "Which deck do you look at?", false, job);
            }
            Do::OnDeck(cards, count, fewer) if *count > 0 => {
                let from: Vec<Id> = self.sides[side].hand.iter().copied().filter(|id| cards.holds(&self.known(*id).card)).collect();
                if !from.is_empty() {
                    let what = "Which card goes on top of your deck?";
                    self.ask = Some(Ask { side, from, what: what.into(), optional: *fewer, job: job.clone() });
                }
            }
            Do::OnDeck(..) => {}
            Do::ThatOnDeck => {
                if let Some(id) = self.about {
                    self.put_on_deck(side, id);
                }
            }
            Do::Meddle => {
                let from = self.sides[1 - side].hand.clone();
                if !from.is_empty() {
                    let what = "Your opponent's hand: which card goes on top of the deck?";
                    self.ask = Some(Ask { side, from, what: what.into(), optional: false, job: job.clone() });
                }
            }
            Do::Tuck => {
                if let Some(at) = self.sides[side].discard.iter().position(|id| Some(*id) == self.about)
                    && self.column(job.source).is_some()
                {
                    let id = self.sides[side].discard.remove(at);
                    self.things[job.source].under.push(id);
                }
            }
            Do::Bury(cards) => {
                let from: Vec<Id> = self.sides[side].hand.iter().copied().filter(|id| cards.holds(&self.known(*id).card)).collect();
                if !from.is_empty() && self.column(self.about.unwrap_or(job.source)).is_some() {
                    let what = "Which card goes beneath it?";
                    self.ask = Some(Ask { side, from, what: what.into(), optional: false, job: job.clone() });
                }
            }
            Do::ReadyOne(from) => self.pick(from.clone(), "Only one gets ready: who?", false, job),
            Do::Law(Law::Even(who)) if self.battle.is_some() => {
                let safe = self.all_meant(who, job.source);
                if let Some(battle) = &mut self.battle {
                    battle.even.extend(safe);
                }
            }
            Do::BreakClosed => {
                let closed: Vec<Id> = self.sides[side].inventory.iter().copied().filter(|id| !self.things[*id].open).collect();
                if !closed.is_empty() {
                    let id = closed[self.random(closed.len())];
                    self.destroy(id);
                }
            }
            Do::PlayResource => {
                let from = self.sides[side].hand.iter().copied().filter(|id| self.known(*id).card.kind == Kind::Resource).collect();
                self.pick(from, "Which resource do you play?", false, job);
            }
            does => {
                let Some(battle) = &mut self.battle else { return false };
                match does {
                    Do::IfGems(least, does) => battle.many.push((job.source, *least, does.clone())),
                    Do::AllRed => battle.red[side] = true,
                    Do::ScoreHere(count) => {
                        let column = battle.column;
                        self.score(side, column, *count);
                    }
                    _ => return false,
                }
            }
        }
        true
    }

    fn put_on_deck(&mut self, side: usize, id: Id) {
        let mine = &mut self.sides[side];
        if let Some(at) = mine.hand.iter().position(|one| *one == id) {
            mine.deck.push(mine.hand.remove(at));
        }
    }

    /// In which score pile of its side a card lies.
    fn piled(&self, side: usize, id: Id) -> Option<usize> {
        self.sides[side].piles.iter().position(|pile| pile.contains(&id))
    }

    /// The same for what was chosen for it.
    pub(super) fn decks_to(&mut self, job: &Job, id: Id) {
        match &job.does {
            Do::PlayFree(free) => {
                let mut next = vec![Do::Enter(id, *free)];
                if free.most > 1 {
                    next.push(Do::PlayFree(Free { most: free.most - 1, ..*free }));
                }
                self.first(&next, job);
            }
            Do::Enter(who, free) => {
                self.enter(*who, id, free.doomed);
            }
            Do::Weigh => {
                if let Some(card) = self.top(job.side) {
                    self.sides[job.side].discard.push(card);
                }
            }
            Do::Arrange(_) => {
                let mut next = job.clone();
                next.done.push(id);
                self.jobs.push_front(next);
            }
            Do::Peek => self.first(&[Do::Seen(id)], job),
            Do::OnDeck(cards, count, fewer) => {
                self.put_on_deck(job.side, id);
                self.first(&[Do::OnDeck(*cards, count - 1, *fewer)], job);
            }
            Do::Meddle => self.put_on_deck(1 - job.side, id),
            Do::Swap(..) => match job.done.first() {
                None => {
                    let mut next = job.clone();
                    next.done.push(id);
                    self.jobs.push_front(next);
                }
                Some(first) => {
                    if let (Some(a), Some(b)) = (self.column(*first), self.column(id)) {
                        self.sides[self.things[id].owner].field.swap(a, b);
                    }
                }
            },
            Do::Bury(_) => {
                self.sides[job.side].hand.retain(|one| *one != id);
                self.things[self.about.unwrap_or(job.source)].under.push(id);
            }
            Do::ReadyOne(_) => self.do_to(&Job { does: Do::Ready(THAT), ..job.clone() }, id),
            Do::ScoreIt(_) => self.score_it(id),
            Do::Repile(_) => self.first(&[Do::PileFrom(id)], job),
            // The cards of a pile lie face down: one is as good as another.
            Do::PileFrom(from) => {
                let piles = &mut self.sides[from / COLUMNS].piles;
                if let Some(card) = piles[from % COLUMNS].pop() {
                    piles[id % COLUMNS].push(card);
                }
            }
            Do::RepileThat => {
                if let Some((card, from)) = self.about.and_then(|card| Some((card, self.piled(job.side, card)?))) {
                    let piles = &mut self.sides[job.side].piles;
                    piles[from].retain(|one| *one != card);
                    piles[id % COLUMNS].push(card);
                }
            }
            // (R) It takes the place of the broken one, whose coin may be spent already: no coin for it.
            Do::PlayResource => self.lay(job.side, id),
            _ => {}
        }
    }
}
