//! The rarer things a card can do, for [`super::rules`]; [`super::phrases`] reads them. Every question
//! asked here has an answer to choose from, or it is not asked: no duel waits for one that nobody can give.
use super::{
    data::counted,
    rules::{Ask, Battle, Duel, Fight, Id, Job, pile, question},
    words::{Better, Cost, Do, Per, Pick, Sort, State, Trait, Who, Whose},
};
use fr_assets::tcg::Kind;
use std::borrow::Cow;

impl Battle {
    pub(super) fn fight(&self) -> Fight {
        Fight { column: self.column, attacker: self.attacker, defender: self.defender, margin: 0 }
    }
}

impl Duel {
    /// The battle that goes on, or the one that is just over.
    pub(super) fn fight(&self) -> Option<Fight> {
        self.battle.as_ref().map(Battle::fight).or(self.last)
    }

    /// Who stands opposite a card, or opposite of where it stood when this was set off.
    pub(super) fn my_foe(&self, source: Id) -> Option<Id> {
        let column = self.column(source).or(self.stood)?;
        self.sides[1 - self.things[source].owner].field[column]
    }

    /// Whether "my others" leaves this one out: the card, or the fighter that a card beside the field is for.
    pub(super) fn itself(&self, source: Id, id: Id) -> bool {
        id == source || (self.column(source).is_none() && self.fighter(self.things[source].owner) == Some(id))
    }

    /// The rarer conditions of [`Who`].
    pub(super) fn narrows(&self, who: &Who, source: Id, id: Id) -> bool {
        let beside = || {
            let about = self.about.and_then(|id| self.column(id));
            let base = self.column(source).or(about).or(self.stood).or(self.fight().map(|fight| fight.column));
            matches!((base, self.column(id)), (Some(a), Some(b)) if a.abs_diff(b) == 1)
        };
        (!who.next_to || beside())
            && !(who.awake && self.is(id, State::Stunned))
            && !(who.besides && self.about == Some(id))
            && (!who.alone || self.foe(id).is_none())
            && who.battling.is_none_or(|yes| yes == self.fight().is_some_and(|fight| [fight.attacker, fight.defender].contains(&id)))
            && who.cost.is_none_or(|(from, to)| (from..=to).contains(&self.known(id).card.cost))
            && who.most_attack.is_none_or(|most| self.power(id).0 <= most)
            && who.frail.is_none_or(|most| {
                let (attack, defense) = self.power(id);
                attack <= most || defense <= most
            })
            && (!who.outdone || self.foe(id).is_some_and(|foe| self.power(id).1 < self.power(foe).0))
    }

    /// Whether there is one of these.
    pub(super) fn there(&self, who: &Who, source: Id) -> bool {
        if who.pick == Pick::Me { self.meant(who, source, source) } else { !self.all_meant(who, source).is_empty() }
    }

    /// Those of them this can be done to.
    pub(super) fn fitting(&self, does: &Do, who: &Who, source: Id) -> Vec<Id> {
        let mut meant = self.all_meant(who, source);
        let here = |id: Id| self.column(id).is_some() || self.sides[self.things[id].owner].inventory.contains(&id);
        meant.retain(|id| match does {
            // Out of play a card can do no more for itself than to come back.
            Do::Return(_) => true,
            _ if !here(*id) => false,
            // (R) Its own card may have been zapped as the price.
            Do::Hunt(_) => (who.pick == Pick::Me || self.is(*id, State::Ready)) && self.hunts_past(*id),
            Do::Attack(_) => self.target(*id).is_some() && self.battle.is_none(),
            Do::FoeOf(_) => self.can_be_attacked(*id),
            Do::Move(_) => !self.free(*id).is_empty(),
            Do::Ready(_) => self.is(*id, State::Zapped),
            _ => true,
        });
        meant
    }

    /// By its foe, on the word of a card. The game starts such a battle whether the foe is zapped or not, and does
    /// not zap it. Not even that it is stunned keeps it from attacking then.
    pub(super) fn can_be_attacked(&self, id: Id) -> bool {
        self.battle.is_none()
            && !self.is(id, State::Stunned)
            && self.foe(id).is_some_and(|foe| self.target(foe).is_some())
    }

    /// A number of a card, for a bonus of `to`.
    pub(super) fn its(&self, whose: Whose, what: Trait, to: Id, source: Id) -> i32 {
        let Some(id) = (match whose {
            Whose::Mine => Some(source),
            Whose::Thats => self.about,
            Whose::Own => Some(to),
        }) else {
            return 0;
        };
        let card = &self.known(id).card;
        match what {
            Trait::Attack => self.power(id).0,
            Trait::Defense => self.power(id).1,
            Trait::Gems => card.gems.iter().sum(),
            Trait::Cost => card.cost,
        }
    }

    /// What a defender has against this attacker.
    pub fn resists(&self, attacker: Id, defender: Id) -> i32 {
        let (attack, defense) = self.power(defender);
        if self.known(attacker).trickster { attack } else { defense }
    }

    /// A card the other side has scored in this column is destroyed.
    pub(super) fn rob(&mut self, side: usize, column: usize) {
        if let Some(card) = self.sides[1 - side].piles[column].pop() {
            self.sides[1 - side].discard.push(card);
            self.say(side, "destroy", "destroys", "a scored card".into());
        }
    }

    pub(super) fn better(&self, better: Better, id: Id) -> bool {
        let owner = self.things[id].owner;
        match better {
            Better::Is(sort) => sort.is(&self.known(id).card),
            Better::HeroInPlay => self.creatures(owner).any(|id| Sort::Hero.is(&self.known(id).card)),
            Better::Pile(least) => self.column(id).is_some_and(|column| self.sides[owner].piles[column].len() >= least as usize),
        }
    }

    /// Attack and defense from the tricks since, and from cards that lend some while they are zapped.
    pub(super) fn beyond(&self, id: Id) -> (i32, i32) {
        let owner = self.things[id].owner;
        let mut sum = (0, 0);
        if let Some(battle) = &self.battle {
            for (_, (attack, defense), from) in battle.growing.iter().filter(|one| one.0 == id) {
                let times = battle.tricks[owner] - from;
                sum = (sum.0 + attack * times, sum.1 + defense * times);
            }
        }
        for source in self.in_play().into_iter().filter(|source| self.things[*source].zapped) {
            for (to, defense) in &self.things[source].lent {
                if to.map_or(source != id && self.things[source].owner == owner, |to| to == id) {
                    sum.1 += defense;
                }
            }
        }
        sum
    }

    /// How many coins and stars each card of an inventory is worth.
    pub(super) fn worth(&self, side: usize) -> i32 {
        1 + self.always().filter(|(source, does)| matches!(does, Do::Rich) && self.things[*source].owner == side).count() as i32
    }

    /// Before everything else that is planned, on behalf of the same card.
    pub(super) fn first(&mut self, does: &[Do], job: &Job) {
        for does in does.iter().rev() {
            self.jobs.push_front(Job { does: does.clone(), done: Vec::new(), ..job.clone() });
        }
    }

    pub(super) fn rare(&mut self, job: &Job) {
        let (source, side) = (job.source, job.side);
        let ask = |from: Vec<Id>, what: Cow<'static, str>, optional: bool| {
            (!from.is_empty()).then(|| Ask { side, from, what, optional, job: job.clone() })
        };
        match &job.does {
            Do::Several { most, fewer, does } if *most > 0 => {
                let (Do::Stun(who) | Do::Zap(who) | Do::Ready(who) | Do::Hunt(who) | Do::ScoreIt(who) | Do::Strike(who)) = &**does else { return };
                let mut from = self.fitting(does, who, source);
                from.retain(|id| !job.done.contains(id));
                if *fewer || from.len() > *most as usize {
                    self.ask = ask(from, question(does).into(), *fewer);
                } else {
                    let each = Job { does: (**does).clone(), ..job.clone() };
                    from.into_iter().for_each(|id| self.do_to(&each, id));
                }
            }
            Do::Each(per, does) => {
                let times = self.per(*per, source, source);
                let all = match &**does {
                    Do::Draw(count) => Do::Draw(count * times),
                    Do::Coins(count) => Do::Coins(count * times),
                    Do::Score(count) => Do::Score(count * times),
                    Do::Stars(count) => Do::Stars(count * times),
                    Do::Several { most, fewer, does } => Do::Several { most: most * times, fewer: *fewer, does: does.clone() },
                    _ => return,
                };
                if times > 0 {
                    self.first(&[all], job);
                }
            }
            Do::If(who, then, other) => {
                let does = if self.there(who, source) { then } else { other };
                self.first(does, job);
            }
            Do::May(price, then) => {
                let Some(from) = self.payable(price, source, side) else { return };
                // Nor is it asked for what would change nothing.
                if !then.is_empty() && !then.iter().any(|does| self.matters(does, source, side)) {
                    return;
                }
                let what = if price.is_empty() { self.offers(then, job).into() } else { asks(price) };
                self.ask = ask(from, what, true);
            }
            Do::Exchange { most, .. } => {
                let from = if *most > 0 { self.sides[side].hand.clone() } else { Vec::new() };
                self.ask = ask(from, "Discard a card for this?".into(), true);
                if self.ask.is_none() {
                    self.declined(job);
                }
            }
            // For all allies, those that come later too.
            Do::Lend(_, defense) => self.things[source].lent.push((None, *defense)),
            Do::RobHere => self.rob(side, self.where_to_score(source, side)),
            Do::IfMany(per, least, does) => {
                if self.per(*per, source, source) >= *least {
                    self.first(does, job);
                }
            }
            Do::Price(costs, _) => {
                let Some(cost) = costs.first() else { return };
                let from = self.choices(cost, source, side).unwrap_or_default();
                let given = matches!(cost, Cost::Give(..));
                self.pick(from, to_pay(cost), given, job);
            }
            Do::Choose(who, does) => {
                let mut from = self.all_meant(who, source);
                // Nobody is chosen for a strength that he does not have.
                let adds = |what| does.iter().any(|does| matches!(does, Do::Buff { per: Per::Its(Whose::Thats, one), .. } if *one == what));
                let (attack, defense) = (adds(Trait::Attack), adds(Trait::Defense));
                from.retain(|id| attack == defense || (if attack { self.power(*id).0 } else { self.power(*id).1 }) > 0);
                self.pick(from, question(&job.does), false, job);
            }
            Do::ChooseResource(_) => {
                let open = self.sides[side].inventory.iter().copied().filter(|id| self.things[*id].open).collect();
                self.pick(open, question(&job.does), false, job);
            }
            Do::TurnThat => {
                if let Some(id) = self.about {
                    self.things[id].open = false;
                }
            }
            Do::Reverse(who) => {
                for id in self.all_meant(who, source) {
                    let (attack, defense) = self.power(id);
                    let bonus = &mut self.things[id].battle;
                    *bonus = (bonus.0 + defense - attack, bonus.1 + attack - defense);
                }
            }
            Do::Reveal(sort) => {
                let closed: Vec<Id> =
                    self.sides[side].inventory.iter().copied().filter(|id| !self.things[*id].open && *id != source).collect();
                if !closed.is_empty() {
                    let id = closed[self.random(closed.len())];
                    self.say(side, "reveal", "reveals", self.known(id).card.title.clone());
                    self.things[id].open = self.known(id).card.kind == Kind::Resource && sort.is(&self.known(id).card);
                }
            }
            Do::EndBattle => {
                self.clear_flips();
                if let Some(battle) = self.battle.take() {
                    self.log.push("The battle ends.".into());
                    self.last = Some(battle.fight());
                    self.part(&battle);
                }
            }
            Do::Befall(fate) => self.before(*fate, job),
            _ if self.decks(job) => {}
            does => {
                let Some(battle) = &mut self.battle else { return };
                match does {
                    Do::Stars(count) => battle.stars[side] += count,
                    Do::IfWinsBy(least, does) => battle.wins.push((source, *least, does.clone())),
                    Do::Winner(does) => battle.prizes.push((source, does.clone())),
                    Do::After(does) => battle.then.push((source, does.clone())),
                    _ => {}
                }
            }
        }
    }

    /// One of these has to be chosen. A single one is, unless it is to be `shown` that it is given away.
    pub(super) fn pick(&mut self, from: Vec<Id>, what: impl Into<Cow<'static, str>>, shown: bool, job: &Job) {
        match from[..] {
            [] => {}
            [only] if !shown => self.do_to(job, only),
            _ => self.ask = Some(Ask { side: job.side, from, what: what.into(), optional: false, job: job.clone() }),
        }
    }

    /// For a price with something to choose: from which. `None`: there is nothing to choose.
    pub(super) fn choices(&self, cost: &Cost, source: Id, side: usize) -> Option<Vec<Id>> {
        match cost {
            Cost::Discard(_) => Some(self.sides[side].hand.clone()),
            Cost::Zap(who) => {
                let mut from = self.all_meant(who, source);
                from.retain(|id| self.is(*id, State::Ready));
                Some(from)
            }
            Cost::Destroy(who) => {
                let mut from = self.all_meant(who, source);
                from.retain(|id| !self.shielded(*id));
                Some(from)
            }
            Cost::Give(cards, _) | Cost::Reveal(cards) => {
                Some(self.sides[side].hand.iter().copied().filter(|id| cards.holds(&self.known(*id).card)).collect())
            }
            // It is named to be attacked.
            Cost::Name(who) => {
                let mut from = self.all_meant(who, source);
                from.retain(|id| self.can_be_attacked(*id));
                Some(from)
            }
            Cost::Unscore => {
                let filled = self.column(source).map(|at| pile(side, at)).filter(|at| self.filled(side, true).contains(at));
                Some(filled.map(|_| source).into_iter().collect())
            }
            Cost::Unstack(who) => {
                let mut from = self.all_meant(who, source);
                from.retain(|id| !self.things[*id].under.is_empty());
                Some(from)
            }
            Cost::BreakResource => {
                let mut from = self.sides[side].inventory.clone();
                from.retain(|id| *id != source && self.things[*id].open);
                Some(from)
            }
            Cost::TurnResource => {
                Some(self.sides[side].inventory.iter().copied().filter(|id| self.things[*id].open).collect())
            }
            _ => None,
        }
    }

    /// What to choose from to pay all of this; the card itself for a plain yes or no. `None`: it cannot be paid.
    pub(super) fn payable(&self, price: &[Cost], source: Id, side: usize) -> Option<Vec<Id>> {
        let mut from = vec![source];
        let here = self.in_play().contains(&source);
        for cost in price {
            let can = match cost {
                Cost::ZapMe => here && self.is(source, State::Ready),
                Cost::TurnMe | Cost::DestroyMe => here,
                Cost::Coins(count) => self.sides[side].coins >= *count,
                cost => {
                    from = self.choices(cost, source, side)?;
                    !from.is_empty()
                }
            };
            if !can {
                return None;
            }
        }
        Some(from)
    }

    /// Whether this would do anything now.
    pub(super) fn matters(&self, does: &Do, source: Id, side: usize) -> bool {
        match does {
            Do::Move(who) | Do::Ready(who) | Do::Stun(who) | Do::Zap(who) | Do::Destroy(who) | Do::Return(who) | Do::Attack(who) => {
                self.fitting(does, who, source).into_iter().any(|id| match does {
                    Do::Stun(_) => !self.is(id, State::Stunned) && !self.known(id).cannot_be_stunned,
                    Do::Zap(_) => self.is(id, State::Ready),
                    Do::Destroy(_) => !self.shielded(id),
                    _ => true,
                })
            }
            Do::ScoreIt(who) => !self.fitting(does, who, source).is_empty(),
            Do::Tuck => self.column(source).is_some() && self.about.is_some_and(|id| self.sides[side].discard.contains(&id)),
            Do::Swap(one, other) => !self.swappers(one, other, source).is_empty(),
            Do::Repile(own) => !self.filled(side, *own).is_empty(),
            Do::PlayFree(free) => !self.players(free, side).is_empty(),
            Do::BreakClosed => self.sides[side].inventory.iter().any(|id| !self.things[*id].open),
            Do::PlayResource => self.sides[side].hand.iter().any(|id| self.known(*id).card.kind == Kind::Resource),
            Do::FoeAttacks => self.can_be_attacked(source),
            Do::Each(per, _) => self.per(*per, source, source) > 0,
            Do::If(who, then, other) => {
                let does = if self.there(who, source) { then } else { other };
                does.iter().any(|does| self.matters(does, source, side))
            }
            _ => true,
        }
    }

    /// The question for something that costs nothing.
    pub(super) fn offers(&self, does: &[Do], job: &Job) -> String {
        let name = |id: Id| &self.known(id).card.title;
        let one = |who: &Who| if who.pick == Pick::Me { Some(job.source) } else { self.all_meant(who, job.source).first().copied() };
        let me = name(job.source);
        let named = match does {
            [Do::Tuck] => job.about.map(|id| format!("Put {} beneath {me}?", name(id))),
            [Do::Stun(who)] => one(who).map(|id| format!("Stun {}?", name(id))),
            [Do::Move(who)] => one(who).map(|id| format!("Move {}?", name(id))),
            [Do::ScoreIt(who)] => one(who).map(|id| format!("Score {}?", name(id))),
            [Do::Return(who)] => one(who).map(|id| format!("Put {} in your hand?", name(id))),
            [Do::Repile(_)] => Some("Move a scored card?".into()),
            [Do::Swap(..)] => Some(format!("Let {me} change places?")),
            _ => None,
        };
        named.unwrap_or_else(|| format!("Use {me}?"))
    }

    /// It was offered and not taken.
    pub(super) fn declined(&mut self, job: &Job) {
        match &job.does {
            Do::Exchange { given, does, .. } => self.first(&vec![(**does).clone(); *given as usize], job),
            Do::Instead(..) => self.step_in(job, None),
            _ => {}
        }
    }

    pub(super) fn rare_to(&mut self, job: &Job, id: Id) {
        let (source, side) = (job.source, job.side);
        match &job.does {
            Do::Several { most, fewer, does } => {
                let mut rest = job.clone();
                rest.done.push(id);
                rest.does = Do::Several { most: most - 1, fewer: *fewer, does: does.clone() };
                self.jobs.push_front(rest);
                self.do_to(&Job { does: (**does).clone(), ..job.clone() }, id);
            }
            Do::Exchange { most, given, does } => {
                self.sides[side].hand.retain(|one| *one != id);
                self.sides[side].discard.push(id);
                self.first(&[Do::Exchange { most: most - 1, given: given + 1, does: does.clone() }], job);
            }
            Do::May(price, then) => {
                self.first(then, job);
                price.iter().for_each(|cost| self.pay(cost, source, side, id));
            }
            Do::Price(costs, then) => {
                let Some((cost, rest)) = costs.split_first() else { return };
                self.pay(cost, source, side, id);
                let mut rest = rest.to_vec();
                if let Cost::Give(cards, count @ 2..) = cost {
                    rest.insert(0, Cost::Give(*cards, count - 1));
                }
                let chosen = Job { about: Some(id), ..job.clone() };
                if rest.is_empty() {
                    self.first(then, &chosen);
                } else {
                    self.first(&[Do::Price(rest, then.clone())], &chosen);
                }
            }
            Do::Choose(_, then) | Do::ChooseResource(then) => self.first(then, &Job { about: Some(id), ..job.clone() }),
            Do::FoeOf(_) => {
                if let Some(foe) = self.foe(id) {
                    self.attack(foe, false);
                }
            }
            Do::Strike(_) => {
                self.things[id].zapped = true;
                if let Some(foe) = self.foe(id) {
                    self.destroy(foe);
                }
            }
            Do::Lend(_, defense) => self.things[source].lent.push((Some(id), *defense)),
            Do::Instead(..) => self.step_in(job, Some(id)),
            _ => self.decks_to(job, id),
        }
    }

    /// `id`: what was chosen for it, if anything was.
    pub(super) fn pay(&mut self, cost: &Cost, source: Id, side: usize, id: Id) {
        match cost {
            Cost::ZapMe => self.things[source].zapped = true,
            Cost::TurnMe => self.things[source].open = false,
            Cost::DestroyMe => self.give_up(source),
            Cost::Coins(count) => self.sides[side].coins -= count,
            Cost::Zap(_) => self.things[id].zapped = true,
            // Paid even if something steps in, as in the original.
            Cost::Destroy(_) => self.destroy(id),
            Cost::TurnResource => self.things[id].open = false,
            Cost::Discard(_) | Cost::Give(..) => {
                self.sides[side].hand.retain(|one| *one != id);
                self.sides[side].discard.push(id);
            }
            Cost::Name(_) => {}
            Cost::Unscore => {
                if let Some(card) = self.column(source).and_then(|column| self.sides[side].piles[column].pop()) {
                    self.sides[side].discard.push(card);
                }
            }
            Cost::BreakResource => self.give_up(id),
            Cost::Unstack(_) => {
                let card = self.things[id].under.pop();
                self.sides[side].discard.extend(card);
            }
            Cost::Reveal(_) => self.say(side, "show", "shows", self.known(id).card.title.clone()),
        }
    }
}

impl Cost {
    /// How many there must be to choose from.
    pub(super) fn count(&self) -> usize {
        if let Self::Give(_, count) = self { *count as usize } else { 1 }
    }
}

fn to_pay(cost: &Cost) -> &'static str {
    match cost {
        Cost::Zap(_) => "Who is zapped for this?",
        Cost::Destroy(_) => "Who is destroyed for this?",
        Cost::Reveal(_) => "Which card do you show?",
        Cost::Unstack(_) => "From beneath whom is a card destroyed?",
        Cost::Name(_) => "Whose foe attacks?",
        Cost::TurnResource => "Which resource is turned face down for this?",
        _ => "Which card do you discard for this?",
    }
}

/// "Zap it and pay 2 coins for this?"
pub(super) fn asks(price: &[Cost]) -> Cow<'static, str> {
    let one = |cost: &Cost| match cost {
        Cost::TurnMe => "turn it face down".into(),
        Cost::ZapMe => "zap it".into(),
        Cost::DestroyMe => "destroy it".into(),
        Cost::Coins(count) => format!("pay {}", counted(*count, "coin")),
        Cost::Discard(_) => "discard a card".into(),
        Cost::Give(..) => "discard one of these".into(),
        Cost::Name(_) => "choose one of these".into(),
        Cost::Reveal(_) => "show one of these".into(),
        Cost::Unscore => "destroy a card in its score pile".into(),
        Cost::BreakResource => "destroy one of these".into(),
        Cost::Unstack(_) => "destroy a card beneath it".into(),
        Cost::Zap(_) => "zap one of these".into(),
        Cost::Destroy(_) => "destroy one of these".into(),
        Cost::TurnResource => "turn one of these face down".to_owned(),
    };
    let all = price.iter().map(one).collect::<Vec<_>>().join(" and ");
    match all.split_at_checked(1) {
        Some((first, rest)) => format!("{}{rest} for this?", first.to_uppercase()).into(),
        None => "Do you want to do this?".into(),
    }
}

#[cfg(test)]
#[path = "effects_tests.rs"]
mod tests;
